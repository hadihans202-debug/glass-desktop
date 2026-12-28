//! Pure rules (no Windows calls), so each branch has a unit test.
use std::time::{Duration, Instant};

pub const LIFE: Duration = Duration::from_millis(1500);
pub const MERGE: Duration = Duration::from_secs(3);

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Kind {
    Volume,
    Brightness,
    /// The default microphone muted or on (flag: muted); no bar.
    Mic,
    /// G-Helper's keyboard light, 0..=3 as value 0, 1/3, 2/3, 1.
    Keyboard,
    /// Charger plugged in (flag) or out; value: the battery level.
    Charger,
    /// G-Helper's power mode changed (its Fn key, G-Helper or ModePicker); value: `mode_value`.
    Mode,
}
impl Kind {
    /// G-Helper answers these keys with a popup of its own at the same moment.
    pub fn ghelper_key(self) -> bool {
        matches!(self, Self::Mic | Self::Keyboard)
    }
}
/// The power modes the HUD names, in ModePicker's order: (name, Segoe glyph, light, dark ink).
/// Glyphs are V1's (Dropdowns.cs ModeGlyph); colours the owner's (IconColors "mode").
pub const MODES: [(&str, char, u32, u32); 5] = [
    ("Silent", '\u{e708}', 0xff0a8a8a, 0xff40c8e0),
    ("Gaming", '\u{e7fc}', 0xff8944ab, 0xffbf5af2),
    ("Turbo", '\u{e945}', 0xffd70015, 0xffff6961),
    ("Work", '\u{e821}', 0xff0040dd, 0xff409cff),
    ("Max Battery", '\u{e7e8}', 0xffb25000, 0xffffd60a),
];
/// A mode name as `Level::value` (Level stays Copy); None for a name the HUD has no look for.
pub fn mode_value(name: &str) -> Option<f32> {
    let i = MODES.iter().position(|m| m.0 == name)?;
    Some(i as f32 / (MODES.len() - 1) as f32)
}
pub fn mode_of(value: f32) -> (&'static str, char, u32, u32) {
    MODES[(value * (MODES.len() - 1) as f32).round().clamp(0., 4.) as usize]
}
/// The active mode's name when it differs from `last` (both from G-Helper's config.json).
pub fn mode_change(last: Option<&str>, now: Option<&str>) -> Option<f32> {
    let now = now?;
    (last.is_some_and(|l| l != now))
        .then(|| mode_value(now))
        .flatten()
}
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Level {
    pub kind: Kind,
    pub value: f32,
    /// Volume and mic: muted. Charger: plugged in.
    pub flag: bool,
}
/// The 3 s after a plug or unplug: Windows and G-Helper switch the screen and keyboard
/// light to the other source's level by themselves, so those changes are not key presses.
pub const POWER_QUIET: Duration = Duration::from_secs(3);
pub fn after_power(kind: Kind, since_power: Option<Duration>) -> bool {
    matches!(kind, Kind::Brightness | Kind::Keyboard | Kind::Mode)
        && since_power.is_some_and(|d| d < POWER_QUIET)
}
/// The pill for a plug-in or an unplug. On a plug-in the island's battery card says it instead
/// (`live_battery_fill`, on unless switched off); an unplug has only the pill.
pub fn charger_pill(plugged: bool, settings: &str) -> bool {
    !plugged
        || matches!(
            glass_sys::quick::value(settings, "live_battery_fill"),
            Some("0" | "false" | "off")
        )
}
#[test]
fn one_plug_gives_only_the_card() {
    assert!(!charger_pill(true, ""), "the card is on by default");
    assert!(!charger_pill(true, "live_battery_fill=1\r\n"));
    assert!(charger_pill(true, "a=1\r\nlive_battery_fill=0\r\n"));
    for settings in ["", "live_battery_fill=0"] {
        assert!(charger_pill(false, settings), "an unplug keeps its pill");
    }
}
/// G-Helper keeps one keyboard-light level per power source ("keyboard_brightness" on the
/// charger, "keyboard_brightness_ac" on battery: its naming, as glass-sys reads it). A key
/// press changes the current source's level; a plug-in only switches source, so it is compared
/// with the same source's last value, never the other one.
pub fn keyboard_change(old: [Option<u8>; 2], new: [Option<u8>; 2], ac: bool) -> Option<u8> {
    let i = usize::from(!ac);
    let (was, now) = (old[i]?, new[i]?);
    (was != now && now <= 3).then_some(now)
}
/// The laptop's own light keys. They reach Windows as a firmware event, never as keyboard input.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum LightKey {
    Screen,
    /// The keyboard light one step up (true) or down.
    Step(bool),
    /// The keyboard light's next step, round to off.
    Cycle,
}
/// The firmware's event numbers; Shift turns the screen keys into keyboard-light keys.
pub fn light_key(event: u32, shift: bool) -> Option<LightKey> {
    Some(match event {
        196 => LightKey::Step(true),
        197 => LightKey::Step(false),
        199 => LightKey::Cycle,
        16 | 32 if shift => LightKey::Step(event == 32),
        16 | 32 => LightKey::Screen,
        _ => return None,
    })
}
/// The firmware's number in one report of the ASUS keyboard's own channel (report 0x5A, then the
/// number; 0 when the key is let go). Newer ROG laptops send their light keys only this way,
/// older ones only as a WMI event, with the same numbers.
pub fn light_code(report: &[u8]) -> Option<u32> {
    match report {
        [0x5a, code, ..] if *code != 0 => Some(u32::from(*code)),
        _ => None,
    }
}
/// One press counted once, should a laptop send it both ways (`hid` or WMI).
#[derive(Default)]
pub struct Once(Option<(bool, u32, Instant)>);
impl Once {
    pub fn news(&mut self, hid: bool, code: u32, at: Instant) -> bool {
        let twin = self.0.is_some_and(|(from, last, then)| {
            from != hid
                && last == code
                && at.saturating_duration_since(then) < Duration::from_millis(200)
        });
        if !twin {
            self.0 = Some((hid, code, at));
        }
        !twin
    }
}
#[test]
fn a_light_key_counts_once_from_either_way() {
    assert_eq!(light_code(&[0x5a, 0xc4, 0, 0, 0, 0]), Some(196));
    assert_eq!(light_code(&[0x5a, 0xc5]), Some(197));
    for other in [&[0x5a, 0][..], &[0x5a], &[0x5d, 0xc4], &[0x5e, 0xc4], &[]] {
        assert_eq!(light_code(other), None, "{other:?}");
    }
    let t = Instant::now();
    let ms = |m| t + Duration::from_millis(m);
    let mut once = Once::default();
    assert!(once.news(true, 196, t));
    assert!(!once.news(false, 196, ms(30)), "the same press, over WMI");
    assert!(once.news(true, 196, ms(90)), "a quick second press");
    assert!(!once.news(false, 196, ms(110)));
    assert!(once.news(false, 197, ms(120)), "another key");
    assert!(once.news(false, 197, ms(150)) && once.news(true, 197, ms(900)));
}
/// The keyboard light a key leads to. G-Helper writes it to its file only 2 s later, after its
/// own popup has come and gone, so this HUD works it out from the last one.
pub fn light_after(key: LightKey, now: u8) -> Option<u8> {
    Some(match key {
        LightKey::Screen => return None,
        LightKey::Step(true) => (now + 1).min(3),
        LightKey::Step(false) => now.saturating_sub(1),
        LightKey::Cycle => (now + 1) % 4,
    })
}
/// What says whether a change of the screen's brightness is worth a popup.
#[derive(Default, Clone, Copy)]
pub struct Signs {
    /// The last press of a screen-brightness key.
    pub key: Option<Instant>,
    /// Windows dims the idle screen now.
    pub dim: bool,
    /// When it stopped.
    pub woke: Option<Instant>,
    /// When the power plan changed: each plan has a brightness of its own.
    pub plan: Option<Instant>,
    /// The last popup.
    pub shown: Option<Instant>,
}
impl Signs {
    const NEAR: Duration = Duration::from_secs(1);
    fn near(at: Option<Instant>, now: Instant) -> bool {
        at.is_some_and(|at| now.saturating_duration_since(at) < Self::NEAR)
    }
    /// Its key was just pressed, or its popup is still up: nothing to wait for.
    pub fn sure(&self, now: Instant) -> bool {
        Self::near(self.key, now) || Self::near(self.shown, now) && self.asked(now)
    }
    /// Someone changed it, not Windows by itself.
    // shortcut: a light sensor's own changes show too, tell them apart if a laptop with one asks.
    pub fn asked(&self, now: Instant) -> bool {
        let own = self.dim || Self::near(self.woke, now) || Self::near(self.plan, now);
        Self::near(self.key, now) || !own
    }
    /// WMI repeats a level (`was` is the one before) with nobody at the PC: only a different one
    /// is news, or a press of the key.
    pub fn news(&self, was: Option<u32>, level: u32, now: Instant) -> bool {
        was != Some(level) || Self::near(self.key, now)
    }
    /// A key at its limit has the level read, which is slow: not again while a held key's last
    /// popup is this young, or the reads would queue up and outlast the press.
    pub fn read(&self, now: Instant) -> bool {
        self.shown
            .is_none_or(|at| now.saturating_duration_since(at) >= Duration::from_millis(300))
    }
}
#[test]
fn a_brightness_change_shows_unless_windows_made_it() {
    let now = Instant::now() + Duration::from_secs(60);
    let ago = |ms| Some(now - Duration::from_millis(ms));
    let quiet = Signs::default();
    assert!(
        quiet.asked(now),
        "no keyboard input before it: the Fn keys send none"
    );
    assert!(!quiet.sure(now), "but it waits for the signs below");
    let plan = Signs {
        plan: ago(200),
        ..quiet
    };
    assert!(!plan.asked(now), "a power-mode switch");
    assert!(
        Signs {
            plan: ago(4000),
            ..quiet
        }
        .asked(now)
    );
    assert!(
        !Signs { dim: true, ..quiet }.asked(now),
        "an idle screen dims"
    );
    assert!(
        !Signs {
            woke: ago(300),
            ..quiet
        }
        .asked(now),
        "and comes back"
    );
    let pressed = Signs {
        key: ago(80),
        ..plan
    };
    assert!(
        pressed.asked(now) && pressed.sure(now),
        "a press always shows"
    );
    let held = Signs {
        shown: ago(100),
        ..quiet
    };
    assert!(held.sure(now), "a held key keeps up");
    assert!(!held.read(now), "and reads nothing between two popups");
    assert!(quiet.read(now) && plan.read(now));
    let shown = Signs {
        shown: ago(300),
        ..quiet
    };
    assert!(shown.read(now));
    // A repeated level is no news to someone who watches a film, a new one or a key is.
    assert!(!quiet.news(Some(40), 40, now));
    assert!(quiet.news(Some(40), 45, now) && quiet.news(None, 40, now));
    assert!(pressed.news(Some(100), 100, now));
    // The charger is known to the HUD's loop.
    let plugged = Some(Duration::from_millis(500));
    assert!(after_power(Kind::Brightness, plugged));
}
#[test]
fn the_workers_and_the_pill_ask_these_rules() {
    let sys = include_str!("sys.rs");
    let body = |from: &str| &sys[sys.find(from).expect("the function")..][..1200];
    assert!(body("pub fn watch_brightness(").contains("signs.asked(now)"));
    assert!(body("pub fn watch_brightness(").contains(".news(was, raw, "));
    assert!(body("fn light_key_pressed(").contains(".read(now)"));
    assert!(body("pub fn watch_light_keys(").contains("logic::light_key(event, shift)"));
    assert!(body("fn light_key_pressed(").contains("logic::light_after(key"));
    let set = include_str!("hud.rs");
    let set = &set[set.find("pub fn set(").expect("set")..];
    let at = |what: &str| set.find(what).expect("the call");
    assert!(
        at("glass_ui::tone_at(") < at("framed(face_at("),
        "the tone before the first frame"
    );
}
#[test]
fn the_light_keys_know_their_level_at_once() {
    use LightKey::*;
    assert_eq!(light_key(196, false), Some(Step(true)));
    assert_eq!(light_key(197, false), Some(Step(false)));
    assert_eq!(light_key(16, false), Some(Screen));
    assert_eq!(light_key(16, true), Some(Step(false)));
    assert_eq!(light_key(32, true), Some(Step(true)));
    assert_eq!(light_key(124, false), None, "another key");
    for (key, now, to) in [
        (Step(true), 1, 2),
        (Step(true), 3, 3),
        (Step(false), 1, 0),
        (Step(false), 0, 0),
        (Cycle, 2, 3),
        (Cycle, 3, 0),
    ] {
        assert_eq!(light_after(key, now), Some(to), "{key:?} from {now}");
    }
    assert_eq!(light_after(Screen, 1), None);
}
pub fn keyboard_name(value: f32) -> &'static str {
    ["Off", "Low", "Med", "High"][(value * 3.).round().clamp(0., 3.) as usize]
}

