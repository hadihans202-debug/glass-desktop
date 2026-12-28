//! The lid light (ASUS Slash), one pattern for each moment: the owner's choices, which one is
//! right now, and when to write it. Free of Windows: `hw::slash_write` does the writing.
use crate::extras::Settings;
pub use glass_core::lid_look::{BRIGHT, FULL, Look, NAMES, parse};
use glass_sys::picker_link;

pub const PAUSES: [&str; 6] = ["None", "1 s", "2 s", "3 s", "4 s", "5 s"];

/// "Fills up", with nothing in it yet.
pub fn bar(brightness: u8) -> Look {
    Look::Bar {
        level: 0,
        brightness,
    }
}
/// The bar's steps for a share of the whole: the last one only when it is all done.
pub fn level28(share: f32) -> u8 {
    (share.clamp(0., 1.) * f32::from(FULL)).floor() as u8
}
/// What each of the strip's segments gets for a level, in the order the strip takes them: its
/// last byte is the first segment. The one being filled gets brighter in 4 steps.
pub fn segments(level: u8, brightness: u8) -> [u8; 7] {
    let full = u16::from(brightness.clamp(1, 3)) * 0x55;
    std::array::from_fn(|i| {
        let steps = level.saturating_sub((6 - i as u8) * 4).min(4);
        (full * u16::from(steps) / 4) as u8
    })
}

/// The first [`STATES`] last as long as they are true; the rest play once, for [`FLASH_MS`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Moment {
    Normal,
    Charging,
    Low,
    Game,
    Music,
    Closed,
    Timing,
    Loading,
    Plugged,
    Unplugged,
    Timer,
    Notice,
    Warning,
    Downloads,
}
pub const STATES: usize = 8;
pub const COUNT: usize = 14;
impl Moment {
    /// It has a level to fill the strip with.
    pub fn fills(self) -> bool {
        matches!(self, Self::Charging | Self::Timing | Self::Loading)
    }
}
/// Which state wins when several are true, the strongest first.
const ORDER: [Moment; STATES] = [
    Moment::Closed,
    Moment::Low,
    Moment::Game,
    Moment::Timing,
    Moment::Loading,
    Moment::Music,
    Moment::Charging,
    Moment::Normal,
];
pub struct Info {
    pub moment: Moment,
    pub key: &'static str,
    pub glyph: char,
    pub title: &'static str,
    pub when: &'static str,
    /// The flash it had before there was a choice (an index into [`NAMES`]).
    was: Option<u8>,
}
const fn info(
    moment: Moment,
    key: &'static str,
    glyph: char,
    title: &'static str,
    when: &'static str,
    was: Option<u8>,
) -> Info {
    Info {
        moment,
        key,
        glyph,
        title,
        when,
        was,
    }
}
/// In [`Moment`]'s order.
pub const MOMENTS: [Info; COUNT] = [
    info(
        Moment::Normal,
        "lid_normal",
        '\u{e706}',
        "Normal use",
        "When nothing else is going on.",
        None,
    ),
    info(
        Moment::Charging,
        "lid_charging",
        '\u{e945}',
        "Charging",
        "On the charger, until the battery reaches its limit.",
        None,
    ),
    info(
        Moment::Low,
        "lid_low",
        '\u{e83f}',
        "Battery low",
        "On battery, at 20% or less.",
        None,
    ),
    info(
        Moment::Game,
        "lid_game",
        '\u{e7fc}',
        "A game is running",
        "While a game is on the screen.",
        None,
    ),
    info(
        Moment::Music,
        "lid_music",
        '\u{e8d6}',
        "Music is playing",
        "As long as an app plays music.",
        None,
    ),
    info(
        Moment::Closed,
        "lid_closed",
        '\u{e708}',
        "Lid closed",
        "While the lid is down and the PC stays awake.",
        None,
    ),
    info(
        Moment::Timing,
        "lid_timing",
        '\u{e916}',
        "A timer is running",
        "As long as a Glass timer counts down.",
        None,
    ),
    info(
        Moment::Loading,
        "lid_loading",
        '\u{e896}',
        "A download is running",
        "Until the downloads Glass sees are done.",
        None,
    ),
    info(
        Moment::Plugged,
        "lid_plug",
        '\u{e945}',
        "Charger plugged in",
        "For 6 seconds.",
        Some(2),
    ),
    info(
        Moment::Unplugged,
        "lid_unplug",
        '\u{e83f}',
        "Charger unplugged",
        "For 6 seconds.",
        Some(6),
    ),
    info(
        Moment::Timer,
        "lid_timer",
        '\u{e916}',
        "A timer is done",
        "For 6 seconds, when a Glass timer rings.",
        None,
    ),
    info(
        Moment::Notice,
        "lid_notice",
        '\u{ea8f}',
        "A notification comes",
        "For 6 seconds, when Glass shows a banner.",
        None,
    ),
    info(
        Moment::Warning,
        "lid_warn",
        '\u{e7ba}',
        "Very hot or memory full",
        "For 6 seconds, with the warning.",
        Some(9),
    ),
    info(
        Moment::Downloads,
        "lid_downloads",
        '\u{e896}',
        "Downloads are done",
        "For 6 seconds, when Stay awake was waiting for them.",
        Some(3),
    ),
];

