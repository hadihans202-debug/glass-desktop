//! Event-driven island state. Times are monotonic milliseconds from preview start.
use crate::Data;
use glass_sys::system_toasts::Toast as Change;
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
    Toast,
    /// Settings > Island "Middle island when idle": the date or the weather on an empty island.
    /// Never ranked or timed: added after ordering, only when nothing else shows.
    Idle,
}
use Kind::*;
const ALL: &[Kind] = &[
    Music, Timer, Stopwatch, Charging, Battery, Focus, Calendar, Call, Download, Copy, Earbuds,
    Bluetooth, Shelf, Copied, Vpn, Hotspot, Friday, Recording, Game, Undo, Rain,
];
const DEFAULT_ORDER: &[&str] = &[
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
        let rank = |key: &str| order.iter().position(|&k| k == key);
        let mut ranks = [0; ALL.len()];
        for (i, &k) in ALL.iter().enumerate() {
            ranks[k as usize] = rank(k.priority()).unwrap_or(order.len() + i);
        }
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
}
impl Item {
    pub(super) fn call_meter(&self) -> bool {
        self.kind == Kind::Call && self.glyph == '\u{e717}'
    }
    fn new(
        kind: Kind,
        label: impl Into<String>,
        glyph: char,
        rgb: u32,
        progress: Option<f32>,
    ) -> Self {
        Self {
            kind,
            label: label.into(),
            glyph,
            color: 0xff000000 | rgb,
            progress,
            paused: false,
            countdown: None,
            friday: None,
            dots: 0,
        }
    }
}
/// The idle island's weather glyph: sun when clear, else a cloud.
fn sky_glyph(code: i32) -> char {
    if code <= 1 { '\u{e706}' } else { '\u{e753}' }
}
/// V1 NowBar idle: "Sun 20 Dec" (date) or "12°  Overcast" (weather; none until a report is in).
fn idle_item(
    idle: IdleLook,
    weather: Option<glass_sys::live::Weather>,
    date: [u16; 3],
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
                sky_glyph(w.code),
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
    timer: Option<(Clock, u64)>,
    timer_path: Option<std::path::PathBuf>,
    // Never forward pause, +1 or chime to a Windows-owned countdown.
    mirrored_timer: Option<(Clock, u64)>,
    watch: Option<Clock>,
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
    /// FRIDAY's hint text and when it leaves.
    hint: Option<(String, u64)>,
    /// Real sources (glass_sys::live): calls, copies, downloads, VPN, hotspot, earbuds.
    live: glass_sys::live::Snapshot,
    /// A Bluetooth audio device just connected: shown until then.
    connected_until: u64,
    /// Calendar meetings (start on this deck's clock, title), soonest first.
    meetings: Vec<(u64, String)>,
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
    shelf: Vec<(std::path::PathBuf, u64)>,
    /// "Rain starting in ~25 min" and until when it shows (V1: 8 s).
    rain: Option<(String, u64)>,
}
/// V1 NowBar.Rain: the alert shows 8 s.
const RAIN_MS: u64 = 8000;
/// V1: files leave the shelf after a day.
const SHELF_MS: u64 = 86_400_000;
/// V1: "Copied" 1.5 s, "Saved" 3 s, "Played" 15 s, a confirmation 3 s.
const COPIED_MS: u64 = 1500;
const SAVED_MS: u64 = 3000;
const PLAYED_MS: u64 = 15000;
const CONFIRM_MS: u64 = 3000;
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
            item.color = 0xff68c8ff;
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
        Some(crate::friday::Command::Cancel(id))
    }
    /// F13, as in V1: pressed again while she is on the island it stops her and clears the
    /// island; otherwise (nothing showing, or Down) it wakes her.
    pub fn friday_key(&mut self) -> crate::friday::Command {
        match self.friday.take() {
            Some(f) if f.phase != crate::friday::Phase::Down => {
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
                && let Some(timer) =
                    Self::decode_timer(text, now, glass_sys::live::filetime_now() / 10000)
            {
                self.timer = Some(timer);
                self.rang = false;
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
    fn save_timer(&self, now: u64) {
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
            Some(format!("{total} {until}"))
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
    pub fn start_timer(&mut self, seconds: u32, now: u64) {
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
            match self
                .shelf
                .iter_mut()
                .find(|f| f.0.as_os_str().eq_ignore_ascii_case(file.as_os_str()))
            {
                Some(f) => f.1 = now,
                None => self.shelf.push((file, now)),
            }
        }
        self.news(Shelf, now);
    }
    /// The shelf now, oldest first.
    pub fn shelf(&self, now: u64) -> Vec<&std::path::Path> {
        self.shelf
            .iter()
            .filter(|f| now < f.1.saturating_add(SHELF_MS))
            .map(|f| f.0.as_path())
            .collect()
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
    pub fn start_stopwatch(&mut self, now: u64) {
        self.watch = Some(Clock::new(now))
    }
    pub fn add_minute(&mut self, now: u64) {
        if let Some((clock, total)) = &mut self.timer {
            *total = (*total)
                .max(clock.elapsed(now))
                .saturating_div(1000)
                .saturating_add(60)
                .saturating_mul(1000);
            self.rang = false;
            self.save_timer(now);
        }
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
        // (Listed most important first; the last news takes the front.)
        for (kind, yes) in news.into_iter().rev() {
            if yes {
                if kind == Bluetooth {
                    self.connected_until = now.saturating_add(5000)
                }
                self.news(kind, now)
            }
        }
    }
    /// Upcoming meetings: (start on this deck's clock, title).
    pub fn meetings(&mut self, mut list: Vec<(u64, String)>) {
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
            .find(|(at, _)| now < at.saturating_add(4000) && at.saturating_sub(now) <= 600000)
            .map(|(at, t)| (*at, t.as_str()))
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
            _ => {}
        }
    }
    pub fn quiet(&mut self) {
        self.toast = None;
        self.charging_until = 0;
        self.moment = None;
    }
    pub fn toast(&self, options: &Options, now: u64) -> Option<Item> {
        self.shown_change(options, now).map(toast_item)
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
        if current.charging && !previous.charging {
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
                    && !(k == Charging
                        && matches!(self.shown_change(options, now), Some(Change::Plugged(..))))
            })
            .filter_map(|k| self.item(k, data, now))
            .collect();
        let left = self
            .visible_timer(now)
            .map(|(clock, total)| total.saturating_sub(clock.elapsed(now)));
        let moment = self
            .moment
            .filter(|(k, until)| now < *until && (*k != Music || data.playing))
            .map(|(k, _)| k);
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
        let front = if urgent { Some(Timer) } else { moment };
        if let Some(i) = items.iter().position(|item| Some(item.kind) == front) {
            items[..=i].rotate_right(1)
        }
        if let Some(item) = items.iter_mut().find(|i| i.kind == Friday) {
            use crate::friday::Phase;
            match item.friday {
                Some(Phase::Listening) if !options.friday.listen_words => {
                    item.label = "Listening…".into()
                }
                Some(Phase::Speaking) if options.friday.captions => {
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
            let date = if self.fixtures.is_empty() {
                let t = glass_sys::preview::time();
                [t.wDayOfWeek, t.wDay, t.wMonth]
            } else {
                [0, 20, 12]
            };
            items.extend(idle_item(options.idle, self.live.weather, date));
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
                let color = 0xff0000 | ((69 + 90 * t / 60000) << 8) | (58 - 48 * t / 60000);
                let text = if left == 0 {
                    "Timer done".into()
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
                let title = if title.is_empty() {
                    "Meeting".into()
                } else {
                    glass_sys::live::short(title, 16)
                };
                let label = if left == 0 {
                    format!("{title} · Now")
                } else {
                    format!("{title} · in {} min", left.div_ceil(60000))
                };
                Item::new(
                    Calendar,
                    label,
                    '\u{e787}',
                    0xff375f,
                    Some(left.min(600000) as f32 / 600000.),
                )
            }
            Call if fixture || self.live.call.is_some() => {
                let (app, muted) = self
                    .live
                    .call
                    .as_ref()
                    .filter(|_| !fixture)
                    .map_or(("Call".into(), false), |c| {
                        (glass_sys::live::short(&c.app, 14), c.muted)
                    });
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
        deck.request(Request::Stopwatch, 9000);
        assert_eq!(deck.item(Stopwatch, &d, 10000).expect("lap").label, "0:04");
        deck.context(Stopwatch, 10000);
        assert!(deck.item(Stopwatch, &d, 10000).is_none());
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
        let date = idle_item(IdleLook::Date, None, [0, 20, 12]).expect("date");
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
