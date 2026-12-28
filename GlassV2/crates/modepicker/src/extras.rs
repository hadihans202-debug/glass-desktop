//! V1 ModePicker's extras (Settings switches, alerts, Stay awake, cleanup, shaders, notes, snippets,
//! hotkeys, the 60 Hz step, Bluetooth batteries, count-up numbers): the decisions, free of Windows so
//! tests reach them. `os` does the Windows side; every change there passes `os::Gate`, which refuses
//! in preview and in test builds.
pub mod calm;
pub mod live;
pub mod os;
pub mod v2;

pub use v2::{HOTKEYS, Hotkey};

use crate::planner::Panel;
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::time::SystemTime;

pub const MIN: u64 = 60_000;
pub const HOUR: u64 = 60 * MIN;
pub const DAY: u64 = 24 * HOUR;
/// V1 DiskLowGb, RestartDays, Optimizer.ClipDays.
pub const DISK_LOW_GB: u64 = 20;
pub const RESTART_DAYS: u64 = 4;
pub const CLIP_DAYS: u64 = 5;
pub const TEMP_DAYS: u64 = 3;

// ---- Settings (V1 Feature, AlertSwitches, SystemSwitches, AnimSwitches, SettingGroups) ----

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tab {
    Alerts,
    System,
    Animations,
    Hardware,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// `feature_<key>` in extras.txt, with its default (V1 Feature.On).
    Feature(bool),
    /// A Windows setting, read from Windows in the background (V1 Tweaks).
    Tweak,
    /// An animation switch; the key is what `glass_ui::Motion::resolve` reads (V1's names).
    Anim,
    /// Slower / Normal / Faster for an animation area (`<key>_speed`).
    Speed,
    /// One of a few values (label, stored value), stored under the key itself.
    Pick(&'static [(&'static str, &'static str)]),
    /// A row that opens a page.
    Page(crate::ui::View),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Switch {
    pub key: &'static str,
    pub group: &'static str,
    pub title: &'static str,
    pub desc: &'static str,
    pub kind: Kind,
}
const fn sw(
    key: &'static str,
    group: &'static str,
    title: &'static str,
    desc: &'static str,
    kind: Kind,
) -> Switch {
    Switch {
        key,
        group,
        title,
        desc,
        kind,
    }
}
const ON: Kind = Kind::Feature(true);
const SPEED_DESC: &str = "Slower 0.75× · Normal · Faster 1.35×";

pub const ALERTS: &[Switch] = &[
    sw(
        "plug",
        "Popups",
        "Plug / unplug popup",
        "Pick a mode when the charger changes",
        ON,
    ),
    sw(
        "battery",
        "Popups",
        "Battery warnings",
        "Low battery, weak charger",
        ON,
    ),
    sw(
        "heat",
        "Popups",
        "High temperature",
        "Names the app heating it up",
        ON,
    ),
    sw(
        "memory",
        "Popups",
        "Low memory",
        "At 90% RAM, names the biggest apps",
        ON,
    ),
    sw(
        "gpu",
        "Popups",
        "RTX 4070 watcher",
        "Apps keeping the big GPU awake",
        ON,
    ),
    sw(
        "btlow",
        "Popups",
        "Low Bluetooth battery",
        "At 20%, once per charge",
        ON,
    ),
    sw(
        "health",
        "Popups",
        "Battery health",
        "When it drops under 80, 70 or 60%",
        ON,
    ),
    sw(
        "sleep",
        "Reminders",
        "Sleep check",
        "Fast drain or heat while asleep",
        ON,
    ),
    sw(
        "break",
        "Reminders",
        "Break reminder",
        "After 2 hours on screen",
        ON,
    ),
    sw(
        "disk",
        "Reminders",
        "Low disk space",
        "When C: drops under 20 GB free",
        ON,
    ),
    sw(
        "restart",
        "Reminders",
        "Restart reminder",
        "After 4 days without a restart",
        ON,
    ),
    sw(
        "shaders",
        "Reminders",
        "Driver update cleanup",
        "Offers to clear shader caches",
        ON,
    ),
    sw(
        "headphones",
        "Sound and lights",
        "Headphones pause",
        "Pauses when they disconnect",
        ON,
    ),
    sw(
        "quiet",
        "Sound and lights",
        "Quiet wake",
        "Mutes speakers on battery away from home Wi-Fi",
        ON,
    ),
    sw(
        "slash",
        "Sound and lights",
        "Lid light",
        "Plays your patterns: Hardware › Lid light",
        ON,
    ),
    sw(
        "healthlog",
        "Panel",
        "Battery health graph",
        "On the battery log, after 8 weeks of readings",
        ON,
    ),
    sw(
        "cleanblocks",
        "Panel",
        "Cleanup blocks",
        "A bar showing what takes space",
        ON,
    ),
    sw(
        "modechips",
        "Panel",
        "Mode preview",
        "Point at a mode to see what changes",
        ON,
    ),
    sw(
        "spacemap",
        "Panel",
        "Where the space went",
        "Folder sizes on C:",
        ON,
    ),
];
pub const SYSTEM: &[Switch] = &[
    sw(
        "gamebar",
        "Gaming",
        "Game Bar recording off",
        "You have NVIDIA clips · saves a few FPS",
        Kind::Tweak,
    ),
    sw(
        "windowed",
        "Gaming",
        "Windowed game boost",
        "Lower latency in borderless games",
        Kind::Tweak,
    ),
    sw(
        "mouse",
        "Gaming",
        "Mouse acceleration off",
        "Steadier aim with a mouse",
        Kind::Tweak,
    ),
    sw(
        "transparency",
        "Battery and cleanup",
        "Transparency off",
        "Less GPU work, a bit more battery",
        Kind::Tweak,
    ),
    sw(
        "hibernate",
        "Battery and cleanup",
        "Hibernate after 3 h asleep",
        "On battery · stops drain in a bag",
        Kind::Tweak,
    ),
    sw(
        "cleanup",
        "Battery and cleanup",
        "Weekly cleanup",
        "Old temp files · game clips auto-delete after 5 days",
        Kind::Feature(false),
    ),
    // Off until it was tried on this laptop (limit 40 % for two minutes).
    sw(
        "heatpause",
        "Battery and cleanup",
        "Pause charging when very hot",
        "The battery rests above 92 °C, then your limit comes back",
        Kind::Feature(false),
    ),
    sw(
        "taskbar",
        "OLED care",
        "Auto-hide taskbar",
        "slides up at the bottom edge",
        Kind::Tweak,
    ),
    sw(
        "screenoff",
        "OLED care",
        "Screen off after locking",
        "1 min after Win+L, never while working",
        Kind::Tweak,
    ),
    sw(
        "dim",
        "OLED care",
        "Dim paused fullscreen",
        "Paused game or video, untouched 10 min",
        ON,
    ),
    sw(
        "dark",
        "OLED care",
        "Dark mode",
        "dark Windows and apps",
        Kind::Tweak,
    ),
    sw(
        "glass",
        "Look",
        "Glass background",
        "Frosted panel and popups",
        ON,
    ),
    sw(
        "winaccent",
        "Look",
        "Windows accent follows mode",
        "Start and highlights · off puts your old colour back",
        Kind::Feature(false),
    ),
];
pub const ANIMATIONS: &[Switch] = &[
    sw(
        "anim",
        "Animations",
        "All animations",
        "Master switch for the ones below",
        Kind::Anim,
    ),
    sw(
        "anim_battery_simple",
        "Animations",
        "On battery: simple animations",
        "Plain fades and swaps, no stretch or spring",
        Kind::Anim,
    ),
    sw(
        "anim_game_pause",
        "Animations",
        "Pause while a game runs",
        "Everything snaps while a game is running",
        Kind::Anim,
    ),
    sw(
        "anim_follow_windows",
        "Animations",
        "Follow Windows' animation effects",
        "Off in Windows turns these off too",
        Kind::Anim,
    ),
    sw(
        "anim_popups",
        "Popups",
        "Popup opening",
        "Rise and fade, popups and panel",
        Kind::Anim,
    ),
    sw(
        "anim_popups",
        "Popups",
        "Popup speed",
        SPEED_DESC,
        Kind::Speed,
    ),
    sw(
        "anim_numbers",
        "Numbers",
        "Count-up numbers",
        "CPU, memory and GPU count up",
        Kind::Anim,
    ),
    sw(
        "anim_numbers",
        "Numbers",
        "Count-up speed",
        SPEED_DESC,
        Kind::Speed,
    ),
    sw(
        "anim_plan",
        "Plan switch",
        "Plan switch",
        "The panel's plan slides to the new one",
        Kind::Anim,
    ),
    sw(
        "anim_plan",
        "Plan switch",
        "Plan switch speed",
        SPEED_DESC,
        Kind::Speed,
    ),
    sw(
        "anim_tray",
        "Tray icon",
        "Tray icon morph",
        "Shrinks, swaps and springs back",
        Kind::Anim,
    ),
    sw(
        "anim_tray",
        "Tray icon",
        "Tray icon speed",
        SPEED_DESC,
        Kind::Speed,
    ),
    sw(
        "anim_fans",
        "3D pictures",
        "Spinning fans",
        "Two fans on the Fans page",
        Kind::Anim,
    ),
    sw(
        "anim_cell",
        "3D pictures",
        "Battery cell",
        "A glass cell that fills with charge",
        Kind::Anim,
    ),
    sw(
        "anim_chip",
        "3D pictures",
        "Graphics chips",
        "Shows the graphics mode on a small board",
        Kind::Anim,
    ),
];
/// Keyboard light levels (G-Helper's 0-3); "keep" leaves it alone.
pub const KB_NOW: &[(&str, &str)] = &[("Off", "0"), ("Low", "1"), ("Mid", "2"), ("High", "3")];
pub const KB_MODE: &[(&str, &str)] = &[
    ("Keep", ""),
    ("Off", "0"),
    ("Low", "1"),
    ("Mid", "2"),
    ("High", "3"),
];
pub const HARDWARE: &[Switch] = &[
    sw(
        "kb_level",
        "Keyboard light",
        "Keyboard light",
        "Sets it now · Fn keys still change it",
        Kind::Pick(KB_NOW),
    ),
    sw(
        "kb_2",
        "Keyboard light",
        "On Silent",
        "Follows the mode · Keep leaves it",
        Kind::Pick(KB_MODE),
    ),
    sw(
        "kb_0",
        "Keyboard light",
        "On Balanced",
        "Follows the mode · Keep leaves it",
        Kind::Pick(KB_MODE),
    ),
    sw(
        "kb_1",
        "Keyboard light",
        "On Turbo",
        "Follows the mode · Keep leaves it",
        Kind::Pick(KB_MODE),
    ),
    sw(
        "fans",
        "Fans and GPU",
        "Fans and RTX clock",
        "Speeds, curves, full-speed fans, clock cap",
        Kind::Page(crate::ui::View::Fans),
    ),
    sw(
        "helper",
        "Admin",
        "Admin helper",
        "Admin jobs without a prompt each time · off removes it",
        Kind::Tweak,
    ),
    sw(
        "admin",
        "Admin",
        "Admin tools",
        "Sound service, Windows temp, network, updates, run as admin",
        Kind::Page(crate::ui::View::Admin),
    ),
    sw(
        "hotkeys",
        "Keys",
        "Hotkeys",
        "Change, record, cheat sheet",
        Kind::Page(crate::ui::View::Hotkeys),
    ),
    sw(
        "lid",
        "Lid light",
        "Lid light",
        "A pattern for each moment",
        Kind::Page(crate::ui::View::Lid),
    ),
];
pub fn switches(tab: Tab) -> &'static [Switch] {
    match tab {
        Tab::Alerts => ALERTS,
        Tab::System => SYSTEM,
        Tab::Animations => ANIMATIONS,
        Tab::Hardware => HARDWARE,
    }
}
pub const SPEEDS: [(&str, &str); 3] = [("Slower", "0.75"), ("Normal", "1"), ("Faster", "1.35")];

/// What Settings shows and the rest of the app obeys: extras.txt's values and the tweaks as read.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Settings {
    pub values: BTreeMap<String, String>,
    /// Windows settings, once read (None: not read yet).
    pub tweaks: Option<BTreeMap<&'static str, bool>>,
}
impl Settings {
    pub fn get(&self, key: &str) -> Option<&str> {
        self.values.get(key).map(String::as_str)
    }
    /// A `feature_<key>` switch, with its listed default (on when unlisted, like V1).
    pub fn feature(&self, key: &str) -> bool {
        match self.get(&format!("feature_{key}")) {
            Some(v) => v == "1",
            None => ALERTS
                .iter()
                .chain(SYSTEM)
                .find(|s| s.key == key)
                .is_none_or(|s| s.kind != Kind::Feature(false)),
        }
    }
    /// A v2 page's own switch (`Act::Flag`): "1" on, "0" off, else its default.
    pub fn flag(&self, key: &str, default: bool) -> bool {
        self.get(key).map_or(default, |v| v == "1")
    }
    /// A switch's position; None while a tweak hasn't been read.
    pub fn on(&self, s: &Switch) -> Option<bool> {
        match s.kind {
            Kind::Feature(_) => Some(self.feature(s.key)),
            Kind::Anim => Some(self.get(s.key) != Some("0")),
            Kind::Tweak => self.tweaks.as_ref()?.get(s.key).copied(),
            Kind::Speed | Kind::Pick(_) | Kind::Page(_) => None,
        }
    }
    /// The picked segment of a Speed or Pick row.
    pub fn picked(&self, s: &Switch) -> usize {
        match s.kind {
            Kind::Pick(opts) => {
                let v = self.get(s.key).unwrap_or(opts[0].1);
                opts.iter().position(|o| o.1 == v).unwrap_or(0)
            }
            _ => self.speed(s.key),
        }
    }
    /// 0 Slower, 1 Normal, 2 Faster.
    pub fn speed(&self, key: &str) -> usize {
        let v = self.get(&format!("{key}_speed")).unwrap_or("1");
        SPEEDS.iter().position(|s| s.1 == v).unwrap_or(1)
    }
    /// The key and value to store for a click on `s` (a speed: segment `seg`).
    pub fn toggled(&self, s: &Switch, seg: usize) -> Option<(String, String)> {
        let flip = |on: bool| if on { "0" } else { "1" }.to_owned();
        match s.kind {
            Kind::Feature(_) => Some((format!("feature_{}", s.key), flip(self.feature(s.key)))),
            Kind::Anim => Some((s.key.to_owned(), flip(self.on(s) == Some(true)))),
            Kind::Speed => Some((format!("{}_speed", s.key), SPEEDS.get(seg)?.1.to_owned())),
            Kind::Pick(opts) => Some((s.key.to_owned(), opts.get(seg)?.1.to_owned())),
            Kind::Tweak | Kind::Page(_) => None,
        }
    }
    /// How many System tweaks are off (V1 OptimizeDone's "n system tweaks still off").
    pub fn tweaks_off(&self) -> usize {
        SYSTEM
            .iter()
            .filter(|s| s.kind == Kind::Tweak && self.on(s) == Some(false))
            .count()
    }
}