/// A change counts as a key press when real input came within this time before it.
pub const PRESSED: Duration = Duration::from_secs(1);
/// The in-game feedback shows at once (G-Helper's way) and fades out over its last 160 ms.
pub const FADE_OUT: Duration = Duration::from_millis(160);
/// A game holds the screen: only a key the user just pressed gets feedback (osd.rs), never a
/// charger or a plug-in's own switch. `exclusive`: Windows reports an exclusive D3D fullscreen
/// game, where a topmost window can knock the game out of fullscreen; ours stays out and
/// G-Helper's own popup is given back there (popups.rs).
pub fn game_osd(
    kind: Kind,
    exclusive: bool,
    since_input: Duration,
    since_power: Option<Duration>,
) -> bool {
    kind != Kind::Charger && !exclusive && since_input <= PRESSED && !after_power(kind, since_power)
}
/// The in-game feedback's alpha `t` after its last (re)show; None once it is gone.
pub fn osd_alpha(t: Duration) -> Option<u8> {
    let left = LIFE.checked_sub(t).filter(|l| !l.is_zero())?;
    Some(if left >= FADE_OUT {
        255
    } else {
        // Ease-out: the fade starts quickly and settles, like the desktop pill's.
        let gone = 1. - left.as_secs_f32() / FADE_OUT.as_secs_f32();
        (255. * (1. - glass_ui::Curve::Out.at(gone))).round() as u8
    })
}

