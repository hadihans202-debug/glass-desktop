//! Reconcile loop lifetimes and direct feedback only on state changes.
use crate::moments::Moment;
use crate::*;
use glass_ui::{Host, Loop, Motion, Preset, Transform};
thread_local! {
    /// The bar loop's game gate (`Fullscreen`), read by every resolve on this thread.
    static GAME: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}
/// Called by the bar loop on each pass with its fullscreen-game state.
pub fn set_game(on: bool) {
    GAME.set(on)
}
/// Motion for one area, re-read on every call: Windows' animation setting (one cheap
/// SystemParametersInfo), the power source and the loop's game state (H-B2-1).
pub fn resolve(s: &Settings, d: &Data, preset: Preset, id: &str) -> Motion {
    resolve_on(s, preset, id, d.on_battery)
}
fn resolve_on(s: &Settings, preset: Preset, id: &str, on_battery: bool) -> Motion {
    Motion::resolve(
        preset,
        id,
        |key| match key {
            "reduce_motion" if s.reduce => Some("1"),
            "anim" if !s.animations => Some("0"),
            _ => s.options.get(key).map(String::as_str),
        },
        glass_ui::windows_motion().unwrap_or(true),
        on_battery,
        GAME.get(),
    )
}
/// Whether a one-off "alive" moment may move: its switch is live, the screen is lit and the
/// battery is not low.
pub(crate) fn alive(m: Motion, off: bool, ac: bool, battery: Option<u8>) -> bool {
    m.live && !m.instant && !m.fade && !off && (ac || battery.is_none_or(|p| p > 20))
}
/// The motion of an "alive" moment under switch `id`, or None when it must not play.
pub(crate) fn lively(s: &Settings, d: &Data, preset: Preset, id: &str) -> Option<Motion> {
    let m = resolve(s, d, preset, id);
    alive(m, glass_sys::screen::off(), d.ac, d.battery).then_some(m)
}
/// How much of the sides' and the island's black sheets shows (OLED care). What he uses, and
/// what says something, is never dimmed.
pub(crate) fn sheet(level: glass_sys::rest::Level, lifted: bool) -> [f32; 2] {
    use glass_sys::rest::Level::*;
    match level {
        _ if lifted => [0., 0.],
        Awake => [0., 0.],
        Still => [0.35, 0.],
        Idle => [0.55, 0.40],
    }
}
/// Sets the sheets of a tree just drawn (`ms` 0) or eases them to a new level.
pub(crate) fn rest(host: &Host, [sides, island]: [f32; 2], ms: f32) -> Result<()> {
    let curve = if ms > 500. {
        glass_ui::Curve::Standard
    } else {
        glass_ui::Curve::Out
    };
    let motion = Motion::resolve(Preset::Default, "island", |_| None, true, false, false);
    for (i, alpha) in [sides, sides, island].into_iter().enumerate() {
        let id = draw::REST + i;
        if host.layer(id).is_ok() {
            host.ease(id, "Opacity", alpha, ms, curve, motion)?;
        }
    }
    Ok(())
}
#[test]
fn the_bar_rests_only_when_left_alone() {
    use glass_sys::rest::Level::*;
    assert_eq!(sheet(Awake, false), [0., 0.]);
    assert_eq!(sheet(Still, false), [0.35, 0.]);
    assert_eq!(sheet(Idle, false), [0.55, 0.40]);
    for level in [Awake, Still, Idle] {
        assert_eq!(sheet(level, true), [0., 0.]);
    }
}
/// The rim's light is one fade, not a loop: "Simple animations on battery" does not stop it, so
/// unplugging, a mode change and a new device light it there too (not on a low battery).
pub(crate) fn edge_light(s: &Settings, d: &Data) -> Option<Motion> {
    let m = resolve_on(s, Preset::Default, "island", false);
    alive(m, glass_sys::screen::off(), d.ac, d.battery).then_some(m)
}
/// The longest wait of the pill's three words (`Host::held`): one line of text, they come as one.
pub(crate) fn words_hold(host: &Host) -> f32 {
    let held = [611, 612, 613].map(|id| host.held(id));
    held.into_iter().fold(0., f32::max)
}
/// Alive 14: the new words come in from one side as the old leave by the other, on the island
/// pill or the music card (whichever keys `host` has). `worded`: the pill showed the old words.
pub(crate) fn slide(host: &Host, forward: bool, worded: bool, motion: Motion) -> Result<()> {
    let held = words_hold(host);
    for (id, out) in [
        (611, false),
        (612, false),
        (613, false),
        (617, true),
        (619, true),
        (620, true),
        (851, false),
        (852, false),
        (1190, true),
        (1191, true),
    ] {
        if host.layer(id).is_ok() {
            // The pill's words (keys below 800) have only a few DIP beside them.
            let reach = if id < 800 { 4. } else { 16. };
            let side = if forward { reach } else { -reach };
            let mut words = song_words(id, out, side);
            if !worded && (611..=613).contains(&id) {
                // Nothing to leave: the new words wait out of sight for their room. The
                // layer's own opacity holds them, so a repainted sprite cannot pop up (B104).
                host.seed(id, 1., 0.)?;
                // One line of text: what holds one word holds all (`transition` adds its own).
                (words.ms, words.delay) = (120., 280. + held - host.held(id));
            }
            host.transition(id, words, out, motion)?;
        }
    }
    Ok(())
}
/// Old words are gone before the new ones can be read.
fn song_words(id: usize, out: bool, side: f32) -> glass_ui::Appear {
    let (ms, delay, x, curve) = if !out {
        (220., 90., side, glass_ui::Curve::Out)
    } else if id < 800 {
        // The pill's own old words go at once, as its words do in `draw::music` (B103).
        (60., 0., -side, glass_ui::Curve::Out)
    } else {
        (110., 0., -side, glass_ui::Curve::Leave)
    };
    glass_ui::Appear {
        ms,
        delay,
        offset: [x, 0.],
        scale: 1.,
        curve,
    }
}
/// Alive 19: after an unlock the bar's items rise in once, left to right.
pub(crate) fn rise(host: &Host, p: &Placement, s: &Settings, motion: Motion) -> Result<()> {
    // Status icons in one shared pill rise with it (draw::status).
    let shared = !s.separate && !p.icons.iter().any(|(r, _)| *r == Route::Center);
    let mut items: Vec<(u32, usize)> = p
        .regions()
        .filter(|(r, _)| !(shared && (r.status() || *r == Route::Center)))
        .map(|(r, b)| (b.x, r.key()))
        .chain(shared.then(|| (p.status.x, Route::Center.key())))
        .chain(p.tray.iter().enumerate().map(|(i, b)| (b.x, TRAY_ID + i)))
        .filter(|item| host.layer(item.1).is_ok())
        .collect();
    items.sort_unstable();
    items.dedup();
    for (i, &(_, id)) in items.iter().enumerate() {
        let from = glass_ui::Appear {
            ms: 220.,
            delay: crate::preview::rise_delay(i, items.len()),
            offset: [0., 12.],
            scale: 1.,
            curve: glass_ui::Curve::Enter,
        };
        host.transition(id, from, false, motion)?;
    }
    Ok(())
}
/// Alive 9: the old cover colour is wiped off the island, the new one under it.
pub(crate) fn pour(host: &Host, motion: Motion) -> Result<()> {
    if host.layer(616).is_ok() {
        host.clip_to(616, 1., 0., glass_ui::Curve::Standard, motion)?;
        host.clip_to(616, 0., 450., glass_ui::Curve::Standard, motion)?;
    }
    Ok(())
}
/// Alive 2: the island's rim lights once and fades.
pub(crate) fn rim(host: &Host, motion: Motion) -> Result<()> {
    if host.layer(618).is_ok() {
        let fade = glass_ui::Appear {
            ms: 900.,
            delay: 0.,
            offset: [0., 0.],
            scale: 1.,
            curve: glass_ui::Curve::Leave,
        };
        host.transition(618, fade, true, motion)?;
    }
    Ok(())
}
#[test]
fn alive_moments_stay_still_when_nothing_may_move() {
    let m = |live, fade, instant| Motion {
        preset: Preset::Default,
        live,
        fade,
        instant,
        speed: 1.,
    };
    assert!(alive(m(true, false, false), false, true, Some(5)));
    assert!(alive(m(true, false, false), false, false, Some(21)));
    assert!(!alive(m(true, false, false), false, false, Some(20)), "low");
    assert!(
        !alive(m(true, false, false), true, true, None),
        "screen off"
    );
    for still in [
        m(false, false, false),
        m(true, true, false),
        m(true, false, true),
    ] {
        assert!(!alive(still, false, true, None));
    }
}
/// The switch that times a bar redraw: a moved or resized island is "Island grows", a new wash
/// "Glass colour change", anything else the layout.
pub fn redraw_motion(s: &Settings, d: &Data, washed: bool, grown: bool) -> Motion {
    let id = if grown {
        "island"
    } else if washed {
        "glass_colour"
    } else {
        "layout"
    };
    resolve(s, d, Preset::Default, id)
}
/// A download's island ring follows "Downloads" (V1's row was the island's), other rings the bubbles.
fn ring_motion(s: &Settings, d: &Data, p: &Placement, key: usize) -> Motion {
    // Ring keys are the pill's or bubble's base + 1, in `items` order.
    let owner = std::iter::once(Route::Song)
        .chain(Route::SIDE)
        .position(|r| draw::ring_key(r) == key);
    let download = owner
        .and_then(|i| p.items.get(i))
        .is_some_and(|i| i.kind == activities::Kind::Download);
    if download {
        resolve(s, d, Preset::Default, "download")
    } else {
        resolve(s, d, Preset::Default, "live_bubbles")
    }
}
/// music_bars_sound (V1 Spectrum): the island's bars move only while the speakers make sound.
/// The default output's peak meter follows the selected bar rate only while music plays on screen;
/// otherwise the meter is dropped (idle cost 0).
#[derive(Default)]
pub struct Sound {
    meter: Option<glass_sys::meter::Meter>,
    failures: u8,
    output: u32,
    loud: Option<std::time::Instant>,
    next: Option<std::time::Instant>,
    pub quiet: bool,
    // Recent peak magnitudes only. Clear immediately on mute, session loss or silence.
    peaks: [f32; draw::VOICE_COUNT.div_ceil(2)],
    level: Option<f32>,
    pub dirty: bool,
}
fn center_peak(host: &Host, id: usize, factor: f32) -> Result<()> {
    let target = host.layer(id)?;
    let mut m = target.TransformMatrix()?;
    m.M22 = factor;
    m.M42 = target.Size()?.Y * (1. - factor) * 0.5;
    target.SetTransformMatrix(m)?;
    Ok(())
}
impl Sound {
    const SILENCE: std::time::Duration = std::time::Duration::from_millis(1500);
    /// How often a silent meter is read: the bars are flat, so only the return of sound counts.
    // shortcut: sound has no start event here, so the bars come back up to 100 ms late (a
    // reading answers the request before it).
    const RESTING: std::time::Duration = std::time::Duration::from_millis(50);
    /// Read the meter when due. True when `quiet` flipped (the bars start or rest).
    pub fn poll(&mut self, on: bool, now: std::time::Instant, fps: u32) -> bool {
        self.poll_endpoint(on, now, fps, false)
    }
    pub fn poll_call(&mut self, on: bool, now: std::time::Instant, fps: u32) {
        self.poll_endpoint(on, now, fps, true);
        if !on {
            self.peaks.fill(0.);
        }
    }
    fn poll_endpoint(&mut self, on: bool, now: std::time::Instant, fps: u32, call: bool) -> bool {
        use glass_sys::meter::{self, Meter, Sample};
        self.dirty = false;
        if !on {
            return self.step(false, None, now);
        }
        self.sync_output(if call {
            meter::communications_generation()
        } else {
            meter::generation()
        });
        if self.next.is_some_and(|due| now < due) {
            return false;
        }
        if self.meter.is_none() {
            self.meter = if call {
                Meter::open_communications()
            } else {
                Meter::open()
            };
        }
        let sample = self
            .meter
            .as_ref()
            .map_or(Sample::Unavailable, Meter::sample);
        if call {
            self.receive_call(sample, now, fps);
            false
        } else {
            self.receive(sample, now, fps)
        }
    }
    fn receive_call(
        &mut self,
        sample: glass_sys::meter::Sample,
        now: std::time::Instant,
        fps: u32,
    ) {
        use glass_sys::meter::Sample;
        // A stale or silent microphone must never inherit the music meter's decorative floor.
        use std::time::Duration;
        match sample {
            Sample::Unavailable => {
                self.receive(sample, now, fps);
            }
            Sample::Pending => {
                self.receive(sample, now, fps);
                if self.loud.is_none_or(|last| {
                    now.saturating_duration_since(last) >= Duration::from_millis(200)
                }) {
                    self.dirty |= self.level.take().is_some();
                }
            }
            Sample::Level(v) => {
                self.failures = 0;
                self.next = Some(now + Duration::from_secs_f64(1. / f64::from(fps.clamp(15, 30))));
                self.loud = Some(now);
                let prior = self.level;
                // Quiet communications inputs can peak near 0.005. Compress above
                // the noise gate so speech clears both minimum drawing heights.
                self.level = if v.is_finite() && v > 0.001 {
                    let signal = v - 0.001;
                    let peak = (signal / (signal + 0.012)).sqrt();
                    let previous = prior.unwrap_or_default();
                    Some(previous + (peak - previous) * if peak > previous { 0.85 } else { 0.45 })
                } else {
                    None
                };
                self.dirty = prior != self.level;
                if let Some(level) = self.level {
                    self.dirty |= self.peaks.iter().any(|v| *v != level);
                    self.peaks.rotate_right(1);
                    self.peaks[0] = level;
                }
            }
        }
        if self.level.is_none() {
            self.peaks.fill(0.);
        }
    }
    pub fn apply_call_strip(&self, host: &Host) -> Result<()> {
        if host.layer(draw::VOICE_START).is_err() {
            return Ok(());
        }
        for i in 0..draw::VOICE_COUNT {
            let factor = self.peaks[i.abs_diff(draw::VOICE_COUNT / 2)].max(0.12);
            center_peak(host, draw::VOICE_START + i, factor)?;
        }
        Ok(())
    }
    fn sync_output(&mut self, output: u32) {
        if self.output != output {
            self.output = output;
            self.peaks.fill(0.);
            self.dirty = self.level.take().is_some();
            self.meter = None;
            self.next = None;
            self.failures = 0;
            self.loud = None;
        }
    }
    fn receive(
        &mut self,
        sample: glass_sys::meter::Sample,
        now: std::time::Instant,
        fps: u32,
    ) -> bool {
        use glass_sys::meter::Sample;
        use std::time::Duration;
        self.next = Some(now + Duration::from_secs_f64(1. / f64::from(fps.clamp(15, 30))));
        let flipped = match sample {
            Sample::Pending => false,
            Sample::Level(peak) => {
                self.failures = 0;
                self.loud.get_or_insert(now);
                self.step(true, Some(peak), now)
            }
            Sample::Unavailable => {
                self.meter = None;
                self.next = Some(now + Duration::from_millis(250u64 << self.failures));
                self.failures = (self.failures + 1).min(4);
                self.loud = None;
                self.dirty = self.level.take().is_some();
                std::mem::replace(&mut self.quiet, false)
            }
        };
        if self.quiet {
            self.next = Some(now + Self::RESTING);
        }
        flipped
    }
    fn step(&mut self, on: bool, peak: Option<f32>, now: std::time::Instant) -> bool {
        if !on {
            self.dirty = self.level.take().is_some();
            (self.meter, self.next, self.loud, self.failures) = (None, None, None, 0);
            return std::mem::replace(&mut self.quiet, false);
        }
        let Some(peak) = peak else { return false };
        let target = if peak >= 0.003 {
            (1. + peak.log10() * 0.34).clamp(0.16, 1.)
        } else {
            0.14
        };
        let old = self.level.unwrap_or(target);
        // Attack quickly and let quieter passages decay over several samples.
        let level = old + (target - old) * if target > old { 0.72 } else { 0.28 };
        self.dirty = self.level.is_none() || (old - level).abs() > 0.002;
        if self.dirty {
            self.level = Some(level);
        }

        if glass_sys::meter::step(peak) > 0 {
            self.loud = Some(now)
        }
        let quiet = self.loud.is_some_and(|t| now - t >= Self::SILENCE);
        std::mem::replace(&mut self.quiet, quiet) != quiet
    }
    pub fn apply_call(&self, host: &Host) -> Result<()> {
        let first = draw::island_base() + 5;
        if host.layer(first).is_ok() {
            for (i, peak) in self.peaks.iter().take(4).enumerate() {
                center_peak(host, first + i, peak.max(0.18))?;
            }
        }
        Ok(())
    }
    pub fn apply_level(&self, host: &Host) -> Result<()> {
        if host.layer(draw::EQ).is_ok() {
            for i in 0..BAR_PERIODS.len() {
                host.meter_height(draw::EQ + i, self.level.unwrap_or(1.))?;
            }
        }
        Ok(())
    }
    /// When the loop must wake for the next read (None: not reading).
    pub fn due(&self) -> Option<std::time::Instant> {
        self.next
    }
}
#[test]
fn music_meter_recovers_after_error_and_device_change() {
    use glass_sys::meter::Sample;
    use std::time::{Duration, Instant};
    let now = Instant::now();
    let mut s = Sound::default();
    for ms in [250, 500, 1000, 2000, 4000, 4000] {
        s.receive(Sample::Unavailable, now, 30);
        assert_eq!(s.due(), Some(now + Duration::from_millis(ms)));
    }
    s.sync_output(1);
    assert!(s.due().is_none());
    s.receive(Sample::Level(0.), now, 30);
    assert!(s.receive(Sample::Level(0.), now + Sound::SILENCE, 30));
    assert!(s.receive(Sample::Unavailable, now + Sound::SILENCE, 30));
    assert!(!s.quiet && s.level.is_none());
    s.receive(Sample::Level(0.8), now + Sound::SILENCE, 15);
    assert_eq!(s.failures, 0);
    s.poll(false, now, 15);
    assert!(s.due().is_none());
}