// ---- Alerts (V1 CheckHeat, CheckMemory, CheckSleep, CheckBreak, CheckDisk, CheckRestart) ----

/// One 30 s look at the laptop.
#[derive(Clone, Copy, Debug, Default)]
pub struct Sense {
    /// Wall clock, ms.
    pub now: u64,
    pub temp: Option<u8>,
    /// G-Helper's CPU limit for this mode (`cpu_temp_<mode>`, V1 default 95).
    pub temp_limit: u8,
    pub turbo: bool,
    pub mem_load: Option<u8>,
    pub pct: Option<i32>,
    pub ac: bool,
    pub idle_s: u64,
    /// A game or anything fullscreen.
    pub fullscreen: bool,
    /// The panel or a popup is up.
    pub busy: bool,
    pub disk_free: Option<u64>,
    pub uptime_ms: u64,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Alert {
    Heat(u8),
    Memory(u8),
    SleepDrain { lost: i32, minutes: f64 },
    SleepHeat { temp: u8, minutes: f64 },
    Break { minutes: f64 },
    Disk(u64),
    Restart { days: u64 },
}

/// The CPU's temperature limit on this laptop, °C.
pub const CPU_LIMIT: u8 = 95;

/// "Very hot" from here: the heat alert and the footer's slow line agree.
pub fn hot_at(limit: u8) -> u8 {
    limit.saturating_sub(3).max(80)
}

/// What "Pause charging when hot" sees at one 30 s look.
#[derive(Clone, Copy, Debug)]
pub struct Heat {
    pub now: u64,
    pub temp: Option<u8>,
    pub pct: Option<i32>,
    pub ac: bool,
    /// The limit he set, and whether a trip charge or a calibration holds it at 100.
    pub limit: i32,
    pub held: bool,
    pub paused: bool,
    pub on: bool,
}
/// When charging rests for heat: two minutes at "very hot" start it; two minutes eight degrees
/// under (five minutes of pause at least), an hour, the charger, a battery under 45 % or two
/// minutes without a temperature end it.
#[derive(Clone, Copy, Debug, Default)]
pub struct HeatRest {
    hot: u32,
    cool: u32,
    blind: u32,
    /// When the pause seen began.
    since: Option<u64>,
    quiet: u64,
}
impl HeatRest {
    /// Some(true): pause now; Some(false): end the pause.
    pub fn look(&mut self, s: &Heat) -> Option<bool> {
        if !s.paused {
            // Ended by something else (the charger, sleep): ten quiet minutes.
            if self.since.take().is_some() {
                self.quiet = self.quiet.max(s.now + 10 * MIN);
            }
            let hot = s.temp.is_some_and(|t| t >= hot_at(CPU_LIMIT));
            self.hot = if hot { self.hot + 1 } else { 0 };
            let room = s.pct.is_some_and(|p| p >= 50 && p < s.limit);
            let go = s.on && s.ac && !s.held && room && self.hot >= 4 && s.now >= self.quiet;
            if go {
                (self.hot, self.cool, self.blind) = (0, 0, 0);
            }
            return go.then_some(true);
        }
        let since = *self.since.get_or_insert(s.now);
        let cool = s.temp.is_some_and(|t| t < hot_at(CPU_LIMIT) - 8);
        self.cool = if cool { self.cool + 1 } else { 0 };
        self.blind = if s.temp.is_none() { self.blind + 1 } else { 0 };
        let over = !s.on
            || !s.ac
            || s.pct.is_some_and(|p| p < 45)
            || self.blind >= 4
            || (self.cool >= 4 && s.now >= since + 5 * MIN)
            || s.now >= since + 60 * MIN;
        if over {
            self.since = None;
            self.quiet = s.now + 10 * MIN;
        }
        over.then_some(false)
    }
    /// He picked a limit or a full charge: half an hour without a new pause.
    pub fn by_hand(&mut self, now: u64) {
        (self.since, self.hot) = (None, 0);
        self.quiet = now + 30 * MIN;
    }
}
#[test]
fn charging_rests_after_two_hot_minutes_and_returns_when_it_cools() {
    let base = Heat {
        now: 0,
        temp: Some(92),
        pct: Some(70),
        ac: true,
        limit: 80,
        held: false,
        paused: false,
        on: true,
    };
    // `n` looks 30 s apart; the first answer and the look it came at.
    let looks = |r: &mut HeatRest, s: &mut Heat, n: u32| {
        (1..=n).find_map(|i| {
            s.now += 30_000;
            let said = r.look(s)?;
            s.paused = said;
            Some((i, said))
        })
    };
    let (mut r, mut s) = (HeatRest::default(), base);
    assert_eq!(looks(&mut r, &mut s, 9), Some((4, true)));
    // 85° keeps it; 83° ends it, but not before five minutes of pause.
    s.temp = Some(85);
    assert_eq!(looks(&mut r, &mut s, 9), None);
    s.temp = Some(83);
    assert_eq!(looks(&mut r, &mut s, 9), Some((4, false)));
    // Ten quiet minutes after it.
    s.temp = Some(95);
    assert_eq!(looks(&mut r, &mut s, 40), Some((20, true)));
    s.temp = Some(83);
    assert_eq!(looks(&mut r, &mut s, 40), Some((11, false)));
    let paused = |temp: Option<u8>, change: fn(&mut Heat)| {
        let (mut r, mut s) = (HeatRest::default(), base);
        looks(&mut r, &mut s, 4);
        s.temp = temp;
        change(&mut s);
        looks(&mut r, &mut s, 200)
    };
    assert_eq!(paused(Some(95), |_| ()), Some((121, false)), "an hour");
    assert_eq!(paused(None, |_| ()), Some((4, false)));
    assert_eq!(paused(Some(95), |s| s.ac = false), Some((1, false)));
    assert_eq!(paused(Some(95), |s| s.on = false), Some((1, false)));
    assert_eq!(paused(Some(95), |s| s.pct = Some(44)), Some((1, false)));
    // Never: too cool, too empty, at the limit already, held, on battery, switched off.
    let never: [fn(&mut Heat); 6] = [
        |s| s.temp = Some(91),
        |s| s.pct = Some(49),
        |s| s.pct = Some(80),
        |s| s.held = true,
        |s| s.ac = false,
        |s| s.on = false,
    ];
    for change in never {
        let (mut r, mut s) = (HeatRest::default(), base);
        change(&mut s);
        assert_eq!(looks(&mut r, &mut s, 20), None);
    }
    let (mut r, mut s) = (HeatRest::default(), base);
    looks(&mut r, &mut s, 4);
    r.by_hand(s.now);
    s.paused = false;
    assert_eq!(looks(&mut r, &mut s, 80), Some((60, true)), "half an hour");
}

#[derive(Clone, Debug)]
pub struct Watch {
    pulses: u64,
    hot_count: u32,
    hot_armed: bool,
    hot_quiet: u64,
    mem_count: u32,
    mem_armed: bool,
    mem_quiet: u64,
    last: Option<(u64, Option<i32>, bool)>,
    hot_wake: Option<f64>,
    held: Vec<Alert>,
    active_since: u64,
    break_snooze: u64,
    disk_quiet: u64,
    restart_snooze: u64,
}
impl Watch {
    pub fn new(now: u64) -> Self {
        Self {
            pulses: 0,
            hot_count: 0,
            hot_armed: true,
            hot_quiet: 0,
            mem_count: 0,
            mem_armed: true,
            mem_quiet: 0,
            last: None,
            hot_wake: None,
            held: Vec::new(),
            active_since: now,
            break_snooze: 0,
            disk_quiet: 0,
            restart_snooze: 0,
        }
    }
    pub fn pulses(&self) -> u64 {
        self.pulses
    }
    /// "Start 20 s" on the break reminder: the 2 hours start again.
    pub fn break_taken(&mut self, now: u64) {
        self.active_since = now;
    }
    /// "In 2 days" on the restart reminder.
    pub fn restart_later(&mut self, now: u64) {
        self.restart_snooze = now + 2 * DAY;
    }
    /// Every 30 s. `on` reads a Settings feature.
    pub fn tick(&mut self, s: &Sense, on: impl Fn(&str) -> bool) -> Vec<Alert> {
        self.pulses += 1;
        let mut out = Vec::new();
        let quiet = !s.busy && !s.fullscreen;
        // Heat: 4 ticks at the limit (2 min), re-armed 8° under it, 20 min apart, never in Turbo.
        if let Some(t) = s.temp.filter(|t| *t > 0) {
            let hot = hot_at(s.temp_limit);
            if t < hot - 8 {
                self.hot_armed = true;
            }
            self.hot_count = if t >= hot { self.hot_count + 1 } else { 0 };
            if self.hot_count >= 4
                && self.hot_armed
                && on("heat")
                && quiet
                && !s.turbo
                && s.now >= self.hot_quiet
            {
                self.hot_armed = false;
                self.hot_count = 0;
                self.hot_quiet = s.now + 20 * MIN;
                out.push(Alert::Heat(t));
            }
        }
        // Memory: 90%+ for a minute, re-armed under 82%, 30 min apart.
        if let Some(load) = s.mem_load {
            if load < 82 {
                self.mem_armed = true;
            }
            self.mem_count = if load >= 90 { self.mem_count + 1 } else { 0 };
            if self.mem_count >= 2
                && self.mem_armed
                && on("memory")
                && quiet
                && s.now >= self.mem_quiet
            {
                self.mem_armed = false;
                self.mem_count = 0;
                self.mem_quiet = s.now + 30 * MIN;
                out.push(Alert::Memory(load));
            }
        }
        // Sleep: a gap over 10 min between ticks was standby; on battery, 5%+ at 2%/h+ is too much.
        if let Some(minutes) = self.hot_wake.take()
            && let Some(t) = s.temp.filter(|t| *t >= 65)
            && on("sleep")
        {
            self.held.push(Alert::SleepHeat { temp: t, minutes });
        }
        if let Some((at, pct, ac)) = self.last {
            let gap = s.now.saturating_sub(at);
            if gap > 10 * MIN {
                self.active_since = s.now;
                let lost = match (pct, s.pct) {
                    (Some(a), Some(b)) if !ac && !s.ac => a - b,
                    _ => 0,
                };
                let minutes = gap as f64 / MIN as f64;
                if lost >= 5 && f64::from(lost) / (minutes / 60.) >= 2. && on("sleep") {
                    self.held.push(Alert::SleepDrain { lost, minutes });
                } else if s.temp.is_some_and(|t| t >= 65) {
                    // Only if still hot 30 s later: the CPU spikes right after waking.
                    self.hot_wake = Some(minutes);
                }
            }
        }
        self.last = Some((s.now, s.pct, s.ac));
        // Break: 2 h without a 5 min pause, 30 min snooze.
        if s.idle_s >= 300 {
            self.active_since = s.now;
        } else if on("break")
            && s.now.saturating_sub(self.active_since) >= 2 * HOUR
            && s.now >= self.break_snooze
            && quiet
        {
            self.break_snooze = s.now + 30 * MIN;
            out.push(Alert::Break {
                minutes: s.now.saturating_sub(self.active_since) as f64 / MIN as f64,
            });
        }
        // Disk: every 5 min, once a day, after a game (held until then).
        if self.pulses % 10 == 5
            && on("disk")
            && s.now >= self.disk_quiet
            && let Some(free) = s.disk_free.filter(|f| *f < DISK_LOW_GB << 30)
        {
            self.disk_quiet = s.now + DAY;
            self.held.retain(|a| !matches!(a, Alert::Disk(_)));
            self.held.push(Alert::Disk(free));
        }
        // Restart: 4 days up, while at the laptop, once a day.
        if self.pulses % 10 == 9
            && on("restart")
            && s.now >= self.restart_snooze
            && s.uptime_ms >= RESTART_DAYS * DAY
            && s.idle_s <= 120
            && quiet
        {
            self.restart_snooze = s.now + DAY;
            out.push(Alert::Restart {
                days: s.uptime_ms / DAY,
            });
        }
        // Held ones (V1 Defer) wait for the game to end.
        if !s.fullscreen {
            out.append(&mut self.held);
        }
        out
    }
}

/// V1 GpuWatch.Find: an app keeping the RTX awake two checks running, not a game, not already told.
#[derive(Clone, Debug, PartialEq)]
pub struct RtxApp {
    pub name: String,
    pub label: String,
    pub path: Option<PathBuf>,
    /// Already has a Windows GPU choice.
    pub preference: bool,
}
pub const GPU_SKIP: &[&str] = &[
    "System",
    "Registry",
    "dwm",
    "csrss",
    "audiodg",
    "explorer",
    "nvcontainer",
    "NVDisplay.Container",
    "NVIDIA Overlay",
    "NVIDIA Share",
    "NVIDIA app",
    "nvsphelper64",
    "GHelper",
    "ModePicker",
    "ModePickerV2",
];
pub(crate) const GAME_FOLDERS: &[&str] = &[
    r"\epic games\",
    r"\steamapps\",
    r"\xboxgames\",
    r"\riot games\",
    r"\ea games\",
    r"\ubisoft game launcher\games\",
];
#[derive(Clone, Debug, Default)]
pub struct GpuWatch {
    seen: BTreeMap<String, u32>,
    snoozed: BTreeMap<String, u64>,
    ruled_out: BTreeSet<String>,
}
impl GpuWatch {
    /// `ignored`: V1's "gpu_ignore" list, ";"-separated.
    pub fn find(&mut self, apps: &[RtxApp], ignored: &str, now: u64) -> Option<RtxApp> {
        let names: BTreeSet<String> = apps
            .iter()
            .filter(|a| !GPU_SKIP.iter().any(|s| s.eq_ignore_ascii_case(&a.name)))
            .map(|a| a.name.to_lowercase())
            .collect();
        self.seen.retain(|n, _| names.contains(n));
        let ignored: Vec<String> = ignored.split(';').map(str::to_lowercase).collect();
        for a in apps {
            let key = a.name.to_lowercase();
            if !names.contains(&key) {
                continue;
            }
            let n = self.seen.entry(key.clone()).or_insert(0);
            *n += 1;
            if *n < 2
                || self.ruled_out.contains(&key)
                || ignored.contains(&key)
                || self.snoozed.get(&key).is_some_and(|u| now < *u)
            {
                continue;
            }
            let Some(path) = &a.path else { continue };
            let p = path.to_string_lossy().to_lowercase();
            if a.preference || GAME_FOLDERS.iter().any(|f| p.contains(f)) {
                self.ruled_out.insert(key);
                continue;
            }
            self.snoozed.insert(key, now + 3 * HOUR);
            return Some(a.clone());
        }
        None
    }
}
/// V1's ignore list with one more name.
pub fn ignore_add(list: &str, name: &str) -> String {
    let mut v: Vec<&str> = list.split(';').filter(|s| !s.is_empty()).collect();
    if !v.iter().any(|s| s.eq_ignore_ascii_case(name)) {
        v.push(name);
    }
    v.join(";")
}

// ---- Stay awake until downloads finish (V1 Downloads) ----

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Awake {
    started: u64,
    last_at: u64,
    last_net: u64,
    saw: bool,
    quiet: u32,
    /// The last download speed, MB/s (the tile shows it).
    pub mbps: f64,
}
impl Awake {
    pub fn new(now: u64, net_bytes: u64) -> Self {
        Self {
            started: now,
            last_at: now,
            last_net: net_bytes,
            saw: false,
            quiet: 0,
            mbps: 0.,
        }
    }
    /// Every 30 s: true once downloads look finished (5 quiet minutes after activity, or nothing in 30).
    pub fn check(&mut self, now: u64, net_bytes: u64, disk_mbps: f64) -> bool {
        let secs = now.saturating_sub(self.last_at) as f64 / 1000.;
        self.mbps = if secs > 0. {
            net_bytes.saturating_sub(self.last_net) as f64 / secs / 1_048_576.
        } else {
            0.
        };
        self.last_net = net_bytes;
        self.last_at = now;
        if self.mbps > 0.25 || disk_mbps > 4. {
            self.saw = true;
            self.quiet = 0;
        } else {
            self.quiet += 1;
        }
        (self.saw && self.quiet >= 10) || (!self.saw && now.saturating_sub(self.started) > 30 * MIN)
    }
}

// ---- Cleanup (V1 Optimizer, Shaders) ----

/// Top-level folders in %TEMP% that cleanup leaves alone (V1 Optimizer.Keep).
pub const KEEP: &[&str] = &["Highlights", "claude"];

/// V1 Shaders.Folders: the driver and DirectX shader caches. `local` is %LOCALAPPDATA%.
pub fn shader_dirs(local: &Path) -> Vec<PathBuf> {
    let low = local
        .parent()
        .map_or_else(|| local.join(".."), |p| p.join("LocalLow"));
    vec![
        local.join(r"NVIDIA\DXCache"),
        local.join(r"NVIDIA\GLCache"),
        low.join(r"NVIDIA\PerDriverVersion\DXCache"),
        low.join(r"NVIDIA\PerDriverVersion\GLCache"),
        local.join("D3DSCache"),
        local.join(r"AMD\DxCache"),
        local.join(r"AMD\DxcCache"),
        local.join(r"AMD\VkCache"),
    ]
}
/// NVIDIA's Fortnite highlights (V1 Optimizer.ClipsFolder).
pub fn clips_dir(temp: &Path) -> PathBuf {
    temp.join("Highlights")
}

/// Unpacked files keep an old "modified" date, so "created" has to be old too (V1).
pub fn is_old(created: SystemTime, modified: SystemTime, cutoff: Option<SystemTime>) -> bool {
    cutoff.is_none_or(|c| created <= c && modified <= c)
}

/// What Optimize cleans in %TEMP%: every top-level entry but the kept folders (V1 Optimizer.Clean).
pub fn temp_targets(temp: &Path) -> Vec<PathBuf> {
    let Ok(list) = std::fs::read_dir(temp) else {
        return Vec::new();
    };
    let mut v: Vec<PathBuf> = list
        .flatten()
        .filter(|e| !KEEP.iter().any(|k| e.file_name().eq_ignore_ascii_case(k)))
        .map(|e| e.path())
        .collect();
    v.sort();
    v
}

/// Bytes that cleaning `temp` would free: only what is older than `cut`, and the game clips
/// older than `clips`.
pub fn temp_size(temp: &Path, cut: SystemTime, clips: SystemTime) -> u64 {
    temp_targets(temp)
        .into_iter()
        .map(|p| (p, cut))
        .chain([(clips_dir(temp), clips)])
        .map(|(p, cut)| match std::fs::symlink_metadata(&p) {
            Ok(m) if m.is_dir() => size_under(vec![p], Some(cut)),
            Ok(m) if m.is_file() && old_file(&m, Some(cut)) => m.len(),
            _ => 0,
        })
        .sum()
}

/// Bytes of files under these folders; links are not followed (the tiles' sizes).
pub fn folder_size(dirs: &[PathBuf]) -> u64 {
    size_under(dirs.to_vec(), None)
}
fn old_file(m: &std::fs::Metadata, cut: Option<SystemTime>) -> bool {
    matches!((m.created(), m.modified()), (Ok(c), Ok(w)) if is_old(c, w, cut))
}
fn size_under(mut pending: Vec<PathBuf>, cut: Option<SystemTime>) -> u64 {
    use std::os::windows::fs::MetadataExt;
    let mut total = 0;
    while let Some(dir) = pending.pop() {
        let Ok(list) = std::fs::read_dir(&dir) else {
            continue;
        };
        for e in list.flatten() {
            let Ok(m) = e.metadata() else { continue };
            if m.file_attributes() & 0x400 != 0 {
                continue;
            }
            if m.is_dir() {
                pending.push(e.path());
            } else if cut.is_none() || old_file(&m, cut) {
                total += m.len();
            }
        }
    }
    total
}
// ---- Notes and snippets (V1 NoteForm, Snippets) ----

pub use glass_core::notes::note_entry;
pub const SNIPPETS_FILE: &str = "Text Snippets.txt";

// ---- Hotkeys (V1 Hotkeys: Ctrl+Alt+N/T/F4/S) ----

/// "Ctrl+Alt+N" -> (MOD_CONTROL | MOD_ALT, 'N'); letters, digits and F1-F24.
pub fn parse_hotkey(s: &str) -> Option<(u32, u32)> {
    let mut mods = 0;
    let mut key = None;
    for part in s.split('+').map(str::trim) {
        match part.to_ascii_lowercase().as_str() {
            "ctrl" | "control" => mods |= 2,
            "alt" => mods |= 1,
            "shift" => mods |= 4,
            "win" => mods |= 8,
            p if key.is_none() && p.len() == 1 && p.chars().all(|c| c.is_ascii_alphanumeric()) => {
                key = Some(u32::from(p.as_bytes()[0].to_ascii_uppercase()))
            }
            p if key.is_none() && p.starts_with('f') => {
                let n: u32 = p[1..].parse().ok().filter(|n| (1..=24).contains(n))?;
                key = Some(0x6F + n)
            }
            _ => return None,
        }
    }
    Some((mods, key?))
}

// ---- 60 Hz (V1 Set60Hz on the Low-power charging plan) ----

/// The rate to switch the internal screen to for Low-power charging: 60 Hz if it offers it and
/// isn't there yet.
pub fn sixty(panel: Option<&Panel>) -> Option<i32> {
    let p = panel?;
    (p.hz != 60 && p.rates.contains(&60)).then_some(60)
}

// ---- Small words ----

/// V1 Bluetooth.Short: "WH-1000XM5 Hands-Free AG" -> "WH-1000XM5", any controller -> "Controller".
pub fn bt_short(name: &str) -> Option<String> {
    let mut n = name.trim().to_owned();
    for tail in [
        " Hands-Free AG",
        " Hands-Free",
        " Avrcp Transport",
        " Stereo",
    ] {
        // `get`: the cut may fall inside a character such as a curly apostrophe.
        if let Some(end) = n.len().checked_sub(tail.len())
            && n.get(end..).is_some_and(|e| e.eq_ignore_ascii_case(tail))
        {
            n.truncate(end);
            break;
        }
    }
    let n = n.trim();
    let low = n.to_lowercase();
    if n.is_empty() {
        None
    } else if low.contains("controller") || low.contains("gamepad") {
        Some("Controller".into())
    } else {
        Some(n.chars().take(16).collect::<String>().trim().to_owned())
    }
}

/// V1 Gb: "1.2 GB".
pub fn gb(bytes: u64) -> String {
    format!("{:.1} GB", bytes as f64 / 1_073_741_824.)
}

/// V1 count-up: a number with a short unit ("54°C", "63%") shown part way from `from` to `to`
/// (cubic ease out); anything else just shows `to`.
pub fn count_text(from: &str, to: &str, t: f32) -> String {
    fn split(s: &str) -> Option<(f64, &str)> {
        let digits = s.bytes().take_while(u8::is_ascii_digit).count();
        let unit = &s[digits..];
        let unit_ok = unit.trim_start().chars().count() <= 3
            && unit.chars().filter(|c| c.is_whitespace()).count() <= 1
            && unit
                .trim_start()
                .chars()
                .all(|c| c == '°' || c == '%' || c.is_ascii_alphabetic());
        ((1..=5).contains(&digits) && unit_ok).then(|| (s[..digits].parse().unwrap_or(0.), unit))
    }
    let (Some((a, _)), Some((b, unit))) = (split(from), split(to)) else {
        return to.to_owned();
    };
    let e = 1. - (1. - f64::from(t.clamp(0., 1.))).powi(3);
    format!("{}{unit}", (a + (b - a) * e).round())
}

// ---- Sound, lights and look (V1 Audio.Headphones, IsHome, CheckDim, WindowsAccent, Tray.Morph) ----

/// Headphones or a headset (wired or Bluetooth) rather than speakers or a screen, by name.
pub fn is_headphones(output: &str) -> bool {
    let o = output.to_lowercase();
    [
        "headphone",
        "headset",
        "earphone",
        "earbud",
        "buds",
        "airpods",
        "hands-free",
        "wh-",
        "wf-",
    ]
    .iter()
    .any(|w| o.contains(w))
}
/// `home_wifi` is a `;`-separated list (V1 State "home_wifi").
pub fn is_home(list: &str, ssid: &str) -> bool {
    list.split(';').any(|h| !h.is_empty() && h == ssid)
}
pub fn home_add(list: &str, ssid: &str) -> String {
    if is_home(list, ssid) || ssid.contains(';') {
        list.to_owned()
    } else if list.is_empty() {
        ssid.to_owned()
    } else {
        format!("{list};{ssid}")
    }
}

/// Dim a paused fullscreen game or video: 10 minutes without keys, mouse or controller, and
/// silent on 3 looks in a row (a quiet movie scene doesn't count). Returns the new silent count
/// and whether to dim now.
pub fn dim_check(
    silent: u32,
    idle_s: u64,
    pad_idle_s: u64,
    fullscreen: bool,
    playing: bool,
) -> (u32, bool) {
    let paused = idle_s >= 600 && pad_idle_s >= 600 && fullscreen && !playing;
    let n = if paused { silent + 1 } else { 0 };
    if n >= 3 { (0, true) } else { (n, false) }
}

fn shade(argb: u32, f: f32) -> [u8; 3] {
    let ch = |s: u32| ((argb >> s) & 0xff) as f32;
    let to = if f >= 0. { 255. } else { 0. };
    let f = f.abs();
    [16, 8, 0].map(|s| (ch(s) + (to - ch(s)) * f).round() as u8)
}
/// Windows' accent palette for a colour: three lighter shades, the colour, four darker (RGBA).
pub fn accent_palette(argb: u32) -> [u8; 32] {
    let mut p = [0u8; 32];
    for (i, f) in [0.55, 0.35, 0.15, 0., -0.25, -0.45, -0.65, -0.8]
        .iter()
        .enumerate()
    {
        p[i * 4..i * 4 + 3].copy_from_slice(&shade(argb, *f));
    }
    p
}
/// 0xAABBGGRR as Windows' accent DWORDs want it (opaque).
pub fn abgr(rgb: [u8; 3]) -> u32 {
    0xff00_0000 | u32::from(rgb[2]) << 16 | u32::from(rgb[1]) << 8 | u32::from(rgb[0])
}

/// The tray morph at `t` (0-1): which icon shows (false old, true new), its size and turn in
/// degrees. The old one shrinks and turns a little; the new one takes over at 35 % and springs
/// back past full size, turning back upright (V1 Tray.Morph).
pub fn morph(t: f32) -> (bool, f32, f32) {
    let t = t.clamp(0., 1.);
    if t < 0.35 {
        let p = 1. - (1. - t / 0.35).powi(3);
        return (false, 1. - 0.45 * p, -18. * p);
    }
    let u = (t - 0.35) / 0.65;
    // a damped spring from 0.55 to 1
    let spring = 1. - (-6. * u).exp() * (9. * u).cos();
    (true, 0.55 + 0.45 * spring, 18. * (1. - spring))
}
/// G-Helper's saved curve (`fan_profile_cpu_<mode>`: "1E-32-...-4B"), if it is a safe one.
pub fn parse_curve(s: &str) -> Option<[u8; 16]> {
    let v: Vec<u8> = s
        .split('-')
        .map(|h| u8::from_str_radix(h.trim(), 16).ok())
        .collect::<Option<_>>()?;
    let c: [u8; 16] = v.try_into().ok()?;
    crate::helper::curve_shape(&c).then_some(c)
}
/// The curve to write for "Full speed" (`max`) or "G-Helper's fan curves".
pub fn fan_target(max: bool, base: Option<[u8; 16]>) -> Option<[u8; 16]> {
    if max {
        // Its own temperatures: a saved or firmware curve may repeat some.
        Some(max_curve())
    } else {
        base.map(rising)
    }
}
/// Each temperature at least 1 °C over the one before, as writing needs. A very weak curve is
/// still refused (the 40 % floor).
fn rising(mut c: [u8; 16]) -> [u8; 16] {
    for i in 1..8 {
        c[i] = c[i].max(c[i - 1].saturating_add(1));
    }
    c
}
#[test]
fn a_flat_silent_curve_can_still_be_written() {
    // The factory Silent curve repeats temperatures; writing needs rising ones.
    let flat = [30, 40, 40, 50, 60, 60, 80, 90, 0, 0, 10, 20, 30, 40, 50, 60];
    assert!(crate::helper::curve_shape(&flat) && !crate::helper::curve_ok(&flat));
    let max = fan_target(true, Some(flat)).expect("max");
    assert!(crate::helper::curve_ok(&max));
    assert_eq!(&max[..8], &[30, 40, 50, 60, 70, 80, 90, 100]);
    let back = fan_target(false, Some(flat)).expect("restore");
    assert!(crate::helper::curve_ok(&back));
    assert_eq!(&back[..8], &[30, 40, 41, 50, 60, 61, 80, 90]);
    assert_eq!(back[8..], flat[8..]);
    assert_eq!(fan_target(false, None), None);
}
/// Full speed at every point, 30-100 °C.
pub fn max_curve() -> [u8; 16] {
    let mut c = [30, 40, 50, 60, 70, 80, 90, 100, 0, 0, 0, 0, 0, 0, 0, 0];
    c[8..].fill(100);
    c
}
#[cfg(test)]
mod tests {
    use super::*;

