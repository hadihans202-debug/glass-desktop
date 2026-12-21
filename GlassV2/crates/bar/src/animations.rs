//! Reconcile loop lifetimes and direct feedback only on state changes.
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
    Motion::resolve(
        preset,
        id,
        |key| match key {
            "reduce_motion" if s.reduce => Some("1"),
            "anim" if !s.animations => Some("0"),
            _ => s.options.get(key).map(String::as_str),
        },
        glass_ui::windows_motion().unwrap_or(true),
        d.on_battery,
        GAME.get(),
    )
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
        match sample {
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
        }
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
    Ok(())
}
/// What the status glyphs and the battery text show; a change crossfades them.
/// (Wi-Fi, Bluetooth, sound glyph, battery %, mains power).
type Status = (
    (Option<bool>, Option<bool>, bool),
    (Option<bool>, bool),
    char,
    Option<u8>,
    bool,
);
#[derive(Default)]
pub struct Effects {
    status: Option<Status>,
    alternate: Option<activities::Kind>,
    tray_open: bool,
    on_battery: Option<bool>,
    pressed: Option<(Route, Transform)>,
    lit: Option<(usize, u8)>,
    loops: Option<(bool, Charge, u32, bool, bool)>,
    attention: Option<activities::Kind>,
    friday: Option<FridayState>,
    done: Option<activities::Kind>,
    searching: bool,
    tray_at: Option<std::time::Instant>,
}
type FridayState = (
    usize,
    crate::friday::Phase,
    activities::FridayLook,
    bool,
    u32,
    bool,
);
/// Start one FRIDAY state's loops with this motion, or stop them with None,
/// on layers that exist (narrow islands skip the bars and the wash).
fn friday_loops(
    host: &Host,
    (id, phase, look, bubble, fps, _): FridayState,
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
                run(id + 14, Loop::Pulse, 0.)?
            }
        }
        Speaking if !bubble => {
            if look.speak_wave {
                bars(7)?
            } else {
                bars(4)?
            }
        }
        _ => {}
    }
    Ok(())
}
impl Effects {
    /// FRIDAY's loops, compositor-only, started when its phase or look changes.
    /// The old state's loops stop first: its ids are reused by whatever takes
    /// the island next (labels at +3, the charging bolt at +12, battery at +10).
    fn friday(&mut self, host: &mut Host, new: &Placement, s: &Settings, d: &Data) -> Result<()> {
        let now = draw::friday_at(new).and_then(|(id, item, bubble)| {
            let phase = item.friday?;
            let name = if phase == crate::friday::Phase::Listening {
                "friday_listen"
            } else {
                "friday"
            };
            let m = resolve(s, d, Preset::Default, name);
            let on = m.live && !m.instant && !m.fade;
            Some(((id, phase, s.live.friday, bubble, s.fps, on), m))
        });
        let state = now.map(|n| n.0);
        if self.friday == state {
            return Ok(());
        }
        if let Some(old) = self.friday.take() {
            friday_loops(host, old, None)?
        }
        if let Some((new, m)) = now.filter(|n| n.0.5) {
            friday_loops(host, new, Some(m))?
        }
        self.friday = state;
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
            if let Some((r, mut body)) = self.pressed.take()
                && new.rect(r).is_some()
            {
                body.press(1., direct)?;
            }
            if let Some(r) = pressed {
                let mut body = host.anchored(r.key(), [0.5, 0.5])?;
                body.press(0.96, direct)?;
                self.pressed = Some((r, body))
            }
        }
        let light = h.pressed.or(h.hover).map(|route| {
            let key = match route {
                Route::Song => Route::Song.key(),
                r if Route::SIDE.contains(&r) => r.key(),
                _ if new.full => 31,
                Route::Logo | Route::Search | Route::App => draw::LEFT,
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
        if !new.bubbles.is_empty() && old.is_none_or(|p| p.bubbles.is_empty()) {
            let join = old.is_some_and(|p| p.music.w > 0) && !motion.fade && !motion.instant;
            host.seed(1797, 1., if join { 1. } else { 0. })?;
            if join {
                host.anchored(1797, [0.5, 0.5])?;
                host.ease(1797, "Scale.Y", 0.05, 170., glass_ui::Curve::Out, motion)?;
                host.ease(1797, "Opacity", 0., 150., glass_ui::Curve::Leave, motion)?;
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
                    body.press(1., motion)?;
                }
                body.opacity(if shown { 1. } else { 0. }, motion)?;
            }
        }
        if new.toast.is_some() && old.is_none_or(|p| p.toast.is_none()) {
            let notice = resolve(s, d, Preset::Snappy, "live_toast");
            if !notice.instant {
                let mut body = host.anchored(139, [0.5, 0.5])?;
                host.seed(139, if notice.fade { 1. } else { 0.91 }, 0.)?;
                body.press(1., notice)?;
                body.opacity(1., notice)?;
            }
        }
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
            (d.wifi, d.wifi_enabled, d.wifi_local_only),
            (d.bluetooth, d.bluetooth_connected),
            draw::status_symbol(Route::Sound, d, s, 0).0,
            d.battery,
            d.ac,
        );
        let swap = resolve(s, d, Preset::Default, "status");
        if let Some(prior) = self.status.filter(|p| *p != status) {
            for (route, changed) in [
                (Route::Wifi, prior.0 != status.0),
                (Route::Bluetooth, prior.1 != status.1),
                (Route::Sound, prior.2 != status.2),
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
            // Plugging in or out morphs the battery: a small bouncy pop (280 ms class).
            let battery = Route::Battery.key();
            if prior.4 != status.4 && host.layer(battery).is_ok() {
                host.pop(battery, 0.86, Preset::Bouncy, swap)?
            }
        }
        self.status = Some(status);
        // Wi-Fi state unknown (looking for a network): the arcs breathe until it settles.
        let searching = d.wifi.is_none()
            && d.wifi_enabled != Some(false)
            && swap.live
            && !swap.fade
            && !swap.instant;
        // Loops pick their keys by power source: restart on a change.
        let power = self.on_battery.is_some_and(|b| b != d.on_battery);
        if searching != self.searching || (searching && power) {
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
            self.searching = searching;
        }
        let alternate = new.alternate().map(|i| i.kind);
        if old.is_some()
            && alternate.is_some()
            && self.alternate.is_some()
            && alternate != self.alternate
        {
            let swap = resolve(s, d, Preset::Default, "live_bubbles");
            let id = draw::island_base();
            for key in [id + 2, id + 3] {
                if host.layer(key).is_ok() {
                    host.reveal(key, false, swap)?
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
            if let Some(old) = self.friday.take() {
                friday_loops(host, old, None)?
            }
        }
        self.on_battery = Some(d.on_battery);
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
        let charge = if d.charging && resolve(s, d, Preset::Default, "charging").live {
            s.charge
        } else {
            Charge::None
        };
        self.friday(host, new, s, d)?;
        // Island rings stroke on the compositor (H-B1-2): countdowns glide linearly to
        // each 1 s sample, other progress eases; a new colour crossfades 200 ms.
        let rings = resolve(s, d, Preset::Default, "live_bubbles");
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
                    width: draw::RING_W,
                    ms,
                    curve,
                };
                host.ring(key, ring, rings)?;
            }
        }
        // A finished transfer pops its glyph (download look: tick pop).
        let done = new
            .alternate()
            .filter(|i| {
                matches!(i.kind, activities::Kind::Download | activities::Kind::Copy)
                    && i.progress.is_some_and(|p| p >= 0.999)
            })
            .map(|i| i.kind);
        if done.is_some() && self.done != done {
            let key = draw::island_base() + 2;
            if host.layer(key).is_ok() {
                host.pop(key, 0.6, Preset::Bouncy, rings)?;
            }
        }
        self.done = done;
        let state = (eq, charge, s.fps, song, battery);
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
        h.card = (i % 2 == 1).then_some(Route::Tray);
        let (q, n) = draw::render(&ui, 1280, &s, &d, Time::SAMPLE, &h, i * 100)?;
        host.animate_tree(n, resolve(&s, &d, Preset::Default, "layout"))?;
        fx.apply(&mut host, Some(&p), &q, &s, &d, &h)?;
        // Only the outgoing and the incoming picture, never a pile-up.
        for key in [Route::Wifi.key() + 1000, Route::Sound.key() + 1000, 714] {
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