#[test]
fn bars_rest_in_silence() {
    use std::time::{Duration, Instant};
    let t = Instant::now();
    let mut s = Sound {
        loud: Some(t),
        ..Default::default()
    };
    assert!(!s.step(true, Some(0.2), t));
    assert!(!s.step(true, Some(0.), t + Duration::from_millis(1000)));
    assert!(s.step(true, Some(0.), t + Duration::from_millis(1600)) && s.quiet);
    assert!(s.step(true, Some(0.3), t + Duration::from_millis(1850)) && !s.quiet);
    s.quiet = true;
    assert!(s.step(false, None, t) && !s.quiet && s.next.is_none());
}
#[test]
fn speaker_level_drives_existing_layers() -> Result<()> {
    let ui = glass_ui::Ui::new_proof()?;
    let (_, tree) = draw::render(
        &ui,
        1440,
        &Settings::default(),
        &Data::fixture(true),
        Time::SAMPLE,
        &Interaction::default(),
        0,
    )?;
    let host = ui.host(glass_ui::Kind::Bar, &tree, 200, false)?;
    let mut s = Sound::default();
    let t = std::time::Instant::now();
    s.step(true, Some(0.01), t);
    s.apply_level(&host)?;
    let low = host.layer(draw::EQ)?.TransformMatrix()?.M22;
    s.step(true, Some(0.9), t);
    s.apply_level(&host)?;
    for i in 0..5 {
        assert!(host.layer(draw::EQ + i)?.TransformMatrix()?.M22 > low);
    }
    s.step(false, None, t);
    s.apply_level(&host)?;
    assert_eq!(host.layer(draw::EQ)?.TransformMatrix()?.M22, 1.);
    Ok(())
}
/// Owner's music-bar periods (s): five bars that never fall into step.
pub const BAR_PERIODS: [f32; 5] = [0.45, 0.53, 0.61, 0.68, 0.74];
/// A colour grows up over the bar and sinks again, never see-through: half faded it would show
/// a mix of two hues that the cover does not have.
const FLOW: Loop = Loop::Grow;
/// Bar `i`'s two colour layers: key, phase, period (s).
fn flow(i: usize) -> [(usize, f32, f32); 2] {
    let step = -0.2 * i as f32;
    [
        (draw::EQ_FLOW + i, step, 2.6),
        (draw::EQ_FLOW + 10 + i, step + 0.5, 3.4),
    ]
}
/// Start or stop (ease to rest) bar `i` of an equaliser on its own period.
pub fn bar(host: &Host, id: usize, i: usize, fps: u32, on: bool) -> Result<()> {
    host.cycle(
        id,
        Loop::Height,
        i as f32 * 0.31,
        BAR_PERIODS[i % BAR_PERIODS.len()],
        fps,
        on,
    )?;
    // Only the music bars carry colour layers (FRIDAY's share this loop).
    if id == draw::EQ + i {
        for (key, phase, period) in flow(i) {
            if host.layer(key).is_err() {
                continue;
            }
            if on {
                // (Shown again after a rest.)
                host.seed(key, 1., 1.)?;
                host.cycle(key, FLOW, phase, period, fps, true)?;
            } else {
                // At rest the bar shows its own colour of the three, and no loop runs.
                host.cycle(key, FLOW, phase, period, fps, false)?;
                host.seed(key, 1., 0.)?;
            }
        }
    }
    Ok(())
}
/// What the status glyphs and the battery text show; a change crossfades them.
/// (Wi-Fi, Bluetooth, sound glyph, battery %, mains power, headphones, Focus mode).
type Status = (
    ((Option<bool>, bool), Option<bool>, bool, u8),
    (Option<bool>, bool),
    char,
    Option<u8>,
    bool,
    bool,
    Option<usize>,
);
#[derive(Default)]
pub struct Effects {
    /// The privacy dots showing (mic, camera) and whether they breathe: the bar's, the island's.
    privacy: [Option<(bool, bool, bool)>; 2],
    #[cfg(test)]
    breathed: Vec<(usize, bool)>,
    status: Option<Status>,
    alternate: Option<activities::Kind>,
    grow: Grow,
    tray_open: bool,
    on_battery: Option<bool>,
    /// (The island's glow presses with it.)
    pressed: Option<(Route, Vec<Transform>)>,
    lit: Option<(usize, u8)>,
    loops: Option<(bool, Charge, u32, bool, bool, bool)>,
    attention: Option<activities::Kind>,
    friday: Option<FridayState>,
    /// Her turning rings: their island base, whether they turn, and how fast.
    gyro: Option<(usize, bool, f32)>,
    /// The voice levels of an assistant at the door, newest first; the bars grow out from it.
    voice: [f32; 4],
    done: Option<activities::Kind>,
    /// The AI helper's mark: its pill's or bubble's base, its glyph and whether its ring turns.
    helper: Option<(usize, char, bool)>,
    /// A file tool with no known end works: its glyph pulses (and on battery).
    working: (bool, bool),
    /// The Wi-Fi and Bluetooth glyphs breathing.
    searching: [bool; 2],
    /// The mute stroke is on the bar (drawn once when it appears).
    stroked: bool,
    tray_at: Option<std::time::Instant>,
    /// The trash message whose page has fallen, and whether that page was mounted.
    fell: (Option<String>, bool),
    #[cfg(test)]
    pub(crate) moments: Vec<Moment>,
}
/// What the island's front shows now against before: another activity, or new words of the same
/// one (a file tool's, an AI helper's or the shelf's, or another phase of her pill; a clock's
/// digits only tick, but a timer that rings says new words).
fn island_swap(was: Option<&activities::Item>, now: Option<&activities::Item>) -> [bool; 2] {
    use activities::Kind::{Ai, Job, Shelf, Timer};
    let Some(now) = now else {
        return [false; 2];
    };
    let other = was.is_none_or(|w| w.kind != now.kind);
    // A timer that just rang (or got more time) says new words, a tick does not.
    let rang = |i: &activities::Item| i.kind == Timer && i.countdown == Some(0);
    let said = was.is_some_and(|w| {
        let new =
            matches!(now.kind, Job | Shelf | Ai) || rang(w) != rang(now) || w.friday != now.friday;
        w.label != now.label && new
    });
    [other, said && !other]
}
#[test]
fn a_timer_that_rings_says_new_words_and_a_tick_does_not() {
    let d = Data::default();
    let mut deck = activities::Deck::default();
    deck.request(glass_sys::live::Request::Timer(2), 0);
    let live = Settings::default().live;
    let at = |deck: &activities::Deck, now| {
        let mut items = deck.ordered(&live, &d, now).into_iter();
        items.find(|i| i.kind == activities::Kind::Timer)
    };
    let (early, tick, late) = (at(&deck, 500), at(&deck, 1000), at(&deck, 1500));
    assert!(deck.timer_rang(2000));
    let done = at(&deck, 2000);
    assert_eq!(island_swap(late.as_ref(), done.as_ref()), [false, true]);
    assert_eq!(island_swap(early.as_ref(), tick.as_ref()), [false; 2]);
    deck.add_minute(2000);
    let more = at(&deck, 2000);
    assert_eq!(island_swap(done.as_ref(), more.as_ref()), [false, true]);
}
/// Letting the speak key go says new words; words heard in one phase only cross.
#[test]
fn a_new_phase_says_new_words_and_heard_words_do_not() {
    use crate::friday::Phase::{Listening, Thinking};
    let live = Settings::default().live;
    let at = |phase, words: &str| {
        let mut deck = activities::Deck::default();
        deck.speaking(Some((phase, words.into())));
        let mut items = deck.ordered(&live, &Data::default(), 0).into_iter();
        items.find(|i| i.kind == activities::Kind::Speak)
    };
    let listening = at(Listening, "Listening...");
    let thinking = at(Thinking, "One moment");
    assert_eq!(
        island_swap(listening.as_ref(), thinking.as_ref()),
        [false, true]
    );
    let (buy, milk) = (at(Listening, "buy"), at(Listening, "buy milk"));
    assert_eq!(island_swap(buy.as_ref(), milk.as_ref()), [false; 2]);
}
/// "Timer done" waits for its room: it is never drawn into a pill still too short for it.
#[test]
fn timer_done_waits_for_the_pill_to_grow() -> Result<()> {
    let ui = glass_ui::Ui::new_proof()?;
    let (s, d) = (Settings::default(), Data::fixture(false));
    let mut h = Interaction::default();
    h.activities.request(glass_sys::live::Request::Timer(2), 0);
    let (was, tree) = draw::render(&ui, 1280, &s, &d, Time::SAMPLE, &h, 0)?;
    let mut host = ui.host(glass_ui::Kind::Bar, &tree, 100, false)?;
    let mut fx = Effects::default();
    fx.apply(&mut host, None, &was, &s, &d, &h)?;
    assert!(fx.grow.unseen.is_none() && h.activities.timer_rang(2000));
    let (done, tree) = draw::render(&ui, 1280, &s, &d, Time::SAMPLE, &h, 2000)?;
    host.animate_tree(tree, redraw_motion(&s, &d, false, true))?;
    fx.apply(&mut host, Some(&was), &done, &s, &d, &h)?;
    let swap = resolve(&s, &d, Preset::Default, "live_bubbles");
    assert_eq!(fx.grow.unseen.is_some(), !swap.fade && !swap.instant);
    Ok(())
}
#[test]
fn old_and_new_song_words_are_never_both_readable() {
    // The card's words, and the pill's.
    for (old, new, both) in [(1190, 851, 0.25), (617, 611, 0.05)] {
        let (old, new) = (song_words(old, true, 16.), song_words(new, false, 16.));
        for t in 0..400 {
            let t = t as f32;
            let was = 1. - old.curve.at((t / old.ms).min(1.));
            let is = new.curve.at(((t - new.delay) / new.ms).clamp(0., 1.));
            assert!(was.min(is) <= both, "{t} ms: {was} {is}");
        }
    }
}
/// The island's width on its way, and whether its newest words were seen yet.
#[derive(Clone, Copy, Default)]
struct Grow {
    /// From, to and since when.
    flight: Option<(f32, f32, std::time::Instant)>,
    /// Until then the words that came last still wait for their room.
    unseen: Option<std::time::Instant>,
}
impl Grow {
    /// The width on screen now (the springs that move it do not overshoot).
    fn width(&self, m: Motion, now: std::time::Instant) -> Option<f32> {
        let (from, to, at) = self.flight?;
        let t = now.saturating_duration_since(at).as_secs_f32() * m.speed;
        let x = std::f32::consts::TAU * t / m.preset.params().0;
        Some(to + (from - to) * (1. + x) * (-x).exp())
    }
    /// The pill goes to `to` now; returns the width it has until then (0: it was not there).
    fn go(&mut self, was: u32, to: u32, m: Motion, now: std::time::Instant) -> f32 {
        let shown = self.width(m, now).unwrap_or(was as f32);
        if self.flight.is_none_or(|f| f.1 != to as f32) {
            self.flight = Some((shown, to as f32, now));
        }
        shown
    }
}
#[test]
fn a_pill_turned_round_on_its_way_still_has_its_room() {
    let m = Motion {
        preset: Preset::Default,
        live: true,
        fade: false,
        instant: false,
        speed: 1.,
    };
    let start = std::time::Instant::now();
    let at = |ms| start + std::time::Duration::from_millis(ms);
    let mut grow = Grow::default();
    // Focus stops: the song's small pill for one frame, then "Focus off" in between.
    assert_eq!(grow.go(120, 60, m, at(0)), 120.);
    let shown = grow.go(60, 95, m, at(16));
    assert!(shown > 110., "{shown}");
    // At rest it has the width it went to.
    assert!((grow.go(95, 200, m, at(2000)) - 95.).abs() < 0.1);
}
type FridayState = (
    usize,
    crate::friday::Phase,
    activities::FridayLook,
    bool,
    u32,
    bool,
    bool,
);
/// Start one FRIDAY state's loops with this motion, or stop them with None,
/// on layers that exist (narrow islands skip the bars and the wash).
fn friday_loops(
    host: &Host,
    (id, phase, look, bubble, fps, _, heard): FridayState,
    motion: Option<Motion>,
) -> Result<()> {
    use crate::friday::Phase::*;
    let on = motion.is_some();
    let run = |key: usize, kind: Loop, phase: f32| -> Result<()> {
        if host.layer(key).is_ok() {
            host.repeat(key, kind, phase, fps, on)?
        }
        Ok(())
    };
    let bars = |n: usize| {
        // A level from the door moves them (`Effects::hear`); stopping still brings them to rest.
        let n = if on && heard { 0 } else { n };
        (0..n).try_for_each(|i| {
            if host.layer(id + 5 + i).is_ok() {
                bar(host, id + 5 + i, i, fps, on)?
            }
            Ok::<_, Box<dyn std::error::Error>>(())
        })
    };
    match phase {
        Listening => {
            run(id + 12, Loop::Ripple, 0.)?;
            if !bubble && look.listen_bars {
                bars(5)?
            }
        }
        Thinking => {
            // The orbit turns in the compositor; Wobble's stop resets the angle.
            if look.think_orbit && host.layer(id + 13).is_ok() {
                if let Some(m) = motion {
                    host.download(id + 13, m)?
                } else {
                    host.repeat(id + 13, Loop::Wobble, 0., fps, false)?
                }
            }
            if !bubble && look.think_shimmer {
                run(id + 3, Loop::Sweep, 0.)?
            }
            if !bubble && look.think_sweep {
                run(id + draw::WASH, Loop::Pulse, 0.)?
            }
        }
        Speaking => {
            if look.rings {
                run(id + 2, Loop::Pulse, 0.)?
            }
            if !bubble {
                bars(if look.speak_wave { 7 } else { 4 })?
            }
        }
        _ => {}
    }
    Ok(())
}
/// Her three rings turn about tilted axes in the ring's plane, `rate` turns in 4 s; a new rate
/// goes on from the angle they have. Still, they rest as three leaning ellipses.
fn gyro(host: &Host, id: usize, was: Option<bool>, turns: bool, rate: f32) -> Result<()> {
    const POSES: [([f32; 2], f32); 3] = [([1., 0.], 1.), ([0.5, 0.87], 1.2), ([-0.5, 0.87], 0.8)];
    for (ring, (axis, pose)) in draw::GYRO.into_iter().zip(POSES) {
        let key = id + ring;
        let Ok(layer) = host.layer(key) else {
            continue;
        };
        if was != Some(turns) {
            let mut about = layer.RotationAxis()?;
            (about.X, about.Y, about.Z) = (axis[0], axis[1], 0.);
            layer.SetRotationAxis(about)?;
            host.widget_turn(key, pose, if turns { 4. } else { 0. })?;
        }
        if turns {
            layer
                .TryGetAnimationController(&"RotationAngle".into())?
                .SetPlaybackRate(rate)?;
        }
    }
    Ok(())
}
impl Effects {
    /// A new voice level from an assistant at the door: the middle bars take it, the older ones
    /// travel outwards. Between two levels the compositor eases; a level that stays moves nothing.
    pub fn hear(&mut self, host: &Host, s: &Settings, d: &Data, level: f32) -> Result<()> {
        self.voice.rotate_right(1);
        self.voice[0] = level;
        self.speak(host, s, d)
    }
    /// The bars at the heard levels (at rest, as drawn, when nothing may move).
    fn speak(&self, host: &Host, s: &Settings, d: &Data) -> Result<()> {
        use crate::friday::Phase::{Listening, Speaking};
        let Some((id, phase, look, false, _, true, true)) = self.friday else {
            return Ok(());
        };
        let n = match phase {
            Listening if look.listen_bars => 5,
            Speaking if look.speak_wave => 7,
            Speaking => 4,
            _ => return Ok(()),
        };
        let motion = resolve(s, d, Preset::Default, "friday");
        for i in 0..n {
            let key = id + 5 + i;
            if host.layer(key).is_ok() {
                let level = self.voice[(2 * i).abs_diff(n - 1).div_ceil(2)];
                host.anchored(key, [0.5, 0.5])?;
                host.ease(
                    key,
                    "Scale.Y",
                    0.2 + 0.8 * level,
                    80.,
                    glass_ui::Curve::Out,
                    motion,
                )?;
            }
        }
        Ok(())
    }
    /// FRIDAY's loops, compositor-only, started when its phase or look changes.
    /// The old state's loops stop first: its ids are reused by whatever takes
    /// the island next (labels at +3, the charging bolt at +12, battery at +10).
    fn friday(
        &mut self,
        host: &mut Host,
        new: &Placement,
        s: &Settings,
        d: &Data,
        heard: bool,
    ) -> Result<()> {
        let now = draw::friday_at(new).and_then(|(id, item, bubble)| {
            let phase = item.friday?;
            let name = if phase == crate::friday::Phase::Listening {
                "friday_listen"
            } else {
                "friday"
            };
            let m = resolve(s, d, Preset::Default, name);
            let on = m.live && !m.instant && !m.fade;
            Some(((id, phase, s.live.friday, bubble, s.fps, on, heard), m))
        });
        let state = now.map(|n| n.0);
        // (Apart from the loops: another phase only changes how fast they turn.)
        let rings = state
            .filter(|n| host.layer(n.0 + draw::GYRO[0]).is_ok())
            .map(|n| {
                let m = resolve(s, d, Preset::Default, "friday_rings");
                let turns = n.5 && m.live && !m.instant && !m.fade;
                let rate = if n.1 == crate::friday::Phase::Thinking {
                    3.
                } else {
                    1.
                };
                (n.0, turns, rate * m.speed)
            });
        if !heard {
            self.voice = [0.; 4]
        }
        // (A layer mounted anew lies flat again: its axis points out of the bar.)
        let flat = rings.is_some_and(|n| {
            let ring = host.layer(n.0 + draw::GYRO[0]);
            ring.is_ok_and(|l| l.RotationAxis().is_ok_and(|a| a.Z != 0.))
        });
        if self.gyro != rings || flat {
            if let Some((id, turns, rate)) = rings {
                let was = self.gyro.filter(|g| g.0 == id && !flat).map(|g| g.1);
                gyro(host, id, was, turns, rate)?
            }
            self.gyro = rings;
        }
        if self.friday == state {
            return self.speak(host, s, d);
        }
        if let Some(old) = self.friday.take() {
            friday_loops(host, old, None)?
        }
        if let Some((new, m)) = now.filter(|n| n.0.5) {
            friday_loops(host, new, Some(m))?
        }
        self.friday = state;
        self.speak(host, s, d)
    }
    /// The AI helper's mark, in the pill or in a bubble: an arc turns while it works; when it
    /// needs the owner or is done the arc closes to a full ring, runs its turn to the end, and
    /// the new symbol swells in where the old one fades. (`Moment` adds the bounce.)
    fn helper(&mut self, host: &mut Host, new: &Placement, s: &Settings, d: &Data) -> Result<()> {
        let shown = new.items.iter().take(1 + new.spread).enumerate();
        let now = shown
            .filter(|(_, i)| i.kind == activities::Kind::Ai)
            .map(|(at, item)| {
                let base = match at {
                    0 => draw::island_base(),
                    at => draw::ring_key(Route::SIDE[at - 1]) - 1,
                };
                let turns =
                    item.thinks() && lively(s, d, Preset::Default, "live_bubbles").is_some();
                (base, item.glyph, turns)
            })
            .next();
        if now == self.helper {
            return Ok(());
        }
        let motion = resolve(s, d, Preset::Default, "live_bubbles");
        let was = self.helper;
        let same = was.filter(|w| now.is_some_and(|n| n.0 == w.0));
        // (The ring's layer stays for whatever takes the pill next.)
        if let Some((base, _, true)) = was
            && !(same.is_some() && now.is_some_and(|n| n.2))
            && host.layer(base + 1).is_ok()
        {
            let round = std::f32::consts::TAU;
            host.ease(
                base + 1,
                "RotationAngle",
                round,
                350.,
                glass_ui::Curve::Out,
                motion,
            )?;
        }
        if let Some((base, glyph, turns)) = now {
            if turns && same.is_none_or(|w| !w.2) && host.layer(base + 1).is_ok() {
                host.widget_turn(base + 1, 0., 1.2)?;
            }
            if same.is_some_and(|w| w.1 != glyph) && host.layer(base + 2).is_ok() {
                host.reveal(base + 2, false, motion)?;
                host.pop(base + 2, 0.6, Preset::Bouncy, motion)?;
            }
        }
        self.helper = now;
        Ok(())
    }
    /// Play `moment` on the pill or bubble at `base`, or with no motion leave everything at
    /// rest. The page never stays: at rest it is hidden.
    fn moment(
        &mut self,
        host: &Host,
        base: usize,
        moment: Moment,
        motion: Option<Motion>,
    ) -> Result<()> {
        use glass_ui::{Appear, Curve};
        let key = base + draw::PAGE;
        let Some(motion) = motion else {
            if moment == Moment::Drop {
                let still = resolve(&Settings::default(), &Data::default(), Preset::Default, "");
                let still = Motion {
                    instant: true,
                    ..still
                };
                host.transition(key, Appear::NONE, true, still)?;
            }
            return Ok(());
        };
        #[cfg(test)]
        self.moments.push(moment);
        if moment == Moment::Drop {
            let fall = Appear {
                ms: 320.,
                delay: 80.,
                offset: [0., 10.],
                scale: 0.5,
                curve: Curve::Leave,
            };
            host.transition(key, Appear::NONE, false, motion)?;
            host.transition(key, fall, true, motion)?;
        } else {
            moment.play(host, base, motion)?;
        }
        Ok(())
    }
    pub fn apply(
        &mut self,
        host: &mut Host,
        old: Option<&Placement>,
        new: &Placement,
        s: &Settings,
        d: &Data,
        h: &Interaction,
    ) -> Result<()> {
        let direct = resolve(s, d, Preset::Snappy, "press");
        let mut pressed = h.pressed.map(|r| s.route(r));
        if pressed.is_some_and(|r| new.rect(r).is_none()) {
            pressed = None
        }
        if self.pressed.as_ref().map(|p| p.0) != pressed {
            if let Some((r, bodies)) = self.pressed.take()
                && new.rect(r).is_some()
            {
                for mut body in bodies {
                    body.press(1., direct)?;
                }
            }
            if let Some(r) = pressed {
                let glow = draw::halo_key(r.key());
                let glow = (r == Route::Song && host.layer(glow).is_ok()).then_some(glow);
                let mut bodies = Vec::new();
                for key in std::iter::once(r.key()).chain(glow) {
                    let mut body = host.anchored(key, [0.5, 0.5])?;
                    body.press(0.96, direct)?;
                    bodies.push(body);
                }
                self.pressed = Some((r, bodies))
            }
        }
        let light = h.pressed.or(h.hover).map(|route| {
            let key = match route {
                Route::Song => Route::Song.key(),
                r if Route::SIDE.contains(&r) => r.key(),
                _ if new.full => 31,
                Route::Logo | Route::Search | Route::Grab | Route::App => draw::LEFT,
                _ if s.enabled(BUBBLES) => s.route(route).key(),
                _ => draw::STATUS,
            };
            (key, if h.pressed.is_some() { 100 } else { 62 })
        });
        if self.lit != light {
            if let Some((id, _)) = self.lit
                && host.layer(id).is_ok()
            {
                host.glow(id, 0., direct)?
            }
            if let Some((id, level)) = light
                && host.layer(id).is_ok()
            {
                host.glow(id, level as f32 / 100., direct)?
            }
            self.lit = light;
        }
        // Stack siblings at the first bubble so keyed FLIP can reverse a fan mid-flight.
        let motion = resolve(s, d, Preset::Snappy, "live_bubbles");
        // The neck shows nothing until it is bound to the drop, and is bound again after every
        // new tree. While the last drop leaves, the binding from before it went stays.
        let drops = !motion.fade && !motion.instant;
        if host.layer(draw::JOIN).is_ok() {
            if !new.bubbles.is_empty() {
                host.seed(draw::JOIN, 1., 0.)?;
                if drops {
                    // The island pill and its first drop, by the gap between them as shown.
                    let (island, drop) = (Route::Song.key(), Route::SIDE[0].key());
                    let frames = draw::FILM_FRAMES as usize;
                    let gaps = draw::FILM_GAPS;
                    host.film(draw::JOIN, island, drop, frames, gaps, 100.)?;
                }
            } else if old.is_none_or(|p| p.bubbles.is_empty()) {
                host.seed(draw::JOIN, 1., 0.)?;
            }
        }
        for (i, route) in Route::SIDE.iter().enumerate().take(new.bubbles.len()) {
            let shown = i < new.spread;
            let fresh = old.is_none_or(|p| i >= p.bubbles.len());
            if fresh || old.is_some_and(|p| (i < p.spread) != shown) {
                let key = route.key();
                if fresh && (!shown || (!motion.fade && !motion.instant)) {
                    host.seed(key, if shown { 0.35 } else { 1. }, 0.)?;
                }
                let mut body = host.anchored(key, [-0.35, 0.5])?;
                if fresh && shown {
                    // The drop that parts from the island goes a hair too far and settles.
                    let drop = i == 0 && old.is_some_and(|p| p.music.w > 0);
                    let motion = if drop {
                        resolve(s, d, Preset::Bouncy, "live_bubbles")
                    } else {
                        motion
                    };
                    body.press(1., motion)?;
                }
                body.opacity(if shown { 1. } else { 0. }, motion)?;
            }
        }
        if new.toast.is_some() && old.is_none_or(|p| p.toast.is_none()) {
            let notice = resolve(s, d, Preset::Snappy, "live_toast");
            if !notice.instant {
                for key in [139, draw::halo_key(139)] {
                    if host.layer(key).is_ok() {
                        let mut body = host.anchored(key, [0.5, 0.5])?;
                        host.seed(key, if notice.fade { 1. } else { draw::TOAST }, 0.)?;
                        body.press(1., notice)?;
                        body.opacity(1., notice)?;
                    }
                }
            }
        }
        let moment = lively(s, d, Preset::Bouncy, "island_moments");
        let island = draw::island_base();
        // What only happens on battery keeps its move there; the rest follows the "alive" rule.
        let on_battery = resolve(s, d, Preset::Bouncy, "island_moments");
        let on_battery = (!on_battery.instant && !on_battery.fade && !glass_sys::screen::off())
            .then_some(on_battery);
        let may = |m: Moment| if m.of_battery() { on_battery } else { moment };
        // (A bar just made shows what is there; none of it is an event.)
        if let (Some(old), Some((_, toast))) = (old, &new.toast)
            && let Some(m) = Moment::of_toast(old.toast.as_ref().map(|t| &t.1), toast)
        {
            let done = self.moment(host, draw::toast_glyph() - 2, m, may(m));
            crate::preview::adorn("skipped: toast moment", done);
        }
        let mut front_moves = false;
        for (i, item) in new.items.iter().enumerate().take(1 + new.spread) {
            if let Some(old) = old
                && let Some(m) = Moment::arrival(&old.items, item)
            {
                let base = match i {
                    0 => island,
                    i => draw::ring_key(Route::SIDE[i - 1]) - 1,
                };
                front_moves |= i == 0 && may(m).is_some();
                let done = self.moment(host, base, m, may(m));
                crate::preview::adorn("skipped: arrival moment", done);
            }
        }
        let trash = new.alternate().filter(|i| draw::trashed(i));
        let trash = trash.map(|i| i.label.clone());
        let page = host.layer(draw::island_base() + draw::PAGE).is_ok();
        // Another message plays; a page mounted again under the same one only has to be hidden.
        if page && self.fell != (trash.clone(), true) {
            let told = self.fell.0 == trash;
            let done = self.moment(host, island, Moment::Drop, moment.filter(|_| !told));
            crate::preview::adorn("skipped: page drop", done);
        }
        self.fell = (trash, page);
        let ticks = resolve(s, d, Preset::Default, "clock");
        if let Some(prior) = old {
            // Skip rolling after a suspended or occluded bar catches up.
            // The current time is already installed in the keyed tree.
            let elapsed = (new.clock_second + 86_400 - prior.clock_second) % 86_400;
            let cadence = if s.clock.seconds { 1 } else { 60 };
            if elapsed <= cadence {
                for (key, text, _) in &new.clock {
                    if prior.clock.iter().any(|(k, t, _)| k == key && t != text) {
                        host.reveal(*key, (310..320).contains(key), ticks)?;
                    }
                }
            }
            if new.music.w > prior.music.w && host.layer(611).is_ok() {
                let labels = resolve(s, d, Preset::Default, "layout");
                host.reveal_after_layout(611, labels)?;
                if host.layer(613).is_ok() {
                    host.reveal_after_layout(613, labels)?
                }
                if host.layer(612).is_ok() {
                    host.reveal_after_layout(612, labels)?;
                }
            }
        }
        // Status glyphs, the battery % and the island's activity crossfade on change.
        let status = (
            (
                (d.wifi, d.linking[0]),
                d.wifi_enabled,
                d.wifi_local_only,
                d.wifi_step,
            ),
            (d.bluetooth, d.bluetooth_connected),
            draw::status_symbol(Route::Sound, d, s, 0).0,
            d.battery,
            d.ac,
            d.headphones,
            d.focus,
        );
        let swap = resolve(s, d, Preset::Default, "status");
        if let Some(prior) = self.status.filter(|p| *p != status) {
            for (route, changed) in [
                (Route::Wifi, prior.0 != status.0),
                (Route::Bluetooth, prior.1 != status.1),
                (Route::Sound, prior.2 != status.2),
                // (From off it comes in with the row instead.)
                (Route::Focus, prior.6.is_some() && prior.6 != status.6),
            ] {
                if changed && host.layer(route.key() + 1000).is_ok() {
                    host.reveal(route.key() + 1000, false, swap)?
                }
            }
            if prior.3 != status.3 && host.layer(714).is_ok() {
                host.reveal(714, true, swap)?
            }
            // Bluetooth connecting swells in with its blue (bouncy pop).
            let bt = Route::Bluetooth.key() + 1000;
            if !prior.1.1 && status.1.1 && host.layer(bt).is_ok() {
                host.pop(bt, 0.7, Preset::Bouncy, swap)?
            }
            // Headphones taking over the sound: one small pop (alive 18).
            let sound = Route::Sound.key() + 1000;
            if prior.5 != status.5
                && alive(swap, glass_sys::screen::off(), d.ac, d.battery)
                && host.layer(sound).is_ok()
            {
                host.pop(sound, 0.7, Preset::Bouncy, swap)?
            }
            // Plugging in or out morphs the battery: a small bouncy pop (280 ms class).
            let battery = Route::Battery.key();
            if prior.4 != status.4 && host.layer(battery).is_ok() {
                host.pop(battery, 0.86, Preset::Bouncy, swap)?
            }
        }
        self.status = Some(status);
        // Muting draws a line across the speaker (alive 16); it leaves with the usual fade.
        let line = host.layer(draw::MUTE_LINE).is_ok();
        if line && !self.stroked {
            let id = draw::MUTE_LINE;
            host.anchored(id, [0.5, 0.5])?;
            let turn = std::f32::consts::FRAC_PI_4;
            host.ease(id, "RotationAngle", turn, 0., glass_ui::Curve::Out, swap)?;
            host.clip_to(id, 0., 0., glass_ui::Curve::Out, swap)?;
            host.clip_to(id, 1., 250., glass_ui::Curve::Out, swap)?;
        }
        self.stroked = line;
        // Wi-Fi state unknown (looking for a network), or a network or device clicked in Control
        // Center on its way: the glyph breathes until it settles.
        let moves = swap.live && !swap.fade && !swap.instant;
        let searching = [
            moves && d.wifi_enabled != Some(false) && (d.wifi.is_none() || d.linking[0]),
            moves && d.bluetooth == Some(true) && d.linking[1],
        ];
        // Loops pick their keys by power source: restart on a change.
        let power = self.on_battery.is_some_and(|b| b != d.on_battery);
        if searching[1] != self.searching[1] || (searching[1] && power) {
            let glyph = Route::Bluetooth.key() + 1000;
            if host.layer(glyph).is_ok() {
                host.repeat(glyph, Loop::Pulse, 0., s.fps, searching[1])?;
            }
            self.searching[1] = searching[1];
        }
        let (searching, was) = (searching[0], &mut self.searching[0]);
        if searching != *was || (searching && power) {
            let glyph = Route::Wifi.key() + 1000;
            if host.layer(glyph).is_ok() {
                host.repeat(glyph, Loop::Pulse, 0., s.fps, searching)?;
            }
            for i in 0..4 {
                if host.layer(920 + i).is_ok() {
                    // Bars light in turn, bottom to top, like arcs sweeping outwards.
                    host.repeat(920 + i, Loop::Pulse, -0.15 * i as f32, s.fps, searching)?;
                }
            }
            *was = searching;
        }
        let front = new.alternate();
        let alternate = front.map(|i| i.kind);
        let [other, said] = island_swap(old.and_then(Placement::alternate), front);
        let island = redraw_motion(s, d, false, true);
        let now = std::time::Instant::now();
        let was = old.map_or(new.music.w, |p| p.music.w);
        // (The room it has now: two changes in a row find the pill still on its way.)
        let shown = self.grow.go(was, new.music.w, island, now);
        let unseen = self.grow.unseen.is_some_and(|t| now < t);
        let words = |p: &Placement| p.alternate().map(|i| i.label.clone());
        let ticked = unseen && old.and_then(words) != words(new);
        if let Some(front) = front.filter(|_| old.is_some() && (other || said || ticked)) {
            let swap = resolve(s, d, Preset::Default, "live_bubbles");
            let id = draw::island_base();
            let grows = new.music.w as f32 > shown + 24.;
            let worded = self.alternate.is_some();
            // The old words are gone before the new ones come, and a pill that grows a lot has
            // made room by then: words are never drawn over words or cut by its end.
            let mut wait = if grows { island } else { swap };
            if worded && grows {
                wait.preset = Preset::Snappy
            } else if worded {
                // Out and in within the 150 ms of a label swap.
                wait.preset = Preset::Press;
                wait.speed *= 1.75;
            }
            // `reveal_after_layout` waits this long.
            let hold = 800. * wait.preset.params().0;
            let change = |host: &mut Host, key: usize| -> Result<()> {
                if unseen {
                    // What it replaces never came into sight and must not flash up to leave.
                    let come = glass_ui::Appear {
                        delay: if grows { hold } else { 0. },
                        scale: 1.,
                        ..glass_ui::Appear::ENTER
                    };
                    host.transition(key, come, false, wait)?
                } else {
                    host.reveal_after_layout(key, wait)?
                }
                Ok(())
            };
            if other && worded && host.layer(id + 2).is_ok() {
                // A working glyph pulses, a finished one hops, a moment plays: those start at once.
                if front_moves || front.working() || front.progress.is_some_and(|p| p >= 0.999) {
                    host.reveal(id + 2, false, swap)?
                } else {
                    change(host, id + 2)?
                }
            }
            if (grows || worded) && host.layer(id + 3).is_ok() {
                change(host, id + 3)?;
            }
            // (Half their fade more: until then they are too faint to be seen leaving.)
            let waits = (grows || worded && !unseen) && !wait.fade && !wait.instant;
            self.grow.unseen = waits.then(|| {
                now + std::time::Duration::from_secs_f32((hold + 60.) / wait.speed / 1000.)
            });
        }
        // The ends of the island's glow change colour as its lines do (the engine fades those):
        // the new one comes, the last one goes, both on the pill's edge.
        for slot in 0..2 {
            let on = new.glow.lit(slot);
            let turned = match old {
                Some(old) => old.glow.lit(slot) != on,
                None => new.glow.leaving(slot),
            };
            for key in draw::halo_ends(Route::Song.key(), slot) {
                if turned && host.layer(key).is_ok() {
                    let fade = glass_ui::Appear {
                        scale: 1.,
                        ..glass_ui::Appear::ENTER
                    };
                    let mut motion = island;
                    motion.instant |= old.is_none();
                    host.transition(key, fade, !on, motion)?;
                }
            }
        }
        self.alternate = alternate;
        // The tray chevron turns over while its menu is open (L245).
        let tray = Route::Tray.key() + 1000;
        let open = h.card == Some(Route::Tray);
        let turn = if open { std::f32::consts::PI } else { 0. };
        // A rebuilt glyph layer starts unturned (its landed angle is 0): turn it back to
        // the menu's state, so an open menu never shows a closed chevron. Checked only
        // once the last turn has landed (an animated angle reads its old base value).
        let rebuilt = self.tray_at.is_none_or(|t| t.elapsed().as_millis() > 400)
            && host
                .layer(tray)
                .is_ok_and(|l| l.RotationAngle().is_ok_and(|a| (a - turn).abs() > 0.01));
        if (open != self.tray_open || rebuilt) && host.layer(tray).is_ok() {
            host.anchored(tray, [0.5, 0.5])?;
            let m = resolve(s, d, Preset::Default, "menus");
            host.ease(
                tray,
                "RotationAngle",
                turn,
                if open { 210. } else { 150. },
                glass_ui::Curve::Out,
                m,
            )?;
            self.tray_open = open;
            self.tray_at = Some(std::time::Instant::now());
        }
        // Loops pick interpolated (mains) or stepped (battery) keys when they start:
        // restart them all when the power source changes.
        if self.on_battery.is_some_and(|b| b != d.on_battery) {
            self.loops = None;
            // Keep "breathing" (.2), so the check below stops or restarts the running loops.
            for p in self.privacy.iter_mut().flatten() {
                (p.0, p.1) = (false, false);
            }
            if let Some(old) = self.friday.take() {
                friday_loops(host, old, None)?
            }
            self.gyro = None;
        }
        self.on_battery = Some(d.on_battery);
        // Mic and camera in use: each dot breathes once and rests (V1 Privacy.cs), on the
        // compositor. A still dot is never touched; a breathing one swaps its entrance fade for the loop.
        let privacy = resolve(s, d, Preset::Default, "privacy");
        let breathe = privacy.live && !privacy.fade && !privacy.instant;
        let shown = new.rect(Route::Privacy).is_some();
        let island = [draw::island_base() + 23, draw::island_base() + 24];
        let groups = [
            (
                [330, 331],
                [shown && d.mic && !d.mic_muted, shown && d.camera],
            ),
            (island, island.map(|key| host.layer(key).is_ok())),
        ];
        for (group, (keys, shown)) in groups.into_iter().enumerate() {
            let dots = (shown[0], shown[1], breathe);
            let prior = self.privacy[group];
            if prior != Some(dots) {
                let was = prior.is_some_and(|p| p.2);
                for (key, shown) in keys.into_iter().zip(shown) {
                    if shown && (breathe || was) && host.layer(key).is_ok() {
                        host.repeat(key, Loop::Breathe, 0., s.fps, breathe)?;
                        #[cfg(test)]
                        self.breathed.push((key, breathe));
                    }
                }
                self.privacy[group] = Some(dots);
            }
        }
        let attention = resolve(s, d, Preset::Snappy, "live_bubbles");
        let alert = new
            .alternate()
            .filter(|i| {
                attention.live
                    && !attention.fade
                    && !attention.instant
                    && (i.countdown == Some(0)
                        || i.kind == activities::Kind::Battery
                            && i.progress.is_some_and(|v| v <= 0.05))
            })
            .map(|i| i.kind);
        if self.attention != alert {
            if new.music.w > 0 {
                host.attention(
                    Route::Song.key(),
                    alert.is_some(),
                    alert == Some(activities::Kind::Timer),
                    attention,
                    s.fps,
                )?;
            }
            self.attention = alert;
        }
        let song = new.music.w > 0 && new.alternate().is_none();
        let battery = new.rect(Route::Battery).is_some();
        let eq = h.player.playing(d.playing)
            && !d.quiet
            && resolve(s, d, Preset::Default, "now_bars").live;
        let charge = if d.charging && resolve(s, d, Preset::Default, "battery_charge").live {
            s.charge
        } else {
            Charge::None
        };
        let heard = h.activities.friday_now().is_some_and(|f| f.level.is_some());
        self.friday(host, new, s, d, heard)?;
        // Island rings stroke on the compositor (H-B1-2): countdowns glide linearly to
        // each 1 s sample, other progress eases; a new colour crossfades 200 ms.
        for &(key, progress, argb, clock) in &new.rings {
            if host.layer(key).is_ok() {
                let (ms, curve) = if clock {
                    (1000., glass_ui::Curve::Linear)
                } else {
                    (350., glass_ui::Curve::Out)
                };
                let ring = glass_ui::Ring {
                    progress,
                    argb,
                    width: draw::ring_width(key),
                    ms,
                    curve,
                };
                host.ring(key, ring, ring_motion(s, d, new, key))?;
            }
        }
        self.helper(host, new, s, d)?;
        // A finished transfer pops its glyph (download look: tick pop).
        let done = new
            .alternate()
            .filter(|i| {
                matches!(
                    i.kind,
                    activities::Kind::Download | activities::Kind::Copy | activities::Kind::Job
                ) && i.progress.is_some_and(|p| p >= 0.999)
            })
            .map(|i| i.kind);
        if done.is_some() && self.done != done {
            let key = draw::island_base() + 2;
            if host.layer(key).is_ok() {
                // The pill's tick pops with its ring's switch.
                let ring = ring_motion(s, d, new, draw::ring_key(Route::Song));
                host.pop(key, 0.6, Preset::Bouncy, ring)?;
                let base = draw::island_base();
                let done = self.moment(host, base, Moment::Tick, moment.filter(|_| !ring.instant));
                crate::preview::adorn("skipped: tick moment", done);
            }
        }
        self.done = done;
        let working = new.alternate().is_some_and(|i| i.working())
            && lively(s, d, Preset::Default, "live_bubbles").is_some();
        let working = (working, d.on_battery);
        if self.working != working {
            let glyph = draw::island_base() + 2;
            if (working.0 || self.working.0) && host.layer(glyph).is_ok() {
                host.repeat(glyph, Loop::Pulse, 0., s.fps, working.0)?;
            }
            self.working = working;
        }
        // (Colour layers mounted after the loops started need their own start.)
        let flowing = host.layer(draw::EQ_FLOW).is_ok();
        let state = (eq, charge, s.fps, song, battery, flowing);
        if self.loops != Some(state) {
            if song {
                for i in 0..BAR_PERIODS.len() {
                    bar(host, draw::EQ + i, i, s.fps, eq)?
                }
            }
            if battery {
                for i in 0..5 {
                    let (kind, phase) = if charge == Charge::Shimmer {
                        (Loop::Sweep, -0.125 * i as f32)
                    } else {
                        (Loop::Pulse, 0.)
                    };
                    host.repeat(draw::CHARGE + i, kind, phase, s.fps, charge != Charge::None)?;
                }
            }
            self.loops = Some(state)
        }
        Ok(())
    }
}
#[test]
fn interruptions() -> Result<()> {
    use glass_ui::{Kind, Ui};
    let ui = Ui::new()?;
    let mut s = Settings::default();
    let mut d = Data::fixture(true);
    let mut h = Interaction::default();
    let mut fx = Effects::default();
    let (mut p, n) = draw::render(&ui, 1280, &s, &d, Time::SAMPLE, &h, 0)?;
    let mut host = ui.host(Kind::Bar, &n, 100, false)?;
    fx.apply(&mut host, None, &p, &s, &d, &h)?;

    for i in 0..12 {
        let song = (i % 2 == 0).then_some(Route::Song);
        h.enter(song, 500 * i);
        h.pressed = song;
        d.on_battery = i >= 8;
        s.reduce = i >= 10;
        s.charge = if i < 4 {
            Charge::Pulse
        } else {
            Charge::Shimmer
        };
        let t = Time {
            minute: i as u16,
            ..Time::SAMPLE
        };
        let (q, n) = draw::render(&ui, 1280, &s, &d, t, &h, i * 500)?;
        assert!(1280u32.abs_diff(q.music.x * 2 + q.music.w) <= 1);
        host.animate_tree(n, resolve(&s, &d, Preset::Default, "layout"))?;
        fx.apply(&mut host, Some(&p), &q, &s, &d, &h)?;
        assert_eq!(fx.loops.map(|v| v.0), Some(i < 8));
        // Previous and current digit only, including a reduced-motion reversal.
        assert!(host.layer(314)?.Children()?.Count()? <= 2);
        p = q;
    }
    Ok(())
}