    fn sense(now: u64) -> Sense {
        Sense {
            now,
            temp_limit: 95,
            ac: true,
            uptime_ms: HOUR,
            disk_free: Some(100 << 30),
            ..Sense::default()
        }
    }

    #[test]
    fn heat_needs_two_minutes_rearms_and_waits_twenty() {
        let mut w = Watch::new(0);
        let on = |_: &str| true;
        let mut t = 0;
        let fire = |w: &mut Watch, temp: u8, t: &mut u64| {
            *t += 30_000;
            let mut s = sense(*t);
            s.temp = Some(temp);
            w.tick(&s, on).contains(&Alert::Heat(temp))
        };
        // Hot = max(80, 95 - 3) = 92: three ticks are not enough, the fourth is.
        assert!(!(0..3).any(|_| fire(&mut w, 93, &mut t)));
        assert!(fire(&mut w, 93, &mut t));
        // Still hot: not again until it cooled under 84 and 20 minutes passed.
        assert!(!(0..10).any(|_| fire(&mut w, 93, &mut t)));
        fire(&mut w, 80, &mut t);
        assert!(
            !(0..3).any(|_| fire(&mut w, 93, &mut t)),
            "re-armed, but 20 min not over"
        );
        assert!(!fire(&mut w, 93, &mut t));
        t += 20 * MIN;
        fire(&mut w, 80, &mut t);
        assert!(!(0..3).any(|_| fire(&mut w, 93, &mut t)));
        assert!(fire(&mut w, 93, &mut t), "re-armed and quiet time over");
        // Never in Turbo, never over a game, never when switched off.
        let mut w = Watch::new(0);
        for (turbo, full, feature) in [
            (true, false, true),
            (false, true, true),
            (false, false, false),
        ] {
            for i in 0..6 {
                let mut s = sense(i * 30_000);
                s.temp = Some(99);
                s.turbo = turbo;
                s.fullscreen = full;
                assert!(w.tick(&s, |_| feature).is_empty());
            }
        }
    }