/// The in-game feedback's first appearance: 3 alpha steps over ~60 ms (85, 170, 255),
/// instead of popping in. Repeats while it is shown stay at full alpha.
pub const OSD_RAMP: Duration = Duration::from_millis(60);
pub fn osd_ramp(since_appeared: Duration) -> u8 {
    let step = (since_appeared.as_millis() * 3 / OSD_RAMP.as_millis()).min(2) as u8;
    85 * (step + 1)
}
/// Windows' own hardware popup (Explorer: volume, brightness and the rest share one window,
/// kept for Explorer's life) or G-Helper's popup.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Osd {
    Windows,
    Helper,
}
/// WS_EX_TOPMOST | WS_EX_NOACTIVATE: Explorer's popup has both; its other untitled XAML
/// windows of that class (Task view and the like) don't.
const POPUP_EX: u32 = 0x0800_0008;
/// Which popup `class`/`title`/`exe`/extended style is. `rect` and `screen` (its monitor):
/// [left, top, right, bottom]; `rect` None or empty before the window is placed. Measured on
/// build 26300 (2880x1800, 200 %): 338x122 at (1271, 1582), centred, 96 px above the bottom
/// (the taskbar's place, even when it is hidden), 468x124 while it animates. V1 asked for the
/// bottom within 40 px, so it never matched there.
pub fn osd(
    class: &str,
    title: &str,
    exe: &str,
    ex_style: u32,
    rect: Option<[i32; 4]>,
    screen: [i32; 4],
) -> Option<Osd> {
    let file = file_name(exe);
    if class == "XamlExplorerHostIslandWindow"
        && title.is_empty()
        && file == "explorer.exe"
        && ex_style & POPUP_EX == POPUP_EX
    {
        let [sl, st, sr, sb] = screen;
        let (sw, sh) = (sr - sl, sb - st);
        let placed = rect.filter(|[l, _, r, _]| r > l);
        return placed
            .is_none_or(|[l, t, r, b]| {
                // Small, in the bottom quarter, centred (taskbar previews are not centred).
                r - l < sw / 2
                    && b - t < sh / 4
                    && b > st + sh * 3 / 4
                    && ((l + r) / 2 - (sl + sr) / 2).abs() <= sw / 10
            })
            .then_some(Osd::Windows);
    }
    (class.starts_with("WindowsForms10.")
        && title == "FloatingNativeWindow"
        && file == "ghelper.exe")
        .then_some(Osd::Helper)
}
/// At start: a popup left with an empty region (NULLREGION, 1) by a killed run, whatever
/// its position. Windows without a region (ERROR, 0) or with a real one are not touched.
pub fn stale_blank(class: &str, title: &str, exe: &str, ex_style: u32, region_kind: i32) -> bool {
    region_kind == 1 && osd(class, title, exe, ex_style, None, [0, 0, 1, 1]).is_some()
}
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Popup {
    /// Preview: V1 owns the popups; nothing is touched.
    Leave,
    /// Kept with an empty visible area for the whole run (hiding flashes while a key is held;
    /// an empty area doesn't, and set ahead it never shows a first frame).
    Blank,
    /// An exclusive-fullscreen game: this HUD stays out, so Windows' and G-Helper's popups
    /// are the ones you see (in a borderless game osd.rs gives the key feedback instead).
    Restore,
}
pub fn blank(live: bool, exclusive_game: bool) -> Popup {
    match (live, exclusive_game) {
        (false, _) => Popup::Leave,
        (true, true) => Popup::Restore,
        (true, false) => Popup::Blank,
    }
}
/// The admin helper keeps G-Helper's popup empty all the time this HUD shows the keys itself:
/// not in an exclusive game, nor while a notice this HUD has no look for is `lent` its area.
pub fn helper_blanks(exclusive_game: bool, lent: bool) -> bool {
    blank(true, exclusive_game) == Popup::Blank && !lent
}
#[test]
fn one_popup_everywhere() {
    assert!(helper_blanks(false, false), "desktop and borderless games");
    assert!(!helper_blanks(true, false), "an exclusive game: theirs");
    assert!(!helper_blanks(false, true) && !helper_blanks(true, true));
    assert!(Kind::Mic.ghelper_key() && Kind::Keyboard.ghelper_key());
    assert!(!Kind::Volume.ghelper_key() && !Kind::Brightness.ghelper_key());
}
/// A blanked popup that showed while this HUD showed nothing (from 0.3 s before it to
/// 0.6 s after) is a notice this HUD has no look for (airplane mode, a key at its limit):
/// it gets its area back until it hides. Later unrelated feedback must leave it alone.
pub const OSD_CHECK: Duration = Duration::from_millis(600);