#[test]
fn battery_while_charging_follows_its_row() -> Result<()> {
    use glass_ui::{Kind, Ui};
    let ui = Ui::new()?;
    let mut s = Settings::default();
    s.options.insert("anim_follow_windows".into(), "0".into());
    s.charge = Charge::Pulse;
    let mut d = Data::fixture(true);
    (d.charging, d.on_battery) = (true, false);
    for (row, charge) in [(None, Charge::Pulse), (Some("0"), Charge::None)] {
        if let Some(v) = row {
            s.options.insert("anim_battery_charge".into(), v.into());
        }
        let mut fx = Effects::default();
        let h = Interaction::default();
        let (p, n) = draw::render(&ui, 1280, &s, &d, Time::SAMPLE, &h, 0)?;
        let mut host = ui.host(Kind::Bar, &n, 100, false)?;
        fx.apply(&mut host, None, &p, &s, &d, &h)?;
        assert_eq!(fx.loops.map(|v| v.1), Some(charge));
    }
    Ok(())
}

#[test]
fn bar_redraws_and_download_rings_follow_their_rows() -> Result<()> {
    use glass_ui::Ui;
    let ui = Ui::new()?;
    let mut s = Settings::default();
    s.options.insert("anim_follow_windows".into(), "0".into());
    let mut d = Data::fixture(true);
    d.on_battery = false;
    let h = Interaction {
        activities: activities::Deck::preview("download", 0),
        ..Default::default()
    };
    let (p, _) = draw::render(&ui, 1280, &s, &d, Time::SAMPLE, &h, 0)?;
    let key = p.rings.first().ok_or("no download ring")?.0;
    for (row, washed, grown, ring) in [
        ("anim_island", false, true, false),
        ("anim_glass_colour", true, false, false),
        ("anim_download", false, false, true),
    ] {
        assert!(!redraw_motion(&s, &d, washed, grown).instant);
        assert!(!ring_motion(&s, &d, &p, key).instant);
        s.options.insert(row.into(), "0".into());
        assert_eq!(redraw_motion(&s, &d, washed, grown).instant, !ring, "{row}");
        assert_eq!(ring_motion(&s, &d, &p, key).instant, ring, "{row}");
        assert!(!redraw_motion(&s, &d, false, false).instant, "{row}");
        s.options.remove(row);
    }
    Ok(())
}
#[test]
fn privacy_dots_breathe_until_their_row_or_reduce_motion_stops_them() -> Result<()> {
    use glass_ui::{Kind, Ui};
    let ui = Ui::new()?;
    let mut s = Settings::default();
    s.options.insert("anim_follow_windows".into(), "0".into());
    let mut d = Data::fixture(true);
    (d.mic, d.mic_muted, d.camera, d.on_battery) = (true, false, true, false);
    let h = Interaction::default();
    let mut fx = Effects::default();
    let (p, n) = draw::render(&ui, 1280, &s, &d, Time::SAMPLE, &h, 0)?;
    let mut host = ui.host(Kind::Bar, &n, 100, false)?;
    fx.apply(&mut host, None, &p, &s, &d, &h)?;
    assert_eq!(fx.privacy[0], Some((true, true, true)));
    s.options.insert("anim_privacy".into(), "0".into());
    fx.apply(&mut host, Some(&p), &p, &s, &d, &h)?;
    assert_eq!(fx.privacy[0], Some((true, true, false)));
    s.options.remove("anim_privacy");
    s.reduce = true;
    fx.apply(&mut host, Some(&p), &p, &s, &d, &h)?;
    assert_eq!(fx.privacy[0], Some((true, true, false)));
    // Unplugged while breathing: the running loops are stopped.
    s.reduce = false;
    fx.apply(&mut host, Some(&p), &p, &s, &d, &h)?;
    fx.breathed.clear();
    d.on_battery = true;
    fx.apply(&mut host, Some(&p), &p, &s, &d, &h)?;
    assert_eq!(fx.breathed, [(330, false), (331, false)]);
    Ok(())
}
#[test]
fn island_privacy_dots_breathe_like_the_bars_own() -> Result<()> {
    use glass_ui::{Kind, Ui};
    let ui = Ui::new()?;
    let mut s = Settings::default();
    s.options.insert("anim_follow_windows".into(), "0".into());
    let mut d = Data::fixture(true);
    (d.mic, d.mic_muted, d.camera, d.on_battery) = (true, false, true, false);
    let h = Interaction {
        activities: activities::Deck::preview("timer", 0),
        ..Default::default()
    };
    let mut fx = Effects::default();
    let (p, n) = draw::render(&ui, 1280, &s, &d, Time::SAMPLE, &h, 0)?;
    let mut host = ui.host(Kind::Bar, &n, 100, false)?;
    fx.apply(&mut host, None, &p, &s, &d, &h)?;
    let island = [draw::island_base() + 23, draw::island_base() + 24];
    for key in island {
        assert!(fx.breathed.contains(&(key, true)), "{:?}", fx.breathed);
    }
    fx.breathed.clear();
    s.reduce = true;
    fx.apply(&mut host, Some(&p), &p, &s, &d, &h)?;
    for key in island {
        assert!(fx.breathed.contains(&(key, false)), "{:?}", fx.breathed);
    }
    Ok(())
}
#[test]
fn fan_retargets_without_losing_hit_regions() -> Result<()> {
    use glass_ui::{Kind, Ui};
    let ui = Ui::new()?;
    let mut s = Settings::default();
    let d = Data::fixture(true);
    let mut h = Interaction::default();
    let mut fx = Effects::default();
    let (mut p, n) = draw::render(&ui, 1080, &s, &d, Time::SAMPLE, &h, 0)?;
    let mut host = ui.host(Kind::Bar, &n, 150, false)?;
    fx.apply(&mut host, None, &p, &s, &d, &h)?;
    for i in 0..8 {
        s.reduce = i >= 5;
        h.fan = i % 2 == 1;
        h.activities = activities::Deck::preview(
            if i == 7 {
                ""
            } else {
                "timer.stopwatch.calendar.download.shelf.vpn.hotspot"
            },
            0,
        );
        let (q, n) = draw::render(&ui, 1080, &s, &d, Time::SAMPLE, &h, i * 30)?;
        if i < 7 {
            assert_eq!(q.spread, if h.fan { 7 } else { 1 });
            assert_eq!(q.badge.is_some(), !h.fan);
        }
        for (i, r) in q.bubbles.iter().take(q.spread).enumerate() {
            assert_eq!(q.at(r.x + 5, r.y + 8), Some(Route::SIDE[i]));
            assert!(r.end() + 8 <= q.right.x);
        }
        if i < 2 {
            let dir = std::path::Path::new("../../target/island-pictures");
            std::fs::create_dir_all(dir)?;
            glass_ui::diagnostics::png(
                &dir.join(format!("fan-{i}.png")),
                1080,
                q.height,
                ui.offscreen(&n, 100)?,
            )?;
        }
        host.animate_tree(n, resolve(&s, &d, Preset::Default, "layout"))?;
        fx.apply(&mut host, Some(&p), &q, &s, &d, &h)?;
        p = q;
    }
    assert!(p.bubbles.is_empty());
    Ok(())
}