    #[test]
    fn memory_twice_at_ninety_then_quiet() {
        let mut w = Watch::new(0);
        let tick = |w: &mut Watch, load: u8, t: u64| {
            let mut s = sense(t);
            s.mem_load = Some(load);
            w.tick(&s, |_| true)
        };
        assert!(tick(&mut w, 91, 30_000).is_empty());
        assert_eq!(tick(&mut w, 92, 60_000), vec![Alert::Memory(92)]);
        assert!(tick(&mut w, 95, 90_000).is_empty());
        assert!(tick(&mut w, 95, 120_000).is_empty(), "not re-armed");
        tick(&mut w, 70, 150_000);
        tick(&mut w, 95, 31 * MIN);
        assert_eq!(tick(&mut w, 95, 32 * MIN), vec![Alert::Memory(95)]);
    }

    #[test]
    fn sleep_drain_and_hot_wake() {
        let mut w = Watch::new(0);
        let mut s = sense(0);
        s.ac = false;
        s.pct = Some(80);
        w.tick(&s, |_| true);
        // 2 hours asleep, 10% gone: 5%/h.
        s.now = 2 * HOUR;
        s.pct = Some(70);
        let a = w.tick(&s, |_| true);
        assert_eq!(
            a,
            vec![Alert::SleepDrain {
                lost: 10,
                minutes: 120.
            }]
        );
        // 8 hours, 6% gone: under 2%/h is normal.
        s.now = 10 * HOUR;
        s.pct = Some(64);
        assert!(w.tick(&s, |_| true).is_empty());
        // Hot on waking counts only if still hot on the next tick.
        s.now = 12 * HOUR;
        s.temp = Some(70);
        assert!(w.tick(&s, |_| true).is_empty());
        s.now += 30_000;
        assert_eq!(
            w.tick(&s, |_| true),
            vec![Alert::SleepHeat {
                temp: 70,
                minutes: 120.
            }]
        );
        // Held while a game is fullscreen, shown after.
        let mut w = Watch::new(0);
        let mut s = sense(0);
        s.ac = false;
        s.pct = Some(80);
        w.tick(&s, |_| true);
        s.now = 2 * HOUR;
        s.pct = Some(60);
        s.fullscreen = true;
        assert!(w.tick(&s, |_| true).is_empty());
        s.fullscreen = false;
        s.now += 30_000;
        assert_eq!(w.tick(&s, |_| true).len(), 1);
    }