#[derive(Default)]
pub struct PendingMic(Option<(Instant, Level, Instant)>);
impl PendingMic {
    pub fn new(at: Instant, level: Level) -> Self {
        // Leave one 60 Hz frame after the worker's final check for delivery.
        Self(Some((
            at,
            level,
            at + OSD_CHECK + Duration::from_millis(20),
        )))
    }
    pub fn answer(&mut self, at: Instant, helper_visible: bool) {
        if let Some((press, _, due)) = &mut self.0
            && *press == at
        {
            if helper_visible {
                self.0 = None;
            } else {
                *due = at;
            }
        }
    }
    pub fn deadline(&self) -> Option<Instant> {
        self.0.map(|v| v.2)
    }
    pub fn take(&mut self, now: Instant) -> Option<Level> {
        if now < self.deadline()? {
            return None;
        }
        self.0.take().map(|v| v.1)
    }
}
#[test]
fn only_one_mic_presenter_per_press() {
    let at = Instant::now();
    let mic = Level {
        kind: Kind::Mic,
        value: 0.,
        flag: true,
    };
    let mut pending = PendingMic::new(at, mic);
    for ms in 0..340 {
        assert_eq!(pending.take(at + Duration::from_millis(ms)), None);
    }
    pending.answer(at, true);
    assert_eq!(pending.take(at + LIFE), None);
    let next = at + Duration::from_millis(400);
    let on = Level { flag: false, ..mic };
    pending = PendingMic::new(next, on);
    pending.answer(at, true);
    pending.answer(next, false);
    assert_eq!(pending.take(next), Some(on));
    assert_eq!(pending.take(next + LIFE), None);
    pending = PendingMic::new(next, on);
    assert_eq!(pending.take(next + OSD_CHECK), None);
    assert_eq!(pending.take(next + Duration::from_millis(620)), Some(on));
}
pub fn handled(hud_changed: Option<Instant>, shown: Instant) -> bool {
    hud_changed.is_some_and(|c| c + Duration::from_millis(300) >= shown && c <= shown + OSD_CHECK)
}
#[derive(PartialEq, Debug)]
pub enum Step {
    /// Nothing on screen: show the one HUD window (created once, then reused).
    Show,
    /// Already up: change its contents in place and restart the life.
    Update {
        kind_changed: bool,
    },
    Ignore,
}
/// One HUD. Rapid changes update it in place and push its 1.5 s life forward.
#[derive(Default)]
pub struct Pill {
    pub shown: Option<Level>,
    pub until: Option<Instant>,
}
impl Pill {
    pub fn change(&mut self, mut level: Level, now: Instant, blocked: bool) -> Step {
        if blocked || !level.value.is_finite() {
            return Step::Ignore;
        }
        level.value = level.value.clamp(0., 1.);
        let step = match (self.until, self.shown) {
            (Some(_), Some(old)) => Step::Update {
                kind_changed: old.kind != level.kind,
            },
            _ => Step::Show,
        };
        self.shown = Some(level);
        self.until = Some(now + LIFE);
        step
    }
    /// True once, when the life has run out.
    pub fn expired(&mut self, now: Instant) -> bool {
        if self.until.is_some_and(|t| now >= t) {
            self.until = None;
            return true;
        }
        false
    }
    /// Hidden at once (a game or fullscreen window came to the front).
    pub fn hide(&mut self) -> bool {
        self.until.take().is_some()
    }
}

/// The speaker's lit waves: 0 when muted or silent, then one per third.
pub fn waves(level: f32, muted: bool) -> u8 {
    match level {
        _ if muted || level <= 0.005 => 0,
        v if v < 0.34 => 1,
        v if v < 0.67 => 2,
        _ => 3,
    }
}
/// "Speakers (Realtek(R) Audio)" -> "Speakers"; "Headphones (2- WH-1000XM4)" -> "WH-1000XM4".
pub fn short_name(name: &str) -> Option<String> {
    if name.is_empty() {
        return None;
    }
    let Some((kind, inner)) = name
        .strip_suffix(')')
        .and_then(|n| n.split_once(" ("))
        .filter(|(k, _)| !k.is_empty())
    else {
        return Some(name.into());
    };
    let inner = match inner.split_once("- ") {
        Some((n, rest)) if !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()) => rest,
        _ => inner,
    };
    let lower = inner.to_lowercase();
    let generic = ["audio", "realtek", "high definition"]
        .iter()
        .any(|w| lower.contains(w));
    Some(
        if generic || inner.is_empty() {
            kind
        } else {
            inner
        }
        .into(),
    )
}
pub fn headphones(name: &str) -> bool {
    let n = name.to_lowercase();
    [
        "headphone",
        "headset",
        "buds",
        "airpods",
        "earphone",
        "wh-",
        "wf-",
    ]
    .iter()
    .any(|w| n.contains(w))
}

// ---- screenshots
/// One picker at a time. Explicit F6 supersedes a pending timed shot,
/// including when both hotkeys arrive in the same message pump.
pub fn capture_requests(keys: u32, age: Option<Duration>, overlay: bool) -> (u32, bool) {
    if overlay || age.is_some_and(|a| a < Duration::from_millis(1500)) {
        (keys & !6, true)
    } else if keys & 2 != 0 {
        (keys & !4, true)
    } else {
        (keys, false)
    }
}
#[test]
fn capture_requests_do_not_stack() {
    let later = Some(Duration::from_secs(8));
    assert_eq!(capture_requests(7, later, true), (1, true));
    assert_eq!(capture_requests(0, None, true), (0, true));
    assert_eq!(capture_requests(6, later, false), (2, true));
    assert_eq!(
        capture_requests(2, Some(Duration::from_millis(900)), false),
        (0, true)
    );
    assert_eq!(capture_requests(4, later, false), (4, false));
}