#[test]
fn overflow_count_reserves_group_gap() -> Result<()> {
    let ui = glass_ui::Ui::new()?;
    let s = Settings::default();
    let d = Data::fixture(true);
    let h = Interaction {
        fan: true,
        activities: activities::Deck::preview(
            "timer.stopwatch.calendar.download.shelf.vpn.hotspot.focus",
            0,
        ),
        ..Default::default()
    };
    let mut counted = false;
    for width in (480..=1080).step_by(10) {
        let (p, _) = draw::render(&ui, width, &s, &d, Time::SAMPLE, &h, 0)?;
        if let Some(badge) = p.badge {
            assert!(badge.end() + GAP <= p.right.x);
            assert!(p.spread + 1 < p.items.len());
            counted = true;
        }
    }
    assert!(counted);
    Ok(())
}

#[test]
fn attention_stops_on_dismissal_and_reduce() -> Result<()> {
    let ui = glass_ui::Ui::new()?;
    let mut d = Data::fixture(false);
    d.charging = false;
    d.ac = false;
    d.battery = Some(6);
    let mut s = Settings::default();
    let mut h = Interaction::default();
    h.activities.start_timer(10, 0);
    let (mut old, n) = draw::render(&ui, 1280, &s, &d, Time::SAMPLE, &h, 0)?;
    assert_eq!(old.alternate().and_then(|i| i.countdown), Some(10));
    let mut host = ui.host(glass_ui::Kind::Bar, &n, 150, false)?;
    let mut fx = Effects::default();
    fx.apply(&mut host, None, &old, &s, &d, &h)?;
    use activities::Kind::{Battery, Timer};
    for (now, pct, reduce, expected) in [
        (10000, 6, false, Some(Timer)),
        (10100, 6, true, None),
        (10200, 6, false, Some(Timer)),
        (10300, 6, false, None),
        (10400, 5, false, Some(Battery)),
        (10500, 5, true, None),
    ] {
        if now == 10300 {
            h.activities.tap(Timer, now);
        }
        d.battery = Some(pct);
        s.reduce = reduce;
        let (new, node) = draw::render(&ui, 1280, &s, &d, Time::SAMPLE, &h, now)?;
        host.set_tree(node)?;
        fx.apply(&mut host, Some(&old), &new, &s, &d, &h)?;
        assert!(fx.attention == expected, "time {now}");
        old = new;
    }
    Ok(())
}