/// What each moment shows; None = no change.
pub type Picks = [Option<Look>; COUNT];
/// `on`: G-Helper's own light is on. The looks nobody chose need that (as they always did):
/// someone who turned the lid off gets no light he did not ask for.
pub fn picks(s: &Settings, on: bool) -> Picks {
    std::array::from_fn(|i| chosen(s, i).or_else(|| usual(i, on)))
}
/// What was chosen for a moment; None = "No change", nothing is stored.
pub fn chosen(s: &Settings, moment: usize) -> Option<Look> {
    let fills = MOMENTS[moment].moment.fills();
    s.get(MOMENTS[moment].key)
        .and_then(parse)
        .filter(|l| fills || !matches!(l, Look::Bar { .. }))
}
/// What a moment shows with nothing chosen for it.
pub fn usual(moment: usize, on: bool) -> Option<Look> {
    let m = &MOMENTS[moment];
    if !on {
        None
    } else if m.moment.fills() {
        Some(bar(3))
    } else {
        m.was.map(Look::new)
    }
}

/// What G-Helper's settings say about the strip.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Host {
    pub present: bool,
    /// Its own look; None: its battery, sound or custom pattern, which can't be put back.
    pub base: Option<Look>,
    /// It keeps the strip dark on battery / with the lid closed.
    pub battery_off: bool,
    pub closed_off: bool,
}
impl Host {
    /// Why the strip can't be used now.
    pub fn blocked(&self, ac: bool) -> Option<&'static str> {
        if self.base.is_none() {
            Some("Not now: G-Helper shows its battery, sound or custom pattern")
        } else if self.battery_off && !ac {
            Some("Not now: G-Helper turns the light off on battery")
        } else {
            None
        }
    }
    pub fn on(&self) -> bool {
        matches!(self.base, Some(Look::Show { .. }))
    }
    /// This moment never shows with G-Helper set as it is.
    pub fn hides(&self, m: Moment) -> Option<&'static str> {
        match m {
            Moment::Low | Moment::Unplugged if self.battery_off => {
                Some("G-Helper turns the light off on battery")
            }
            Moment::Closed if self.closed_off => {
                Some("G-Helper turns the light off when the lid closes")
            }
            _ => None,
        }
    }
}

/// On the charger and still filling (one percent of slack: a full battery sinks a little).
pub fn charging(ac: bool, pct: Option<u8>, stop: i32) -> bool {
    let stop = if stop > 0 { stop } else { 100 };
    ac && pct.is_none_or(|p| i32::from(p) + 1 < stop)
}