    #[test]
    fn break_disk_and_restart_timing() {
        let mut w = Watch::new(0);
        let mut got = Vec::new();
        let mut s = sense(0);
        s.disk_free = Some(5 << 30);
        s.uptime_ms = 5 * DAY;
        for i in 1..=300 {
            s.now = i * 30_000;
            got.extend(w.tick(&s, |_| true));
        }
        // 150 minutes: one break at 2 h (snoozed 30 min, so a second at 2 h 30), disk once, restart once.
        let breaks = got
            .iter()
            .filter(|a| matches!(a, Alert::Break { .. }))
            .count();
        assert_eq!(breaks, 2);
        assert_eq!(
            got.iter().filter(|a| matches!(a, Alert::Disk(_))).count(),
            1
        );
        assert_eq!(
            got.iter()
                .filter(|a| matches!(a, Alert::Restart { days: 5 }))
                .count(),
            1
        );
        // A 5 minute pause resets the break clock.
        let mut w = Watch::new(0);
        let mut s = sense(0);
        s.idle_s = 400;
        s.now = 3 * HOUR;
        assert!(w.tick(&s, |_| true).is_empty());
        s.idle_s = 0;
        s.now += 30_000;
        assert!(w.tick(&s, |_| true).is_empty());
        // Switched off: nothing.
        let mut w = Watch::new(0);
        let mut s = sense(0);
        s.disk_free = Some(1 << 30);
        s.uptime_ms = 9 * DAY;
        for i in 1..=300 {
            s.now = i * 30_000;
            assert!(w.tick(&s, |_| false).is_empty());
        }
    }