#[test]
fn bar_periods_follow_the_owner_pick() {
    assert_eq!(BAR_PERIODS[0], 0.45);
    assert_eq!(BAR_PERIODS[3], 0.68);
    assert!(
        BAR_PERIODS.windows(2).all(|p| p[0] < p[1]),
        "four distinct periods"
    );
}

#[test]
fn status_glyph_swaps_crossfade_and_power_restarts_loops() -> Result<()> {
    use glass_ui::{Kind, Ui};
    let ui = Ui::new()?;
    let s = Settings::default();
    let mut d = Data::fixture(true);
    let mut h = Interaction::default();
    let mut fx = Effects::default();
    let (mut p, n) = draw::render(&ui, 1280, &s, &d, Time::SAMPLE, &h, 0)?;
    let mut host = ui.host(Kind::Bar, &n, 100, false)?;
    fx.apply(&mut host, None, &p, &s, &d, &h)?;
    for i in 0..6 {
        d.wifi = Some(i % 2 == 0);
        d.muted = i % 3 == 0;
        d.battery = Some(40 + i as u8);
        d.on_battery = i >= 3;
        d.focus = [None, Some(0), Some(1), Some(1), None, Some(3)][i as usize];
        h.card = (i % 2 == 1).then_some(Route::Tray);
        let (q, n) = draw::render(&ui, 1280, &s, &d, Time::SAMPLE, &h, i * 100)?;
        host.animate_tree(n, resolve(&s, &d, Preset::Default, "layout"))?;
        fx.apply(&mut host, Some(&p), &q, &s, &d, &h)?;
        // Only the outgoing and the incoming picture, never a pile-up.
        let focus = Route::Focus.key() + 1000;
        assert_eq!(host.layer(focus).is_ok(), d.focus.is_some());
        for key in [
            Route::Wifi.key() + 1000,
            Route::Sound.key() + 1000,
            focus,
            714,
        ] {
            if let Ok(layer) = host.layer(key) {
                assert!(layer.Children()?.Count()? <= 2, "key {key}");
            }
        }
        assert_eq!(fx.on_battery, Some(d.on_battery));
        if host.layer(Route::Tray.key() + 1000).is_ok() {
            assert_eq!(fx.tray_open, h.card.is_some());
        }
        p = q;
    }
    Ok(())
}