/// What the bar's process said is running (`picker_link::LID`). Every number is checked here.
#[derive(Clone, Copy, Debug, Default)]
pub struct Work {
    timer: Option<Timer>,
    /// Its level, and when it was last heard of.
    download: Option<(u8, u64)>,
}
#[derive(Clone, Copy, Debug)]
struct Timer {
    /// ms left when it was told, and the whole time.
    left: u64,
    total: u64,
    at: u64,
    paused: bool,
}
/// The bar says when a kind of work is over, and repeats a download at least every 30 s. This
/// is only for a bar that is gone.
const GONE_MS: u64 = 300_000;
impl Work {
    pub fn hear(&mut self, kind: usize, value: isize, now: u64) {
        match kind {
            picker_link::TIMER | picker_link::PAUSED => {
                let (left, total) = picker_link::unpair(value);
                if total > 0 && left <= total {
                    self.timer = Some(Timer {
                        left: u64::from(left) * 1000,
                        total: u64::from(total) * 1000,
                        at: now,
                        paused: kind == picker_link::PAUSED,
                    });
                }
            }
            picker_link::DOWNLOAD => {
                if let Some(level) = u8::try_from(value).ok().filter(|l| *l <= FULL) {
                    self.download = Some((level, now));
                }
            }
            _ => match kind.checked_sub(picker_link::ENDED) {
                Some(picker_link::TIMER | picker_link::PAUSED) => self.timer = None,
                Some(picker_link::DOWNLOAD) => self.download = None,
                _ => {}
            },
        }
    }
    /// How full a running (or paused) timer is.
    pub fn timer(&mut self, now: u64) -> Option<u8> {
        let gone = |t: &Timer| now.saturating_sub(t.at) > t.left + GONE_MS;
        self.timer = self.timer.filter(|t| t.paused || !gone(t));
        self.timer.map(|t| t.level(now))
    }
    pub fn download(&mut self, now: u64) -> Option<u8> {
        let gone = |at: u64| now.saturating_sub(at) > GONE_MS;
        self.download = self.download.filter(|d| !gone(d.1));
        self.download.map(|d| d.0)
    }
    /// When the timer's bar takes its next step.
    pub fn due(&self, now: u64) -> Option<u64> {
        let t = self.timer.filter(|t| !t.paused)?;
        let next = u64::from(t.level(now)) + 1;
        let at = (next * t.total).div_ceil(u64::from(FULL));
        (next <= u64::from(FULL)).then(|| t.at + at - (t.total - t.left))
    }
}
impl Timer {
    fn level(&self, now: u64) -> u8 {
        let ran = if self.paused {
            0
        } else {
            now.saturating_sub(self.at)
        };
        let done = self.total - self.left.saturating_sub(ran);
        (done * u64::from(FULL) / self.total) as u8
    }
}

pub const FLASH_MS: u64 = 6000;
pub const TRY_MS: u64 = 3000;
/// Two writes are at least this far apart.
pub const GAP_MS: u64 = 1000;
const TRIES: u8 = 3;