    #[test]
    fn gpu_watch_two_checks_skips_games_and_ignored() {
        let app = |name: &str, path: &str, preference: bool| RtxApp {
            name: name.into(),
            label: name.into(),
            path: Some(path.into()),
            preference,
        };
        let apps = vec![
            app(
                "Discord",
                r"C:\Users\x\AppData\Local\Discord\Discord.exe",
                false,
            ),
            app("Fortnite", r"D:\Epic Games\Fortnite\f.exe", false),
            app("obs64", r"C:\obs\obs64.exe", true),
            app("dwm", r"C:\Windows\dwm.exe", false),
        ];
        let mut w = GpuWatch::default();
        assert_eq!(w.find(&apps, "", 0), None, "first sighting");
        assert_eq!(
            w.find(&apps, "", 60_000).map(|a| a.name),
            Some("Discord".into())
        );
        // Snoozed 3 h; games and apps with a GPU choice are ruled out.
        assert_eq!(w.find(&apps, "", 120_000), None);
        assert_eq!(
            w.find(&apps, "", 4 * HOUR).map(|a| a.name),
            Some("Discord".into())
        );
        let mut w = GpuWatch::default();
        w.find(&apps, "discord", 0);
        assert_eq!(w.find(&apps, "discord", 60_000), None, "ignored");
        assert_eq!(ignore_add("a;b", "B"), "a;b");
        assert_eq!(ignore_add("", "Discord"), "Discord");
    }