#[test]
fn quiet_communications_peaks_clear_both_drawing_floors() {
    use glass_sys::meter::Sample;
    let mut meter = Sound::default();
    let now = std::time::Instant::now();
    for v in [0.001, 0.002, 0.0052] {
        meter.receive_call(Sample::Level(v), now, 30);
    }
    assert!(meter.peaks[0] > meter.peaks[1] && meter.peaks[1] > 0.18);
    assert_eq!(meter.peaks[2], 0.);
    meter.receive_call(Sample::Level(f32::NAN), now, 30);
    assert!(meter.peaks.iter().all(|p| *p == 0.));
}
#[test]
fn island_call_meter_clears_on_loss_without_audio() {
    use glass_sys::meter::Sample;
    let mut meter = Sound::default();
    let now = std::time::Instant::now();
    meter.receive_call(Sample::Level(0.5), now, 30);
    assert!(meter.level.is_some());
    assert!(meter.peaks[0] > 0. && meter.peaks[1] == 0.);
    meter.receive_call(Sample::Level(0.), now, 30);
    assert!(meter.peaks.iter().all(|v| *v == 0.));
    assert!(meter.level.is_none() && meter.dirty);
    meter.receive_call(Sample::Level(0.5), now, 30);
    meter.receive_call(
        Sample::Pending,
        now + std::time::Duration::from_millis(300),
        30,
    );
    assert!(meter.level.is_none() && meter.dirty);
    meter.receive_call(Sample::Level(0.5), now, 30);
    meter.receive_call(Sample::Unavailable, now, 30);
    assert!(meter.level.is_none());
    meter.receive_call(Sample::Level(0.4), now, 30);
    assert!(meter.peaks.iter().any(|v| *v > 0.));
    meter.poll_call(false, now, 30);
    assert!(meter.level.is_none() && meter.due().is_none() && meter.meter.is_none());
    assert!(meter.dirty && meter.peaks.iter().all(|v| *v == 0.));
    meter.receive_call(Sample::Level(0.5), now, 30);
    assert!(meter.peaks[0] > 0. && meter.peaks[1..].iter().all(|v| *v == 0.));
}