#[derive(PartialEq, Debug)]
pub enum F6 {
    /// A game in front: the key goes to the game.
    Ignore,
    ShareX,
    /// Windows' own capture (ms-screenclip:): no ShareX, or ShareX would upload.
    Snip,
}
pub fn f6(game: bool, sharex_usable: bool) -> F6 {
    match (game, sharex_usable) {
        (true, _) => F6::Ignore,
        (_, true) => F6::ShareX,
        _ => F6::Snip,
    }
}
/// The capture shortcut follows its switch and is let go for a game, as F6 is (`want` from
/// `hold_f6`). `Some(on)`: register or release it now.
pub fn shot_step(switch: bool, want: bool, held: bool) -> Option<bool> {
    let on = switch && want;
    (on != held).then_some(on)
}
#[test]
fn the_capture_shortcut_is_let_go_in_a_game() {
    let game = hold_f6(true, "game.exe");
    assert_eq!(shot_step(true, game, true), Some(false), "a game in front");
    assert_eq!(shot_step(true, game, false), None);
    assert_eq!(shot_step(true, true, false), Some(true), "taken back after");
    assert_eq!(shot_step(true, true, true), None);
    assert_eq!(shot_step(false, true, true), Some(false), "switched off");
}
/// F6 stays registered over every app, browsers and Explorer included (V1 lost Chrome and
/// Explorer when it let go per app). Only a fullscreen game in front gets the key back.
pub fn hold_f6(fullscreen: bool, exe: &str) -> bool {
    const BROWSERS: [&str; 7] = [
        "chrome.exe",
        "msedge.exe",
        "firefox.exe",
        "brave.exe",
        "opera.exe",
        "vivaldi.exe",
        "explorer.exe",
    ];
    let file = exe.rsplit(['\\', '/']).next().unwrap_or("").to_lowercase();
    !fullscreen || BROWSERS.contains(&file.as_str())
}
/// When to look at the front window again without Windows telling of a change: 2 s behind a game
/// (less work there), 1 s under any other full screen, once more after a change, else never.
pub fn look_again(moved: bool, full: bool, game: bool) -> Option<Duration> {
    match (full, game) {
        (true, true) => Some(Duration::from_secs(2)),
        (true, false) => Some(Duration::from_secs(1)),
        _ => moved.then_some(Duration::from_secs(2)),
    }
}
#[test]
fn a_game_is_looked_at_less_often() {
    let secs = |m, f, g| look_again(m, f, g).map(|d| d.as_secs());
    assert_eq!(secs(false, true, true), Some(2));
    assert_eq!(secs(true, true, true), Some(2));
    assert_eq!(secs(false, true, false), Some(1), "a full-screen film");
    assert_eq!(secs(true, false, false), Some(2), "one more look");
    assert_eq!(secs(false, false, false), None, "the desktop: no timer");
}
/// The capture shortcut's mode (`shot_mode`, V1 ShotMode names; Settings > Screenshots).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Capture {
    Area,
    Window,
    Screen,
    /// A long page in one picture: Glass's own window (`--scroll-shot`).
    Scrolling,
}
impl Capture {
    /// ShareX's own hotkey actions (V1 ShareX.Action); a scrolling shot is never ShareX's.
    pub fn sharex(self) -> Option<&'static str> {
        match self {
            Self::Area => Some("-RectangleRegion"),
            Self::Window => Some("-ActiveWindow"),
            Self::Screen => Some("-PrintScreen"),
            Self::Scrolling => None,
        }
    }
    /// Windows' Snipping Tool, opened straight in that mode (its area picker should Glass's own
    /// scrolling window not start).
    pub fn snip(self) -> &'static str {
        match self {
            Self::Area | Self::Scrolling => "ms-screenclip:",
            Self::Window => "ms-screenclip:?clippingMode=Window",
            Self::Screen => "ms-screenclip:?clippingMode=Fullscreen",
        }
    }
}
/// The capture shortcut's mode and timer from the shared settings: `shot_mode` (default Area)
/// and `shot_timer` (V1: only 3, 5 or 10 s count, anything else is no timer).
pub fn capture(settings: &str) -> (Capture, u64) {
    let get = |k| glass_sys::quick::value(settings, k);
    let mode = match get("shot_mode") {
        Some("Window") => Capture::Window,
        Some("Screen") => Capture::Screen,
        Some("Scrolling") => Capture::Scrolling,
        _ => Capture::Area,
    };
    let timer = get("shot_timer")
        .and_then(|v| v.parse().ok())
        .filter(|n| matches!(n, 3 | 5 | 10))
        .unwrap_or(0);
    (mode, timer)
}
/// V1's capture shortcut, Ctrl+Shift+5 (macOS Shift+Cmd+5), unless `key_shot=0`. The preview
/// adds Alt so V1 keeps its key while both run.
pub fn shot_key(preview: bool) -> (u32, u32) {
    const NOREPEAT: u32 = 0x4000;
    (NOREPEAT | 2 | 4 | if preview { 1 } else { 0 }, 0x35)
}
#[test]
fn capture_reads_mode_and_timer() {
    assert_eq!(capture(""), (Capture::Area, 0));
    assert_eq!(
        capture("shot_mode=Window\r\nshot_timer=5\r\n"),
        (Capture::Window, 5)
    );
    assert_eq!(
        capture("shot_mode=Screen\nshot_timer=7"),
        (Capture::Screen, 0)
    );
    assert_eq!(
        capture("shot_mode=Scrolling\nshot_timer=3"),
        (Capture::Scrolling, 3)
    );
    assert_eq!(Capture::Screen.sharex(), Some("-PrintScreen"));
    assert_eq!(Capture::Scrolling.sharex(), None, "ShareX never gets it");
    assert_eq!(shot_key(false), (0x4006, 0x35));
}
/// (modifiers, virtual key). Production takes the plain F6 key (no modifier), exactly like
/// V1; the preview takes Ctrl+Alt+F6 so V1 keeps F6 while both run.
pub fn hotkey(preview: bool) -> (u32, u32) {
    const NOREPEAT: u32 = 0x4000;
    const ALT: u32 = 1;
    const CONTROL: u32 = 2;
    const VK_F6: u32 = 0x75;
    if preview {
        (NOREPEAT | CONTROL | ALT, VK_F6)
    } else {
        (NOREPEAT, VK_F6)
    }
}
const TOOLS: [&str; 6] = [
    "lightshot.exe",
    "snippingtool.exe",
    "screenclippinghost.exe",
    "screensketch.exe",
    "sharex.exe",
    "lightshot64.exe",
];
fn file_name(path: &str) -> String {
    path.rsplit(['\\', '/']).next().unwrap_or("").to_lowercase()
}
/// The clipboard image came from a screenshot tool: it owns the clipboard or was in front.
pub fn from_tool(owner: &str, foreground: &str) -> bool {
    [owner, foreground]
        .iter()
        .any(|p| !p.is_empty() && TOOLS.contains(&file_name(p).as_str()))
}
/// The picture's size inside the card (aspect kept), in DIP.
pub fn fit(w: u32, h: u32, max_w: u32, max_h: u32) -> (u32, u32) {
    let k = (max_w as f64 / w.max(1) as f64).min(max_h as f64 / h.max(1) as f64);
    (
        ((w as f64 * k).round() as u32).max(1),
        ((h as f64 * k).round() as u32).max(1),
    )
}

#[derive(PartialEq, Debug)]
pub enum Arrival {
    Show,
    /// The clipboard copy of this screenshot is on screen: give it its saved file.
    Attach,
    Ignore,
}
/// A screenshot tool copies to the clipboard and saves a file: one thumbnail for both if
/// they come within 3 s of each other.
#[derive(Default)]
pub struct Merge {
    shown: Option<Instant>,
    file: Option<String>,
    pub leaving: bool,
}
impl Merge {
    fn recent(&self, now: Instant) -> bool {
        !self.leaving && self.shown.is_some_and(|t| now.duration_since(t) < MERGE)
    }
    pub fn clipboard(&mut self, now: Instant) -> Arrival {
        if self.recent(now) {
            return Arrival::Ignore;
        }
        self.shown = Some(now);
        self.file = None;
        self.leaving = false;
        Arrival::Show
    }
    pub fn file(&mut self, now: Instant, path: &str) -> Arrival {
        if !self.leaving
            && self.shown.is_some()
            && self
                .file
                .as_deref()
                .is_some_and(|f| f.eq_ignore_ascii_case(path))
        {
            return Arrival::Ignore;
        }
        let attach = self.recent(now) && self.file.is_none();
        self.file = Some(path.into());
        if attach {
            return Arrival::Attach;
        }
        self.shown = Some(now);
        self.leaving = false;
        Arrival::Show
    }
}