    #[test]
    fn awake_finishes_after_quiet_or_nothing() {
        let mut a = Awake::new(0, 0);
        // 5 MB/s for a while, then quiet for 5 minutes.
        let mut net = 0;
        let mut t = 0;
        for _ in 0..4 {
            t += 30_000;
            net += 150 << 20;
            assert!(!a.check(t, net, 0.));
        }
        assert!((a.mbps - 5.).abs() < 0.01);
        for i in 0..10 {
            t += 30_000;
            assert_eq!(a.check(t, net, 0.), i == 9);
        }
        // Disk writes count as busy (installs unpack after downloading).
        let mut a = Awake::new(0, 0);
        assert!(!a.check(30_000, 0, 50.));
        // Nothing at all for 30 minutes: done.
        let mut a = Awake::new(0, 0);
        assert!(!a.check(30 * MIN, 0, 0.));
        assert!(a.check(30 * MIN + 30_000, 0, 0.));
    }

    #[test]
    fn cleanup_targets_are_v1s() {
        let local = Path::new(r"C:\Users\u\AppData\Local");
        let d = shader_dirs(local);
        assert_eq!(d.len(), 8);
        assert!(d.contains(&PathBuf::from(
            r"C:\Users\u\AppData\LocalLow\NVIDIA\PerDriverVersion\DXCache"
        )));
        assert!(d.iter().all(|p| p.starts_with(r"C:\Users\u\AppData")));
        assert_eq!(
            clips_dir(Path::new(r"C:\T")),
            PathBuf::from(r"C:\T\Highlights")
        );
        let day = std::time::Duration::from_secs(86_400);
        let now = SystemTime::now();
        let cut = Some(now - 3 * day);
        assert!(is_old(now - 4 * day, now - 5 * day, cut));
        assert!(!is_old(now - day, now - 5 * day, cut), "unpacked recently");
        assert!(!is_old(now - 5 * day, now - day, cut));
        assert!(is_old(now, now, None), "shader caches: everything");
    }

