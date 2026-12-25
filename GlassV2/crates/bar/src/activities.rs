//! Event-driven island state. Times are monotonic milliseconds from preview start.
use crate::Data;
use glass_sys::{
    file_tools::View,
    ports::{Plug, Plugs, Ports},
    system_toasts::Toast as Change,
};
pub(crate) const TOAST_KEYS: &[&str] = &[
    "toast_mic",
    "toast_charger",
    "toast_mode",
    "toast_keyboard",
    "toast_touchpad",
    "toast_camera",
    "toast_fn",
    "toast_gpu",
    "toast_limit",
];
fn toast_index(change: Change) -> usize {
    use Change::*;
    match change {
        MicMuted(_) => 0,
        Plugged(..) => 1,
        Mode(_) => 2,
        Keyboard(_) => 3,
        Touchpad(_) => 4,
        Camera(_) => 5,
        FnLock(_) => 6,
        Gpu(_) => 7,
        ChargeLimit(_) => 8,
    }
}
fn toast_item(change: Change) -> Item {
    use Change::*;
    let state = |yes| if yes { "on" } else { "off" };
    let (label, glyph, color) = match change {
        MicMuted(true) => ("Mic muted".into(), '\u{e74f}', 0xff9f0a),
        MicMuted(false) => ("Mic unmuted".into(), '\u{e720}', 0x30d158),
        Plugged(ac, pct) => {
            let status = if ac { "Plugged in" } else { "Unplugged" };
            let text = pct.map_or_else(|| status.to_owned(), |p| format!("{status} · {p}%"));
            (text, '\u{e945}', if ac { 0x30d158 } else { 0xff9f0a })
        }
        Mode(n) => (
            match n {
                0 => "Gaming".into(),
                1 => "Turbo".into(),
                2 => "Silent".into(),
                _ => format!("Custom mode · {n}"),
            },
            '\u{e7e8}',
            0x64d2ff,
        ),
        Keyboard(n) => (format!("Keyboard · {n}"), '\u{e765}', 0x64d2ff),
        Touchpad(on) => (format!("Touchpad {}", state(on)), '\u{efa5}', 0x64d2ff),
        Camera(on) => (format!("Camera {}", state(on)), '\u{e722}', 0x30d158),
        FnLock(on) => (format!("Fn lock {}", state(on)), '\u{e72e}', 0x64d2ff),
        Gpu(n) => (
            format!(
                "GPU · {}",
                match n {
                    0 => "Eco",
                    1 => "Standard",
                    _ => "Ultimate",
                }
            ),
            '\u{e7f4}',
            0x5e5ce6,
        ),
        ChargeLimit(n) => (format!("Charge limit reached · {n}%"), '\u{e83f}', 0x30d158),
    };
    Item::new(Toast, label, glyph, color, None)
}
use std::collections::BTreeMap;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Music,
    Timer,
    Stopwatch,
    Charging,
    Battery,
    Focus,
    Calendar,
    Call,
    Download,
    Copy,
    Earbuds,
    Bluetooth,
    Vpn,
    Hotspot,
    Copied,
    Shelf,
    Friday,
    /// A ShareX screen recording, then "Saved" (V1 NowBar "recording").
    Recording,
    /// A game just closed: how long it was played (V1 GameSession "Played …").
    Game,
    /// V1 Confirmations: what just happened, with Undo when it can be undone.
    Undo,
    /// Rain coming within the hour (V1 WeatherWidget -> NowBar "rain"), told once a spell.
    Rain,
    /// A line said once: the internet went or came back, or the day's first unlock.
    Notice,
    /// What was just plugged into the laptop, drawn on its side view.
    Port,
    /// A file tool that works or just ended (glass_sys::file_tools).
    Job,
    Toast,
    /// Settings > Island "Middle island when idle": the date or the weather on an empty island.
    /// Never ranked or timed: added after ordering, only when nothing else shows.
    Idle,
}
use Kind::*;
const ALL: &[Kind] = &[
    Music, Timer, Stopwatch, Charging, Battery, Focus, Calendar, Call, Download, Copy, Earbuds,
    Bluetooth, Shelf, Copied, Vpn, Hotspot, Friday, Recording, Game, Undo, Rain, Notice, Port, Job,
];
pub const DEFAULT_ORDER: &[&str] = &[
    "call",
    "timer_done",
    "recording",
    "friday",
    "meeting",
    "battery",
    "timer",
    "music",
    "download",
    "lap",
    "charging",
    "bluetooth",
    "rain",
    "focus",
    "game",
    "copied",
];
impl Kind {
    fn priority(self) -> &'static str {
        match self {
            Stopwatch => "lap",
            Calendar => "meeting",
            Earbuds => "bluetooth",
            Copy => "download",
            Port => "charging",
            Job => "music",
            _ => self.name(),
        }
    }
    fn name(self) -> &'static str {
        match self {
            Music => "music",
            Timer => "timer",
            Stopwatch => "stopwatch",
            Charging => "charging",
            Battery => "battery",
            Focus => "focus",
            Calendar => "calendar",
            Call => "call",
            Download => "download",
            Copy => "copy",
            Earbuds => "earbuds",
            Bluetooth => "bluetooth",
            Vpn => "vpn",
            Hotspot => "hotspot",
            Copied => "copied",
            Shelf => "shelf",
            Friday => "friday",
            Recording => "recording",
            Game => "game",
            Undo => "undo",
            Rain => "rain",
            Notice => "notice",
            Port => "port",
            Job => "job",
            Toast => "toast",
            Idle => "idle",
        }
    }
    fn group(self) -> Kind {
        match self {
            Stopwatch => Timer,
            Battery => Charging,
            Copy => Download,
            Bluetooth => Earbuds,
            Hotspot => Vpn,
            _ => self,
        }
    }
}
/// The owner's FRIDAY picks: defaults are the 1st choices, the 2nd ones are options.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FridayLook {
    /// Beside music as its own bubble instead of in front of it.
    pub split: bool,
    pub large: bool,
    pub captions: bool,
    pub listen_bars: bool,
    pub listen_words: bool,
    pub think_orbit: bool,
    pub think_shimmer: bool,
    pub think_sweep: bool,
    /// Moving wave while speaking, or the music bars.
    pub speak_wave: bool,
    /// An amber dot only, or a grey ring with the reason.
    pub down_dot: bool,
    /// The answer card drops below the island instead of growing from it.
    pub answer_below: bool,
    /// Ask in a card with a preview instead of chips in the island.
    pub ask_card: bool,
    /// Three thin rings turn round her dot while she listens, thinks or speaks, or one still ring.
    pub rings: bool,
}
impl FridayLook {
    fn from_values(v: &BTreeMap<String, String>) -> Self {
        let is = |key: &str, value: &str| v.get(key).is_some_and(|x| x == value);
        let has = |key: &str, part: &str, default: bool| {
            v.get(key)
                .map_or(default, |x| x.split(',').any(|p| p.trim() == part))
        };
        Self {
            split: is("friday_look", "split"),
            large: matches!(
                v.get("friday_large_island").map(String::as_str),
                Some("1" | "true" | "on")
            ),
            captions: matches!(
                v.get("friday_captions").map(String::as_str),
                Some("1" | "true" | "on")
            ),
            listen_bars: has("friday_listen", "bars", true),
            listen_words: has("friday_listen", "words", true),
            think_orbit: has("friday_think", "orbit", true),
            think_shimmer: has("friday_think", "shimmer", true),
            think_sweep: has("friday_think", "sweep", true),
            speak_wave: !is("friday_speak_look", "bars"),
            down_dot: is("friday_down", "dot"),
            answer_below: is("friday_answer", "below"),
            ask_card: is("friday_ask", "card"),
            rings: !matches!(
                v.get("anim_friday_rings").map(String::as_str),
                Some("0" | "false" | "off")
            ),
        }
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum IdleLook {
    Hide,
    Date,
    Weather,
}
#[derive(Clone)]
pub struct Options {
    pub friday: FridayLook,
    pub glow: u32,
    pub tint: u32,
    pub light: bool,
    /// The bar under the island is solid black (OLED protection).
    pub black: bool,
    /// What an empty island shows: nothing (hide), the date or the weather (`bar_idle`).
    pub idle: IdleLook,
    /// The mic / camera dots at the island's edge (`live_privacy`, V1 NowBar.ShowPrivacy).
    pub privacy: bool,
    disabled: u32,
    override_osd: bool,
    disabled_toasts: u16,
    ranks: [usize; ALL.len()],
    timer_done: usize,
}
impl Default for Options {
    fn default() -> Self {
        Self::from_values(&BTreeMap::new())
    }
}
impl Options {
    pub fn from_values(v: &BTreeMap<String, String>) -> Self {
        let style = v
            .get("live_style")
            .map(String::as_str)
            .unwrap_or("glow_tint");
        let num = |key: &str, default: u32, limit: u32| {
            v.get(key)
                .and_then(|x| x.parse::<i32>().ok())
                .map_or(default, |n| n.clamp(0, limit as i32) as u32)
        };
        let mut order = Vec::new();
        for key in v
            .get("live_order")
            .into_iter()
            .flat_map(|s| s.split(','))
            .map(str::trim)
            .chain(DEFAULT_ORDER.iter().copied())
        {
            if DEFAULT_ORDER.contains(&key) && !order.contains(&key) {
                order.push(key)
            }
        }
        // Two apart: a file job goes right before the music it covers.
        let rank = |key: &str| order.iter().position(|&k| k == key).map(|i| i * 2 + 1);
        let mut ranks = [0; ALL.len()];
        for (i, &k) in ALL.iter().enumerate() {
            ranks[k as usize] = rank(k.priority()).unwrap_or(order.len() * 2 + 1 + i);
        }
        ranks[Job as usize] -= 1;
        let friday = FridayLook::from_values(v);
        if friday.split {
            // Music keeps the island; FRIDAY becomes the first bubble beside it.
            let music = ranks[Music as usize];
            for r in ranks.iter_mut().filter(|r| **r > music) {
                *r += 1
            }
            ranks[Friday as usize] = music + 1;
        }
        let mut disabled = 0;
        for &k in ALL {
            let flag = |kind: Kind| v.get(&format!("live_{}", kind.name())).map(String::as_str);
            if matches!(
                flag(k).or_else(|| flag(k.group())),
                Some("0" | "off" | "false")
            ) || (k == Kind::Friday
                && matches!(
                    v.get("friday_on").map(String::as_str),
                    Some("0" | "off" | "false")
                ))
            {
                disabled |= 1 << k as u32
            }
        }
        Self {
            friday,
            glow: if matches!(style, "tint" | "tinted" | "plain") {
                0
            } else {
                num("live_glow", 14, 28)
            },
            tint: if matches!(style, "glow" | "plain") {
                0
            } else {
                num("live_tint", 20, 45)
            },
            light: crate::config::island_look(&|k| v.get(k).map_or("", String::as_str)) == "light",
            black: crate::config::black(v),
            idle: match v.get("bar_idle").map(String::as_str) {
                Some("date") => IdleLook::Date,
                Some("weather") => IdleLook::Weather,
                _ => IdleLook::Hide,
            },
            privacy: !matches!(
                v.get("live_privacy").map(String::as_str),
                Some("0" | "off" | "false")
            ),
            disabled,
            override_osd: v.get("toast_owner").is_some_and(|v| v == "glass"),
            disabled_toasts: TOAST_KEYS.iter().enumerate().fold(0, |bits, (i, &key)| {
                if matches!(v.get(key).map(String::as_str), Some("0" | "false" | "off")) {
                    bits | (1 << i)
                } else {
                    bits
                }
            }),
            ranks,
            timer_done: rank("timer_done").unwrap_or_default(),
        }
    }
    pub fn enabled(&self, k: Kind) -> bool {
        self.disabled & (1 << k as u32) == 0
    }
}
#[derive(Clone)]
pub struct Item {
    pub kind: Kind,
    pub label: String,
    pub color: u32,
    pub glyph: char,
    pub progress: Option<f32>,
    pub paused: bool,
    pub countdown: Option<u64>,
    pub friday: Option<crate::friday::Phase>,
    /// Privacy dots at the island's edge: 1 mic (orange), 2 camera (green). Front item only.
    pub dots: u8,
    /// `Kind::Port`: which socket is lit on the side view.
    pub socket: Option<usize>,
}
impl Item {
    pub(super) fn call_meter(&self) -> bool {
        self.kind == Kind::Call && self.glyph == '\u{e717}'
    }
    /// A file tool that cannot say how far it is.
    pub(super) fn working(&self) -> bool {
        self.kind == Kind::Job && self.progress.is_none() && self.glyph == WORKING
    }
    fn new(
        kind: Kind,
        label: impl Into<String>,
        glyph: char,
        rgb: u32,
        progress: Option<f32>,
    ) -> Self {
        // Warnings, recording, calls and an album's accent keep their colour with
        // "Colourful icons" off.
        let keep = matches!(kind, Kind::Recording | Kind::Call)
            || matches!(rgb, 0xff453a | 0xffd60a)
            || (kind == Kind::Toast && rgb == 0xff9f0a)
            || (kind == Kind::Music && rgb != 0x30d158);
        let color = 0xff000000 | rgb;
        Self {
            kind,
            label: label.into(),
            glyph,
            color: if keep {
                color
            } else {
                glass_sys::tint::hue(color, 0xff8e8e93)
            },
            progress,
            paused: false,
            countdown: None,
            friday: None,
            dots: 0,
            socket: None,
        }
    }
}
/// The idle island's weather glyph: sun when clear, else a cloud.
// shortcut: night is 19:00 to 06:00; use the forecast's sunrise and sunset once the island's
// weather carries them.
fn sky_glyph(code: i32, hour: u16) -> char {
    match code {
        ..=1 if !(6..19).contains(&hour) => '\u{e708}',
        ..=1 => '\u{e706}',
        _ => '\u{e753}',
    }
}
/// V1 NowBar idle: "Sun 20 Dec" (date) or "12°  Overcast" (weather; none until a report is in).
fn idle_item(
    idle: IdleLook,
    weather: Option<glass_sys::live::Weather>,
    date: [u16; 3],
    hour: u16,
) -> Option<Item> {
    const DAYS: [&str; 7] = ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"];
    const MONTHS: [&str; 12] = [
        "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
    ];
    let [weekday, day, month] = date;
    match idle {
        IdleLook::Hide => None,
        IdleLook::Date => Some(Item::new(
            Kind::Idle,
            format!(
                "{} {day} {}",
                DAYS[usize::from(weekday) % 7],
                MONTHS[usize::from(month.clamp(1, 12)) - 1]
            ),
            '\u{e787}',
            0x8e8e93,
            None,
        )),
        IdleLook::Weather => weather.map(|w| {
            Item::new(
                Kind::Idle,
                format!("{}°  {}", w.temp, glass_sys::live::describe(w.code)),
                sky_glyph(w.code, hour),
                // (calm like the date: idle is not an activity, so no coloured glow)
                0x8e8e93,
                None,
            )
        }),
    }
}
fn clock(seconds: u64) -> String {
    if seconds >= 3600 {
        format!(
            "{}:{:02}:{:02}",
            seconds / 3600,
            seconds / 60 % 60,
            seconds % 60
        )
    } else {
        format!("{}:{:02}", seconds / 60, seconds % 60)
    }
}
#[derive(Clone)]
struct Clock {
    since: u64,
    accumulated: u64,
    paused: bool,
}
impl Clock {
    fn new(now: u64) -> Self {
        Self {
            since: now,
            accumulated: 0,
            paused: false,
        }
    }
    fn elapsed(&self, now: u64) -> u64 {
        if self.paused {
            self.accumulated
        } else {
            self.accumulated
                .saturating_add(now.saturating_sub(self.since))
        }
    }
    fn toggle(&mut self, now: u64) {
        self.accumulated = self.elapsed(now);
        self.paused = !self.paused;
        self.since = now;
    }
    fn next(&self, now: u64) -> Option<u64> {
        (!self.paused).then(|| now.saturating_add(1000 - self.elapsed(now) % 1000))
    }
}
#[derive(Default, Clone)]
pub struct Deck {
    /// (line, glyph, colour, until).
    notice: Option<(String, char, u32, u64)>,
    /// The island's rim: (colour, until, which lighting).
    edge: Option<(u32, u64, u32)>,
    timer: Option<(Clock, u64)>,
    timer_path: Option<std::path::PathBuf>,
    /// The timer is a "focus 25" session.
    session: bool,
    /// The end (UTC .NET ticks) of the quiet that session turned on; 0: none of ours, it was
    /// quiet already.
    quiet_end: i64,
    /// The session changed: its quiet must follow. True: it just began.
    quiet_due: Option<bool>,
    // Never forward pause, +1 or chime to a Windows-owned countdown.
    mirrored_timer: Option<(Clock, u64)>,
    watch: Option<Clock>,
    /// The stopwatch's time at each Lap.
    laps: Vec<u64>,
    charging_until: u64,
    focus_until: u64,
    focus_label: &'static str,
    meeting_at: Option<u64>,
    fixtures: Vec<Kind>,
    started: u64,
    pinned: Option<Kind>,
    toast: Option<(Change, u64, bool)>,
    moment: Option<(Kind, u64)>,
    since: [u64; ALL.len()],
    friday: Option<crate::friday::Friday>,
    /// The door session he dismissed: its later lines stay away.
    hushed: u64,
    /// FRIDAY's hint text and when it leaves.
    hint: Option<(String, u64)>,
    /// Real sources (glass_sys::live): calls, copies, downloads, VPN, hotspot, earbuds.
    live: glass_sys::live::Snapshot,
    /// A Bluetooth audio device just connected: shown until then.
    connected_until: u64,
    /// Calendar meetings, soonest first.
    meetings: Vec<Meeting>,
    /// The timer ran out and its alert went (until the next start).
    rang: bool,
    /// "Copied · …" until then.
    copied_until: u64,
    /// The recording just ended: "Saved" until then.
    saved_until: u64,
    /// The game that just closed, minutes played, and until when it shows.
    played: Option<(String, u64, u64)>,
    /// The shown confirmation and when it leaves.
    confirm: Option<(glass_sys::live::Confirm, u64)>,
    /// V1's shelf: files dropped on the bar (paths only, nothing moved) and when (deck ms).
    /// Then: a folder, and its row's number, which stays with it while others come and go.
    shelf: Vec<(std::path::PathBuf, u64, bool, usize)>,
    shelf_rows_made: usize,
    /// Files are held over the bar: the island says it takes them.
    holding: bool,
    /// "Rain starting in ~25 min" and until when it shows (V1: 8 s).
    rain: Option<(String, u64)>,
    plugs: Plugs,
    /// What was plugged in, until when.
    port: Option<(Plug, u64)>,
    /// The file job on the island, and when its result leaves (0 while it runs).
    job: Option<(View, u64)>,
}
/// Start on the deck's clock, title, and the call link if it has one.
pub type Meeting = (u64, String, Option<String>);
/// What a focus session wants of the notifications' quiet. `was`: the end it gave that quiet
/// before (0: none of its own).
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Quiet {
    Begin { left_ms: u64, was: i64 },
    Move { left_ms: u64, was: i64 },
    End { was: i64 },
}
/// V1 NowBar.Rain: the alert shows 8 s.
const RAIN_MS: u64 = 8000;
const RIM_MS: u64 = 1000;
const NET_MS: u64 = 4000;
const GREET_MS: u64 = 8000;
/// V1: files leave the shelf after a day.
const SHELF_MS: u64 = 86_400_000;
/// V1: "Copied" 1.5 s, "Saved" 3 s, "Played" 15 s, a confirmation 3 s.
const COPIED_MS: u64 = 1500;
const SAVED_MS: u64 = 3000;
const PLAYED_MS: u64 = 15000;
const CONFIRM_MS: u64 = 3000;
/// An eye break: 20 s looking at something far away.
const EYES_MS: u64 = 20_000;
/// V1 `Charge.Short`: "2 h 10 m", "45 m".
fn played_text(minutes: u64) -> String {
    match (minutes / 60, minutes % 60) {
        (0, m) => format!("{m} m"),
        (h, 0) => format!("{h} h"),
        (h, m) => format!("{h} h {m} m"),
    }
}
/// V1 `Confirmations` texts; the same kind again while one shows adds to its count.
fn confirm_text(c: &glass_sys::live::Confirm) -> String {
    let items = if c.count == 1 {
        "1 item".to_string()
    } else {
        format!("{} items", c.count)
    };
    match c.what.as_str() {
        "shot" if c.count == 1 => "Screenshot moved to the Trash".into(),
        "trash" | "shot" => format!("Moved {items} to the Trash"),
        "moved" => format!("Moved {items} to the desktop"),
        _ => format!("Copied {items} to the desktop"),
    }
}
/// The side view, as long as the scope says; a file job's result.
const PORT_MS: u64 = 2000;
const JOB_MS: u64 = 8000;
/// The glyph of a file tool at work.
const WORKING: char = '\u{e8b9}';
/// How long a hint stays on her island, as in V1.
const HINT_MS: u64 = 8000;
impl Deck {
    /// Dot-separated fixture kinds. A timer may include seconds, e.g. timer9.focus.
    pub fn preview(value: &str, now: u64) -> Self {
        let mut kinds = Vec::new();
        let mut seconds = None;
        let mut friday = None;
        let mut hint = false;
        for name in value.split('.') {
            let kind = if let Some(f) = crate::friday::fixture(name) {
                friday = Some(f);
                Friday
            } else if name == "friday_hint" {
                hint = true;
                Friday
            } else if let Some(sec) = name
                .strip_prefix("timer")
                .and_then(|s| s.parse::<u32>().ok())
            {
                seconds = Some(sec);
                Timer
            } else if name == "toast" {
                Toast
            } else if let Some(&k) = ALL.iter().find(|k| k.name() == name) {
                k
            } else {
                continue;
            };
            if !kinds.contains(&kind) {
                kinds.push(kind)
            }
        }
        let mut deck = Self::fixture(&kinds, now);
        if let Some(n) = seconds {
            deck.start_timer(n, now)
        }
        deck.friday = friday;
        if hint {
            let text = "Meeting ended. Saved to Documents\\FRIDAY meetings";
            deck.friday(crate::friday::Event::Hint(text.into()), now);
        }
        deck
    }
    pub fn fixture(kinds: &[Kind], now: u64) -> Self {
        let mut deck = Self {
            fixtures: kinds.to_vec(),
            started: now,
            ..Default::default()
        };
        for &kind in kinds {
            match kind {
                Toast => {
                    deck.toast = Some((Change::MicMuted(true), now.saturating_add(1500), false))
                }
                Timer => deck.start_timer(74, now),
                Stopwatch => deck.start_stopwatch(now),
                Focus => deck.focus_until = now.saturating_add(2000),
                Charging => deck.charging_until = now.saturating_add(4000),
                Port => deck.port = Some((Plug::Barrel, now.saturating_add(PORT_MS))),
                Calendar => deck.meeting_at = Some(now.saturating_add(240000)),
                _ => {}
            }
        }
        deck
    }
    pub fn upcoming(minutes: u64, reminder: bool) -> Item {
        let mut deck = Self {
            meeting_at: Some(minutes * 60000),
            ..Default::default()
        };
        deck.news(Calendar, 0);
        let mut item = deck
            .item(Calendar, &Data::default(), 0)
            .expect("scheduled event");
        if !reminder && minutes > 1 {
            item.color = glass_sys::tint::hue(0xff68c8ff, 0xff8e8e93);
        }
        if reminder {
            item.label = "Reminder · Now".into();
            item.glyph = '\u{ea8f}';
        }
        item
    }
    /// One FRIDAY event; returns whether the island must redraw.
    pub fn friday(&mut self, event: crate::friday::Event, now: u64) -> bool {
        if let crate::friday::Event::Hint(text) = event {
            // A hint never ends or covers a session: it shows only on an empty island.
            if self.friday.is_some() {
                return false;
            }
            self.since[Friday as usize] = now;
            self.hint = Some((text, now.saturating_add(HINT_MS)));
            return true;
        }
        let fresh = self.friday.is_none();
        let changed = crate::friday::Friday::apply(&mut self.friday, event);
        if changed && fresh {
            self.since[Friday as usize] = now
        }
        if self.friday.is_some() {
            self.hint = None
        }
        changed
    }
    /// What the assistant at the public door shows now; returns whether the island must redraw.
    pub fn assistant(&mut self, said: glass_sys::rings_door::Said, now: u64) -> bool {
        let fresh = self.friday.is_none();
        let said = said.filter(|s| s.0 != self.hushed);
        let changed = crate::friday::Friday::said(&mut self.friday, said);
        if self.friday.is_some() {
            if fresh {
                self.since[Friday as usize] = now
            }
            self.hint = None
        }
        changed
    }
    pub fn collapse_answer(&mut self) {
        if let Some(f) = self
            .friday
            .as_mut()
            .filter(|f| f.phase == crate::friday::Phase::Answer)
        {
            f.open = false;
        }
    }
    pub fn friday_now(&self) -> Option<&crate::friday::Friday> {
        self.friday.as_ref()
    }
    /// A click on FRIDAY's island dismisses it and tells her to stop. In
    /// Answer the first click opens her card; the next one (or a click
    /// outside the card) closes it the same way.
    pub fn friday_tap(&mut self) -> Option<crate::friday::Command> {
        let Some(f) = self.friday.as_mut() else {
            // A hint just goes.
            self.hint = None;
            return None;
        };
        if f.phase == crate::friday::Phase::Answer && !f.open {
            f.open = true;
            return None;
        }
        let id = f.session;
        self.friday = None;
        self.hushed = crate::friday::door_session(id).unwrap_or(self.hushed);
        Some(crate::friday::Command::Cancel(id))
    }
    /// F13, as in V1: pressed again while she is on the island it stops her and clears the
    /// island; otherwise (nothing showing, or Down) it wakes her.
    pub fn friday_key(&mut self) -> crate::friday::Command {
        match self.friday.take() {
            Some(f) if f.phase != crate::friday::Phase::Down => {
                self.hushed = crate::friday::door_session(f.session).unwrap_or(self.hushed);
                crate::friday::Command::Cancel(f.session)
            }
            f => {
                self.friday = f;
                crate::friday::Command::Press
            }
        }
    }
    /// A command FRIDAY didn't hear: a session shows Offline; a press on an empty island
    /// shows a hint, so F13 never does nothing.
    pub fn friday_unheard(&mut self, c: crate::friday::Command, now: u64) -> bool {
        use crate::friday::{Command, Event, Reason};
        if self.friday.is_some() {
            self.friday(Event::Down(Reason::Offline), now)
        } else if matches!(c, Command::Press | Command::Lens | Command::Ask(_)) {
            self.friday(Event::Hint("FRIDAY is offline".into()), now)
        } else {
            false
        }
    }
    /// A result row in the open answer card: FRIDAY opens it, the card closes.
    pub fn friday_open(&mut self, index: u8) -> Option<crate::friday::Command> {
        let f = self.friday.as_ref().filter(|f| {
            f.phase == crate::friday::Phase::Answer
                && f.open
                && f.found.iter().any(|r| r.0 == index)
        })?;
        let id = f.session;
        self.friday = None;
        Some(crate::friday::Command::Open(id, index))
    }
    pub fn toggle_remember(&mut self) {
        if let Some(value) = self
            .friday
            .as_mut()
            .filter(|f| f.phase == crate::friday::Phase::Ask)
            .and_then(|f| f.remember.as_mut())
        {
            *value = !*value;
        }
    }
    /// Send, Keep local or Edit for an Ask. FRIDAY carries on thinking, or
    /// listens again to take the edit.
    pub fn friday_choice(
        &mut self,
        answer: fn(u64) -> crate::friday::Command,
    ) -> Option<crate::friday::Command> {
        let f = self
            .friday
            .as_mut()
            .filter(|f| f.phase == crate::friday::Phase::Ask)?;
        use crate::friday::Command;
        // One message binds permission to the exact choice even on rapid input.
        let c = match (answer(f.session), f.remember.take()) {
            (Command::Send(id), Some(true)) => Command::RememberSend(id),
            (Command::Local(id), Some(true)) => Command::RememberLocal(id),
            (choice, _) => choice,
        };
        f.phase = if matches!(c, crate::friday::Command::Edit(_)) {
            crate::friday::Phase::Listening
        } else {
            crate::friday::Phase::Thinking
        };
        f.line.clear();
        Some(c)
    }
    // Only the live shell owns this numeric sidecar. A positive value is the
    // UTC deadline in ms, a negative value the paused remainder. Never persist
    // a Windows Clock mirror: Clock owns its schedule, pause and alarm.
    pub fn resume_timer(&mut self, path: std::path::PathBuf, now: u64) {
        let mut buf = [0u8; 64];
        if let Ok(mut f) = std::fs::File::open(&path) {
            use std::io::Read;
            if let Ok(n) = f.read(&mut buf)
                && n < buf.len()
                && let Ok(text) = std::str::from_utf8(&buf[..n])
            {
                // A focus session's record goes on with " focus <end of its quiet>".
                let (text, end) = match text.split_once(" focus ") {
                    Some((timer, end)) => (timer, Some(end.parse::<i64>().unwrap_or(0).max(0))),
                    None => (text, None),
                };
                if let Some(timer) =
                    Self::decode_timer(text, now, glass_sys::live::filetime_now() / 10000)
                {
                    self.timer = Some(timer);
                    self.rang = false;
                    (self.session, self.quiet_end) = (end.is_some(), end.unwrap_or(0));
                }
            }
        }
        self.timer_path = Some(path);
    }
    fn decode_timer(text: &str, now: u64, utc: i64) -> Option<(Clock, u64)> {
        let (total, until) = text.split_once(' ')?;
        let total = total.parse::<u64>().ok()?;
        let until = until.parse::<i64>().ok()?;
        let paused = until < 0;
        let left = if paused {
            until.checked_neg()?
        } else {
            until.checked_sub(utc)?
        };
        let left = u64::try_from(left).ok()?;
        if total > 86_400_000 || left == 0 || left > total {
            return None;
        }
        Some((
            Clock {
                since: now,
                accumulated: total - left,
                paused,
            },
            total,
        ))
    }
    // Mutations only. The countdown and render paths never read or write disk.
    fn save_timer(&mut self, now: u64) {
        self.session &= self.timer.is_some();
        if self.quiet_end != 0 {
            self.quiet_due.get_or_insert(false);
        }
        self.write_timer(now);
    }
    /// What the session's quiet needs now. The caller writes it and answers with
    /// [`Self::quiet_is`].
    pub(crate) fn take_quiet(&mut self, now: u64) -> Option<Quiet> {
        let begin = self.quiet_due.take()?;
        let was = self.quiet_end;
        let timer = self.timer.as_ref().filter(|_| self.session);
        let left_ms = timer.map_or(0, |(c, total)| total.saturating_sub(c.elapsed(now)));
        match timer {
            _ if left_ms == 0 => (was != 0).then_some(Quiet::End { was }),
            _ if begin => Some(Quiet::Begin { left_ms, was }),
            // Paused: the quiet keeps its end; Resume moves it.
            Some((c, _)) if c.paused || was == 0 => None,
            _ => Some(Quiet::Move { left_ms, was }),
        }
    }
    pub(crate) fn quiet_is(&mut self, end: i64, now: u64) {
        self.quiet_end = end;
        self.write_timer(now);
    }
    pub(crate) fn in_session(&self) -> bool {
        self.session
    }
    /// A session that was running (`was`) is over and its quiet is still to be turned off.
    pub(crate) fn quiet_ended(&self, was: bool) -> bool {
        was && !self.session && self.quiet_end != 0
    }
    fn write_timer(&self, now: u64) {
        let Some(path) = &self.timer_path else { return };
        let record = self.timer.as_ref().and_then(|(clock, total)| {
            let left = total.saturating_sub(clock.elapsed(now));
            if left == 0 {
                return None;
            }
            let until = if clock.paused {
                -(left as i64)
            } else {
                glass_sys::live::filetime_now() / 10000 + left as i64
            };
            Some(if self.session {
                format!("{total} {until} focus {}", self.quiet_end)
            } else {
                format!("{total} {until}")
            })
        });
        let Some(record) = record else {
            let _ = std::fs::remove_file(path);
            return;
        };
        let temp = path.with_extension("tmp");
        if std::fs::write(&temp, record)
            .and_then(|_| std::fs::rename(&temp, path))
            .is_err()
        {
            // Never revive a superseded timer after a failed update.
            let _ = std::fs::remove_file(path);
            let _ = std::fs::remove_file(temp);
        }
    }
    // shortcut: one timer slot, so a focus session replaces a running timer and the other way
    // round; add a second slot if the owner wants both.
    pub fn start_timer(&mut self, seconds: u32, now: u64) {
        self.session = false;
        self.timer = Some((Clock::new(now), u64::from(seconds) * 1000));
        self.save_timer(now);
        self.rang = false;
    }
    /// A request from another process (glass_sys::live): Spotlight / FRIDAY timers and
    /// stopwatches (V1 Countdown.Start, LapWatch.Start), confirmations (V1 Confirmations.Show).
    pub fn request(&mut self, r: glass_sys::live::Request, now: u64) {
        use glass_sys::live::Request as R;
        match r {
            R::Timer(seconds) => {
                self.start_timer(seconds, now);
                self.news(Timer, now);
            }
            R::Stopwatch => {
                match &mut self.watch {
                    Some(c) if c.paused => c.toggle(now),
                    Some(_) => {}
                    None => self.start_stopwatch(now),
                }
                self.news(Stopwatch, now);
            }
            R::Focus(seconds) => {
                self.start_timer(seconds, now);
                (self.session, self.quiet_due) = (true, Some(true));
                self.write_timer(now);
                self.news(Timer, now);
            }
            R::EyeBreak => self.tell(
                "Look far away for 20 s".into(),
                '\u{e7b3}',
                0x64d2ff,
                EYES_MS,
                now,
            ),
            R::Confirm(mut c) => {
                if let Some((old, until)) = self.confirm.take()
                    && now < until
                    && old.what == c.what
                    && old.paste.is_none()
                    && c.paste.is_none()
                {
                    c.count = c.count.saturating_add(old.count);
                    // Undo then puts back both; a kind with no Undo merges into none.
                    let mut undo = old.undo;
                    undo.extend(c.undo);
                    c.undo = undo;
                    c.since = if old.since == 0 {
                        c.since
                    } else {
                        old.since.min(c.since)
                    };
                }
                self.confirm = Some((c, now.saturating_add(CONFIRM_MS)));
                self.news(Undo, now);
            }
        }
    }
    /// The timer just ran out: true once (the chime and the banner), until the next start.
    pub fn timer_rang(&mut self, now: u64) -> bool {
        let done = self
            .timer
            .as_ref()
            .is_some_and(|(c, total)| !c.paused && c.elapsed(now) >= *total);
        let ring = done && !self.rang;
        self.rang |= done;
        if ring {
            self.save_timer(now);
            if self.windows_timer(now) {
                self.timer = None;
            }
        }
        ring
    }
    /// When the running timer runs out (to wake for its alert while a game holds the screen).
    pub fn timer_end(&self, now: u64) -> Option<u64> {
        let (c, total) = self.timer.as_ref().filter(|(c, _)| !c.paused)?;
        (!self.rang).then(|| now.saturating_add(total.saturating_sub(c.elapsed(now))))
    }
    /// Right-click: a running timer gets a minute more (V1 "+1"); a paused timer or the
    /// stopwatch ends (V1's card "Stop" / "Reset").
    pub fn context(&mut self, kind: Kind, now: u64) {
        match kind {
            Timer if self.timer.as_ref().is_some_and(|(c, _)| !c.paused) => self.add_minute(now),
            Timer => {
                self.timer = None;
                self.save_timer(now);
            }
            Stopwatch => self.watch = None,
            _ => {}
        }
        if self.pinned == Some(kind) {
            self.pinned = None
        }
    }
    /// Files dropped on the bar (V1 NowBar.Drop): new ones go at the end; one already there
    /// starts its day again.
    pub fn shelve(&mut self, files: Vec<std::path::PathBuf>, now: u64) {
        self.shelf.retain(|f| now < f.1.saturating_add(SHELF_MS));
        for file in files.into_iter().filter(|f| f.is_absolute()).take(256) {
            // Asked once here: a sleeping network drive must not stall every redraw.
            // shortcut: a file deleted elsewhere is no longer greyed out; re-check off-thread
            // if that matters.
            let folder = file.is_dir();
            match self
                .shelf
                .iter_mut()
                .find(|f| f.0.as_os_str().eq_ignore_ascii_case(file.as_os_str()))
            {
                Some(f) => (f.1, f.2) = (now, folder),
                None => {
                    self.shelf.push((file, now, folder, self.shelf_rows_made));
                    self.shelf_rows_made += 1;
                }
            }
        }
        self.news(Shelf, now);
    }
    /// Files are held over the bar, or no longer. True when that changed.
    pub(crate) fn hold_files(&mut self, on: bool) -> bool {
        std::mem::replace(&mut self.holding, on) != on
    }
    /// The file tools have something new. Call it only while the island can be seen: a result
    /// then stays [`JOB_MS`] from its first look, and its files go on top of the shelf once.
    pub(crate) fn job(&mut self, view: Option<View>, options: &Options, now: u64) {
        let Some(view) = view else {
            self.job = None;
            return;
        };
        let known = self.job.as_ref().filter(|(old, _)| old.id == view.id);
        let ended = view.end.is_some();
        let until = known.map_or(0, |k| k.1);
        let first = ended && until == 0;
        if known.is_none() || first {
            self.news(Job, now);
        }
        if first && !view.made.is_empty() && options.enabled(Shelf) {
            let mine = std::mem::take(&mut self.shelf);
            self.shelve(view.made.clone(), now);
            let new = |f: &std::path::Path| self.shelf.iter().any(|s| s.0 == f);
            let rest: Vec<_> = mine.into_iter().filter(|f| !new(&f.0)).collect();
            self.shelf.extend(rest);
            self.news(Job, now);
        }
        let until = if first {
            now.saturating_add(JOB_MS)
        } else {
            until
        };
        self.job = Some((view, until));
    }
    /// The result has been seen long enough: true once, then the caller clears it.
    pub(crate) fn job_over(&mut self, now: u64) -> bool {
        self.job
            .take_if(|(_, until)| *until != 0 && now >= *until)
            .is_some()
    }
    pub(crate) fn job_now(&self) -> Option<&View> {
        self.job.as_ref().map(|j| &j.0)
    }
    /// A new reading of the laptop's sockets. `quiet`: after a game, a sleep or a dark screen it
    /// is only remembered, never shown.
    pub(crate) fn ports(&mut self, seen: Ports, quiet: bool, now: u64) {
        if quiet {
            self.plugs.rebase(seen);
        } else if let Some(plug) = self.plugs.update(now, seen) {
            self.port = Some((plug, now.saturating_add(PORT_MS)));
            self.news(Port, now);
            if self.charger_side(now) {
                // Said once: neither comes back when the side view goes.
                self.charging_until = 0;
                self.toast
                    .take_if(|(change, ..)| matches!(change, Change::Plugged(..)));
            }
        }
    }
    /// When the sockets must be read once more.
    pub(crate) fn ports_retry(&self) -> Option<u64> {
        self.plugs.retry_at()
    }
    /// The side view says it already: no "Charging" or "Plugged in" beside it.
    fn charger_shows(&self, options: &Options, now: u64) -> bool {
        options.enabled(Port) && self.charger_side(now)
    }
    fn charger_side(&self, now: u64) -> bool {
        self.port
            .is_some_and(|(plug, until)| now < until && matches!(plug, Plug::Barrel | Plug::UsbC))
    }
    /// The shelf now, oldest first.
    pub fn shelf(&self, now: u64) -> Vec<&std::path::Path> {
        self.shelf_rows(now).into_iter().map(|f| f.0).collect()
    }
    /// [`Self::shelf`] with "is a folder" and the row's number, for the card.
    pub(crate) fn shelf_rows(&self, now: u64) -> Vec<(&std::path::Path, bool, usize)> {
        self.shelf
            .iter()
            .filter(|f| now < f.1.saturating_add(SHELF_MS))
            .map(|f| (f.0.as_path(), f.2, f.3))
            .collect()
    }
    /// The row of [`Self::shelf`] a card id names; `part` is SHELF_ROW, SHELF_X or SHELF_MORE.
    pub(crate) fn shelf_index(&self, id: usize, part: usize, now: u64) -> Option<usize> {
        let at = id.checked_sub(part)?;
        let mut rows = self.shelf_rows(now).into_iter();
        rows.position(|r| r.2 * crate::draw::SHELF_STEP == at)
    }
    /// Take row `index` of [`Self::shelf`] off it (x, or dragged out somewhere); all with None.
    /// Returns whether the shelf still holds anything.
    pub fn unshelve(&mut self, index: Option<usize>, now: u64) -> bool {
        let gone = index.and_then(|i| self.shelf(now).get(i).map(|p| p.to_path_buf()));
        match gone {
            Some(p) => self.shelf.retain(|f| f.0 != p),
            None if index.is_none() => self.shelf.clear(),
            None => {}
        }
        !self.shelf(now).is_empty()
    }
    /// Files that no longer exist leave the shelf. True when one did.
    pub(crate) fn drop_missing(&mut self, gone: &[std::path::PathBuf]) -> bool {
        let n = self.shelf.len();
        self.shelf.retain(|f| !gone.contains(&f.0));
        n != self.shelf.len()
    }
    /// A click on the confirmation: what Undo puts back (and when that trash action began).
    pub(crate) fn expire_confirmation(&mut self, now: u64) -> bool {
        if self.confirm.as_ref().is_some_and(|(_, end)| now >= *end) {
            self.confirm = None;
            return true;
        }
        false
    }
    pub fn take_paste(&mut self, now: u64) -> Option<glass_sys::live::PasteUndo> {
        let (c, until) = self.confirm.as_ref()?;
        if c.paste.is_none() || now >= *until {
            return None;
        }
        self.confirm.take()?.0.paste
    }
    pub fn desktop_confirmation(&self) -> bool {
        self.confirm.as_ref().is_some_and(|(c, _)| {
            matches!(c.what.as_str(), "copied" | "moved") && c.undo.is_empty() && c.paste.is_none()
        })
    }
    pub fn undo(&mut self) -> Option<(Vec<std::path::PathBuf>, i64)> {
        let (c, _) = self.confirm.take()?;
        (!c.undo.is_empty()).then_some((c.undo, c.since))
    }
    /// A game closed after `played_ms` (V1: "Played …" after 2 minutes or more).
    pub fn game_ended(&mut self, name: String, played_ms: u64, now: u64) {
        if played_ms >= 120_000 {
            self.played = Some((name, played_ms / 60000, now.saturating_add(PLAYED_MS)));
            self.news(Game, now);
        }
    }
    pub(crate) fn focus_changed(&mut self, name: &'static str, now: u64) {
        self.focus_label = name;
        self.focus_until = now.saturating_add(2000);
        self.news(Focus, now);
    }
    /// Each finished lap's own length in ms, oldest first (V1 LapWatch.Laps).
    pub(crate) fn laps(&self) -> Vec<u64> {
        let mut last = 0;
        self.laps
            .iter()
            .map(|&at| at - std::mem::replace(&mut last, at))
            .collect()
    }
    pub fn start_stopwatch(&mut self, now: u64) {
        self.laps.clear();
        self.watch = Some(Clock::new(now))
    }
    pub fn add_minute(&mut self, now: u64) {
        self.add_minutes(1, now)
    }
    fn add_minutes(&mut self, minutes: u64, now: u64) {
        if let Some((clock, total)) = &mut self.timer {
            *total = (*total)
                .max(clock.elapsed(now))
                .saturating_div(1000)
                .saturating_add(60 * minutes)
                .saturating_mul(1000);
            self.rang = false;
            self.save_timer(now);
        }
    }
    /// A button of the timer or stopwatch card; false: the card closes.
    pub(crate) fn clock_press(&mut self, kind: Kind, button: usize, now: u64) -> bool {
        if kind == Stopwatch {
            match (button, &mut self.watch) {
                (0, Some(c)) => c.toggle(now),
                (1, Some(c)) => {
                    let at = c.elapsed(now);
                    self.laps.push(at);
                }
                (2, _) => {
                    self.watch = None;
                    self.laps.clear();
                    return false;
                }
                _ => {}
            }
            return self.watch.is_some();
        }
        match button {
            0 => {
                if let Some((clock, _)) = &mut self.timer {
                    clock.toggle(now);
                    self.save_timer(now);
                }
            }
            1 => self.add_minutes(1, now),
            2 => self.add_minutes(5, now),
            3 => {
                self.timer = None;
                self.save_timer(now);
                return false;
            }
            _ => {}
        }
        self.timer.is_some()
    }
    /// What the timer's or stopwatch's card shows: the time, whether it is paused, and the
    /// timer's share left. None: nothing of ours to control (gone, or Windows Clock's timer).
    pub(crate) fn clock_face(&self, kind: Kind, now: u64) -> Option<(String, bool, Option<f32>)> {
        match kind {
            Timer if !self.windows_timer(now) => {
                let (c, total) = self.timer.as_ref()?;
                let left = total.saturating_sub(c.elapsed(now));
                Some((
                    clock(left.div_ceil(1000)),
                    c.paused,
                    Some(left as f32 / (*total).max(1) as f32),
                ))
            }
            Recording => {
                let since = self.live.recording?;
                Some((clock(since.elapsed().as_secs()), false, None))
            }
            Stopwatch => {
                let c = self.watch.as_ref()?;
                Some((clock(c.elapsed(now) / 1000), c.paused, None))
            }
            _ => None,
        }
    }
    /// What a click on the download pill opens.
    pub(super) fn download_target(&self, shown: &str) -> Option<crate::Outside> {
        use crate::Outside;
        if let Some(path) = self.completed_download(shown) {
            return Some(Outside::Reveal(path.into()));
        }
        if self
            .live
            .downloads
            .first()
            .is_some_and(|d| d.key.starts_with("steam:"))
        {
            return Some(Outside::Steam);
        }
        if self
            .live
            .downloads
            .first()
            .is_some_and(|d| d.key.starts_with("epic:"))
        {
            return Some(Outside::Epic);
        }
        // A browser's running download is its part file; Steam's has no path to show.
        let mut files = self
            .live
            .downloads
            .iter()
            .filter(|d| !d.finished && std::path::Path::new(&d.key).is_absolute());
        let file = files.next()?;
        Some(match files.next() {
            None => Outside::Reveal(file.key.clone().into()),
            Some(_) => Outside::Downloads,
        })
    }
    pub fn news(&mut self, kind: Kind, now: u64) {
        if matches!(kind, Toast | Idle) {
            return;
        }
        self.since[kind as usize] = now;
        self.moment = Some((kind, now.saturating_add(4000)));
    }
    /// Take a new live snapshot; something new comes to the front as in V1 (a call, a copy,
    /// a new or finished download, low earbuds, a device that just connected).
    pub fn live(&mut self, s: glass_sys::live::Snapshot, now: u64) {
        let old = std::mem::replace(&mut self.live, s);
        let new = &self.live;
        let clock_changed = new.clock_due != old.clock_due;
        if clock_changed {
            self.mirrored_timer = new.clock_due.and_then(|end| {
                let ticks = end.saturating_sub(glass_sys::live::filetime_now());
                (ticks > 0).then(|| (Clock::new(now), (ticks as u64).div_ceil(10_000)))
            });
        }
        let key = |d: &glass_sys::live::Download| (d.key.clone(), d.finished);
        let low = |e: &Option<glass_sys::live::Earbuds>| {
            e.as_ref().and_then(|e| e.level).is_some_and(|l| l <= 20)
        };
        let call = new.call.is_some() && old.call.is_none();
        let copied = new.copied.as_ref().map(|c| c.0) != old.copied.as_ref().map(|c| c.0)
            && new.copied.is_some();
        if copied {
            self.copied_until = now.saturating_add(COPIED_MS)
        }
        let recording = new.recording.is_some() != old.recording.is_some();
        if recording && new.recording.is_none() {
            self.saved_until = now.saturating_add(SAVED_MS)
        }
        // A new rain spell (sky.rs numbers them): told once, as V1.
        let spell = |s: &glass_sys::live::Snapshot| s.weather.and_then(|w| w.rain);
        let rain = match (spell(new), spell(&old)) {
            (Some((n, minutes)), was) if was.is_none_or(|w| w.0 != n) => {
                self.rain = Some((
                    glass_sys::live::rain_line(minutes),
                    now.saturating_add(RAIN_MS),
                ));
                true
            }
            _ => false,
        };
        let news = [
            (Recording, recording),
            (Call, call),
            (
                Timer,
                clock_changed && self.mirrored_timer.is_some() && self.timer.is_none(),
            ),
            (Copy, new.copy.is_some() && old.copy.is_none()),
            (
                Download,
                new.downloads
                    .iter()
                    .any(|d| !old.downloads.iter().any(|o| key(o) == key(d))),
            ),
            (Earbuds, low(&new.earbuds) && !low(&old.earbuds)),
            (
                Bluetooth,
                new.connected != old.connected && new.earbuds.is_some(),
            ),
            (Copied, copied),
            (Rain, rain),
        ];
        let net = new.internet.filter(|&n| old.internet != Some(n));
        let joined = new.connected > old.connected;
        // (Listed most important first; the last news takes the front.)
        for (kind, yes) in news.into_iter().rev() {
            if yes {
                if kind == Bluetooth {
                    self.connected_until = now.saturating_add(5000)
                }
                self.news(kind, now)
            }
        }
        if let Some((_, online)) = net {
            let (line, glyph, rgb) = if online {
                ("Back online", '\u{e701}', 0x30d158)
            } else {
                ("No internet", '\u{eb5e}', 0xff9f0a)
            };
            self.tell(line.into(), glyph, rgb, NET_MS, now);
        }
        if joined {
            self.light(0xff0a84ff, now);
        }
    }
    /// What a shut down would cut off now, for the question before it ("2 downloads · call").
    /// Words and counts only; empty when nothing is known.
    // shortcut: browsers and Steam, Explorer's copies and ShareX only; add a source to
    // glass-sys `live` when the owner misses one.
    pub fn cut_off(&self) -> String {
        let s = &self.live;
        let many = |n: usize, one: &str, more: &str| match n {
            0 => None,
            1 => Some(format!("1 {one}")),
            n => Some(format!("{n} {more}")),
        };
        let downloads = s.downloads.iter().filter(|d| !d.finished).count();
        let copies = s.copy.as_ref().map_or(0, |c| c.jobs.max(1) as usize);
        [
            many(downloads, "download", "downloads"),
            s.call.is_some().then(|| "call".into()),
            many(copies, "file copy", "file copies"),
            s.recording.is_some().then(|| "recording".into()),
        ]
        .into_iter()
        .flatten()
        .collect::<Vec<_>>()
        .join(" · ")
    }
    /// The call link of the meeting on the pill now, whatever the pill says about it.
    pub(super) fn meeting_link(&self, now: u64) -> Option<&str> {
        let (at, _) = self.meeting(now)?;
        let shown = self.meetings.iter().find(|m| m.0 == at)?;
        shown.2.as_deref()
    }
    /// The finished file a drag of this pill carries, once it went far enough (V1: 5 px).
    pub(super) fn drag_file(&self, item: &Item, dx: i32, dy: i32) -> Option<std::path::PathBuf> {
        if item.kind != Download || dx.abs().max(dy.abs()) < 5 {
            return None;
        }
        self.completed_download(&item.label).map(Into::into)
    }
    /// Upcoming meetings.
    pub fn meetings(&mut self, mut list: Vec<Meeting>) {
        list.sort_by_key(|m| m.0);
        self.meetings = list;
    }
    /// The meeting to show: from 10 minutes before until 4 s after it starts.
    fn meeting(&self, now: u64) -> Option<(u64, &str)> {
        if let Some(at) = self.meeting_at {
            return Some((at, ""));
        }
        self.meetings
            .iter()
            .find(|(at, ..)| now < at.saturating_add(4000) && at.saturating_sub(now) <= 600000)
            .map(|(at, t, _)| (*at, t.as_str()))
    }
    pub fn rotate(&mut self, items: &[Item], delta: i16) {
        if items.len() < 2 || delta == 0 {
            return;
        }
        self.pick(items[if delta > 0 { items.len() - 1 } else { 1 }].kind);
    }
    pub fn pick(&mut self, kind: Kind) {
        self.moment = None;
        self.pinned = Some(kind)
    }
    /// A new feed can arrive between painting a pill and its activation.
    /// Select only the completed file associated with the displayed label.
    pub(super) fn completed_download(&self, shown: &str) -> Option<&std::path::Path> {
        let first = self.live.downloads.first()?;
        let path = std::path::Path::new(&first.key);
        (first.finished && path.is_absolute() && download(&self.live.downloads)?.label == shown)
            .then_some(path)
    }
    pub fn tap(&mut self, kind: Kind, now: u64) {
        match kind {
            Timer => {
                if let Some((clock, total)) = &mut self.timer {
                    if clock.elapsed(now) >= *total {
                        self.timer = None;
                        if self.pinned == Some(kind) {
                            self.pinned = None
                        }
                    } else {
                        clock.toggle(now)
                    }
                    self.save_timer(now);
                }
            }
            Stopwatch => {
                if let Some(clock) = &mut self.watch {
                    clock.toggle(now)
                }
            }
            Focus => self.focus_until = 0,
            Notice => self.notice = None,
            _ => {}
        }
    }
    /// Alive 2: the colour the island's rim lights in, and which lighting this is.
    pub fn rim(&self, now: u64) -> Option<(u32, u32)> {
        self.edge.filter(|e| now < e.1).map(|e| (e.0, e.2))
    }
    fn light(&mut self, color: u32, now: u64) {
        let seq = self.edge.map_or(1, |e| e.2.wrapping_add(1));
        self.edge = Some((color, now.saturating_add(RIM_MS), seq));
    }
    fn tell(&mut self, line: String, glyph: char, rgb: u32, ms: u64, now: u64) {
        let until = now.saturating_add(ms);
        self.notice = Some((line, glyph, rgb, until));
        self.since[Notice as usize] = now;
        self.moment = Some((Notice, until));
    }
    /// Alive 12: the day's first unlock. No meeting title, place or song is in the line.
    pub fn greet(&mut self, d: &Data, minute: u64, now: u64) {
        let midnight = (24 * 60u64).saturating_sub(minute) * 60_000;
        let mut today = self
            .meetings
            .iter()
            .filter(|m| m.0 >= now && m.0 - now < midnight)
            .map(|m| minute + (m.0 - now).div_ceil(60_000));
        let hello = match minute / 60 {
            ..12 => "Good morning",
            12..18 => "Good afternoon",
            _ => "Good evening",
        };
        let mut line = match today.next() {
            None => format!("{hello} · no meetings"),
            Some(at) => {
                let time = format!("{:02}:{:02}", at / 60, at % 60);
                match today.count() {
                    0 => format!("{hello} · meeting at {time}"),
                    n => format!("{hello} · {} meetings from {time}", n + 1),
                }
            }
        };
        if let Some((_, minutes)) = self.live.weather.and_then(|w| w.rain) {
            line += &format!(" · rain in {minutes} min");
        }
        if let Some(percent) = d.battery {
            line += &format!(" · {percent}%");
        }
        self.tell(line, '\u{e706}', 0x8e8e93, GREET_MS, now);
    }
    pub fn quiet(&mut self) {
        self.toast = None;
        self.charging_until = 0;
        self.moment = None;
        self.notice = None;
        self.edge = None;
        self.port = None;
    }
    pub fn toast(&self, options: &Options, now: u64) -> Option<Item> {
        self.shown_change(options, now)
            .filter(|c| !matches!(c, Change::Plugged(..)) || !self.charger_shows(options, now))
            .map(toast_item)
    }
    fn shown_change(&self, options: &Options, now: u64) -> Option<Change> {
        let (change, until, osd) = self.toast?;
        (now < until
            && (!osd || options.override_osd)
            && options.disabled_toasts & (1 << toast_index(change)) == 0)
            .then_some(change)
    }
    pub fn update(&mut self, previous: &Data, current: &Data, now: u64) {
        if let Some((_, _, osd)) = &mut self.toast {
            *osd |= current.ghelper_running
        }
        if let Some(change) = current.toast
            && previous.toast != Some(change)
            && self
                .toast
                .is_none_or(|(old, until, _)| old != change || until <= now)
        {
            self.toast = Some((change, now.saturating_add(1500), current.ghelper_running))
        }
        // (The first real reading is not a change.)
        if previous.battery.is_some() && current.battery.is_some() && previous.ac != current.ac {
            self.light(if current.ac { 0xff30d158 } else { 0xffff9f0a }, now);
        }
        if previous.mode.is_some() && current.mode.is_some() && previous.mode != current.mode {
            self.light(0xff64d2ff, now);
        }
        if current.playing
            && !current.title.is_empty()
            && (!previous.playing
                || previous.title != current.title
                || previous.artist != current.artist)
            && self.fixtures.is_empty()
        {
            self.news(Music, now);
        }
        if !current.ac
            && !current.charging
            && current.battery.is_some_and(|n| n <= 10)
            && (previous.ac || previous.battery.is_none_or(|n| n > 10))
        {
            self.news(Battery, now);
        }
        // (Windows can say "charging" a while after the plug.)
        if current.charging && !previous.charging && !self.charger_side(now) {
            self.news(Charging, now);
            self.charging_until = now.saturating_add(4000);
        }
        if !current.charging && !self.fixtures.contains(&Charging) {
            self.charging_until = 0
        }
        if let Some(k) = self.pinned
            && self.item(k, current, now).is_none()
        {
            self.pinned = None
        }
    }
    pub fn next(&self, now: u64) -> Option<u64> {
        let timer = self.visible_timer(now).and_then(|(clock, total)| {
            let left = total.saturating_sub(clock.elapsed(now));
            (!clock.paused && left > 0).then(|| now.saturating_add((left - 1) % 1000 + 1))
        });
        let watch = self.watch.as_ref().and_then(|c| c.next(now));
        let meeting = self.meeting(now).map(|(at, _)| {
            if at > now {
                now.saturating_add((at - now - 1) % 60000 + 1)
            } else {
                at.saturating_add(4000)
            }
        });
        // The next meeting coming into its 10 minutes.
        let soon = self
            .meetings
            .iter()
            .map(|m| m.0.saturating_sub(600000))
            .find(|&t| t > now);
        let call = (self.live.call.is_some() || self.fixtures.contains(&Call))
            .then(|| now.saturating_add(1000 - self.call_ms(now) % 1000));
        [
            timer,
            watch,
            meeting,
            Some(self.charging_until),
            Some(self.focus_until),
            self.toast.map(|(_, until, _)| until),
            self.moment.map(|(_, until)| until),
            self.hint.as_ref().map(|h| h.1),
            call,
            soon,
            Some(self.connected_until),
            Some(self.copied_until),
            Some(self.saved_until),
            self.played.as_ref().map(|p| p.2),
            self.confirm.as_ref().map(|c| c.1),
            self.rain.as_ref().map(|r| r.1),
            self.notice.as_ref().map(|n| n.3),
            self.port.map(|p| p.1),
            self.ports_retry(),
            self.job.as_ref().map(|j| j.1),
            // Once the press is painted: the settings files can keep the caller waiting.
            self.quiet_due.map(|_| now.saturating_add(1)),
            self.edge.map(|e| e.1),
            self.live
                .recording
                .map(|since| now.saturating_add(1000 - since.elapsed().as_millis() as u64 % 1000)),
            self.expires(Copied),
            self.expires(Bluetooth),
            self.expires(Shelf),
            self.shelf
                .iter()
                .map(|f| f.1.saturating_add(SHELF_MS))
                .min(),
        ]
        .into_iter()
        .flatten()
        .filter(|&t| t > now)
        .min()
    }
    pub fn ordered(&self, options: &Options, data: &Data, now: u64) -> Vec<Item> {
        let mut items: Vec<_> = ALL
            .iter()
            .copied()
            .filter(|&k| {
                options.enabled(k)
                    // Others see the screen: no copied text and no file names.
                    && !(data.presenting
                        && matches!(k, Copied | Shelf | Download)
                        && !(k == Shelf && self.holding))
                    && !(k == Charging
                        && (self.charger_shows(options, now)
                            || matches!(
                                self.shown_change(options, now),
                                Some(Change::Plugged(..))
                            )))
            })
            .filter_map(|k| self.item(k, data, now))
            .collect();
        let left = self
            .visible_timer(now)
            .map(|(clock, total)| total.saturating_sub(clock.elapsed(now)));
        let moment = self
            .moment
            // A new song does not cover the job: its pill is the only Cancel.
            .filter(|(k, until)| {
                now < *until && (*k != Music || data.playing && self.job.is_none())
            })
            // The charger's side view stands for "Charging".
            .map(|(k, _)| match k {
                Charging if self.charger_shows(options, now) => Port,
                k => k,
            });
        items.sort_by_key(|item| {
            let k = item.kind;
            let rank = if k == Music && !data.playing {
                usize::MAX
            } else if k == Timer && left == Some(0) {
                options.timer_done
            } else {
                options.ranks[k as usize]
            };
            (rank, std::cmp::Reverse(self.since[k as usize]))
        });
        // A side bubble is icon-only. Let a temporary text hint (or an
        // inline decision) borrow the music slot, retaining the song as the
        // adjacent bubble. Pins, urgent timers and live moments still win.
        if options.friday.split
            && items.first().is_some_and(|i| i.kind == Music)
            && let Some(i) = items.iter().position(|it| match it.friday {
                Some(crate::friday::Phase::Hint) => true,
                Some(crate::friday::Phase::Ask) => !options.friday.ask_card,
                _ => false,
            })
        {
            items[..=i].rotate_right(1);
        }
        // Keep the remaining wheel order cyclic when the user picks a new front.
        if let Some(i) = items.iter().position(|item| Some(item.kind) == self.pinned) {
            items.rotate_left(i)
        }
        let urgent = left.is_some_and(|t| t > 0 && t <= 10000)
            && items.iter().any(|item| item.kind == Timer && !item.paused);
        let front = if self.holding && options.enabled(Shelf) {
            Some(Shelf)
        } else if urgent {
            Some(Timer)
        } else {
            moment
        };
        if let Some(i) = items.iter().position(|item| Some(item.kind) == front) {
            items[..=i].rotate_right(1)
        }
        if let Some(item) = items.iter_mut().find(|i| i.kind == Friday) {
            use crate::friday::Phase;
            match item.friday {
                // Others see the screen: not what she heard, says or was told to show.
                Some(Phase::Hint) if data.presenting => item.label = "FRIDAY".into(),
                Some(Phase::Thinking | Phase::Ask | Phase::Down) if data.presenting => {
                    if let Some(f) = &self.friday {
                        item.label = f.plain()
                    }
                }
                Some(Phase::Listening) if data.presenting || !options.friday.listen_words => {
                    item.label = "Listening…".into()
                }
                Some(Phase::Speaking) if options.friday.captions && !data.presenting => {
                    if let Some(reply) = self
                        .friday
                        .as_ref()
                        .map(|f| f.reply.trim())
                        .filter(|r| !r.is_empty())
                    {
                        item.label =
                            glass_sys::live::short(reply, 80).replace(['\n', '\r', '\t'], " ");
                    }
                }
                _ => {}
            }
        }
        if items.is_empty() && options.idle != IdleLook::Hide {
            let (date, hour) = if self.fixtures.is_empty() {
                let t = glass_sys::preview::time();
                ([t.wDayOfWeek, t.wDay, t.wMonth], t.wHour)
            } else {
                ([0, 20, 12], 12)
            };
            items.extend(idle_item(options.idle, self.live.weather, date, hour));
        }
        if options.privacy
            && let Some(front) = items.first_mut()
        {
            front.dots = u8::from(data.mic && !data.mic_muted) | (u8::from(data.camera) << 1);
        }
        items
    }
    fn expires(&self, kind: Kind) -> Option<u64> {
        if !self.fixtures.contains(&kind) {
            return None;
        }
        let ms = match kind {
            Copied => 1500,
            Bluetooth => 5000,
            Shelf => 86400000,
            _ => return None,
        };
        Some(self.started.saturating_add(ms))
    }
    pub fn windows_timer(&self, now: u64) -> bool {
        self.timer
            .as_ref()
            .is_none_or(|(c, total)| c.elapsed(now) >= *total)
            && self
                .mirrored_timer
                .as_ref()
                .is_some_and(|(c, total)| c.elapsed(now) < *total)
    }

    fn visible_timer(&self, now: u64) -> Option<&(Clock, u64)> {
        if self.windows_timer(now) {
            self.mirrored_timer.as_ref()
        } else {
            self.timer.as_ref()
        }
    }

    fn item(&self, kind: Kind, d: &Data, now: u64) -> Option<Item> {
        if self.expires(kind).is_some_and(|t| t <= now) {
            return None;
        }
        let fixture = self.fixtures.contains(&kind);
        Some(match kind {
            Music if !d.title.is_empty() || fixture => Item::new(
                Music,
                "Now playing",
                '\u{e8d6}',
                d.accent.unwrap_or(0x30d158),
                None,
            ),
            Timer => {
                let (clock, total) = self.visible_timer(now)?;
                let left = total.saturating_sub(clock.elapsed(now));
                let secs = left.div_ceil(1000);
                let t = left.min(60000) as u32;
                let session = self.session && !self.windows_timer(now);
                let color = if session {
                    0x5e5ce6
                } else {
                    0xff0000 | ((69 + 90 * t / 60000) << 8) | (58 - 48 * t / 60000)
                };
                let text = if left == 0 {
                    if session {
                        "Take a break"
                    } else {
                        "Timer done"
                    }
                    .into()
                } else if session && secs > 10 {
                    format!("Focus · {}", clock_text(clock, secs))
                } else {
                    clock_text(clock, secs)
                };
                let mut item = Item::new(
                    Timer,
                    text,
                    '\u{e916}',
                    color,
                    Some(left as f32 / (*total).max(1) as f32),
                );
                item.countdown = Some(secs);
                item.paused = clock.paused;
                item
            }
            Stopwatch => {
                let c = self.watch.as_ref()?;
                let mut item = Item::new(
                    Stopwatch,
                    clock_text(c, c.elapsed(now) / 1000),
                    '\u{e916}',
                    0x64d2ff,
                    None,
                );
                item.paused = c.paused;
                item
            }
            Charging if now < self.charging_until && (fixture || d.charging) => {
                let pct = if fixture { 64 } else { d.battery? };
                Item::new(
                    Charging,
                    format!("Charging · {pct}%"),
                    '\u{e945}',
                    0x30d158,
                    Some(f32::from(pct) / 100.),
                )
            }
            Battery if fixture || !d.ac && !d.charging && d.battery.is_some_and(|v| v <= 20) => {
                let pct = if fixture { 8 } else { d.battery? };
                let text = if let Some(sec) = d.remaining.filter(|_| !fixture) {
                    format!("{pct}% · {} left", clock(sec.into()))
                } else {
                    format!("Low battery · {pct}%")
                };
                Item::new(
                    Battery,
                    text,
                    '\u{e83f}',
                    if pct <= 10 { 0xff453a } else { 0xffd60a },
                    Some(f32::from(pct) / 100.),
                )
            }
            Focus if now < self.focus_until => Item::new(
                Focus,
                if self.focus_label.is_empty() {
                    "Focus"
                } else {
                    self.focus_label
                },
                '\u{e708}',
                0x5e5ce6,
                None,
            ),
            Calendar => {
                let (at, title) = self.meeting(now)?;
                if now >= at.saturating_add(4000) {
                    return None;
                }
                let left = at.saturating_sub(now);
                let title = if title.is_empty() || d.presenting {
                    "Meeting".into()
                } else {
                    glass_sys::live::short(title, 16)
                };
                let when = if left == 0 {
                    "Now".into()
                } else {
                    format!("in {} min", left.div_ceil(60000))
                };
                // The title gives way, so the warning fits.
                // shortcut: fixed 30 %, add a setting if the owner asks.
                let low = d.battery.filter(|&v| v <= 30 && !d.ac && !d.charging);
                let (label, color) = match low {
                    Some(pct) => (format!("{when} · {pct}% · plug in"), 0xffd60a),
                    None => (format!("{title} · {when}"), 0xff375f),
                };
                Item::new(
                    Calendar,
                    label,
                    '\u{e787}',
                    color,
                    Some(left.min(600000) as f32 / 600000.),
                )
            }
            Call if fixture || self.live.call.is_some() => {
                let (app, muted) = self.live.call.as_ref().filter(|_| !fixture).map_or(
                    ("Call".into(), false),
                    |c| {
                        // (A browser call's name can be the tab's title.)
                        let app = if d.presenting {
                            "Call".into()
                        } else {
                            glass_sys::live::short(&c.app, 14)
                        };
                        (app, c.muted)
                    },
                );
                let time = clock(self.call_ms(now) / 1000);
                Item::new(
                    Call,
                    format!("{app} · {time}{}", if muted { " · Muted" } else { "" }),
                    if muted { '\u{ec54}' } else { '\u{e717}' },
                    if muted { 0xff9460 } else { 0x30d158 },
                    None,
                )
            }
            Download if fixture => Item::new(
                Download,
                "Archive · 64% · 8 MB/s · 0:18",
                '\u{e896}',
                0x0a84ff,
                Some(0.64),
            ),
            Download => download(&self.live.downloads)?,
            Copy if fixture => Item::new(Copy, "Copying 2 jobs", '\u{e8c8}', 0x0a84ff, Some(0.40)),
            Copy => {
                let c = self.live.copy?;
                let jobs = if c.jobs > 1 {
                    format!("Copying {} jobs", c.jobs)
                } else {
                    "Copying".into()
                };
                let pct = c.percent.map_or(String::new(), |p| format!(" · {p}%"));
                Item::new(
                    Copy,
                    jobs + &pct,
                    '\u{e8c8}',
                    0x0a84ff,
                    c.percent.map(|p| f32::from(p) / 100.),
                )
            }
            Earbuds if fixture => {
                Item::new(Earbuds, "Earbuds · 78%", '\u{e7f6}', 0x0a84ff, Some(0.78))
            }
            // (V1: shown once Windows has the battery level.)
            Earbuds => {
                let e = self.live.earbuds.as_ref()?;
                let level = e.level?;
                Item::new(
                    Earbuds,
                    format!("{} · {level}%", glass_sys::live::short(&e.name, 16)),
                    '\u{e7f6}',
                    if level <= 20 { 0xffd60a } else { 0x0a84ff },
                    Some(f32::from(level) / 100.),
                )
            }
            Bluetooth if fixture => {
                Item::new(Bluetooth, "Connected · 82%", '\u{e702}', 0x0a84ff, None)
            }
            Bluetooth if now < self.connected_until => {
                let e = self.live.earbuds.as_ref()?;
                let name = glass_sys::live::short(&e.name, 16);
                let label = e
                    .level
                    .map_or(format!("{name} · Connected"), |l| format!("{name} · {l}%"));
                Item::new(Bluetooth, label, '\u{e702}', 0x0a84ff, None)
            }
            Vpn if fixture => Item::new(Vpn, "VPN · Work", '\u{e72e}', 0x0a84ff, None),
            Vpn => {
                let name = self.live.vpn.as_ref()?;
                Item::new(
                    Vpn,
                    format!("VPN · {}", glass_sys::live::short(name, 18)),
                    '\u{e72e}',
                    0x0a84ff,
                    None,
                )
            }
            Hotspot if fixture => {
                Item::new(Hotspot, "Hotspot · 2 devices", '\u{e701}', 0x30d158, None)
            }
            Hotspot => {
                let n = self.live.hotspot?;
                let label = match n {
                    0 => "Hotspot".into(),
                    1 => "Hotspot · 1 device".into(),
                    n => format!("Hotspot · {n} devices"),
                };
                Item::new(Hotspot, label, '\u{e701}', 0x30d158, None)
            }
            Copied if fixture => {
                Item::new(Copied, "Copied · Sample text", '\u{e8c8}', 0x8e8e93, None)
            }
            Copied if now < self.copied_until => {
                let (_, what) = self.live.copied.as_ref()?;
                Item::new(
                    Copied,
                    format!("Copied · {what}"),
                    '\u{e8c8}',
                    0x8e8e93,
                    None,
                )
            }
            Shelf if self.holding => {
                Item::new(Shelf, "Drop to keep here", '\u{e8b7}', 0x7d7aff, None)
            }
            Shelf => {
                let n = if fixture { 3 } else { self.shelf(now).len() };
                if n == 0 {
                    return None;
                }
                let files = if n == 1 {
                    "1 file".into()
                } else {
                    format!("{n} files")
                };
                Item::new(Shelf, files, '\u{e8b7}', 0x7d7aff, None)
            }
            Recording => match self.live.recording {
                Some(since) => Item::new(
                    Recording,
                    format!("Recording · {}", clock(since.elapsed().as_secs())),
                    '\u{25cf}',
                    0xff453a,
                    None,
                ),
                None if now < self.saved_until => {
                    Item::new(Recording, "Saved", '\u{e73e}', 0xff453a, None)
                }
                None => return None,
            },
            Game => {
                let (name, minutes, until) = self.played.as_ref()?;
                if now >= *until {
                    return None;
                }
                Item::new(
                    Game,
                    format!(
                        "Played {} · {}",
                        played_text(*minutes),
                        glass_sys::live::short(name, 16)
                    ),
                    '\u{e7fc}',
                    0xbf5af2,
                    None,
                )
            }
            Undo => {
                let (c, until) = self.confirm.as_ref()?;
                if now >= *until {
                    return None;
                }
                let undo = if c.undo.is_empty() && c.paste.is_none() {
                    ""
                } else {
                    " · Undo"
                };
                let glyph = if c.what.ends_with("trash") || c.what == "shot" {
                    '\u{e74d}'
                } else {
                    '\u{e77f}'
                };
                Item::new(
                    Undo,
                    format!("{}{undo}", confirm_text(c)),
                    glyph,
                    0x8e8e93,
                    None,
                )
            }
            Friday => {
                let (label, phase) = match &self.friday {
                    Some(f) => (f.label(), f.phase),
                    None => {
                        let hint = self.hint.as_ref().filter(|h| now < h.1)?;
                        (hint.0.clone(), crate::friday::Phase::Hint)
                    }
                };
                let down = phase == crate::friday::Phase::Down;
                // Violet mood ring; grey while FRIDAY can't help.
                let mut item = Item::new(
                    Friday,
                    label,
                    '\u{e720}',
                    if down { 0x8e8e93 } else { 0x7f77dd },
                    None,
                );
                item.friday = Some(phase);
                item
            }
            // V1 NowBar "rain": ☔ and the line, teal (V1 KTeal).
            Rain if fixture => Item::new(
                Rain,
                glass_sys::live::rain_line(23),
                '\u{e753}',
                0x40c8e0,
                None,
            ),
            Notice => {
                let (line, glyph, rgb, until) = self.notice.as_ref()?;
                if now >= *until {
                    return None;
                }
                Item::new(Notice, line.clone(), *glyph, *rgb, None)
            }
            Port => {
                let (plug, until) = self.port?;
                if now >= until {
                    return None;
                }
                let mut item = Item::new(Port, plug.title(), '\u{e83e}', 0x30d158, None);
                item.socket = plug.socket();
                item
            }
            Job if fixture => Item::new(
                Job,
                "Making it smaller · 2 of 5",
                WORKING,
                0x0a84ff,
                Some(0.4),
            ),
            Job => {
                let (view, _) = self.job.as_ref()?;
                let (glyph, rgb, progress) = match view.end {
                    None => (WORKING, 0x0a84ff, view.fraction()),
                    Some(_) if view.ready() => ('\u{e73e}', 0x30d158, Some(1.)),
                    Some(_) => ('\u{e7ba}', 0xff9f0a, None),
                };
                Item::new(Job, view.line(), glyph, rgb, progress)
            }
            Rain => {
                let (text, until) = self.rain.as_ref()?;
                if now >= *until {
                    return None;
                }
                Item::new(Rain, text.clone(), '\u{e753}', 0x40c8e0, None)
            }
            _ => return None,
        })
    }
}
impl Deck {
    pub(super) fn app_muted(&self) -> bool {
        self.live.call_app_muted
    }
    pub(super) fn active_call(&self) -> Option<&glass_sys::live::Call> {
        self.live
            .call
            .as_ref()
            .filter(|_| !self.fixtures.contains(&Kind::Call))
    }
    pub(super) fn call_heading(&self) -> &str {
        // The default fallback can be a private browser tab name.
        match self.active_call().map(|c| c.app.as_str()) {
            Some(
                app @ ("Meet" | "Google Meet" | "Teams" | "Discord" | "WhatsApp" | "Zoom" | "Slack"
                | "Messenger" | "Telegram" | "Skype" | "Phone Link"),
            ) => app,
            _ => "Call in progress",
        }
    }
    pub(super) fn call_elapsed(&self, now: u64) -> String {
        clock(self.call_ms(now) / 1000)
    }
    /// A live call can predate the bar.
    fn call_ms(&self, now: u64) -> u64 {
        match &self.live.call {
            Some(c) => c.since.elapsed().as_millis() as u64,
            None => now.saturating_sub(self.started),
        }
    }
}
/// V1 NowBar "download": one shows name · % (or size, or source) · speed · time left;
/// several running: "3 files" with their combined progress; "Done · name" when finished.
fn download(list: &[glass_sys::live::Download]) -> Option<Item> {
    use glass_sys::live::{eta, short, size};
    let d = list.first()?;
    let running: Vec<_> = list.iter().filter(|x| !x.finished).collect();
    let more = if list.len() > 1 && (d.finished || running.len() < 2) {
        format!(" +{}", list.len() - 1)
    } else {
        String::new()
    };
    if d.finished {
        let mut item = Item::new(
            Download,
            format!("Done · {}{more}", short(&d.name, 18)),
            '\u{e73e}',
            0x30d158,
            None,
        );
        item.progress = Some(1.);
        return Some(item);
    }
    let (what, frac, speed, left, done) = if running.len() > 1 {
        let total: u64 = running.iter().map(|x| x.total).sum();
        let done: u64 = running.iter().map(|x| x.done).sum();
        let frac = (running.iter().all(|x| x.total > 0) && total > 0)
            .then(|| (done as f64 / total as f64) as f32);
        let left = running
            .iter()
            .map(|x| x.left())
            .collect::<Option<Vec<_>>>()
            .and_then(|v| v.into_iter().max());
        (
            format!("{} files", running.len()),
            frac,
            running.iter().map(|x| x.speed).sum(),
            left,
            done,
        )
    } else {
        (short(&d.name, 18), d.fraction(), d.speed, d.left(), d.done)
    };
    let mut label = what + " · ";
    label += &match frac {
        Some(f) => format!("{}%", (f * 100.) as u32),
        None if done > 0 => size(done as f64),
        None => d.source.into(),
    };
    if speed > 0. {
        label += &format!(" · {}/s", size(speed))
    }
    if let Some(t) = left {
        label += &format!(" · {}", eta(t))
    }
    label += &more;
    Some(Item::new(Download, label, '\u{e896}', 0x0a84ff, frac))
}
fn clock_text(c: &Clock, seconds: u64) -> String {
    let text = clock(seconds);
    if c.paused {
        format!("{text} · Paused")
    } else {
        text
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use crate::draw::job;
    use glass_sys::file_tools::Why;
    fn kinds(deck: &Deck, o: &Options, d: &Data, now: u64) -> Vec<Kind> {
        deck.ordered(o, d, now).iter().map(|i| i.kind).collect()
    }
    #[test]
    fn a_file_job_stands_before_music_and_its_files_go_on_top_once() {
        let o = Options::default();
        let song = |title: &str| Data {
            title: title.into(),
            playing: true,
            ..Default::default()
        };
        let (quiet, d) = (Data::default(), song("One"));
        let mut deck = Deck::default();
        deck.shelve(vec![r"C:\old.jpg".into(), r"C:\new.jpg".into()], 0);
        deck.update(&quiet, &d, 1000);
        deck.job(Some(job(1, None)), &o, 2000);
        // Also after its own moment, and when the song changes meanwhile.
        for now in [2000, 7000] {
            assert_eq!(kinds(&deck, &o, &d, now)[..2], [Job, Music], "{now}");
        }
        deck.update(&d, &song("Two"), 7000);
        assert_eq!(kinds(&deck, &o, &song("Two"), 7001)[0], Job);
        let item = &deck.ordered(&o, &d, 7001)[0];
        assert_eq!(
            (item.label.as_str(), item.progress),
            ("Making smaller · 3 of 5", Some(0.4))
        );
        // Others see the screen: the pill stays, the shelf goes.
        let shared = Data {
            presenting: true,
            ..d.clone()
        };
        assert_eq!(kinds(&deck, &o, &shared, 7001), [Job, Music]);
        // It ends: 8 s from its first look, its file first, once.
        let mut done = job(1, Some(Ok(())));
        done.made = vec![r"C:\new.jpg".into(), r"C:\made.jpg".into()];
        deck.job(Some(done.clone()), &o, 60_000);
        let shelf = |deck: &Deck| -> Vec<String> {
            let files = deck.shelf(60_000).into_iter();
            files.map(|f| f.display().to_string()).collect()
        };
        assert_eq!(shelf(&deck), [r"C:\new.jpg", r"C:\made.jpg", r"C:\old.jpg"]);
        assert_eq!(deck.next(60_000 + 4000), Some(68_000));
        deck.unshelve(Some(1), 60_000);
        deck.job(Some(done.clone()), &o, 61_000);
        assert_eq!(
            shelf(&deck),
            [r"C:\new.jpg", r"C:\old.jpg"],
            "never put back"
        );
        assert!(!deck.job_over(67_999) && deck.job_over(68_000) && !deck.job_over(68_001));
        assert!(deck.job_now().is_none());
        // A failed one is told too; with no shelf nothing is put there.
        let no_shelf = Options::from_values(&[("live_shelf".into(), "0".into())].into());
        deck.job(Some(job(2, Some(Err(Why::Gone)))), &no_shelf, 70_000);
        assert_eq!(kinds(&deck, &no_shelf, &d, 70_001)[0], Job);
        (done.id, done.made) = (3, vec![r"C:\third.jpg".into()]);
        deck.job(Some(done), &no_shelf, 71_000);
        assert_eq!(shelf(&deck).len(), 2);
    }
    #[test]
    fn a_plug_shows_for_two_seconds_in_place_of_the_charging_pill() {
        let o = Options::default();
        let read = |ac, usb_c, jack| Ports {
            ac: Some(ac),
            usb_c,
            jack: Some(jack),
            hdmi: Some(0),
        };
        let away = Data {
            battery: Some(60),
            title: "Song".into(),
            playing: true,
            ..Default::default()
        };
        let plugged = Data {
            ac: true,
            charging: true,
            toast: Some(Change::Plugged(true, Some(60))),
            ..away.clone()
        };
        let mut deck = Deck::default();
        // The first reading is no news.
        deck.ports(read(false, None, false), false, 0);
        assert_eq!(kinds(&deck, &o, &away, 0), [Music]);
        deck.update(&away, &plugged, 1000);
        assert!(deck.toast(&o, 1000).is_some());
        // The kind is not known yet: asked once more, 2 s later.
        deck.ports(read(true, None, false), false, 1000);
        assert_eq!(deck.ports_retry(), Some(3000));
        deck.ports(read(true, Some(false), false), false, 1100);
        let front = deck.ordered(&o, &plugged, 1100).remove(0);
        assert_eq!((front.kind, front.socket), (Port, Some(0)));
        assert!(!kinds(&deck, &o, &plugged, 1100).contains(&Charging));
        assert!(deck.toast(&o, 1100).is_none());
        // (Its light goes first.)
        assert_eq!(deck.next(2600), Some(3100));
        // Neither the "Charging" pill nor the toast comes back after it.
        assert_eq!(kinds(&deck, &o, &plugged, 3100), [Music]);
        assert!(deck.toast.is_none());
        // Headphones hide nothing.
        deck.charging_until = 5000;
        deck.ports(read(true, Some(false), true), false, 3200);
        assert_eq!(kinds(&deck, &o, &plugged, 3200)[..2], [Port, Music]);
        assert!(kinds(&deck, &o, &plugged, 3200).contains(&Charging));
        deck.quiet();
        assert!(!kinds(&deck, &o, &plugged, 3201).contains(&Port));
        // Changed during a game: only remembered.
        deck.ports(read(true, Some(false), false), true, 9000);
        deck.ports(read(true, Some(false), false), false, 9001);
        assert!(!kinds(&deck, &o, &plugged, 9001).contains(&Port));
        // Switched off: the usual pill and toast are back.
        let off = Options::from_values(&[("live_port".into(), "0".into())].into());
        deck.ports(read(false, None, false), false, 10_000);
        deck.update(&plugged, &away, 10_000);
        deck.update(&away, &plugged, 12_000);
        assert!(deck.toast(&off, 12_000).is_some());
        assert!(kinds(&deck, &off, &plugged, 13_600).contains(&Charging));
        deck.ports(read(true, Some(true), false), false, 12_000);
        assert!(deck.toast(&o, 12_100).is_none());
        // Windows says "charging" only after the plug: the side view has said it.
        let waiting = Data {
            charging: false,
            ..plugged.clone()
        };
        deck.update(&waiting, &plugged, 13_000);
        assert_eq!(kinds(&deck, &o, &plugged, 14_100), [Music]);
    }
    #[test]
    #[ignore = "needs the running Windows Clock timer deadline in FILETIME ticks"]
    fn real_clock_island_selection() {
        let end = std::env::var("GLASS_CLOCK_FILETIME")
            .expect("set the timer deadline")
            .parse::<i64>()
            .expect("numeric FILETIME");
        assert!(end > glass_sys::live::filetime_now());
        let profile = crate::config::Profile::open(Default::default()).expect("live settings");
        let mut deck = Deck::default();
        deck.live(
            glass_sys::live::Snapshot {
                clock_due: Some(end),
                ..Default::default()
            },
            0,
        );
        let data = Data::default();
        let selected = |at| {
            deck.ordered(&profile.initial.live, &data, at)
                .into_iter()
                .find(|i| i.kind == Timer)
                .expect("running timer missing")
                .label
        };
        let first = selected(0);
        std::thread::sleep(std::time::Duration::from_secs(1));
        assert_ne!(first, selected(1000));
    }
    #[test]
    fn clock_timer_ticks_without_a_duplicate_alert_or_replacing_spotlight() {
        let mut deck = Deck::default();
        let d = Data::default();
        deck.live(
            glass_sys::live::Snapshot {
                clock_due: Some(glass_sys::live::filetime_now() + 600_000_000),
                ..Default::default()
            },
            100,
        );
        assert_eq!(deck.item(Timer, &d, 100).expect("timer").label, "1:00");
        assert!(deck.next(100).is_some());
        deck.mirrored_timer = Some((Clock::new(100), 59_500));
        assert_eq!(deck.next(100), Some(600));
        assert!(deck.windows_timer(100));
        deck.tap(Timer, 200);
        assert_eq!(deck.item(Timer, &d, 30100).expect("timer").label, "0:30");
        assert!(!deck.timer_rang(60100));
        assert!(deck.item(Timer, &d, 60100).is_none());
        assert!(!deck.windows_timer(60100));
        deck.start_timer(20, 60100);
        deck.live(Default::default(), 60200);
        assert_eq!(deck.item(Timer, &d, 60200).expect("timer").label, "0:20");
    }

    #[test]
    fn timer_restarts_keep_remaining_time_and_ignore_stale_state() {
        let (clock, total) =
            Deck::decode_timer("60000 160000", 20, 110000).expect("running deadline");
        assert_eq!(total - clock.elapsed(1020), 49000);
        let (clock, total) =
            Deck::decode_timer("60000 -31000", 20, 110000).expect("paused remainder");
        assert_eq!(total - clock.elapsed(1020), 31000);
        assert!(clock.paused);
        for text in [
            "60000 110000",
            "1 110002",
            "0 0",
            "-5 -1",
            "5 -9223372036854775808",
            "5 3 2",
        ] {
            assert!(Deck::decode_timer(text, 0, 110000).is_none());
        }
    }
    #[test]
    fn timer_restart_roundtrip_after_pause_resume_and_dismissal() {
        let dir = std::env::temp_dir().join(format!(
            "glass-countdown-{}-{}",
            std::process::id(),
            glass_sys::live::filetime_now()
        ));
        std::fs::create_dir(&dir).expect("timer test directory");
        let path = dir.join("countdown.state");
        let mut d = Deck::default();
        d.resume_timer(path.clone(), 0);
        d.start_timer(600, 0);
        let mut restart = Deck::default();
        restart.resume_timer(path.clone(), 0);
        assert!(
            restart
                .timer_end(0)
                .is_some_and(|end| end > 590000 && end <= 600000)
        );
        d.tap(Timer, 15000);
        restart.resume_timer(path.clone(), 10);
        assert!(restart.timer_end(10).is_none());
        restart.tap(Timer, 10);
        assert_eq!(restart.timer_end(10), Some(585010));
        restart.tap(Timer, 11);
        restart.context(Timer, 12);
        assert!(!path.exists());
        std::fs::remove_dir(dir).expect("timer state cleared");
    }
    #[test]
    fn native_expiry_yields_to_clock_and_added_minute_rings_once() {
        let mut d = Deck {
            mirrored_timer: Some((Clock::new(0), 120000)),
            ..Deck::default()
        };
        d.start_timer(1, 0);
        assert!(!d.windows_timer(500));
        assert!(d.timer_rang(1000));
        assert!(d.windows_timer(1000));
        d.start_timer(1, 0);
        d.mirrored_timer = None;
        assert!(d.timer_rang(1000));
        d.add_minute(1000);
        assert!(!d.windows_timer(1001));
        assert!(d.timer_rang(61000));
        assert!(!d.timer_rang(61001));
    }
    #[test]
    fn mono_items_are_neutral_but_warnings_and_recording_keep_theirs() {
        use glass_sys::tint;
        tint::force_switches(Some(tint::MONO));
        let item = |kind, rgb| Item::new(kind, "x", 'x', rgb, None).color;
        assert_eq!(item(Kind::Download, 0x0a84ff), 0xff8e8e93);
        assert_eq!(item(Kind::Music, 0x30d158), 0xff8e8e93);
        assert_eq!(item(Kind::Music, 0x123456), 0xff123456, "album accent");
        assert_eq!(item(Kind::Recording, 0xff453a), 0xffff453a);
        assert_eq!(item(Kind::Call, 0x30d158), 0xff30d158);
        assert_eq!(item(Kind::Battery, 0xffd60a), 0xffffd60a);
        assert_eq!(item(Kind::Earbuds, 0xffd60a), 0xffffd60a);
        assert_eq!(item(Kind::Toast, 0xff9f0a), 0xffff9f0a);
        tint::force_switches(None);
        assert_eq!(item(Kind::Download, 0x0a84ff), 0xff0a84ff);
    }

    #[test]
    fn timer_pauses_adds_and_dismisses() {
        let mut deck = Deck::default();
        deck.start_timer(60, 100);
        let d = Data::default();
        assert_eq!(deck.next(100), Some(1100));
        assert_eq!(deck.item(Timer, &d, 100).expect("timer").color, 0xffff9f0a);
        deck.tap(Timer, 30100);
        assert_eq!(deck.next(50100), None);
        deck.add_minute(50100);
        deck.tap(Timer, 60100);
        assert_eq!(deck.item(Timer, &d, 60100).expect("timer").label, "1:30");
        assert_eq!(
            deck.item(Timer, &d, 150100).expect("timer").color,
            0xffff453a
        );
        assert_eq!(deck.next(150100), None);
        deck.tap(Timer, 150101);
        assert!(deck.item(Timer, &d, 150101).is_none());
    }
    #[test]
    fn a_focus_session_asks_for_quiet_and_gives_it_back() {
        use glass_sys::live::Request;
        let d = Data::default();
        let label = |deck: &Deck, now| deck.item(Timer, &d, now).map(|i| i.label);
        let mut deck = Deck::default();
        assert_eq!(deck.take_quiet(0), None);
        deck.request(Request::Focus(1500), 0);
        assert_eq!(label(&deck, 0).as_deref(), Some("Focus · 25:00"));
        assert_eq!(deck.next(0), Some(1), "written after the pill is painted");
        let begin = |left_ms, was| Some(Quiet::Begin { left_ms, was });
        assert_eq!(deck.take_quiet(0), begin(1_500_000, 0));
        deck.quiet_is(77, 0);
        assert_eq!(deck.take_quiet(0), None, "once");
        // Pause leaves the quiet alone; Resume and +1 move its end.
        deck.clock_press(Timer, 0, 60_000);
        assert_eq!(deck.take_quiet(60_000), None);
        deck.clock_press(Timer, 0, 100_000);
        let moved = |left_ms, was| Some(Quiet::Move { left_ms, was });
        assert_eq!(deck.take_quiet(100_000), moved(1_440_000, 77));
        deck.quiet_is(78, 100_000);
        deck.add_minute(100_000);
        assert_eq!(deck.take_quiet(100_000), moved(1_500_000, 78));
        // A second session keeps hold of the first one's quiet.
        deck.request(Request::Focus(60), 200_000);
        assert_eq!(deck.take_quiet(200_000), begin(60_000, 78));
        deck.quiet_is(79, 200_000);
        assert_eq!(label(&deck, 251_000).as_deref(), Some("0:09"));
        assert!(deck.timer_rang(260_000) && deck.in_session());
        assert_eq!(deck.take_quiet(260_000), Some(Quiet::End { was: 79 }));
        deck.quiet_is(0, 260_000);
        assert_eq!(label(&deck, 260_000).as_deref(), Some("Take a break"));
        deck.tap(Timer, 261_000);
        assert!(!deck.in_session() && deck.take_quiet(261_000).is_none());
        // Cancel, and a plain timer in its place, end it too.
        for plain in [false, true] {
            deck.request(Request::Focus(60), 300_000);
            deck.take_quiet(300_000);
            deck.quiet_is(80, 300_000);
            if plain {
                deck.request(Request::Timer(60), 301_000);
                assert_eq!(label(&deck, 301_000).as_deref(), Some("1:00"));
            } else {
                deck.clock_press(Timer, 3, 301_000);
            }
            assert_eq!(deck.take_quiet(301_000), Some(Quiet::End { was: 80 }));
            deck.quiet_is(0, 301_000);
        }
        // Quiet was on already (0): nothing of ours to move or end.
        deck.request(Request::Focus(60), 400_000);
        deck.take_quiet(400_000);
        deck.quiet_is(0, 400_000);
        deck.add_minute(400_000);
        deck.clock_press(Timer, 3, 401_000);
        assert_eq!(deck.take_quiet(401_000), None);
    }
    #[test]
    fn a_stopped_session_is_known_before_its_quiet_is_written() {
        use glass_sys::live::Request;
        let mut deck = Deck::default();
        deck.request(Request::Focus(1500), 0);
        deck.take_quiet(0);
        deck.quiet_is(77, 0);
        assert!(!deck.quiet_ended(true), "still running");
        deck.clock_press(Timer, 3, 20);
        assert!(deck.quiet_ended(true) && !deck.quiet_ended(false));
    }
    #[test]
    fn a_focus_session_survives_a_restart() {
        use glass_sys::live::Request;
        let path = std::env::temp_dir().join(format!(
            "glass-focus-{}-{}",
            std::process::id(),
            glass_sys::live::filetime_now()
        ));
        let mut deck = Deck::default();
        deck.resume_timer(path.clone(), 0);
        deck.request(Request::Focus(86_400), 0);
        let read = |path: &std::path::Path| {
            let mut d = Deck::default();
            d.resume_timer(path.into(), 0);
            d
        };
        assert!(read(&path).in_session(), "before its quiet is written");
        deck.take_quiet(0);
        deck.quiet_is(639_021_312_000_000_000, 0);
        let mut again = read(&path);
        assert!(again.in_session() && again.take_quiet(0).is_none());
        again.clock_press(Timer, 3, 10);
        let was = 639_021_312_000_000_000;
        assert_eq!(again.take_quiet(10), Some(Quiet::End { was }));
        assert!(!path.exists());
        // An older file has no such word.
        deck.start_timer(60, 0);
        let plain = read(&path);
        assert!(!plain.in_session() && plain.timer_end(0).is_some());
        let _ = std::fs::remove_file(path);
    }
    #[test]
    fn a_meeting_soon_on_a_low_battery_says_plug_in_and_keeps_its_link() {
        let link = "https://teams.live.com/meet/1";
        let mut deck = Deck::default();
        deck.meetings(vec![(480_000, "Design".into(), Some(link.into()))]);
        let data = |battery, ac| Data {
            battery,
            ac,
            ..Default::default()
        };
        let shown = |d: &Data, now| deck.item(Calendar, d, now).map(|i| (i.label, i.color));
        let low = data(Some(18), false);
        assert_eq!(
            shown(&low, 0),
            Some(("in 8 min · 18% · plug in".into(), 0xffffd60a))
        );
        assert_eq!(
            shown(&low, 480_000).map(|i| i.0).as_deref(),
            Some("Now · 18% · plug in")
        );
        for d in [
            data(Some(31), false),
            data(Some(18), true),
            data(None, false),
        ] {
            assert_eq!(
                shown(&d, 0).map(|i| i.0).as_deref(),
                Some("Design · in 8 min")
            );
        }
        // The link follows the meeting, not the words on the pill.
        assert_eq!(deck.meeting_link(0), Some(link));
        assert_eq!(deck.meeting_link(480_000), Some(link));
        assert_eq!(deck.meeting_link(484_000), None);
        deck.meetings(vec![(480_000, "Design".into(), None)]);
        assert_eq!(deck.meeting_link(0), None);
    }
    #[test]
    fn a_shut_down_says_what_it_cuts_off() {
        let load = |finished| glass_sys::live::Download {
            key: "private-key".into(),
            name: "private.pdf".into(),
            source: "Browser",
            done: 1,
            total: 2,
            speed: 0.,
            finished,
        };
        let line = |s| {
            let mut deck = Deck::default();
            deck.live(s, 0);
            deck.cut_off()
        };
        use glass_sys::live::{Copying, Snapshot};
        assert_eq!(line(Snapshot::default()), "");
        let one = |finished| Snapshot {
            downloads: vec![load(finished)],
            ..Default::default()
        };
        assert_eq!(line(one(true)), "", "already there");
        assert_eq!(line(one(false)), "1 download");
        assert_eq!(
            line(Snapshot {
                downloads: vec![load(false), load(true), load(false)],
                call: Some(glass_sys::live::Call {
                    app: "private".into(),
                    since: std::time::Instant::now(),
                    muted: false,
                }),
                copy: Some(Copying {
                    jobs: 1,
                    percent: None,
                }),
                recording: Some(std::time::Instant::now()),
                ..Default::default()
            }),
            "2 downloads · call · 1 file copy · recording"
        );
    }
    #[test]
    fn presenting_keeps_names_off_the_island() {
        let mut deck = Deck::fixture(&[Music, Copied, Shelf, Download, Charging], 0);
        deck.meetings(vec![(480_000, "Private plan".into(), None)]);
        let shown = |presenting| {
            let d = Data {
                presenting,
                ..Data::fixture(true)
            };
            let mut all: Vec<_> = deck
                .ordered(&Options::default(), &d, 0)
                .into_iter()
                .map(|i| (i.kind.name(), i.label))
                .collect();
            all.sort();
            all
        };
        let kinds = |all: &[(&'static str, String)]| all.iter().map(|i| i.0).collect::<Vec<_>>();
        let open = shown(false);
        let shut = shown(true);
        assert!(open.iter().any(|i| i.1.contains("Private")));
        assert_eq!(kinds(&shut), ["calendar", "charging", "music"]);
        assert_eq!(shut[0].1, "Meeting · in 8 min");
        assert_eq!(kinds(&open).len(), kinds(&shut).len() + 3);
    }
    #[test]
    fn presenting_keeps_the_call_and_friday_words_off_the_island() {
        use crate::friday::Event;
        let options = Options::from_values(&[("friday_captions".into(), "1".into())].into());
        let shows = |deck: &Deck, presenting, words: &str| {
            let d = Data {
                presenting,
                ..Data::default()
            };
            let items = deck.ordered(&options, &d, 10);
            assert_eq!(items.len(), 1);
            items[0].label.contains(words)
        };
        let mut call = Deck::default();
        call.live(
            glass_sys::live::Snapshot {
                call: Some(glass_sys::live::Call {
                    app: "Dr Smith".into(),
                    since: std::time::Instant::now(),
                    muted: false,
                }),
                ..Default::default()
            },
            0,
        );
        assert!(shows(&call, false, "Dr Smith") && !shows(&call, true, "Dr Smith"));
        assert!(shows(&call, true, "Call · "));
        let mut deck = Deck::default();
        deck.friday(Event::Hint("Dr Smith".into()), 0);
        assert!(shows(&deck, false, "Dr Smith") && !shows(&deck, true, "Dr Smith"));
        deck.friday(Event::Woke(1), 1);
        deck.friday(Event::Heard(1, "Dr Smith".into()), 2);
        assert!(shows(&deck, false, "Dr Smith") && !shows(&deck, true, "Dr Smith"));
        deck.friday(Event::Reply(1, "Dr Smith".into()), 3);
        deck.friday(Event::Speaking(1), 4);
        assert!(shows(&deck, false, "Dr Smith") && !shows(&deck, true, "Dr Smith"));
    }
    #[test]
    fn only_a_finished_download_can_be_dragged_out() {
        let deck = |finished| {
            let mut deck = Deck::default();
            deck.live(
                glass_sys::live::Snapshot {
                    downloads: vec![glass_sys::live::Download {
                        key: r"C:\x\essay.pdf".into(),
                        name: "essay.pdf".into(),
                        source: "Browser",
                        done: 1,
                        total: 1,
                        speed: 0.,
                        finished,
                    }],
                    ..Default::default()
                },
                0,
            );
            let item = deck.item(Download, &Data::default(), 0).expect("download");
            (deck, item)
        };
        let (done, item) = deck(true);
        assert_eq!(done.drag_file(&item, -6, 0), Some(r"C:\x\essay.pdf".into()));
        assert_eq!(done.drag_file(&item, 4, -4), None);
        let (running, item) = deck(false);
        assert_eq!(running.drag_file(&item, 60, 0), None);
    }
    #[test]
    fn requests_start_timers_and_ring_once() {
        use glass_sys::live::Request;
        let d = Data::default();
        let mut deck = Deck::default();
        deck.request(Request::Timer(2), 0);
        assert_eq!(deck.item(Timer, &d, 0).expect("timer").label, "0:02");
        assert_eq!(deck.timer_end(500), Some(2000));
        assert!(!deck.timer_rang(1999));
        assert!(deck.timer_rang(2000), "the alert");
        assert!(!deck.timer_rang(2500), "once");
        assert_eq!(deck.timer_end(2500), None);
        assert_eq!(
            deck.item(Timer, &d, 2500).expect("done").label,
            "Timer done"
        );
        // A new request replaces it and can ring again.
        deck.request(Request::Timer(1), 3000);
        assert!(deck.timer_rang(4000));
        // Right-click: running +1 min, paused or stopwatch: gone.
        deck.request(Request::Timer(60), 5000);
        deck.context(Timer, 5000);
        assert_eq!(deck.item(Timer, &d, 5000).expect("timer").label, "2:00");
        deck.tap(Timer, 6000);
        deck.context(Timer, 6000);
        assert!(deck.item(Timer, &d, 6000).is_none());
        deck.request(Request::Stopwatch, 0);
        deck.tap(Stopwatch, 3000);
        // An eye break: 20 s, over in one tap, and the running timer is untouched.
        deck.request(Request::Timer(60), 8000);
        deck.request(Request::EyeBreak, 8000);
        let shows = |deck: &Deck, now| {
            deck.ordered(&Options::default(), &Data::default(), now)
                .iter()
                .any(|i| i.kind == Notice)
        };
        assert!(shows(&deck, 27_999) && !shows(&deck, 28_000));
        assert_eq!(deck.timer_end(8000), Some(68_000));
        deck.request(Request::EyeBreak, 8000);
        deck.tap(Notice, 8001);
        assert!(!shows(&deck, 8001));
        deck.request(Request::Stopwatch, 9000);
        assert_eq!(deck.item(Stopwatch, &d, 10000).expect("lap").label, "0:04");
        deck.context(Stopwatch, 10000);
        assert!(deck.item(Stopwatch, &d, 10000).is_none());
    }
    #[test]
    fn the_shelf_card_never_asks_the_disk_again() -> std::io::Result<()> {
        let dir = std::env::temp_dir().join(format!("glass-shelf-{}", std::process::id()));
        std::fs::create_dir_all(&dir)?;
        let mut deck = Deck::default();
        deck.shelve(vec![dir.clone()], 0);
        std::fs::remove_dir(&dir)?;
        assert_eq!(deck.shelf_rows(1), [(dir.as_path(), true, 0)]);
        Ok(())
    }
    #[test]
    fn a_missing_file_leaves_the_shelf() {
        let mut deck = Deck::default();
        deck.shelve(vec![r"C:\a.txt".into(), r"C:\b.txt".into()], 0);
        assert!(!deck.drop_missing(&[r"C:\c.txt".into()]));
        assert!(deck.drop_missing(&[r"C:\a.txt".into()]));
        let pill = deck.item(Shelf, &Data::default(), 0).expect("pill");
        assert_eq!(pill.label, "1 file");
    }
    #[test]
    fn shelf_keeps_dropped_files_for_a_day() {
        use std::path::Path;
        let d = Data::default();
        let mut deck = Deck::default();
        assert!(deck.item(Shelf, &d, 0).is_none());
        deck.shelve(vec![r"C:\a.txt".into(), "relative.txt".into()], 0);
        assert_eq!(deck.item(Shelf, &d, 0).expect("pill").label, "1 file");
        assert_eq!(deck.ordered(&Options::default(), &d, 0)[0].kind, Shelf);
        // The same file again (any case) starts its day again; a new one goes last.
        deck.shelve(vec![r"c:\A.TXT".into(), r"D:\b".into()], 1000);
        assert_eq!(
            deck.shelf(1000),
            [Path::new(r"C:\a.txt"), Path::new(r"D:\b")]
        );
        assert_eq!(deck.item(Shelf, &d, 1000).expect("pill").label, "2 files");
        assert_eq!(deck.next(6000), Some(1000 + SHELF_MS), "woken when it ends");
        assert!(deck.shelf(1000 + SHELF_MS).is_empty(), "gone after a day");
        // x (or a drop somewhere) takes one row; Clear the rest.
        assert!(deck.unshelve(Some(0), 1000));
        assert_eq!(deck.shelf(1000), [Path::new(r"D:\b")]);
        assert!(deck.unshelve(Some(5), 1000), "a stale row changes nothing");
        assert!(!deck.unshelve(None, 1000));
        assert!(deck.item(Shelf, &d, 1000).is_none());
    }
    #[test]
    fn files_held_over_the_bar_bring_the_shelf_forward_until_they_leave() {
        let (mut deck, o, d) = (Deck::default(), Options::default(), Data::fixture(true));
        deck.start_timer(5, 0);
        assert!(deck.hold_files(true) && !deck.hold_files(true));
        let front = |deck: &Deck, d: &Data| deck.ordered(&o, d, 0)[0].label.clone();
        assert_eq!(front(&deck, &d), "Drop to keep here");
        let shown = Data {
            presenting: true,
            ..Data::fixture(true)
        };
        assert_eq!(front(&deck, &shown), "Drop to keep here", "names nothing");
        // Switched off, nothing is promised.
        let off = Options::from_values(&[("live_shelf".into(), "0".into())].into());
        assert!(deck.ordered(&off, &d, 0).iter().all(|i| i.kind != Shelf));
        assert!(deck.hold_files(false));
        assert!(deck.ordered(&o, &d, 0).iter().all(|i| i.kind != Shelf));
    }
    #[test]
    fn a_shelf_row_keeps_its_number_when_another_goes() {
        let mut deck = Deck::default();
        deck.shelve(vec![r"C:\a".into(), r"C:\b".into(), r"C:\c".into()], 0);
        deck.unshelve(Some(0), 0);
        deck.shelve(vec![r"C:\d".into()], 0);
        deck.shelve(vec![r"C:\e".into()], 0);
        let rows: Vec<_> = deck.shelf_rows(0).iter().map(|r| r.2).collect();
        assert_eq!(rows, [1, 2, 3, 4], "and no number comes twice");
    }
    #[test]
    fn focus_feedback_respects_the_live_switch_and_expires() {
        let mut deck = Deck::default();
        let data = Data::default();
        deck.focus_changed("Work", 100);
        assert_eq!(
            deck.ordered(&Options::default(), &data, 101)[0].label,
            "Work"
        );
        let off = Options::from_values(&BTreeMap::from([("live_focus".into(), "0".into())]));
        assert!(
            deck.ordered(&off, &data, 101)
                .iter()
                .all(|i| i.kind != Focus)
        );
        // Over a playing song: the word for two seconds, the song beside it, then the song.
        let song = Data::fixture(true);
        let shown = |now| -> Vec<Kind> {
            let items = deck.ordered(&Options::default(), &song, now);
            items.iter().map(|i| i.kind).collect()
        };
        assert_eq!(shown(101), [Focus, Music]);
        assert_eq!(shown(2100), [Music]);
        deck.focus_changed("Focus off", 300);
        assert_eq!(
            deck.ordered(&Options::default(), &data, 301)[0].label,
            "Focus off"
        );
        assert!(deck.item(Focus, &data, 2300).is_none());
    }
    #[test]
    fn paste_undo_expires_and_never_merges_with_ipc() {
        use glass_sys::live::{Confirm, PasteUndo, Request};
        let mut deck = Deck::default();
        let copied = |paste| {
            Request::Confirm(Confirm {
                what: "copied".into(),
                count: 1,
                paste,
                ..Default::default()
            })
        };
        deck.request(copied(None), 0);
        deck.request(copied(Some(PasteUndo::new(|| {}))), 5);
        assert_eq!(deck.confirm.as_ref().expect("confirmation").0.count, 1);
        assert!(!deck.desktop_confirmation());
        assert!(
            deck.item(Undo, &Data::default(), 6)
                .expect("undo pill")
                .label
                .ends_with("Undo")
        );
        assert!(deck.clone().take_paste(5 + CONFIRM_MS).is_none());
        assert!(deck.clone().take_paste(6).is_some());
        deck.request(copied(None), 7);
        assert!(deck.desktop_confirmation());
        assert!(deck.take_paste(8).is_none());
    }
    #[test]
    fn confirmations_merge_and_undo() {
        use glass_sys::live::{Confirm, Request};
        let d = Data::default();
        let mut deck = Deck::default();
        let trash = |n: u32, p: &str, since: i64| {
            Request::Confirm(Confirm {
                paste: None,
                what: "trash".into(),
                count: n,
                undo: vec![p.into()],
                since,
            })
        };
        deck.request(trash(1, r"C:", 50), 0);
        deck.request(trash(2, r"C:", 40), 1000);
        let item = deck.item(Undo, &d, 1000).expect("pill");
        assert_eq!(item.label, "Moved 3 items to the Trash · Undo");
        assert_eq!(deck.ordered(&Options::default(), &d, 1000)[0].kind, Undo);
        assert!(deck.item(Undo, &d, 4000).is_none(), "3 s after the last");
        let mut expired = deck.clone();
        assert!(!expired.expire_confirmation(3999));
        assert!(expired.expire_confirmation(4000));
        assert!(expired.undo().is_none());
        let (paths, since) = deck.undo().expect("undo");
        assert_eq!((paths.len(), since), (2, 40));
        assert!(deck.undo().is_none());
        deck.request(
            Request::Confirm(Confirm {
                paste: None,
                what: "shot".into(),
                count: 1,
                undo: vec![r"C:\s.png".into()],
                since: 1,
            }),
            0,
        );
        assert_eq!(
            deck.item(Undo, &d, 0).expect("shot").label,
            "Screenshot moved to the Trash · Undo"
        );
        deck.request(
            Request::Confirm(Confirm {
                what: "copied".into(),
                count: 3,
                ..Default::default()
            }),
            0,
        );
        assert_eq!(
            deck.item(Undo, &d, 0).expect("copy").label,
            "Copied 3 items to the desktop"
        );
        assert!(deck.undo().is_none(), "nothing to put back");
    }
    #[test]
    fn copied_recording_and_played_from_live_sources() {
        let d = Data::default();
        let mut deck = Deck::default();
        let mut s = glass_sys::live::Snapshot {
            copied: Some((1, "\u{201c}hi\u{201d}".into())),
            ..Default::default()
        };
        deck.live(s.clone(), 0);
        assert_eq!(
            deck.item(Copied, &d, 100).expect("copied").label,
            "Copied · \u{201c}hi\u{201d}"
        );
        assert!(deck.item(Copied, &d, 1500).is_none());
        deck.live(s.clone(), 2000);
        assert!(deck.item(Copied, &d, 2000).is_none(), "same copy: no news");
        s.recording = Some(std::time::Instant::now());
        deck.live(s.clone(), 3000);
        assert!(
            deck.item(Recording, &d, 3000)
                .expect("rec")
                .label
                .starts_with("Recording · 0:0")
        );
        s.recording = None;
        deck.live(s, 4000);
        assert_eq!(
            deck.item(Recording, &d, 4000).expect("saved").label,
            "Saved"
        );
        assert!(deck.item(Recording, &d, 7000).is_none());
        deck.game_ended("Short".into(), 119_000, 0);
        assert!(deck.item(Game, &d, 0).is_none(), "under 2 min");
        deck.game_ended("Elden Ring".into(), 130 * 60_000, 0);
        assert_eq!(
            deck.item(Game, &d, 0).expect("game").label,
            "Played 2 h 10 m · Elden Ring"
        );
        assert!(deck.item(Game, &d, PLAYED_MS).is_none());
        assert_eq!(played_text(45), "45 m");
        assert_eq!(played_text(120), "2 h");
    }
    #[test]
    fn idle_island_rain_alert_and_privacy_dots() {
        let mut d = Data::default();
        let values = |pairs: &[(&str, &str)]| {
            Options::from_values(
                &pairs
                    .iter()
                    .map(|(k, v)| (k.to_string(), v.to_string()))
                    .collect(),
            )
        };
        let weather = |rain| glass_sys::live::Weather {
            temp: 12,
            code: 3,
            rain,
        };
        // Hide (default): an empty island stays empty; Date: V1's "ddd d MMM".
        assert!(
            Deck::default()
                .ordered(&Options::default(), &d, 0)
                .is_empty()
        );
        let date = idle_item(IdleLook::Date, None, [0, 20, 12], 12).expect("date");
        assert_eq!((date.kind, date.label.as_str()), (Idle, "Sun 20 Dec"));
        // Weather: nothing until a report is in.
        let o = values(&[("bar_idle", "weather")]);
        let mut deck = Deck::default();
        assert!(deck.ordered(&o, &d, 0).is_empty());
        let mut s = glass_sys::live::Snapshot {
            weather: Some(weather(None)),
            ..Default::default()
        };
        deck.live(s.clone(), 0);
        assert_eq!(deck.ordered(&o, &d, 0)[0].label, "12°  Overcast");
        // A new spell is told once for 8 s and takes the front; the same spell is not told again.
        s.weather = Some(weather(Some((1, 23))));
        deck.live(s.clone(), 100);
        let front = &deck.ordered(&o, &d, 100)[0];
        assert_eq!(
            (front.kind, front.label.as_str()),
            (Rain, "Rain starting in ~25 min")
        );
        assert!(deck.item(Rain, &d, 99 + RAIN_MS).is_some());
        assert!(deck.item(Rain, &d, 100 + RAIN_MS).is_none());
        assert_eq!(deck.next(4100), Some(100 + RAIN_MS));
        s.weather = Some(weather(Some((1, 10))));
        deck.live(s.clone(), 200);
        assert_eq!(deck.ordered(&o, &d, 100 + RAIN_MS)[0].kind, Idle);
        assert!(!values(&[("live_rain", "0")]).enabled(Rain));
        // Privacy dots ride on the front item only, and only with live_privacy on.
        d.mic = true;
        d.camera = true;
        let mut deck = Deck::preview("timer.download", 0);
        let items = deck.ordered(&Options::default(), &d, 0);
        assert_eq!((items[0].dots, items[1].dots), (3, 0));
        d.mic_muted = true;
        assert_eq!(deck.ordered(&Options::default(), &d, 0)[0].dots, 2);
        let off = values(&[("live_privacy", "0")]);
        assert_eq!(deck.ordered(&off, &d, 0)[0].dots, 0);
        deck.news(Idle, 0);
    }
    /// Off-screen pictures of the idle island, the rain alert and the privacy dots (light and
    /// dark, 100 and 200 %): `G5_PICTURES=<dir> cargo test -p bar --lib -- --ignored g5_pictures`.
    #[test]
    #[ignore = "writes pictures"]
    fn g5_pictures() -> Result<(), Box<dyn std::error::Error>> {
        use glass_ui::{Node, Paint, Ui};
        let Some(dir) = std::env::var_os("G5_PICTURES").map(std::path::PathBuf::from) else {
            return Ok(());
        };
        std::fs::create_dir_all(&dir)?;
        let ui = Ui::new()?;
        let now = 100_000;
        let weather = |rain| glass_sys::live::Weather {
            temp: 12,
            code: 61,
            rain,
        };
        let live = |w| {
            let mut deck = Deck::default();
            deck.live(
                glass_sys::live::Snapshot {
                    weather: Some(w),
                    ..Default::default()
                },
                now,
            );
            deck
        };
        let mut rain = live(weather(None));
        rain.live(
            glass_sys::live::Snapshot {
                weather: Some(weather(Some((1, 23)))),
                ..Default::default()
            },
            now,
        );
        let cases: [(&str, &str, Deck, bool); 4] = [
            ("idle-date", "date", Deck::default(), false),
            ("idle-weather", "weather", live(weather(None)), false),
            ("rain-alert", "hide", rain, false),
            ("privacy-dots", "hide", Deck::preview("timer", now), true),
        ];
        let mut n = 0;
        for (name, idle, deck, dots) in &cases {
            for (look, looks) in [("dark", 0), ("light", crate::LIGHT)] {
                let mut s = crate::Settings {
                    looks,
                    ..crate::Settings::default()
                };
                s.options.insert("bar_idle".into(), (*idle).into());
                s.live = Options::from_values(&s.options);
                s.live.light = looks != 0;
                let mut d = crate::Data::fixture(false);
                d.playing = false;
                (d.mic, d.camera) = (*dots, *dots);
                let h = crate::Interaction {
                    activities: deck.clone(),
                    ..Default::default()
                };
                let (_, tree) =
                    crate::draw::render(&ui, 1440, &s, &d, crate::Time::SAMPLE, &h, now)?;
                let (w, ht) = tree.size();
                let root = Node::leaf(w, ht, Paint::Empty)?
                    .with_children(vec![(0, 0, crate::draw::wallpaper(w, ht)?), (0, 0, tree)])?;
                for scale in [100, 200] {
                    glass_ui::diagnostics::png(
                        &dir.join(format!("island-{name}-{look}-{scale}.png")),
                        (w * scale + 50) / 100,
                        (ht * scale + 50) / 100,
                        ui.offscreen(&root, scale)?,
                    )?;
                    n += 1;
                }
            }
        }
        // The bar's status icons: battery styles, Bluetooth badge, sound bars, muted mic.
        let styles: [(&str, &[(&str, &str)]); 5] = [
            ("battery-segments", &[]),
            ("battery-outline", &[("bar_battery_style", "outline")]),
            ("battery-solid", &[("bar_battery_style", "solid")]),
            ("battery-slim", &[("bar_battery_style", "slim")]),
            (
                "icons-badge-bars-muted",
                &[("bar_icon_bt", "badge"), ("bar_icon_sound", "bars")],
            ),
        ];
        for (name, pairs) in styles {
            for (look, light) in [("dark", "0"), ("light", "1")] {
                let mut values: std::collections::BTreeMap<String, String> = pairs
                    .iter()
                    .map(|(k, v)| (k.to_string(), v.to_string()))
                    .collect();
                values.insert("bar_light".into(), light.into());
                let s = crate::config::settings(values);
                let mut d = crate::Data::fixture(false);
                d.mic_muted = name.ends_with("muted");
                d.volume = Some(50);
                let (_, tree) = crate::draw::render(
                    &ui,
                    1440,
                    &s,
                    &d,
                    crate::Time::SAMPLE,
                    &crate::Interaction::default(),
                    now,
                )?;
                let (w, ht) = tree.size();
                let root = Node::leaf(w, ht, Paint::Empty)?
                    .with_children(vec![(0, 0, crate::draw::wallpaper(w, ht)?), (0, 0, tree)])?;
                for scale in [100, 200] {
                    glass_ui::diagnostics::png(
                        &dir.join(format!("bar-{name}-{look}-{scale}.png")),
                        (w * scale + 50) / 100,
                        (ht * scale + 50) / 100,
                        ui.offscreen(&root, scale)?,
                    )?;
                    n += 1;
                }
            }
        }
        assert_eq!(n, 36);
        Ok(())
    }
    #[test]
    fn events_expire_without_idle_ticks() {
        let d = Data::default();
        let mut deck = Deck::fixture(&[Focus, Charging, Calendar], 0);
        assert_eq!(deck.next(0), Some(2000));
        assert_eq!(deck.next(2000), Some(4000));
        assert_eq!(deck.next(4000), Some(60000));
        assert_eq!(
            deck.item(Calendar, &d, 240000).expect("meeting").label,
            "Meeting · Now"
        );
        assert_eq!(deck.next(244000), None);
        deck.start_stopwatch(300000);
        deck.tap(Stopwatch, 366000);
        assert_eq!(
            deck.item(Stopwatch, &d, 900000).expect("stopwatch").label,
            "1:06 · Paused"
        );
        assert_eq!(deck.next(900000), None);
    }
    #[test]
    fn fixtures_are_explicit_and_expire_on_time() {
        let d = Data::default();
        let o = Options::default();
        assert!(Deck::default().ordered(&o, &d, 0).is_empty());
        let deck = Deck::preview(
            "download.copy.earbuds.bluetooth.vpn.hotspot.copied.shelf",
            40,
        );
        for (elapsed, n) in [(0, 8), (1499, 8), (1500, 7), (5000, 6), (86400000, 5)] {
            assert_eq!(deck.ordered(&o, &d, 40 + elapsed).len(), n);
        }
        assert_eq!(deck.next(40), Some(1540));
        assert_eq!(deck.next(86400040), None);
        let deck = Deck::preview("call.timer9", 50);
        assert_eq!(deck.next(50), Some(1050));
        assert_eq!(
            deck.item(Call, &d, 6050).expect("call").label,
            "Call · 0:06"
        );
        assert_eq!(deck.item(Timer, &d, 6050).expect("timer").label, "0:03");
    }
    #[test]
    fn priority_override_moment_pick_and_urgent_timer() {
        let d = Data::fixture(true);
        let o = Options::default();
        let mut deck = Deck::preview("call.timer15.music.download", 0);
        let front = |deck: &Deck, t| deck.ordered(&o, &d, t)[0].kind;
        assert_eq!(front(&deck, 0), Call);
        deck.news(Download, 10);
        assert_eq!(front(&deck, 4009), Download);
        assert_eq!(front(&deck, 4010), Call);
        deck.pick(Music);
        assert_eq!(front(&deck, 4999), Music);
        deck.news(Download, 5000);
        assert_eq!(front(&deck, 5000), Timer);
        assert_eq!(front(&deck, 15000), Music);
        deck.tap(Timer, 15010);
        assert_eq!(front(&deck, 15010), Music);
    }
    #[test]
    fn wheel_cycles_through_all_items() {
        let d = Data::default();
        let o = Options::default();
        let mut deck = Deck::preview("download.call.timer14", 0);
        for expected in [Call, Timer, Download, Call] {
            let items = deck.ordered(&o, &d, 0);
            assert_eq!(items[0].kind, expected);
            deck.rotate(&items, -120);
        }
        assert_eq!(deck.ordered(&o, &d, 4000)[0].kind, Timer);
        assert_eq!(
            Deck::preview("timer0.download", 0).ordered(&o, &d, 0)[0].kind,
            Timer
        );
    }
    #[test]
    fn owner_order_disables_and_paused_song() {
        let mut d = Data::fixture(true);
        let mut deck = Deck::preview("call.download.copy.music.vpn", 0);
        let o = Options::from_values(&BTreeMap::from([
            ("live_order".into(), "music,bad,download,download".into()),
            ("live_call".into(), "0".into()),
        ]));
        assert_eq!(deck.ordered(&o, &d, 0)[0].kind, Music);
        deck.news(Copy, 10);
        d.playing = false;
        let line: Vec<_> = deck
            .ordered(&o, &d, 4500)
            .iter()
            .map(|item| item.kind)
            .collect();
        assert_eq!(line, [Copy, Download, Vpn, Music]);
    }
    #[test]
    fn toast_replaces_expires_and_respects_owner() {
        let mut deck = Deck::default();
        let d = Data::default();
        let mut new = Data {
            toast: Some(Change::MicMuted(true)),
            ..Default::default()
        };
        let o = Options::default();
        deck.update(&d, &new, 0);
        deck.update(&d, &new, 700);
        assert_eq!(deck.next(700), Some(1500));
        assert_eq!(deck.toast(&o, 1499).expect("mic").label, "Mic muted");
        new.toast = Some(Change::Plugged(true, None));
        deck.update(&d, &new, 1499);
        assert_eq!(deck.toast(&o, 1500).expect("power").label, "Plugged in");
        assert!(deck.toast(&o, 2999).is_none());
        assert_eq!(deck.next(2999), None);
        new.ghelper_running = true;
        new.toast = Some(Change::Camera(false));
        deck.update(&d, &new, 3000);
        assert!(deck.toast(&o, 3000).is_none());
        let mut v = BTreeMap::from([("toast_owner".into(), "glass".into())]);
        assert_eq!(
            deck.toast(&Options::from_values(&v), 3000)
                .expect("camera")
                .label,
            "Camera off"
        );
        v.insert("toast_camera".into(), "0".into());
        assert!(deck.toast(&Options::from_values(&v), 3000).is_none());
    }
    #[test]
    fn charger_shows_once_and_does_not_replay_after_fullscreen() {
        let mut deck = Deck::default();
        let o = Options::default();
        let d = Data {
            toast: Some(Change::Plugged(true, Some(64))),
            charging: true,
            battery: Some(64),
            ..Default::default()
        };
        deck.update(&Data::default(), &d, 0);
        assert!(deck.ordered(&o, &d, 0).is_empty());
        assert_eq!(
            deck.toast(&o, 0).expect("charger").label,
            "Plugged in · 64%"
        );
        deck.update(&d, &d, 1501);
        assert!(deck.toast(&o, 1501).is_none());
        assert_eq!(deck.ordered(&o, &d, 1501)[0].kind, Charging);
        deck.quiet();
        assert!(deck.ordered(&o, &d, 1502).is_empty());
        assert_eq!(deck.next(1502), None);
    }
    #[test]
    fn all_toast_filters_match() {
        use Change::*;
        let changes = [
            MicMuted(false),
            Plugged(true, Some(64)),
            Mode(1),
            Keyboard(2),
            Touchpad(false),
            Camera(false),
            FnLock(true),
            Gpu(0),
            ChargeLimit(80),
        ];
        for (i, change) in changes.into_iter().enumerate() {
            assert_eq!(toast_index(change), i);
            assert!(!toast_item(change).label.is_empty());
        }
    }
    #[test]
    fn settings_fall_back_to_group_and_clamp() {
        let mut v = BTreeMap::from([
            ("live_timer".into(), "0".into()),
            ("live_glow".into(), "99".into()),
            ("live_tint".into(), "-3".into()),
        ]);
        let o = Options::from_values(&v);
        assert!(!o.enabled(Stopwatch));
        assert_eq!((o.glow, o.tint), (28, 0));
        v.insert("live_stopwatch".into(), "1".into());
        assert!(Options::from_values(&v).enabled(Stopwatch));
    }
}

#[test]
fn adding_to_expired_timer_keeps_whole_seconds() {
    let mut deck = Deck::default();
    deck.start_timer(1, 0);
    deck.add_minute(1499);
    assert_eq!(deck.timer.as_ref().map(|t| t.1), Some(61_000));
}
#[test]
fn split_hint_borrows_music_slot_and_returns_it() {
    use crate::friday::Event;
    use Kind::*;
    let options = Options::from_values(&[("friday_look".into(), "split".into())].into());
    let data = Data {
        title: "x".into(),
        playing: true,
        ..Default::default()
    };
    let mut deck = Deck::default();
    deck.friday(Event::Hint("Status".into()), 100);
    let kinds = |d: &Deck, now| {
        d.ordered(&options, &data, now)
            .into_iter()
            .map(|i| i.kind)
            .collect::<Vec<_>>()
    };
    assert_eq!(kinds(&deck, 101), [Friday, Music]);
    deck.pinned = Some(Music);
    assert_eq!(kinds(&deck, 102), [Music, Friday]);
    deck.pinned = None;
    assert_eq!(kinds(&deck, 8100), [Music]);
}
#[test]
fn friday_hints_show_only_without_a_session() {
    use crate::friday::{Event, Phase};
    let (d, o) = (Data::default(), Options::default());
    let shown = |deck: &Deck, now| {
        deck.item(Friday, &d, now)
            .map(|i| (i.label, i.friday == Some(Phase::Hint)))
    };
    let mut deck = Deck::default();
    assert!(deck.friday(Event::Hint("Meeting started".into()), 100));
    assert_eq!(shown(&deck, 100), Some(("Meeting started".into(), true)));
    // It leaves after 8 s, and the bar wakes for that.
    assert_eq!(deck.next(100), Some(8100));
    assert!(shown(&deck, 8100).is_none() && deck.ordered(&o, &d, 8100).is_empty());
    // A session takes the island and drops the hint; a hint never covers a session.
    deck.friday(Event::Hint("x".into()), 9000);
    deck.friday(Event::Woke(1), 9001);
    assert!(!deck.friday(Event::Hint("y".into()), 9002));
    assert_eq!(shown(&deck, 9003).map(|s| s.1), Some(false));
    deck.friday(Event::Done(1), 9004);
    assert!(shown(&deck, 9005).is_none());
    // A click sends nothing and dismisses it.
    deck.friday(Event::Hint("z".into()), 9006);
    assert_eq!(deck.friday_tap(), None);
    assert!(shown(&deck, 9007).is_none());
}
#[test]
fn friday_key_stops_her_and_offline_always_shows() {
    use crate::friday::{Command, Event, Phase, Reason};
    let d = Data::default();
    // F13 with nothing on the island wakes her; while she is there it stops her.
    let mut deck = Deck::default();
    assert_eq!(deck.friday_key(), Command::Press);
    deck.friday(Event::Woke(3), 0);
    assert_eq!(deck.friday_key(), Command::Cancel(3));
    assert!(deck.friday_now().is_none());
    // Down is not a session to stop: F13 tries again and keeps the reason showing.
    deck.friday(Event::Woke(4), 0);
    deck.friday(Event::Down(Reason::Offline), 0);
    assert_eq!(deck.friday_key(), Command::Press);
    assert_eq!(deck.friday_now().map(|f| f.phase), Some(Phase::Down));
    // Unheard with a session: Offline on the island.
    let mut deck = Deck::default();
    deck.friday(Event::Woke(5), 0);
    assert!(deck.friday_unheard(Command::Press, 10));
    assert_eq!(deck.friday_now().map(|f| f.phase), Some(Phase::Down));
    // Unheard press on an empty island: a hint, not silence. A lost Cancel shows nothing.
    let mut deck = Deck::default();
    assert!(!deck.friday_unheard(Command::Cancel(1), 10));
    assert!(deck.item(Friday, &d, 10).is_none());
    assert!(deck.friday_unheard(Command::Press, 10));
    let item = deck.item(Friday, &d, 10);
    assert_eq!(
        item.map(|i| (i.label, i.friday)),
        Some(("FRIDAY is offline".into(), Some(Phase::Hint)))
    );
}
#[test]
fn live_sources_show_and_clear() {
    use glass_sys::live::{Call as C, Copying, Download as D, Earbuds as E, Snapshot};
    let d = Data::default();
    let o = Options::default();
    let mut deck = Deck::default();
    let since = std::time::Instant::now() - std::time::Duration::from_secs(65);
    let dl = |name: &str, done, total, speed, finished| D {
        key: name.into(),
        name: name.into(),
        source: "Browser",
        done,
        total,
        speed,
        finished,
    };
    deck.live(
        Snapshot {
            call: Some(C {
                app: "Discord".into(),
                since,
                muted: true,
            }),
            copy: Some(Copying {
                jobs: 2,
                percent: Some(40),
            }),
            downloads: vec![dl("a.zip", 2 * 1048576, 0, 1048576., false)],
            vpn: Some("NordLynx".into()),
            hotspot: Some(1),
            earbuds: Some(E {
                name: "WH-1000XM5".into(),
                level: Some(15),
            }),
            connected: 1,
            ..Default::default()
        },
        100_000,
    );
    let label = |deck: &Deck, k| deck.item(k, &d, 100_000).map(|i| i.label);
    assert_eq!(
        label(&deck, Call).as_deref(),
        Some("Discord · 1:05 · Muted")
    );
    assert_eq!(label(&deck, Copy).as_deref(), Some("Copying 2 jobs · 40%"));
    assert_eq!(
        label(&deck, Download).as_deref(),
        Some("a.zip · 2 MB · 1 MB/s")
    );
    assert_eq!(label(&deck, Vpn).as_deref(), Some("VPN · NordLynx"));
    assert_eq!(label(&deck, Hotspot).as_deref(), Some("Hotspot · 1 device"));
    assert_eq!(label(&deck, Earbuds).as_deref(), Some("WH-1000XM5 · 15%"));
    assert_eq!(label(&deck, Bluetooth).as_deref(), Some("WH-1000XM5 · 15%"));
    assert!(deck.item(Bluetooth, &d, 105_000).is_none());
    // The call is first (owner order) and ticks each second.
    assert_eq!(deck.ordered(&o, &d, 100_000)[0].kind, Call);
    assert!(
        deck.next(100_000)
            .is_some_and(|t| (100_001..=101_000).contains(&t))
    );
    // Two downloads running: combined; then one done.
    deck.live(
        Snapshot {
            downloads: vec![
                dl("a.zip", 500, 1000, 100., false),
                dl("b.iso", 500, 1000, 100., false),
            ],
            ..Default::default()
        },
        110_000,
    );
    assert_eq!(
        deck.item(Download, &d, 110_000).map(|i| i.label).as_deref(),
        Some("2 files · 50% · 200 B/s · less than a minute left")
    );
    deck.live(
        Snapshot {
            downloads: vec![dl("a.zip", 1000, 1000, 0., true)],
            ..Default::default()
        },
        111_000,
    );
    assert_eq!(
        deck.item(Download, &d, 111_000).map(|i| i.label).as_deref(),
        Some("Done · a.zip")
    );
    // Everything ended: nothing left, no ticking.
    deck.live(Snapshot::default(), 120_000);
    assert!(deck.ordered(&o, &d, 120_000).is_empty());
    assert_eq!(deck.next(120_000), None);
}

#[test]
fn disabled_companion_overrides_visible_island() {
    let mut v = BTreeMap::from([("live_friday".into(), "1".into())]);
    assert!(Options::from_values(&v).enabled(Kind::Friday));
    v.insert("friday_on".into(), "0".into());
    assert!(!Options::from_values(&v).enabled(Kind::Friday));
}

#[test]
fn island_reply_requires_captions_and_speaking() {
    use crate::friday::Event;
    let mut deck = Deck::default();
    let show = Options::from_values(&[("friday_captions".into(), "1".into())].into());
    let label = |deck: &Deck, options: &Options| {
        deck.ordered(options, &Data::default(), 12)[0].label.clone()
    };
    deck.friday(Event::Woke(8), 1);
    deck.friday(Event::Speaking(8), 2);
    assert_eq!(label(&deck, &show), "Speaking…");
    deck.friday(Event::Reply(8, "One\nline".into()), 3);
    assert_eq!(label(&deck, &Options::default()), "Speaking…");
    assert_eq!(label(&deck, &show), "One line");
    deck.friday(Event::Thinking(8), 4);
    assert_eq!(label(&deck, &show), "Thinking…");
}

#[test]
fn island_call_mute_chooses_glyph_over_meter() -> std::result::Result<(), &'static str> {
    use glass_sys::live::{Call, Snapshot};
    let mut deck = Deck::default();
    let since = std::time::Instant::now();
    for (muted, app_muted) in [
        (false, false),
        (false, true),
        (true, true),
        (true, false),
        (false, true),
        (false, false),
    ] {
        deck.live(
            Snapshot {
                call: Some(Call {
                    app: "Meet".into(),
                    since,
                    muted,
                }),
                call_app_muted: app_muted,
                ..Default::default()
            },
            0,
        );
        let item = deck
            .item(Kind::Call, &Data::default(), 1)
            .ok_or("missing call")?;
        assert_eq!(deck.app_muted(), app_muted);
        assert_eq!(item.call_meter(), !muted);
        assert_eq!(item.glyph, if muted { '\u{ec54}' } else { '\u{e717}' });
        assert_eq!(
            deck.active_call().ok_or("missing active call")?.muted,
            muted
        );
        assert_eq!(deck.call_heading(), "Meet");
    }
    deck.live(Snapshot::default(), 2);
    assert!(deck.active_call().is_none());
    Ok(())
}
#[cfg(test)]
mod alive_tests {
    use super::*;
    fn front(deck: &Deck, now: u64) -> Option<String> {
        deck.ordered(&Options::default(), &Data::default(), now)
            .first()
            .map(|i| i.label.clone())
    }
    #[test]
    fn the_idle_island_shows_a_moon_at_night() {
        assert_eq!(sky_glyph(0, 12), '\u{e706}');
        assert_eq!(sky_glyph(0, 22), '\u{e708}');
        assert_eq!(sky_glyph(1, 5), '\u{e708}');
        assert_eq!(sky_glyph(3, 22), '\u{e753}', "cloud stays cloud");
    }
    #[test]
    fn internet_lost_and_back_is_told_once_each() {
        let mut deck = Deck::default();
        let mut s = glass_sys::live::Snapshot::default();
        deck.live(s.clone(), 100);
        assert_eq!(front(&deck, 100), None);
        s.internet = Some((1, false));
        deck.live(s.clone(), 1000);
        assert_eq!(front(&deck, 1000).as_deref(), Some("No internet"));
        assert_eq!(front(&deck, 5000), None, "it says it once and leaves");
        deck.live(s.clone(), 6000);
        assert_eq!(front(&deck, 6000), None, "the same news again");
        s.internet = Some((2, true));
        deck.live(s, 7000);
        assert_eq!(front(&deck, 7000).as_deref(), Some("Back online"));
    }
    #[test]
    fn the_rim_lights_once_for_plug_mode_and_bluetooth() {
        let mut deck = Deck::default();
        let was = Data {
            battery: Some(50),
            mode: Some(2),
            ..Default::default()
        };
        // The first real reading is not a change.
        deck.update(&Data::default(), &was, 0);
        assert_eq!(deck.rim(0), None);
        let mut now = was.clone();
        now.ac = true;
        deck.update(&was, &now, 1000);
        let plugged = deck.rim(1000).expect("plugged");
        assert_eq!(plugged.0, 0xff30d158);
        assert_eq!(deck.rim(2000), None);
        deck.update(&now, &was, 3000);
        assert_eq!(deck.rim(3000).map(|r| r.0), Some(0xffff9f0a));
        let mut mode = was.clone();
        mode.mode = Some(1);
        deck.update(&was, &mode, 5000);
        assert_eq!(deck.rim(5000).map(|r| r.0), Some(0xff64d2ff));
        let s = glass_sys::live::Snapshot {
            connected: 1,
            ..Default::default()
        };
        deck.live(s, 7000);
        let bt = deck.rim(7000).expect("bluetooth");
        assert_eq!(bt.0, 0xff0a84ff);
        assert_ne!(bt.1, plugged.1, "each lighting has its own number");
        assert_eq!(deck.next(7000), Some(8000), "one wake takes the layer away");
    }
    #[test]
    fn good_morning_counts_meetings_rain_and_battery() {
        let mut deck = Deck::default();
        let s = glass_sys::live::Snapshot {
            weather: Some(glass_sys::live::Weather {
                temp: 3,
                code: 3,
                rain: Some((1, 23)),
            }),
            ..Default::default()
        };
        deck.live(s, 0);
        // 08:00 now: meetings at 09:30 and 11:00, and one tomorrow.
        let minute = 8 * 60;
        deck.meetings(vec![
            (90 * 60_000 + 20_000, "Secret title".into(), None),
            (180 * 60_000 + 20_000, "Other".into(), None),
            (25 * 3_600_000, "Tomorrow".into(), None),
        ]);
        let d = Data {
            battery: Some(82),
            ..Default::default()
        };
        deck.greet(&d, minute, 20_000);
        assert_eq!(
            front(&deck, 20_000).as_deref(),
            Some("Good morning · 2 meetings from 09:30 · rain in 23 min · 82%")
        );
        deck.meetings(Vec::new());
        let mut quiet = Deck::default();
        quiet.greet(&Data::default(), 13 * 60, 0);
        assert_eq!(
            front(&quiet, 0).as_deref(),
            Some("Good afternoon · no meetings")
        );
        assert_eq!(front(&quiet, 8000), None);
    }
}