/// A clipboard change counts only once its picture was read: a failed or foreign read never
/// touches the merge, so a later file can't be attached to (and deleted from) an older card.
pub fn clipboard_arrival(merge: &mut Merge, now: Instant, picture_read: bool) -> Arrival {
    if picture_read {
        merge.clipboard(now)
    } else {
        Arrival::Ignore
    }
}

// ---- ShareX (started as a separate program with its documented command-line actions)

/// A fresh ShareX uploads every capture ("UploadImageToHost"): then F6 uses Windows' own
/// capture instead. `json`: ApplicationConfig.json, None when there is none (ShareX defaults).
pub fn uploads_every_capture(json: Option<&str>) -> bool {
    let Some(value) = json.and_then(|j| string_value(j, "AfterCaptureJob")) else {
        return true;
    };
    value.to_lowercase().contains("uploadimagetohost")
}
/// The first candidate that exists (App Paths, Program Files, per-user install).
pub fn pick_exe(candidates: &[String], exists: impl Fn(&str) -> bool) -> Option<String> {
    candidates
        .iter()
        .map(|c| c.trim().trim_matches('"'))
        .find(|c| !c.is_empty() && exists(c))
        .map(String::from)
}
fn after_key<'a>(json: &'a str, key: &str) -> Option<&'a str> {
    let at = json.find(&format!("\"{key}\""))? + key.len() + 2;
    Some(json[at..].trim_start().strip_prefix(':')?.trim_start())
}
/// A JSON string value with its escapes undone (enough for enum names).
fn string_value(json: &str, key: &str) -> Option<String> {
    let mut chars = after_key(json, key)?.strip_prefix('"')?.chars();
    let mut out = String::new();
    while let Some(c) = chars.next() {
        match c {
            '"' => return Some(out),
            '\\' => match chars.next()? {
                'n' => out.push('\n'),
                't' => out.push('\t'),
                'u' => {
                    let hex: String = chars.by_ref().take(4).collect();
                    out.push(char::from_u32(u32::from_str_radix(&hex, 16).ok()?)?);
                }
                other => out.push(other),
            },
            c => out.push(c),
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn windows_popup_found_on_every_shape() {
        let screen = [0, 0, 2880, 1800];
        let ex = r"C:\Windows\explorer.exe";
        let x = "XamlExplorerHostIslandWindow";
        let pop = 0x0820_0088; // as measured: NOACTIVATE | NOREDIRECTIONBITMAP | TOOLWINDOW | TOPMOST
        let at = |rect| osd(x, "", ex, pop, rect, screen);
        // Build 26300 at 200 %: resting, mid-animation, and the same at 100 % on 1440x900.
        assert_eq!(at(Some([1271, 1582, 1609, 1704])), Some(Osd::Windows));
        assert_eq!(at(Some([1206, 1580, 1674, 1704])), Some(Osd::Windows));
        assert_eq!(
            osd(
                x,
                "",
                ex,
                pop,
                Some([636, 791, 805, 852]),
                [0, 0, 1440, 900]
            ),
            Some(Osd::Windows)
        );
        // Taskbar hidden or auto-hidden: lower; the media card above it: taller.
        assert_eq!(at(Some([1271, 1670, 1609, 1792])), Some(Osd::Windows));
        assert_eq!(at(Some([1206, 1300, 1674, 1704])), Some(Osd::Windows));
        // A second monitor to the right.
        assert_eq!(
            osd(
                x,
                "",
                ex,
                pop,
                Some([4111, 1582, 4449, 1704]),
                [2880, 0, 5760, 1800]
            ),
            Some(Osd::Windows)
        );
        // Not placed yet (created): judged by the rest, set right again when it shows.
        assert_eq!(at(None), Some(Osd::Windows));
        assert_eq!(at(Some([0, 32, 0, 32])), Some(Osd::Windows));
        // Not the popup: big (Task view), high up, off-centre (a taskbar preview), no
        // NOACTIVATE (the empty XAML host Explorer keeps), a title, another process.
        assert_eq!(at(Some([0, 64, 2880, 1800])), None);
        assert_eq!(at(Some([1271, 800, 1609, 922])), None);
        assert_eq!(at(Some([200, 1582, 538, 1704])), None);
        assert_eq!(osd(x, "", ex, 0x0020_0088, None, screen), None);
        assert_eq!(osd(x, "Task Switching", ex, pop, None, screen), None);
        assert_eq!(osd(x, "", r"C:\x\other.exe", pop, None, screen), None);
        let gh = r"C:\Tools\GHelper.exe";
        let forms = "WindowsForms10.Window.8.app.0.1";
        assert_eq!(
            osd(forms, "FloatingNativeWindow", gh, 0, None, screen),
            Some(Osd::Helper)
        );
        assert_eq!(osd(forms, "G-Helper", gh, 0, None, screen), None);
    }
    #[test]
    fn popups_blank_for_the_run_and_lend_only_unhandled_notices() {
        // Preview leaves them alone (V1 handles them); production blanks; an exclusive game
        // gives both back (V2 stays out there).
        assert_eq!(blank(false, false), Popup::Leave);
        assert_eq!(blank(false, true), Popup::Leave);
        assert_eq!(blank(true, false), Popup::Blank);
        assert_eq!(blank(true, true), Popup::Restore);
        let t = Instant::now() + Duration::from_secs(5);
        let ms = |m: u64| Duration::from_millis(m);
        assert!(
            handled(Some(t + ms(500)), t),
            "late HUD change still counts"
        );
        assert!(handled(Some(t - ms(100)), t));
        assert!(!handled(Some(t - ms(700)), t));
        assert!(!handled(None, t));
        assert!(handled(Some(t + ms(600)), t));
        assert!(!handled(Some(t + ms(601)), t));
        // The start-up sweep: only the two popups, only with an empty region.
        let x = "XamlExplorerHostIslandWindow";
        let ex = r"C:\Windows\explorer.exe";
        let pop = 0x0820_0088;
        assert!(stale_blank(x, "", ex, pop, 1));
        assert!(!stale_blank(x, "", ex, pop, 0), "no region: never touched");
        assert!(
            !stale_blank(x, "", ex, pop, 2),
            "a real region of its own: never touched"
        );
        assert!(!stale_blank(x, "Search", ex, pop, 1));
        assert!(!stale_blank(x, "", ex, 0x88, 1));
        assert!(!stale_blank(x, "", r"C:\x\other.exe", pop, 1));
        let gh = r"C:\Tools\GHelper.exe";
        assert!(stale_blank(
            "WindowsForms10.Window.8",
            "FloatingNativeWindow",
            gh,
            0,
            1
        ));
        assert!(!stale_blank(
            "Chrome_WidgetWin_1",
            "",
            r"C:\x\chrome.exe",
            0,
            1
        ));
    }
    #[test]
    fn keyboard_light_and_charger_rules() {
        // A key press on the charger.
        assert_eq!(
            keyboard_change([Some(2), Some(1)], [Some(3), Some(1)], true),
            Some(3)
        );
        // Plugged in: the charger's level differs from the battery's, but nothing changed.
        assert_eq!(
            keyboard_change([Some(2), Some(1)], [Some(2), Some(1)], true),
            None
        );
        assert_eq!(
            keyboard_change([Some(2), Some(1)], [Some(2), Some(0)], false),
            Some(0)
        );
        assert_eq!(
            keyboard_change([None, None], [Some(2), Some(1)], true),
            None
        );
        assert_eq!(
            ["Off", "Low", "Med", "High"],
            [0., 1. / 3., 2. / 3., 1.].map(keyboard_name)
        );
        let s = |ms| Some(Duration::from_millis(ms));
        assert!(after_power(Kind::Brightness, s(500)));
        assert!(after_power(Kind::Keyboard, s(2900)));
        assert!(!after_power(Kind::Brightness, s(3100)));
        assert!(!after_power(Kind::Brightness, None));
        assert!(!after_power(Kind::Volume, s(100)));
        assert!(!after_power(Kind::Charger, s(0)));
        // The charger HUD and the mic share the one pill with the others.
        let t = Instant::now();
        let mut p = Pill::default();
        assert_eq!(p.change(lv(Kind::Charger, 0.8), t, false), Step::Show);
        assert_eq!(
            p.change(lv(Kind::Mic, 0.), t + Duration::from_millis(200), false),
            Step::Update { kind_changed: true }
        );
    }
    fn lv(kind: Kind, value: f32) -> Level {
        Level {
            kind,
            value,
            flag: false,
        }
    }
    #[test]
    fn one_hud_updates_in_place() {
        let t = Instant::now();
        let mut p = Pill::default();
        assert_eq!(p.change(lv(Kind::Volume, 0.5), t, true), Step::Ignore);
        assert_eq!(p.change(lv(Kind::Volume, 0.5), t, false), Step::Show);
        // A held key: 30 changes a second never make a second window.
        for i in 1..30 {
            let at = t + Duration::from_millis(33 * i);
            assert_eq!(
                p.change(lv(Kind::Volume, 0.5 + i as f32 / 100.), at, false),
                Step::Update {
                    kind_changed: false
                }
            );
            assert!(!p.expired(at));
        }
        let last = t + Duration::from_millis(33 * 29);
        assert_eq!(
            p.change(lv(Kind::Brightness, 2.), last, false),
            Step::Update { kind_changed: true }
        );
        assert_eq!(p.shown.map(|l| l.value), Some(1.));
        assert!(!p.expired(last + LIFE - Duration::from_millis(1)));
        assert!(p.expired(last + LIFE));
        assert!(!p.expired(last + LIFE * 2));
        assert_eq!(
            p.change(lv(Kind::Volume, 0.2), last + LIFE * 2, false),
            Step::Show
        );
        assert!(p.hide() && !p.hide());
        assert_eq!(p.change(lv(Kind::Volume, f32::NAN), t, false), Step::Ignore);
    }
    #[test]
    fn speaker_waves_and_names() {
        assert_eq!([0., 0.2, 0.5, 0.9].map(|v| waves(v, false)), [0, 1, 2, 3]);
        assert_eq!(waves(0.9, true), 0);
        for (name, short) in [
            ("Headphones (Realtek(R) Audio)", "Headphones"),
            ("Speakers (2- WH-1000XM4)", "WH-1000XM4"),
            ("WH-1000XM4", "WH-1000XM4"),
            ("Speakers (High Definition Audio Device)", "Speakers"),
        ] {
            assert_eq!(short_name(name).as_deref(), Some(short));
        }
        assert_eq!(short_name(""), None);
        assert!(headphones("Headset (Buds2 Pro)") && !headphones("Speakers"));
    }
    #[test]
    fn f6_everywhere_but_games() {
        assert_eq!(f6(false, true), F6::ShareX);
        assert_eq!(f6(false, false), F6::Snip);
        assert_eq!(f6(true, true), F6::Ignore);
        // The V1 regression: never let go of F6 for a browser or Explorer.
        for exe in [
            r"C:\Program Files\Google\Chrome\Application\chrome.exe",
            r"C:\Windows\explorer.exe",
            "msedge.exe",
        ] {
            assert!(hold_f6(false, exe) && hold_f6(true, exe), "{exe}");
        }
        assert!(hold_f6(false, r"D:\Games\game.exe"));
        assert!(!hold_f6(true, r"D:\Games\game.exe"));
        let (mods, vk) = hotkey(false);
        assert_eq!((mods & 0xf, vk), (0, 0x75), "production: the plain F6 key");
        let (mods, vk) = hotkey(true);
        assert!(mods & 0xf != 0 && vk == 0x75, "preview: not V1's F6");
        assert!(mods & 0x4000 != 0, "a held key captures once");
    }
    #[test]
    fn clipboard_and_file_merge_within_three_seconds() {
        let t = Instant::now();
        let mut m = Merge::default();
        assert_eq!(m.clipboard(t), Arrival::Show);
        assert_eq!(m.clipboard(t + Duration::from_secs(1)), Arrival::Ignore);
        let at = t + Duration::from_millis(2900);
        assert_eq!(m.file(at, r"C:\S\a.png"), Arrival::Attach);
        assert_eq!(
            m.file(at, r"C:\S\A.PNG"),
            Arrival::Ignore,
            "rename of the same file"
        );
        assert_eq!(m.file(at, r"C:\S\b.png"), Arrival::Show, "a second shot");
        // File first, then its clipboard copy.
        let t2 = t + Duration::from_secs(20);
        assert_eq!(m.file(t2, r"C:\S\c.png"), Arrival::Show);
        assert_eq!(m.clipboard(t2 + Duration::from_secs(2)), Arrival::Ignore);
        // Late save, after the window: its own thumbnail.
        let t3 = t + Duration::from_secs(40);
        assert_eq!(m.clipboard(t3), Arrival::Show);
        assert_eq!(m.file(t3 + MERGE, r"C:\S\d.png"), Arrival::Show);
        // A dismissed card never takes a file.
        assert_eq!(m.clipboard(t3 + Duration::from_secs(10)), Arrival::Show);
        m.leaving = true;
        assert_eq!(
            m.file(t3 + Duration::from_secs(11), r"C:\S\e.png"),
            Arrival::Show
        );
        // An unreadable clipboard picture: the next file is its own card, never attached.
        let mut m = Merge::default();
        let t = Instant::now();
        assert_eq!(clipboard_arrival(&mut m, t, false), Arrival::Ignore);
        assert_eq!(
            m.file(t + Duration::from_millis(500), "a.png"),
            Arrival::Show
        );
        assert_eq!(
            clipboard_arrival(&mut m, t + Duration::from_secs(9), true),
            Arrival::Show
        );
        assert_eq!(
            m.file(t + Duration::from_secs(10), "b.png"),
            Arrival::Attach
        );
    }
    #[test]
    fn tools_names_and_fit() {
        assert!(from_tool(r"C:\x\Lightshot.exe", ""));
        assert!(from_tool("", r"C:\W\SnippingTool.exe"));
        assert!(!from_tool(r"C:\x\chrome.exe", r"C:\x\Discord.exe"));
        assert!(!from_tool("", ""));
        assert_eq!(fit(1920, 1080, 186, 140), (186, 105));
        assert_eq!(fit(400, 1600, 186, 140), (35, 140));
    }
    #[test]
    fn sharex_detection() {
        assert!(uploads_every_capture(None));
        assert!(uploads_every_capture(Some("{}")));
        assert!(!uploads_every_capture(Some(
            r#"{"AfterCaptureJob": "CopyImageToClipboard, SaveImageToFile"}"#
        )));
        assert!(uploads_every_capture(Some(
            r#"{"AfterCaptureJob":"CopyImageToClipboard, UploadImageToHost"}"#
        )));
        let c = [
            String::new(),
            r#""C:\Program Files\ShareX\ShareX.exe""#.into(),
            r"C:\U\Programs\ShareX\ShareX.exe".into(),
        ];
        assert_eq!(
            pick_exe(&c, |p| p.starts_with(r"C:\U")).as_deref(),
            Some(r"C:\U\Programs\ShareX\ShareX.exe")
        );
        assert_eq!(
            pick_exe(&c, |_| true).as_deref(),
            Some(r"C:\Program Files\ShareX\ShareX.exe")
        );
        assert_eq!(pick_exe(&c, |_| false), None);
    }
    #[test]
    fn game_feedback_only_for_a_key_just_pressed() {
        let ms = Duration::from_millis;
        // A borderless game: a key pressed a moment ago shows; a change with no input
        // for over a second (an app, auto-brightness) does not.
        for kind in [
            Kind::Mic,
            Kind::Volume,
            Kind::Brightness,
            Kind::Keyboard,
            Kind::Mode,
        ] {
            assert!(game_osd(kind, false, ms(40), None), "{kind:?}");
            assert!(game_osd(kind, false, PRESSED, None));
            assert!(!game_osd(kind, false, ms(1001), None), "not user-pressed");
            // Exclusive D3D fullscreen: G-Helper's own popup is given back instead.
            assert!(!game_osd(kind, true, ms(40), None), "exclusive fullscreen");
        }
        assert!(
            !game_osd(Kind::Charger, false, ms(40), None),
            "a plug is no key"
        );
        // A plug-in's own brightness / keyboard-light switch is not a press; volume still is.
        assert!(!game_osd(Kind::Brightness, false, ms(40), Some(ms(500))));
        assert!(!game_osd(Kind::Keyboard, false, ms(40), Some(ms(500))));
        // ModePicker's own switch on a plug-in is not a press either.
        assert!(!game_osd(Kind::Mode, false, ms(40), Some(ms(500))));
        assert!(game_osd(Kind::Volume, false, ms(40), Some(ms(500))));
        assert!(game_osd(Kind::Brightness, false, ms(40), Some(POWER_QUIET)));
    }
    #[test]
    fn mode_changes_name_the_new_mode_only() {
        // The first read only sets the baseline; same mode again is no change.
        assert_eq!(mode_change(None, Some("Turbo")), None);
        assert_eq!(mode_change(Some("Turbo"), Some("Turbo")), None);
        assert_eq!(mode_change(Some("Turbo"), None), None, "unreadable config");
        let v = mode_change(Some("Silent"), Some("Max Battery")).expect("changed");
        assert_eq!(mode_of(v).0, "Max Battery");
        // A name the HUD has no look for is skipped, never shown as another mode.
        assert_eq!(mode_change(Some("Silent"), Some("Custom 7")), None);
        for (name, ..) in MODES {
            let v = mode_value(name).expect("known");
            assert!((0. ..=1.).contains(&v), "survives Pill::change's clamp");
            assert_eq!(mode_of(v).0, name);
        }
    }
    #[test]
    fn game_feedback_shows_at_once_then_fades() {
        assert_eq!(osd_alpha(Duration::ZERO), Some(255), "no fade-in: instant");
        assert_eq!(osd_alpha(LIFE - FADE_OUT), Some(255));
        let mid = osd_alpha(LIFE - FADE_OUT / 2).expect("fading");
        assert!(mid < 60, "ease-out is mostly gone halfway: {mid}");
        let mut last = 255;
        for ms in (0..=160).step_by(8) {
            let a = osd_alpha(LIFE - FADE_OUT + Duration::from_millis(ms)).unwrap_or(0);
            assert!(a <= last, "never brightens while fading");
            last = a;
        }
        assert_eq!(osd_alpha(LIFE), None);
        assert_eq!(osd_alpha(LIFE * 2), None);
        // First appearance: three steps, then full.
        assert_eq!(osd_ramp(Duration::ZERO), 85);
        assert_eq!(osd_ramp(Duration::from_millis(30)), 170);
        assert_eq!(osd_ramp(OSD_RAMP), 255);
        assert_eq!(osd_ramp(Duration::from_secs(9)), 255);
    }
}

#[test]
fn a_clicked_screenshot_opens_an_editor() {
    let file = r"C:\Fixture dir\a&b.png";
    assert_eq!(editor(file, true, true), Editor::ShareX);
    assert_eq!(
        editor(file, false, true),
        Editor::Open(
            "ms-screensketch:edit?source=Glass&isTemporary=false&filePath=C%3A%5CFixture%20dir%5Ca%26b.png"
                .into()
        )
    );
    assert_eq!(editor(file, false, false), Editor::Open(file.into()));
    // The card's click goes through it.
    assert!(include_str!("shot.rs").contains("sys::edit(&f)"));
    assert!(include_str!("sys.rs").contains("logic::editor("));
}

#[derive(PartialEq, Debug)]
pub enum Editor {
    ShareX,
    Open(String),
}
/// A click on the screenshot thumbnail (V1 Screenshot.Edit; only pictures get a card).
pub fn editor(file: &str, sharex: bool, snip: bool) -> Editor {
    if sharex {
        return Editor::ShareX;
    }
    if !snip {
        return Editor::Open(file.into());
    }
    let mut uri = String::from("ms-screensketch:edit?source=Glass&isTemporary=false&filePath=");
    for b in file.bytes() {
        if b.is_ascii_alphanumeric() || b"-_.~".contains(&b) {
            uri.push(char::from(b));
        } else {
            uri.push_str(&format!("%{b:02X}"));
        }
    }
    Editor::Open(uri)
}