    #[test]
    fn temp_targets_keep_clips_and_claude_and_sizes_count() -> std::io::Result<()> {
        let root = std::env::temp_dir().join(format!("mp-targets-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        for d in ["a/b", "Highlights", "CLAUDE"] {
            std::fs::create_dir_all(root.join(d))?;
        }
        for f in ["x.tmp", "a/y.tmp", "a/b/z.tmp", "Highlights/clip.mp4"] {
            std::fs::write(root.join(f), b"12345")?;
        }
        assert_eq!(
            temp_targets(&root),
            vec![root.join("a"), root.join("x.tmp")]
        );
        // Just made: nothing is 3 days old yet; top-level files count once they are.
        let now = std::time::SystemTime::now();
        let minute = std::time::Duration::from_secs(60);
        let past = now - minute * 60;
        assert_eq!(temp_size(&root, past, past), 0);
        assert_eq!(temp_size(&root, now + minute, past), 15);
        assert_eq!(temp_size(&root, past, now + minute), 5, "old clips count");
        assert_eq!(folder_size(&[root.join("a")]), 10);
        assert_eq!(folder_size(&[root.clone(), root.join("nope")]), 20);
        assert!(temp_targets(&root.join("nope")).is_empty());
        std::fs::remove_dir_all(&root)
    }
    #[test]
    fn notes_round_trip() {
        // What Spotlight adds, the Notes page reads.
        let file = std::env::temp_dir().join(format!("mp-notes-{}.txt", std::process::id()));
        std::fs::write(&file, "2026-01-01 10:00  old").expect("write");
        glass_core::notes::save(&file, "from Spotlight").expect("save");
        let text = std::fs::read_to_string(&file).expect("read");
        let _ = std::fs::remove_file(&file);
        let texts: Vec<_> = v2::parse_notes(&text).into_iter().map(|n| n.text).collect();
        assert_eq!(texts, ["old", "from Spotlight"]);
        assert_eq!(note_entry("2026-12-19 14:05", "  "), None);
        assert_eq!(
            note_entry("2026-12-19 14:05", " buy milk\nand eggs "),
            Some(format!(
                "2026-12-19 14:05  buy milk\r\n{}and eggs\r\n",
                " ".repeat(18)
            ))
        );
    }

    #[test]
    fn hotkeys_parse_and_ids() {
        assert_eq!(parse_hotkey("Ctrl+Alt+N"), Some((3, 0x4E)));
        assert_eq!(parse_hotkey("Ctrl+Alt+F4"), Some((3, 0x73)));
        assert_eq!(parse_hotkey("ctrl + shift + 5"), Some((6, 0x35)));
        assert_eq!(parse_hotkey("Ctrl+Alt"), None);
        assert_eq!(parse_hotkey("Ctrl+Alt+F25"), None);
        assert_eq!(parse_hotkey("Ctrl+Alt+NN"), None);
        for (h, _, _, s) in HOTKEYS {
            assert!(parse_hotkey(s).is_some());
            assert_eq!(Hotkey::from_id(h.id()), Some(h));
        }
        assert_eq!(Hotkey::Note.id(), 0x4003);
        assert_eq!(Hotkey::from_id(1), None);
    }

    #[test]
    fn sixty_hz_step() {
        let p = |hz, rates: &[i32]| Panel {
            device: r"\\.\DISPLAY1".into(),
            hz,
            rates: rates.to_vec(),
        };
        assert_eq!(sixty(Some(&p(240, &[60, 240]))), Some(60));
        assert_eq!(sixty(Some(&p(60, &[60, 240]))), None, "already there");
        assert_eq!(sixty(Some(&p(165, &[165]))), None, "not offered");
        assert_eq!(
            sixty(None),
            None,
            "no internal screen, or G-Helper manages it"
        );
    }

    #[test]
    fn settings_defaults_and_toggles() {
        let mut s = Settings::default();
        assert!(s.feature("heat"));
        assert!(!s.feature("cleanup"), "weekly cleanup is off by default");
        let anim = &ANIMATIONS[0];
        assert_eq!(s.on(anim), Some(true));
        assert_eq!(s.on(&SYSTEM[0]), None, "tweaks unread");
        assert_eq!(
            s.toggled(&ALERTS[2], 0),
            Some(("feature_heat".into(), "0".into()))
        );
        assert_eq!(
            s.toggled(&SYSTEM[5], 0),
            Some(("feature_cleanup".into(), "1".into()))
        );
        assert_eq!(
            s.toggled(&ANIMATIONS[5], 2),
            Some(("anim_popups_speed".into(), "1.35".into()))
        );
        assert_eq!(
            s.toggled(&SYSTEM[0], 0),
            None,
            "tweaks are written to Windows"
        );
        s.values.insert("anim_popups_speed".into(), "0.75".into());
        assert_eq!(s.speed("anim_popups"), 0);
        assert_eq!(s.speed("anim_numbers"), 1);
        s.tweaks = Some([("gamebar", false), ("dark", true)].into_iter().collect());
        assert_eq!(s.tweaks_off(), 1);
        for tab in [Tab::Alerts, Tab::System, Tab::Animations, Tab::Hardware] {
            // A group's rows stay together (Settings draws one header per run).
            let l = switches(tab);
            let mut seen: Vec<&str> = Vec::new();
            for w in l {
                if seen.last() != Some(&w.group) {
                    assert!(!seen.contains(&w.group), "{} split", w.group);
                    seen.push(w.group);
                }
            }
        }
    }

    #[test]
    fn picks_lights_and_look() -> Result<(), &'static str> {
        let mut s = Settings::default();
        let kb = HARDWARE.iter().find(|w| w.key == "kb_1").ok_or("kb_1")?;
        assert_eq!(s.picked(kb), 0, "Keep by default");
        assert_eq!(s.toggled(kb, 4), Some(("kb_1".into(), "3".into())));
        s.values.insert("kb_1".into(), "2".into());
        assert_eq!(s.picked(kb), 3);
        assert!(!s.feature("winaccent") && s.feature("glass") && s.feature("slash"));
        assert!(
            is_headphones("Headphones (WH-1000XM5)")
                && !is_headphones("Speakers (Realtek(R) Audio)")
        );
        assert_eq!(home_add("", "Home"), "Home");
        assert_eq!(home_add("Home", "Flat 2"), "Home;Flat 2");
        assert!(is_home("Home;Flat 2", "Flat 2") && !is_home("Home;Flat 2", "Flat"));
        // three silent looks, then dim; any input or sound starts over
        assert_eq!(dim_check(0, 700, 700, true, false), (1, false));
        assert_eq!(dim_check(2, 700, 700, true, false), (0, true));
        assert_eq!(
            dim_check(2, 700, 30, true, false),
            (0, false),
            "controller in use"
        );
        assert_eq!(dim_check(2, 700, 700, true, true), (0, false));
        let p = accent_palette(0xffff6a1a);
        assert_eq!(&p[12..15], &[0xff, 0x6a, 0x1a]);
        assert!(p[0] > p[12 + 1] && p[28] < 0x40);
        assert_eq!(abgr([0x11, 0x22, 0x33]), 0xff33_2211);
        let (new0, s0, r0) = morph(0.);
        let (new1, s1, r1) = morph(1.);
        assert!(!new0 && (s0 - 1.).abs() < 1e-3 && new1 && (s1 - 1.).abs() < 0.01);
        assert!(r0.abs() < 1e-3 && r1.abs() < 0.5 && morph(0.34).2 < -17. && morph(0.36).2 > 15.);
        assert!(morph(0.34).1 < 0.6 && morph(0.36).0);
        assert!(
            (0..=20).any(|i| morph(0.35 + i as f32 * 0.03).1 > 1.),
            "springs past full size"
        );
        let g = parse_curve("1E-32-3C-41-46-4B-50-55-00-00-0C-12-19-23-32-4B").ok_or("curve")?;
        assert_eq!((g[0], g[15]), (30, 75));
        assert_eq!(parse_curve("1E-32-3C"), None);
        assert_eq!(
            parse_curve("1E-32-3C-41-46-4B-50-55-00-00-00-00-00-00-00-00"),
            None
        );
        let m = max_curve();
        assert!(crate::helper::curve_ok(&m) && m[8..].iter().all(|s| *s == 100) && m[0] == 30);
        Ok(())
    }

    #[test]
    fn words() {
        assert_eq!(
            bt_short("WH-1000XM5 Hands-Free AG").as_deref(),
            Some("WH-1000XM5")
        );
        assert_eq!(
            bt_short("Xbox Wireless Controller").as_deref(),
            Some("Controller")
        );
        assert_eq!(
            bt_short("A very long headset name here").as_deref(),
            Some("A very long head")
        );
        assert_eq!(bt_short("  "), None);
        assert_eq!(
            bt_short("A\u{2019}s AirPods").as_deref(),
            Some("A\u{2019}s AirPods")
        );
        assert_eq!(gb(1_610_612_736), "1.5 GB");
        assert_eq!(count_text("0°C", "54°C", 1.), "54°C");
        assert_eq!(count_text("0%", "80%", 0.5), "70%");
        assert_eq!(count_text("0°C", "Eco", 0.5), "Eco");
        assert_eq!(count_text("—", "54°C", 0.5), "54°C");
        assert_eq!(count_text("10 MB", "20 MB", 0.), "10 MB");
    }
}