/// Which look is right now, and when to write it. Times are ms of one steady clock.
#[derive(Clone, Debug, Default)]
pub struct Lid {
    states: [bool; STATES],
    /// How full a bar is for each state, and in a trial.
    levels: [u8; STATES],
    tried: u8,
    flash: Option<(usize, u64)>,
    trial: Option<(usize, Look, u64)>,
    /// Our look on the strip; None = G-Helper's.
    shown: Option<Look>,
    /// G-Helper may have written over ours: from then on it is written again.
    stale: Option<u64>,
    /// A write failed: what the strip shows is not known.
    dirty: bool,
    /// The write out now, and whether the strip has to be set up for it first: a bar on top of
    /// our own bar is only its seven bytes.
    out: Option<Option<Look>>,
    setup: bool,
    last: Option<u64>,
    failed: Option<(Option<Look>, u8)>,
    was_blocked: bool,
}
impl Lid {
    pub fn state(&mut self, m: Moment, on: bool) {
        if let Some(s) = self.states.get_mut(m as usize) {
            *s = on;
        }
    }
    /// How full the strip is in a state that fills it.
    pub fn level(&mut self, m: Moment, level: u8) {
        if let Some(l) = self.levels.get_mut(m as usize) {
            *l = level.min(FULL);
        }
    }
    /// The write [`Self::next`] just asked for needs the strip set up first.
    pub fn setup(&self) -> bool {
        self.setup
    }
    /// A write now would have to wait this long.
    fn wait(&self, now: u64) -> u64 {
        self.last
            .map_or(0, |l| (l + GAP_MS).saturating_sub(now).min(GAP_MS))
    }
    /// A moment that plays once. One set to "no change" leaves a running one alone.
    pub fn flash(&mut self, m: Moment, picks: &Picks, now: u64) {
        // A chat message does not cut a timer or a warning short.
        let held = m == Moment::Notice
            && self.flash.is_some_and(|f| {
                now < f.1 && [Moment::Timer as usize, Moment::Warning as usize].contains(&f.0)
            });
        if picks[m as usize].is_some() && !held {
            self.flash = Some((m as usize, now + self.wait(now) + FLASH_MS));
        }
    }
    pub fn try_out(&mut self, moment: usize, look: Look, now: u64) {
        // Asked by hand: a strip that did not answer is asked again.
        self.failed = None;
        // A bar goes from empty to full in that time, and then stands full for a moment.
        let full = if matches!(look, Look::Bar { .. }) {
            GAP_MS
        } else {
            0
        };
        self.trial = Some((moment, look, now + self.wait(now) + TRY_MS + full));
    }
    pub fn stale(&mut self, at: u64) {
        self.stale = Some(at);
    }
    /// Something of ours is (or may be) on the strip: G-Helper's look is due before we go.
    pub fn ours(&self) -> bool {
        self.shown.is_some() || self.dirty || self.out.is_some()
    }
    /// The look for now and the moment it comes from. None: G-Helper's own look.
    pub fn wanted(&self, picks: &Picks) -> Option<(usize, Look)> {
        let filled = |look, level| match look {
            Look::Bar { brightness, .. } => Look::Bar { level, brightness },
            _ => look,
        };
        if let Some((m, look, _)) = self.trial {
            return Some((m, filled(look, self.tried)));
        }
        let flash = self.flash.iter().map(|f| f.0);
        let states = ORDER
            .iter()
            .map(|m| *m as usize)
            .filter(|m| *m == Moment::Normal as usize || self.states[*m]);
        flash.chain(states).find_map(|m| {
            let level = self.levels.get(m).copied().unwrap_or(0);
            picks[m].map(|look| (m, filled(look, level)))
        })
    }
    /// What to write now, if anything: `Some(None)` puts G-Helper's look back. The answer goes to
    /// [`Self::wrote`]. `on`: the master switch.
    pub fn next(
        &mut self,
        now: u64,
        picks: &Picks,
        on: bool,
        blocked: bool,
    ) -> Option<Option<Look>> {
        self.flash = self.flash.filter(|f| on && now < f.1);
        self.trial = self.trial.filter(|t| on && now < t.2);
        if let Some((.., end)) = self.trial {
            // One step for each second there is a write.
            let ran = (now + TRY_MS + GAP_MS).saturating_sub(end) / GAP_MS;
            self.tried = (u64::from(FULL) * ran * GAP_MS / TRY_MS).min(FULL.into()) as u8;
        }
        if blocked {
            self.was_blocked = true;
            return None;
        }
        if std::mem::take(&mut self.was_blocked) {
            self.stale = Some(now);
        }
        let want = if on {
            self.wanted(picks).map(|w| w.1)
        } else {
            None
        };
        let again = self.stale.is_some_and(|t| now >= t);
        if again && self.shown.is_none() {
            self.stale = None;
        }
        let redo = self.dirty || again && self.shown.is_some();
        if self.out.is_some() || want == self.shown && !redo || self.wait(now) > 0 {
            return None;
        }
        if !again && self.failed == Some((want, TRIES)) {
            return None;
        }
        if again {
            (self.stale, self.failed) = (None, None);
        }
        self.last = Some(now);
        self.setup = redo || !matches!(self.shown, Some(Look::Bar { .. }));
        self.out = Some(want);
        Some(want)
    }
    pub fn wrote(&mut self, ok: bool, now: u64) {
        let Some(look) = self.out.take() else { return };
        self.last = Some(now);
        self.dirty = !ok;
        if ok {
            (self.shown, self.failed) = (look, None);
        } else {
            let before = self.failed.filter(|f| f.0 == look).map_or(0, |f| f.1);
            self.failed = Some((look, before + 1));
        }
    }
    /// It was asked three times and never took.
    pub fn gave_up(&self) -> bool {
        self.failed.is_some_and(|f| f.1 >= TRIES)
    }
    /// The next time something changes by itself.
    pub fn due(&self, now: u64) -> Option<u64> {
        [
            self.flash.map(|f| f.1),
            self.trial.map(|t| t.2),
            self.stale,
            self.last.map(|l| l + GAP_MS),
        ]
        .into_iter()
        .flatten()
        .filter(|t| *t > now)
        .min()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A strip that only remembers what it was told, and when.
    #[derive(Default)]
    struct Fake {
        lid: Lid,
        now: u64,
        writes: Vec<(u64, Option<Look>)>,
        broken: bool,
    }
    impl Fake {
        fn run(&mut self, picks: &Picks, on: bool, blocked: bool, ms: u64) {
            let end = self.now + ms;
            while self.now < end {
                if let Some(w) = self.lid.next(self.now, picks, on, blocked) {
                    self.writes.push((self.now, w));
                    self.lid.wrote(!self.broken, self.now);
                }
                self.now += 10;
            }
        }
        fn told(&mut self) -> Vec<Option<Look>> {
            std::mem::take(&mut self.writes)
                .into_iter()
                .map(|w| w.1)
                .collect()
        }
    }
    /// Another pattern for every moment.
    fn all() -> Picks {
        std::array::from_fn(|i| Some(Look::new(i as u8)))
    }
    const NONE: Picks = [None; COUNT];

    #[test]
    fn every_moment_writes_its_own_pattern_and_goes_back_to_normal() {
        for (i, m) in MOMENTS.iter().enumerate() {
            assert_eq!(m.moment as usize, i, "{}", m.key);
            let mut f = Fake::default();
            f.run(&all(), true, false, 2000);
            assert_eq!(f.told(), [Some(Look::new(0))], "normal use");
            if i == 0 {
                continue;
            }
            if i < STATES {
                f.lid.state(m.moment, true);
                f.run(&all(), true, false, 20_000);
                assert_eq!(f.told(), [Some(Look::new(i as u8))], "{}: once", m.key);
                f.lid.state(m.moment, false);
            } else {
                f.lid.flash(m.moment, &all(), f.now);
                f.run(&all(), true, false, FLASH_MS - 100);
                assert_eq!(f.told(), [Some(Look::new(i as u8))], "{}", m.key);
            }
            f.run(&all(), true, false, 1500);
            assert_eq!(f.told(), [Some(Look::new(0))], "{}: back", m.key);
        }
    }

    #[test]
    fn a_notification_leaves_the_timer_running() {
        let mut f = Fake::default();
        f.lid.flash(Moment::Timer, &all(), 0);
        f.lid.flash(Moment::Notice, &all(), 1000);
        assert_eq!(
            f.lid.wanted(&all()).map(|w| w.0),
            Some(Moment::Timer as usize)
        );
        f.run(&all(), true, false, FLASH_MS + 100);
        f.lid.flash(Moment::Notice, &all(), f.now);
        assert_eq!(
            f.lid.wanted(&all()).map(|w| w.0),
            Some(Moment::Notice as usize)
        );
    }
    #[test]
    fn try_asks_a_strip_that_gave_up_again() {
        let mut f = Fake {
            broken: true,
            ..Fake::default()
        };
        f.run(&all(), true, false, 10_000);
        assert!(f.lid.gave_up());
        f.told();
        f.broken = false;
        f.lid.try_out(Moment::Timer as usize, Look::new(8), f.now);
        f.run(&all(), true, false, 1500);
        assert_eq!(f.told().first(), Some(&Some(Look::new(8))));
    }

    #[test]
    fn the_stronger_moment_wins_and_the_weaker_one_comes_back() {
        let mut f = Fake::default();
        let shown = |f: &Fake| f.lid.wanted(&all()).map(|w| w.0);
        for m in ORDER.iter().rev() {
            f.lid.state(*m, true);
            assert_eq!(shown(&f), Some(*m as usize));
        }
        f.lid.state(Moment::Closed, false);
        assert_eq!(shown(&f), Some(Moment::Low as usize));
    }

    #[test]
    fn no_change_leaves_the_light_alone() {
        // Nothing chosen: not one write, whatever happens.
        let mut f = Fake::default();
        for m in &MOMENTS {
            f.lid.state(m.moment, true);
            f.lid.flash(m.moment, &NONE, f.now);
            f.run(&NONE, true, false, 2000);
        }
        f.lid.stale(f.now);
        f.run(&NONE, true, false, 2000);
        assert_eq!(f.told(), []);
        // A game with "no change" leaves the music's pattern on.
        let mut p = all();
        p[Moment::Game as usize] = None;
        let mut f = Fake::default();
        f.lid.state(Moment::Music, true);
        f.run(&p, true, false, 2000);
        f.lid.state(Moment::Game, true);
        f.lid.flash(Moment::Timer, &NONE, f.now);
        f.run(&p, true, false, 2000);
        assert_eq!(f.told(), [Some(Look::new(Moment::Music as u8))]);
    }

    #[test]
    fn never_two_writes_within_a_second() {
        let mut f = Fake::default();
        for i in 0..60 {
            f.lid.state(Moment::Game, i % 2 == 0);
            f.run(&all(), true, false, 130);
        }
        assert!(f.writes.len() > 3);
        for w in f.writes.windows(2) {
            assert!(w[1].0 - w[0].0 >= GAP_MS, "{w:?}");
        }
    }

    #[test]
    fn the_switch_off_writes_nothing() {
        let mut f = Fake::default();
        for m in &MOMENTS {
            f.lid.state(m.moment, true);
            f.lid.flash(m.moment, &all(), f.now);
            f.lid.try_out(0, Look::Off, f.now);
            f.run(&all(), false, false, 2000);
        }
        assert_eq!(f.told(), []);
        // Turned off while a pattern of ours is on: G-Helper's look goes back once, then nothing.
        f.lid.state(Moment::Game, true);
        f.run(&all(), true, false, 1500);
        f.told();
        f.run(&all(), false, false, 9000);
        assert_eq!(f.told(), [None]);
        assert!(!f.lid.ours());
    }

    #[test]
    fn try_shows_for_three_seconds_then_what_is_right_for_now() {
        let mut f = Fake::default();
        f.run(&all(), true, false, 500);
        // Half a second after a write: the try starts late, and still gets its 3 s.
        f.lid.try_out(Moment::Timer as usize, Look::new(18), f.now);
        f.lid.state(Moment::Music, true);
        f.run(&all(), true, false, 9000);
        let music = Some(Look::new(Moment::Music as u8));
        let w = std::mem::take(&mut f.writes);
        let told: Vec<_> = w.iter().map(|w| w.1).collect();
        assert_eq!(told, [Some(Look::new(0)), Some(Look::new(18)), music]);
        assert_eq!(w[2].0 - w[1].0, TRY_MS);
        // Nothing chosen anywhere: back to G-Helper's.
        let mut f = Fake::default();
        f.lid.try_out(0, Look::Off, 0);
        f.run(&NONE, true, false, 9000);
        assert_eq!(f.told(), [Some(Look::Off), None]);
    }

    #[test]
    fn a_blocked_strip_gets_nothing_and_ours_again_after() {
        let mut f = Fake::default();
        f.run(&all(), true, false, 2000);
        f.told();
        f.lid.state(Moment::Low, true);
        f.run(&all(), true, true, 5000);
        assert_eq!(f.told(), []);
        f.lid.state(Moment::Low, false);
        f.run(&all(), true, false, 2000);
        assert_eq!(f.told(), [Some(Look::new(0))]);
        // After sleep G-Helper writes its own: ours goes on again, once.
        f.lid.stale(f.now + 5000);
        f.run(&all(), true, false, 12_000);
        assert_eq!(f.told(), [Some(Look::new(0))]);
    }

    #[test]
    fn a_failing_strip_is_asked_three_times() {
        let mut f = Fake {
            broken: true,
            ..Fake::default()
        };
        f.run(&all(), true, false, 20_000);
        assert_eq!(f.told().len(), 3);
        assert!(f.lid.gave_up() && f.lid.ours());
        // The next moment asks again, and once it works all is well.
        f.broken = false;
        f.lid.state(Moment::Game, true);
        f.run(&all(), true, false, 5000);
        assert_eq!(f.told(), [Some(Look::new(Moment::Game as u8))]);
        assert!(!f.lid.gave_up());
    }

    #[test]
    fn the_bar_fills_its_segments_one_after_the_other() {
        assert_eq!(segments(0, 3), [0; 7]);
        assert_eq!(segments(1, 3), [0, 0, 0, 0, 0, 0, 63]);
        assert_eq!(segments(14, 1), [0, 0, 0, 42, 85, 85, 85]);
        assert_eq!(segments(27, 2), [127, 170, 170, 170, 170, 170, 170]);
        assert_eq!(segments(FULL, 3), [255; 7]);
        assert_eq!([0., 0.5, 0.999, 1., 7.].map(level28), [0, 14, 27, 28, 28]);
    }

    /// The strip follows a level, at most once a second, and is set up only when something else
    /// was on it.
    #[test]
    fn a_running_bar_writes_a_step_when_there_is_one() {
        let mut picks = all();
        let at = Moment::Loading as usize;
        picks[at] = Some(bar(2));
        let level = |level| {
            Some(Some(Look::Bar {
                level,
                brightness: 2,
            }))
        };
        let mut lid = Lid::default();
        lid.state(Moment::Loading, true);
        lid.level(Moment::Loading, 3);
        let step = |lid: &mut Lid, now| {
            let w = lid.next(now, &picks, true, false);
            lid.wrote(true, now);
            (w, w.is_some() && lid.setup())
        };
        assert_eq!(step(&mut lid, 0), (level(3), true));
        assert_eq!(step(&mut lid, 5000), (None, false), "the same level");
        lid.level(Moment::Loading, 4);
        assert_eq!(step(&mut lid, 5010), (level(4), false), "only the segments");
        lid.level(Moment::Loading, 9);
        assert_eq!(step(&mut lid, 5500), (None, false), "too soon");
        assert_eq!(step(&mut lid, 6010), (level(9), false));
        // A flash over it, and after sleep: the strip is set up again.
        lid.flash(Moment::Timer, &picks, 8000);
        assert_eq!(step(&mut lid, 8000).0, Some(picks[Moment::Timer as usize]));
        assert_eq!(step(&mut lid, 8000 + FLASH_MS), (level(9), true));
        lid.stale(20_000);
        assert_eq!(step(&mut lid, 20_000), (level(9), true));
        // A write that failed.
        lid.level(Moment::Loading, 10);
        assert_eq!(lid.next(30_000, &picks, true, false), level(10));
        lid.wrote(false, 30_000);
        assert_eq!(step(&mut lid, 31_000), (level(10), true));
    }

    #[test]
    fn trying_a_bar_runs_it_from_empty_to_full() {
        let mut f = Fake::default();
        f.lid.try_out(Moment::Charging as usize, bar(3), 0);
        f.run(&NONE, true, false, 9000);
        let levels: Vec<_> = (f.told().into_iter())
            .map(|w| match w {
                Some(Look::Bar { level, .. }) => Some(level),
                _ => None,
            })
            .collect();
        assert_eq!(levels, [Some(0), Some(9), Some(18), Some(28), None]);
    }

    #[test]
    fn a_timer_steps_by_itself_and_bad_numbers_are_refused() {
        use picker_link::{DOWNLOAD, ENDED, PAUSED, TIMER, pair};
        let mut w = Work::default();
        w.hear(TIMER, pair(5, 0), 0);
        w.hear(TIMER, pair(61, 60), 0);
        w.hear(DOWNLOAD, 29, 0);
        w.hear(DOWNLOAD, -1, 0);
        w.hear(77, 5, 0);
        assert_eq!((w.timer(0), w.download(0), w.due(0)), (None, None, None));
        // 28 s in all, half of them gone: a step each second.
        w.hear(TIMER, pair(14, 28), 1000);
        assert_eq!(w.timer(1000), Some(14));
        assert_eq!(w.due(1000), Some(2000));
        assert_eq!((w.timer(1999), w.timer(2000)), (Some(14), Some(15)));
        assert_eq!((w.timer(15_000), w.due(15_000)), (Some(28), None));
        w.hear(PAUSED, pair(7, 28), 5000);
        assert_eq!((w.timer(900_000), w.due(900_000)), (Some(21), None));
        w.hear(ENDED + TIMER, 0, 900_000);
        assert_eq!(w.timer(900_000), None);
        // A slow download stays; one whose bar is gone does not.
        w.hear(DOWNLOAD, 12, 0);
        assert_eq!(w.download(120_000), Some(12));
        assert_eq!(w.download(GONE_MS + 1), None);
        w.hear(DOWNLOAD, 13, 0);
        w.hear(ENDED + DOWNLOAD, 0, 10);
        assert_eq!(w.download(20), None);
    }

    #[test]
    fn choices_are_stored_by_name_and_junk_is_the_usual_one() {
        let mut s = Settings::default();
        s.values.insert("lid_plug".into(), "junk".into());
        s.values.insert("lid_unplug".into(), "keep".into());
        s.values.insert("lid_game".into(), "Flow:1:0".into());
        s.values.insert("lid_low".into(), "bar:3".into());
        let name = |l: Option<Look>| match l {
            Some(Look::Show { pattern, .. }) => NAMES[usize::from(pattern)],
            Some(Look::Bar { .. }) => "bar",
            _ => "",
        };
        // The flashes from before the choosers, unless G-Helper's light is off.
        let p = picks(&s, true).map(name);
        let mut want = [""; COUNT];
        want[Moment::Plugged as usize] = "Loading";
        want[Moment::Unplugged as usize] = "Flux";
        want[Moment::Warning as usize] = "Hazard";
        want[Moment::Downloads as usize] = "Bit Stream";
        want[Moment::Game as usize] = "Flow";
        for m in [Moment::Charging, Moment::Timing, Moment::Loading] {
            want[m as usize] = "bar";
        }
        assert_eq!(p, want);
        // One picked for Charging before there was a bar stays.
        s.values.insert("lid_charging".into(), "Ramp:3:0".into());
        assert_eq!(name(picks(&s, true)[Moment::Charging as usize]), "Ramp");
        s.values.remove("lid_charging");
        let dark = picks(&s, false);
        assert_eq!(dark.iter().flatten().count(), 1, "only the chosen one");
    }

    #[test]
    fn charging_ends_at_the_limit() {
        assert!(charging(true, Some(50), 80) && charging(true, None, 80));
        assert!(!charging(true, Some(80), 80) && !charging(true, Some(79), 80));
        assert!(!charging(false, Some(50), 80));
        assert!(charging(true, Some(98), 0) && !charging(true, Some(99), 0));
    }
}