#[test]
fn equaliser_colours_drift_slowly_and_one_bar_after_another() {
    for i in 0..BAR_PERIODS.len() {
        let [second, third] = flow(i);
        assert_eq!(
            (second.0, third.0),
            (draw::EQ_FLOW + i, draw::EQ_FLOW + 10 + i)
        );
        assert!(
            second.2 >= 2. && third.2 > second.2,
            "slow, and not in step"
        );
        if i > 0 {
            assert!(
                flow(i - 1)[0].1 > second.1,
                "the wave travels along the bars"
            );
        }
    }
}
#[test]
fn the_mute_stroke_and_the_unlock_rise_run_on_the_bar() -> Result<()> {
    let ui = glass_ui::Ui::new_proof()?;
    let s = Settings::default();
    let mut d = Data::fixture(false);
    (d.muted, d.mute_line, d.headphones, d.wifi_step) = (true, true, true, 1);
    let h = Interaction::default();
    let (p, tree) = draw::render(&ui, 1440, &s, &d, Time::SAMPLE, &h, 0)?;
    let mut host = ui.host(glass_ui::Kind::Bar, &tree, 100, false)?;
    Effects::default().apply(&mut host, None, &p, &s, &d, &h)?;
    let motion = Motion {
        preset: Preset::Default,
        live: true,
        fade: false,
        instant: false,
        speed: 1.,
    };
    rise(&host, &p, &s, motion)
}
#[test]
fn a_silent_meter_is_read_less_often() {
    use glass_sys::meter::Sample;
    use std::time::{Duration, Instant};
    let t = Instant::now();
    let mut s = Sound::default();
    s.receive(Sample::Level(0.), t, 30);
    let later = t + Sound::SILENCE;
    s.receive(Sample::Level(0.), later, 30);
    assert!(s.quiet);
    assert_eq!(s.due(), Some(later + Sound::RESTING));
    // A reading answers the request before it: two gaps must stay within 100 ms.
    assert!(2 * Sound::RESTING <= Duration::from_millis(100));
    s.receive(Sample::Pending, later, 30);
    assert_eq!(s.due(), Some(later + Sound::RESTING));
    // The first sound brings the full rate back.
    s.receive(Sample::Level(0.5), later, 30);
    assert!(!s.quiet);
    assert_eq!(s.due(), Some(later + Duration::from_secs_f64(1. / 30.)));
}
/// M1: the bolt drops, the tick hops and the page falls, once per event; the page is never
/// left over the bin, whatever the switch, Reduce motion or a new mount says.
#[test]
fn each_island_moment_plays_once_and_the_page_is_never_left() -> Result<()> {
    use glass_sys::live::{Confirm, Request};
    let ui = glass_ui::Ui::new_proof()?;
    let mut s = Settings::default();
    s.options.insert("anim_follow_windows".into(), "0".into());
    let mut d = Data::fixture(false);
    (d.on_battery, d.ac, d.battery) = (false, true, Some(80));
    let trash = |n: u32| {
        let mut h = Interaction::default();
        for _ in 0..n {
            h.activities.request(
                Request::Confirm(Confirm {
                    what: "trash".into(),
                    count: 1,
                    ..Default::default()
                }),
                0,
            );
        }
        h
    };
    let toast = |label: &str, p: &mut Placement| {
        if let Some((_, item)) = &mut p.toast {
            (item.label, item.glyph) = (label.into(), '\u{e945}');
        }
    };
    // Bolt: only as "Plugged in" appears.
    let mut h = Interaction {
        activities: activities::Deck::preview("toast", 0),
        ..Default::default()
    };
    let (mut p, tree) = draw::render(&ui, 1440, &s, &d, Time::SAMPLE, &h, 0)?;
    assert!(p.toast.is_some());
    let mut host = ui.host(glass_ui::Kind::Bar, &tree, 100, false)?;
    let mut fx = Effects::default();
    toast("Unplugged", &mut p);
    fx.apply(&mut host, None, &p, &s, &d, &h)?;
    assert!(fx.moments.is_empty());
    let (mut before, _) = draw::render(&ui, 1440, &s, &d, Time::SAMPLE, &h, 0)?;
    toast("Unplugged", &mut before);
    toast("Plugged in · 64%", &mut p);
    fx.apply(&mut host, Some(&before), &p, &s, &d, &h)?;
    fx.apply(&mut host, Some(&p), &p, &s, &d, &h)?;
    assert_eq!(std::mem::take(&mut fx.moments), [Moment::Bolt]);
    // Page: once per message, again for a second file.
    let page = draw::island_base() + draw::PAGE;
    for n in [1, 1, 2] {
        h = trash(n);
        let (q, tree) = draw::render(&ui, 1440, &s, &d, Time::SAMPLE, &h, 1)?;
        host.animate_tree(tree, resolve(&s, &d, Preset::Default, "layout"))?;
        assert!(host.layer(page).is_ok(), "no page");
        fx.apply(&mut host, Some(&p), &q, &s, &d, &h)?;
        p = q;
    }
    assert_eq!(std::mem::take(&mut fx.moments), [Moment::Drop; 2]);
    // Switch off, or Reduce motion: hidden at once, and a page mounted anew too.
    for reduce in [false, true] {
        s.reduce = reduce;
        let off = if reduce { "1" } else { "0" };
        s.options.insert("anim_island_moments".into(), off.into());
        let (q, tree) = draw::render(&ui, 1440, &s, &d, Time::SAMPLE, &h, 1)?;
        let mut host = ui.host(glass_ui::Kind::Bar, &tree, 100, false)?;
        let mut fx = Effects::default();
        fx.apply(&mut host, None, &q, &s, &d, &h)?;
        assert!(fx.moments.is_empty());
        assert_eq!(host.layer(page)?.Opacity()?, 0., "a page over the bin");
    }
    s.reduce = false;
    s.options.remove("anim_island_moments");
    let (q, tree) = draw::render(&ui, 1440, &s, &d, Time::SAMPLE, &h, 1)?;
    let mut host = ui.host(glass_ui::Kind::Bar, &tree, 100, false)?;
    let mut again = Effects {
        fell: (fx.fell.0.clone(), false),
        ..Default::default()
    };
    again.apply(&mut host, None, &q, &s, &d, &h)?;
    assert!(again.moments.is_empty(), "the same message fell already");
    assert_eq!(host.layer(page)?.Opacity()?, 0.);
    Ok(())
}
#[test]
fn the_done_tick_hops_with_both_its_switches_on() -> Result<()> {
    let ui = glass_ui::Ui::new_proof()?;
    let mut d = Data::fixture(false);
    (d.on_battery, d.ac, d.battery) = (false, true, Some(80));
    let h = Interaction {
        activities: activities::Deck::preview("download", 0),
        ..Default::default()
    };
    for (off, hops) in [("", 1), ("anim_download", 0), ("anim_island_moments", 0)] {
        let mut s = Settings::default();
        s.options.insert("anim_follow_windows".into(), "0".into());
        s.options.insert(off.into(), "0".into());
        let (mut p, tree) = draw::render(&ui, 1440, &s, &d, Time::SAMPLE, &h, 0)?;
        let mut host = ui.host(glass_ui::Kind::Bar, &tree, 100, false)?;
        let mut fx = Effects::default();
        p.items[0].progress = Some(1.);
        fx.apply(&mut host, None, &p, &s, &d, &h)?;
        fx.apply(&mut host, Some(&p), &p, &s, &d, &h)?;
        assert_eq!(fx.moments, vec![Moment::Tick; hops], "off: {off}");
    }
    Ok(())
}
