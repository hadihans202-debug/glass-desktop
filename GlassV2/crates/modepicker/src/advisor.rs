//! ModePicker's 12 AI features (owner picks, 2026-12-19) on the shared `ai` crate. Each feature
//! has its own system prompt and answer schema (`prompts`) and is told only the facts it needs
//! (`user_text`; window titles are never facts, and `ai::gate::clean` still runs on every request).
//! An answer is checked against what was sent (`check`): an action the feature may not take, or a
//! target that wasn't offered, is dropped. Nothing changes until the UI runs an `Action`: Suggest
//! asks every time; Fully auto learns first (`Learn`) and never runs a risky one by itself.
use crate::planner::{
    Machine,
    ai::{clean_text, plain_text},
    plan as planner,
};
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::Duration;

pub mod os;
pub mod prompts;
pub mod view;

#[cfg(test)]
pub(crate) mod fake;
#[cfg(test)]
mod tests;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Feature {
    Plan,
    Drive,
    Battery,
    Heat,
    Game,
    Charge,
    Wifi,
    Ask,
    Summary,
    Startup,
    Drivers,
    Background,
}
pub const FEATURES: [Feature; 12] = [
    Feature::Plan,
    Feature::Drive,
    Feature::Battery,
    Feature::Heat,
    Feature::Game,
    Feature::Charge,
    Feature::Wifi,
    Feature::Ask,
    Feature::Summary,
    Feature::Startup,
    Feature::Drivers,
    Feature::Background,
];

impl Feature {
    pub fn id(self) -> &'static str {
        match self {
            Self::Plan => "plan",
            Self::Drive => "drive",
            Self::Battery => "battery",
            Self::Heat => "heat",
            Self::Game => "game",
            Self::Charge => "charge",
            Self::Wifi => "wifi",
            Self::Ask => "ask",
            Self::Summary => "summary",
            Self::Startup => "startup",
            Self::Drivers => "drivers",
            Self::Background => "background",
        }
    }
    pub fn from_id(s: &str) -> Option<Self> {
        FEATURES.into_iter().find(|f| f.id() == s)
    }
    pub fn title(self) -> &'static str {
        match self {
            Self::Plan => "Auto plan",
            Self::Drive => "Low drive advisor",
            Self::Battery => "Battery coach",
            Self::Heat => "Heat and noise explainer",
            Self::Game => "Game prep",
            Self::Charge => "Charge habits",
            Self::Wifi => "Wi-Fi explainer",
            Self::Ask => "Ask ModePicker",
            Self::Summary => "Daily and weekly summary",
            Self::Startup => "Startup apps advisor",
            Self::Drivers => "Driver and update advisor",
            Self::Background => "Background apps advisor",
        }
    }
    pub fn glyph(self) -> char {
        match self {
            Self::Plan => '\u{e9d9}',
            Self::Drive => '\u{eda2}',
            Self::Battery => '\u{e83f}',
            Self::Heat => '\u{e9ca}',
            Self::Game => '\u{e7fc}',
            Self::Charge => '\u{e83e}',
            Self::Wifi => '\u{e701}',
            Self::Ask => '\u{e8bd}',
            Self::Summary => '\u{e9d2}',
            Self::Startup => '\u{e7e8}',
            Self::Drivers => '\u{e895}',
            Self::Background => '\u{e7c4}',
        }
    }
    pub fn task(self) -> ai::Task {
        match self {
            Self::Plan | Self::Game => ai::Task::Plan,
            Self::Drive | Self::Startup | Self::Background => ai::Task::Cleanup,
            Self::Heat | Self::Wifi | Self::Drivers | Self::Battery | Self::Charge => {
                ai::Task::Explain
            }
            Self::Ask => ai::Task::Chat,
            Self::Summary => ai::Task::Summary,
        }
    }
    /// The actions its answer may carry (the schema lists the same ids).
    pub fn kinds(self) -> &'static [Kind] {
        use Kind::*;
        match self {
            Self::Plan => &[Mode, Gpu, Charge, Refresh, Close],
            Self::Drive => &[Recycle, Move, Settings, CleanTemp],
            Self::Battery => &[Mode, Gpu, Refresh, Charge, Close],
            Self::Heat => &[Mode, Close],
            Self::Game => &[OneDrive, Updates, Close, Mode, Gpu],
            Self::Charge => &[Charge],
            Self::Wifi => &[WifiFix, Settings],
            Self::Ask => &[
                Mode, Gpu, Charge, Refresh, Updates, OneDrive, Startup, Close, Link, Settings,
                WifiFix, CleanTemp,
            ],
            Self::Summary => &[Settings],
            Self::Startup => &[Startup, Settings],
            Self::Drivers => &[Link, Settings],
            Self::Background => &[Close, Startup],
        }
    }
    fn max_tokens(self) -> u32 {
        match self {
            Self::Summary | Self::Ask | Self::Drivers => 900,
            _ => 700,
        }
    }
    /// The longest `say` it may show.
    fn say_max(self) -> usize {
        match self {
            Self::Ask | Self::Summary => 600,
            _ => 300,
        }
    }
}

/// What a suggestion can do, by kind (learning counts per kind).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Kind {
    Mode,
    Gpu,
    Charge,
    Refresh,
    Updates,
    OneDrive,
    Startup,
    Close,
    Recycle,
    Move,
    Link,
    Settings,
    WifiFix,
    CleanTemp,
}
pub const KINDS: [Kind; 14] = [
    Kind::Mode,
    Kind::Gpu,
    Kind::Charge,
    Kind::Refresh,
    Kind::Updates,
    Kind::OneDrive,
    Kind::Startup,
    Kind::Close,
    Kind::Recycle,
    Kind::Move,
    Kind::Link,
    Kind::Settings,
    Kind::WifiFix,
    Kind::CleanTemp,
];
impl Kind {
    /// The answer's "do" value.
    pub fn id(self) -> &'static str {
        match self {
            Self::Mode => "mode",
            Self::Gpu => "gpu",
            Self::Charge => "charge",
            Self::Refresh => "refresh",
            Self::Updates => "pause_updates",
            Self::OneDrive => "pause_onedrive",
            Self::Startup => "startup_off",
            Self::Close => "close_app",
            Self::Recycle => "recycle",
            Self::Move => "move_to_d",
            Self::Link => "link",
            Self::Settings => "settings",
            Self::WifiFix => "wifi_fix",
            Self::CleanTemp => "clean_temp",
        }
    }
    pub fn from_id(s: &str) -> Option<Self> {
        KINDS.into_iter().find(|k| k.id() == s)
    }
    /// Deleting or moving files and ending apps (owner: "risky things always ask"); uninstalls
    /// and driver changes are never done here at all, only linked.
    pub fn risky(self) -> bool {
        matches!(
            self,
            Self::Close | Self::Recycle | Self::Move | Self::CleanTemp | Self::WifiFix
        )
    }
    /// Opens something for the owner to read: only ever on a tap.
    pub fn tap_only(self) -> bool {
        matches!(self, Self::Link | Self::Settings)
    }
}

/// A change the UI performs (`ui::app::advice`); the advisor never does it itself.
#[derive(Clone, Debug, PartialEq)]
pub enum Action {
    /// A G-Helper power mode slot.
    Mode(i32),
    Gpu {
        eco: bool,
    },
    Charge(i32),
    Refresh(i32),
    PauseUpdates,
    ResumeUpdates,
    PauseOneDrive,
    ResumeOneDrive,
    /// A Run entry: its place in `check::RUN_KEYS` and name.
    StartupOff(usize, String),
    StartupOn(usize, String),
    /// Ask an app to close (exe name): the end-task confirm comes first.
    Close(String),
    /// To the Recycle Bin.
    Recycle(PathBuf),
    /// To `os::moved_to`, on D:.
    Move(PathBuf),
    MoveBack {
        from: PathBuf,
        to: PathBuf,
    },
    /// An official vendor support page (`official`).
    Link(String),
    Settings(&'static str),
    WifiFix,
    CleanTemp,
}
impl Action {
    pub fn kind(&self) -> Kind {
        match self {
            Self::Mode(_) => Kind::Mode,
            Self::Gpu { .. } => Kind::Gpu,
            Self::Charge(_) => Kind::Charge,
            Self::Refresh(_) => Kind::Refresh,
            Self::PauseUpdates | Self::ResumeUpdates => Kind::Updates,
            Self::PauseOneDrive | Self::ResumeOneDrive => Kind::OneDrive,
            Self::StartupOff(..) | Self::StartupOn(..) => Kind::Startup,
            Self::Close(_) => Kind::Close,
            Self::Recycle(_) => Kind::Recycle,
            Self::Move(_) | Self::MoveBack { .. } => Kind::Move,
            Self::Link(_) => Kind::Link,
            Self::Settings(_) => Kind::Settings,
            Self::WifiFix => Kind::WifiFix,
            Self::CleanTemp => Kind::CleanTemp,
        }
    }
    /// What puts it back, from the state before it ran (`f`). None: nothing to undo.
    pub fn undo(&self, f: &Facts) -> Option<Action> {
        match self {
            Self::Mode(_) => (f.slot >= 0).then_some(Self::Mode(f.slot)),
            Self::Gpu { .. } => matches!(f.gpu, 0 | 1).then_some(Self::Gpu { eco: f.gpu == 0 }),
            Self::Charge(_) => (f.limit > 0).then_some(Self::Charge(f.limit)),
            Self::Refresh(_) => (f.hz > 0).then_some(Self::Refresh(f.hz)),
            Self::PauseUpdates => Some(Self::ResumeUpdates),
            Self::PauseOneDrive => Some(Self::ResumeOneDrive),
            Self::StartupOff(p, n) => Some(Self::StartupOn(*p, n.clone())),
            Self::Move(p) => Some(Self::MoveBack {
                from: os::moved_to(p)?,
                to: p.clone(),
            }),
            _ => None,
        }
    }
    /// The button's words.
    pub fn verb(&self) -> String {
        let name = |p: &Path| {
            p.file_name()
                .map_or(String::new(), |n| n.to_string_lossy().into_owned())
        };
        match self {
            Self::Close(n) => format!("Close {n}"),
            Self::Recycle(p) => format!("Recycle {}", name(p)),
            Self::Move(p) => format!("Move {} to D:", name(p)),
            Self::Link(_) => "Open the official page".into(),
            Self::Settings(_) => "Open Settings".into(),
            _ => "Do it".into(),
        }
    }
}

// ---- What a feature is told ----

#[derive(Clone, Debug, Default, PartialEq)]
pub struct App {
    pub name: String,
    pub label: String,
    pub cpu: f64,
    pub mb: u64,
    pub window: bool,
    /// Runs without a window (tray apps).
    pub background: bool,
    /// May be asked to close: not part of Windows, not spared, not the app in front.
    pub endable: bool,
}
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Run {
    pub from: u8,
    pub to: u8,
    pub minutes: u64,
    /// "plugged", "ran out", "unknown" or "now".
    pub end: &'static str,
    pub days_ago: u64,
}
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Drive {
    pub free: u64,
    pub total: u64,
    /// Bytes C: lost a day on average over the last days (None: not enough days yet).
    pub per_day: Option<i64>,
    /// D: free bytes when it is a fixed drive.
    pub d_free: Option<u64>,
}
#[derive(Clone, Debug, Default, PartialEq)]
pub struct File {
    pub path: PathBuf,
    pub bytes: u64,
    /// Days since it last changed.
    pub days: u64,
}
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Startup {
    pub place: usize,
    pub name: String,
    pub command: String,
    pub on: bool,
    /// In one place only and not security software.
    pub ok: bool,
}
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Wifi {
    pub ssid: String,
    pub signal: u8,
    pub rx_mbps: f64,
    pub tx_mbps: f64,
    pub radio: String,
    pub band: String,
    pub channel: String,
}

/// Everything a feature may be told: the owner's allowed list (app names and usage, file names,
/// sizes, dates and paths, times, specs, drivers, Windows version, programs, time zone, account,
/// Wi-Fi and Bluetooth names). No window titles, ever.
#[derive(Clone, Debug, Default)]
pub struct Facts {
    pub on_ac: bool,
    /// -1: unknown.
    pub pct: i32,
    /// Watts now, draining (on battery).
    pub watts_now: Option<f64>,
    pub health: Option<u8>,
    pub cycles: Option<u32>,
    pub limit: i32,
    /// A trip or calibration holds the limit: no charge changes.
    pub held: bool,
    pub mode: String,
    pub slot: i32,
    /// Power names an answer may pick, with their slots.
    pub powers: Vec<(&'static str, i32)>,
    /// 0 Eco, 1 Standard, 2 Ultimate, -1 unknown.
    pub gpu: i32,
    pub gpu_apps: Vec<String>,
    pub hz: i32,
    pub rates: Vec<i32>,
    pub temp: i32,
    /// The last 10 minutes, oldest first.
    pub temps: Vec<u8>,
    pub fans: [Option<u32>; 2],
    pub cpu_total: f64,
    pub ram: i32,
    pub apps: Vec<App>,
    pub active: String,
    pub game: Option<String>,
    pub runs: Vec<Run>,
    /// Learned drain per mode.
    pub watts: Vec<(String, f64)>,
    pub changes: Vec<String>,
    pub drive: Option<Drive>,
    pub files: Vec<File>,
    pub startup: Vec<Startup>,
    pub installed: Vec<String>,
    pub drivers: Vec<String>,
    pub windows: String,
    pub laptop: String,
    pub wifi: Option<Wifi>,
    pub wifi_drops: u32,
    pub bluetooth: Vec<String>,
    pub onedrive: bool,
    pub account: String,
    pub time_zone: String,
    pub local_time: String,
    /// Summary: "day" or "week".
    pub period: &'static str,
}

fn gb(b: u64) -> f64 {
    (b as f64 / 1e8).round() / 10.
}
fn gpu_name(g: i32) -> &'static str {
    match g {
        0 => "eco",
        1 => "standard",
        2 => "ultimate",
        _ => "unknown",
    }
}

/// The user message for `feature`: only the facts it needs, as JSON. `question` is Ask's text.
pub fn user_text(feature: Feature, f: &Facts, question: &str) -> String {
    let apps = |n: usize| -> Vec<Value> {
        f.apps
            .iter()
            .take(n)
            .map(|a| {
                json!({"name": a.name, "label": a.label, "cpu_percent": a.cpu.round(), "memory_mb": a.mb,
                       "has_window": a.window, "background": a.background, "can_close": a.endable})
            })
            .collect()
    };
    let runs: Vec<Value> = f
        .runs
        .iter()
        .map(|r| json!({"start_percent": r.from, "end_percent": r.to, "minutes": r.minutes, "ended": r.end, "days_ago": r.days_ago}))
        .collect();
    let power = || {
        json!({"plugged_in": f.on_ac, "battery_percent": f.pct, "drain_watts_now": f.watts_now,
               "power_mode": f.mode, "powers": f.powers.iter().map(|p| p.0).collect::<Vec<_>>(),
               "gpu_mode": gpu_name(f.gpu), "gpu_apps": f.gpu_apps,
               "refresh_hz": f.hz, "refresh_options": f.rates, "charge_limit": f.limit})
    };
    let temps = || {
        let n = f.temps.len().max(1) as f64;
        json!({"cpu_temp_c": f.temp,
               "last_10_min": {"min": f.temps.iter().min(), "max": f.temps.iter().max(),
                               "average": (f.temps.iter().map(|&t| f64::from(t)).sum::<f64>() / n).round()},
               "fan_rpm": {"cpu": f.fans[0], "gpu": f.fans[1]}, "cpu_load_percent": f.cpu_total.round()})
    };
    let drive = || {
        f.drive.as_ref().map(|d| {
            json!({"c_free_gb": gb(d.free), "c_total_gb": gb(d.total),
                   "gb_per_day": d.per_day.map(|b| (b as f64 / 1e8).round() / 10.),
                   "d_drive": d.d_free.is_some(), "d_free_gb": d.d_free.map(gb)})
        })
    };
    let startup = || -> Vec<Value> {
        f.startup
            .iter()
            .map(|s| json!({"name": s.name, "command": s.command, "on": s.on, "can_turn_off": s.on && s.ok}))
            .collect()
    };
    let when = json!({"local_time": f.local_time, "time_zone": f.time_zone});
    let v = match feature {
        // The planner builds its own (V1's state JSON).
        Feature::Plan => json!({}),
        Feature::Drive => {
            let files: Vec<Value> = f
                .files
                .iter()
                .map(|x| {
                    let ext = x
                        .path
                        .extension()
                        .map_or(String::new(), |e| e.to_string_lossy().to_lowercase());
                    json!({"path": x.path.display().to_string(), "size_mb": x.bytes / 1_048_576,
                           "days_since_change": x.days, "type": ext})
                })
                .collect();
            json!({"drive": drive(), "files": files, "when": when})
        }
        Feature::Battery => json!({"power": power(), "battery_health_percent": f.health,
            "cycles": f.cycles, "apps": apps(8), "learned_watts_per_mode": f.watts,
            "battery_runs": runs, "when": when}),
        Feature::Heat => {
            json!({"heat": temps(), "power": power(), "apps": apps(6), "game": f.game})
        }
        Feature::Game => json!({"game": f.game, "power": power(), "onedrive": f.onedrive,
            "apps": apps(10), "ram_percent": f.ram}),
        Feature::Charge => {
            json!({"charge_limit": f.limit, "held": f.held, "battery_health_percent": f.health,
            "cycles": f.cycles, "plugged_in": f.on_ac, "battery_runs": runs})
        }
        Feature::Wifi => {
            json!({"wifi": f.wifi.as_ref().map(|w| json!({"network": w.ssid, "signal_percent": w.signal,
                "receive_mbps": w.rx_mbps, "send_mbps": w.tx_mbps, "radio": w.radio, "band": w.band, "channel": w.channel})),
            "drops_today": f.wifi_drops, "bluetooth_devices": f.bluetooth, "plugged_in": f.on_ac})
        }
        Feature::Ask => json!({"question": question, "power": power(), "heat": temps(),
            "apps": apps(8), "drive": drive(), "network": f.wifi.as_ref().map(|w| &w.ssid),
            "laptop": f.laptop, "windows": f.windows, "account": f.account, "when": when,
            "startup": startup()}),
        Feature::Summary => {
            json!({"period": f.period, "battery_runs": runs, "mode_changes": f.changes,
            "battery_health_percent": f.health, "cycles": f.cycles, "drive": drive(),
            "apps_now": apps(6), "when": when})
        }
        Feature::Startup => {
            json!({"startup": startup(), "installed_programs": f.installed, "laptop": f.laptop})
        }
        Feature::Drivers => json!({"laptop": f.laptop, "windows": f.windows, "drivers": f.drivers}),
        Feature::Background => {
            let starts: Vec<&str> = f
                .startup
                .iter()
                .filter(|s| s.on)
                .map(|s| s.name.as_str())
                .collect();
            json!({"apps": apps(14), "starts_with_windows": starts, "startup": startup(),
                   "plugged_in": f.on_ac, "ram_percent": f.ram})
        }
    };
    v.to_string()
}

// ---- What comes back ----

#[derive(Clone, Debug, PartialEq)]
pub struct Item {
    pub title: String,
    pub why: String,
    pub action: Option<Action>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Advice {
    pub feature: Feature,
    pub say: Option<String>,
    pub items: Vec<Item>,
    /// The provider that answered; None = ModePicker's rules.
    pub by: Option<&'static str>,
}

/// Settings pages an answer may open.
pub const SETTINGS: [(&str, &str); 8] = [
    ("storage", "ms-settings:storagesense"),
    ("startup", "ms-settings:startupapps"),
    ("apps", "ms-settings:appsfeatures"),
    ("update", "ms-settings:windowsupdate"),
    ("wifi", "ms-settings:network-wifi"),
    ("battery", "ms-settings:batterysaver"),
    ("power", "ms-settings:powersleep"),
    ("bluetooth", "ms-settings:bluetooth"),
];

/// Vendors whose own sites may be linked (driver and update advice).
const OFFICIAL: [&str; 8] = [
    "asus.com",
    "nvidia.com",
    "amd.com",
    "intel.com",
    "microsoft.com",
    "realtek.com",
    "mediatek.com",
    "qualcomm.com",
];

/// The link, if it is a plain https page on an official vendor's site and not a file download.
pub fn official(url: &str) -> Option<String> {
    let rest = url.strip_prefix("https://")?;
    if url.len() > 300
        || url
            .chars()
            .any(|c| c.is_whitespace() || c.is_control() || "\"'<>\\`".contains(c))
    {
        return None;
    }
    let end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    let host = rest[..end].to_ascii_lowercase();
    if host.contains(['@', ':']) {
        return None;
    }
    let path = rest[end..]
        .split(['?', '#'])
        .next()
        .unwrap_or("")
        .to_ascii_lowercase();
    const FILES: [&str; 10] = [
        ".exe", ".msi", ".zip", ".cab", ".inf", ".7z", ".rar", ".bat", ".cmd", ".ps1",
    ];
    if FILES.iter().any(|e| path.ends_with(e)) {
        return None;
    }
    OFFICIAL
        .iter()
        .any(|d| host == *d || host.ends_with(&format!(".{d}")))
        .then(|| url.to_owned())
}

/// The action an answer asked for, if this feature may take it and its target was offered.
fn action(k: Kind, target: Option<&Value>, value: Option<&Value>, f: &Facts) -> Option<Action> {
    let t = target.and_then(Value::as_str).map_or("", str::trim);
    let v = value
        .and_then(Value::as_f64)
        .filter(|v| v.fract() == 0.0 && v.abs() < 1e6)
        .map(|v| v as i32);
    let free_gpu = matches!(f.gpu, 0 | 1);
    let file = |t: &str| {
        f.files
            .iter()
            .find(|x| x.path.as_os_str().eq_ignore_ascii_case(t))
            .map(|x| x.path.clone())
    };
    match k {
        Kind::Mode => f
            .powers
            .iter()
            .find(|p| p.0.eq_ignore_ascii_case(t))
            .map(|p| Action::Mode(p.1)),
        Kind::Gpu => match t.to_ascii_lowercase().as_str() {
            "standard" if free_gpu => Some(Action::Gpu { eco: false }),
            // Never Eco with an app or a game on the RTX.
            "eco" if free_gpu && f.gpu_apps.is_empty() && f.game.is_none() => {
                Some(Action::Gpu { eco: true })
            }
            _ => None,
        },
        Kind::Charge => v
            .filter(|c| planner::CHARGES.contains(c) && !f.held)
            .map(Action::Charge),
        Kind::Refresh => v.filter(|h| f.rates.contains(h)).map(Action::Refresh),
        Kind::Updates => Some(Action::PauseUpdates),
        Kind::OneDrive => f.onedrive.then_some(Action::PauseOneDrive),
        Kind::Startup => f
            .startup
            .iter()
            .find(|s| s.on && s.ok && s.name.eq_ignore_ascii_case(t))
            .map(|s| Action::StartupOff(s.place, s.name.clone())),
        Kind::Close => f
            .apps
            .iter()
            .find(|a| a.endable && a.name.eq_ignore_ascii_case(t))
            .filter(|a| !a.name.eq_ignore_ascii_case(&f.active))
            .filter(|a| {
                f.game
                    .as_ref()
                    .is_none_or(|g| !g.eq_ignore_ascii_case(&a.name))
            })
            .map(|a| Action::Close(a.name.clone())),
        Kind::Recycle => file(t).map(Action::Recycle),
        Kind::Move => f.drive.as_ref().and_then(|d| d.d_free).and_then(|room| {
            let p = file(t)?;
            let size = f.files.iter().find(|x| x.path == p)?.bytes;
            (size < room.saturating_sub(5 << 30)).then_some(Action::Move(p))
        }),
        Kind::Link => official(t).map(Action::Link),
        Kind::Settings => SETTINGS
            .iter()
            .find(|s| s.0.eq_ignore_ascii_case(t) || s.1 == t)
            .map(|s| Action::Settings(s.1)),
        Kind::WifiFix => Some(Action::WifiFix),
        Kind::CleanTemp => Some(Action::CleanTemp),
    }
}

/// Keeps only what is allowed. None: not an answer at all (not a JSON object, or nothing in it).
pub fn check(feature: Feature, text: &str, f: &Facts) -> Option<Advice> {
    let root: Value = serde_json::from_str(text).ok()?;
    let root = root.as_object()?;
    let say = root
        .get("say")
        .and_then(|v| plain_text(v, feature.say_max()));
    let mut items: Vec<Item> = Vec::new();
    for d in root
        .get("items")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_object)
    {
        if items.len() >= 5 {
            break;
        }
        let Some(title) = d.get("title").and_then(|v| clean_text(v, 80)) else {
            continue;
        };
        let action = d
            .get("do")
            .and_then(Value::as_str)
            .and_then(Kind::from_id)
            .filter(|k| feature.kinds().contains(k))
            .and_then(|k| action(k, d.get("target"), d.get("value"), f));
        if items
            .iter()
            .any(|i| i.action.is_some() && i.action == action)
        {
            continue;
        }
        items.push(Item {
            title,
            why: d
                .get("why")
                .and_then(|v| plain_text(v, 160))
                .unwrap_or_default(),
            action,
        });
    }
    (say.is_some() || !items.is_empty()).then_some(Advice {
        feature,
        say,
        items,
        by: None,
    })
}

// ---- Rules: the quiet answer when no cloud AI answers ----

fn item(title: impl Into<String>, why: impl Into<String>, a: Option<Action>) -> Item {
    Item {
        title: title.into(),
        why: why.into(),
        action: a,
    }
}

/// The plan's change lines as suggestions.
fn plan_items(p: &planner::Plan) -> Vec<Item> {
    let mut out = Vec::new();
    for s in &p.steps {
        let a = match &s.action {
            Some(planner::Action::Mode(m)) => Action::Mode(*m),
            Some(planner::Action::Gpu { eco }) => Action::Gpu { eco: *eco },
            Some(planner::Action::Charge(c)) => Action::Charge(*c),
            Some(planner::Action::Refresh { hz, .. }) => Action::Refresh(*hz),
            Some(planner::Action::Close(apps)) => {
                for h in apps.iter().take(3) {
                    out.push(item(
                        format!("Close {}", h.label),
                        s.why.clone(),
                        Some(Action::Close(h.name.clone())),
                    ));
                }
                continue;
            }
            None => continue,
        };
        out.push(item(s.title.clone(), s.why.clone(), Some(a)));
    }
    out
}

/// ModePicker's own answer for the features where plain rules help; None elsewhere.
pub fn rules(feature: Feature, f: &Facts, m: Option<&Machine>) -> Option<Advice> {
    let slot_of = |n: &str| f.powers.iter().find(|p| p.0 == n).map(|p| p.1);
    let mut items = Vec::new();
    let mut say = None;
    match feature {
        Feature::Plan => {
            let m = m?;
            items = plan_items(&planner::build(m, &planner::rules(m)));
        }
        Feature::Drive => {
            let d = f.drive.as_ref()?;
            let pct = d.free * 100 / d.total.max(1);
            let days = d
                .per_day
                .filter(|b| *b > 0)
                .map(|b| d.free / b.unsigned_abs());
            say = Some(match days {
                Some(n) if n < 60 => format!(
                    "C: has {} GB free ({pct}%) and fills about {} GB a day: full in about {n} days.",
                    gb(d.free),
                    gb(d.per_day.unwrap_or(0).unsigned_abs())
                ),
                _ => format!("C: has {} GB free ({pct}%).", gb(d.free)),
            });
            let installer = |p: &Path| {
                p.extension().is_some_and(|e| {
                    ["exe", "msi", "zip", "7z", "rar", "iso"]
                        .contains(&e.to_string_lossy().to_lowercase().as_str())
                })
            };
            for x in f
                .files
                .iter()
                .filter(|x| x.days > 30 && installer(&x.path))
                .take(3)
            {
                let name = x
                    .path
                    .file_name()
                    .map_or(String::new(), |n| n.to_string_lossy().into_owned());
                items.push(item(
                    format!("Recycle {name}"),
                    format!("{} MB, unchanged for {} days", x.bytes / 1_048_576, x.days),
                    Some(Action::Recycle(x.path.clone())),
                ));
            }
        }
        Feature::Battery if !f.on_ac => {
            if f.hz > 60 && f.rates.contains(&60) {
                items.push(item(
                    "Switch the screen to 60 Hz",
                    "Saves power on battery",
                    Some(Action::Refresh(60)),
                ));
            }
            if f.gpu == 1 && f.gpu_apps.is_empty() && f.game.is_none() {
                items.push(item(
                    "Turn the RTX off (Eco)",
                    "No app is using it",
                    Some(Action::Gpu { eco: true }),
                ));
            }
        }
        Feature::Heat if f.temp >= 90 => {
            if let Some(s) = slot_of("silent").filter(|s| *s != f.slot) {
                items.push(item(
                    "Switch to Silent",
                    format!("The CPU is at {} °C", f.temp),
                    Some(Action::Mode(s)),
                ));
            }
        }
        Feature::Game => {
            if f.onedrive {
                items.push(item(
                    "Pause OneDrive",
                    "Stops syncing while you play",
                    Some(Action::PauseOneDrive),
                ));
            }
            items.push(item(
                "Pause Windows Update for a week",
                "No downloads during play",
                Some(Action::PauseUpdates),
            ));
        }
        Feature::Charge if f.limit > 85 && !f.held => {
            items.push(item(
                "Set the charge limit to 80%",
                format!(
                    "Charging to {}% every day wears the battery faster",
                    f.limit
                ),
                Some(Action::Charge(80)),
            ));
        }
        Feature::Wifi => {
            let w = f.wifi.as_ref()?;
            say = Some(if w.signal < 40 {
                format!(
                    "The signal to {} is weak ({}%): move closer to the router or use 5 GHz.",
                    w.ssid, w.signal
                )
            } else {
                format!("Connected to {} with a {}% signal.", w.ssid, w.signal)
            });
            if f.wifi_drops > 0 {
                items.push(item(
                    "Restart Wi-Fi",
                    format!("It dropped {} times today", f.wifi_drops),
                    Some(Action::WifiFix),
                ));
            }
        }
        _ => return None,
    }
    (say.is_some() || !items.is_empty()).then_some(Advice {
        feature,
        say,
        items,
        by: None,
    })
}

/// Asks the cloud for `feature` and checks the answer; with no cloud (preview, no key) or no
/// usable answer, the rules answer. The bool: the cloud answered (the schedule retries if not).
/// Blocks up to about 20 s: call off the UI thread.
pub fn run<N: ai::Net>(
    cloud: Option<&mut ai::Ai<N>>,
    feature: Feature,
    f: &Facts,
    m: Option<&Machine>,
    question: &str,
) -> (Option<Advice>, bool) {
    let Some(cloud) = cloud.filter(|c| c.ready()) else {
        let mut r = rules(feature, f, m);
        if feature == Feature::Ask {
            r = Some(Advice {
                feature,
                say: Some("No AI key is saved yet: add one in Optimise › Gemini key.".into()),
                items: Vec::new(),
                by: None,
            });
        }
        return (r, false);
    };
    if feature == Feature::Plan {
        let Some(m) = m else {
            return (None, false);
        };
        return match planner::ask_ai(cloud, m) {
            Ok((w, by)) => {
                let items = plan_items(&planner::build(m, &w));
                (
                    Some(Advice {
                        feature,
                        say: None,
                        items,
                        by: Some(by),
                    }),
                    true,
                )
            }
            Err(_) => (rules(feature, f, Some(m)), false),
        };
    }
    let user = user_text(feature, f, question);
    let req = ai::Request {
        task: feature.task(),
        system: prompts::system(feature),
        user: &user,
        schema: Some(prompts::schema(feature)),
        max_tokens: feature.max_tokens(),
        timeout: Duration::from_secs(20),
    };
    match cloud.ask(&req).ok().and_then(|a| {
        check(feature, &a.text, f).map(|mut adv| {
            adv.by = Some(a.provider);
            adv
        })
    }) {
        Some(a) => (Some(a), true),
        None => (rules(feature, f, m), false),
    }
}

// ---- When to ask, and what ----

/// The feature a major event asks for at once.
pub fn for_event(e: ai::schedule::Event) -> Option<Feature> {
    use ai::schedule::Event as E;
    Some(match e {
        E::Plugged => Feature::Plan,
        E::Unplugged | E::BatteryLow | E::BatteryCritical => Feature::Battery,
        E::GameStarted => Feature::Game,
        E::GameStopped => Feature::Background,
        E::DriveLow => Feature::Drive,
        E::Hot => Feature::Heat,
        E::WifiDropped => Feature::Wifi,
        E::AskTapped => Feature::Ask,
        E::Minor => return None,
    })
}

/// A timed check asks for one feature: the one that is due and waited longest. `last` gives
/// each feature's last ask (Unix seconds, 0 never); `hour` and `sunday` are local time.
pub fn timed(
    s: &Settings,
    on_ac: bool,
    last: impl Fn(Feature) -> u64,
    now: u64,
    hour: u32,
    sunday: bool,
) -> Option<Feature> {
    const H: u64 = 3600;
    let period = |f: Feature| -> Option<u64> {
        Some(match f {
            Feature::Plan => 0,
            Feature::Battery if !on_ac => 0,
            Feature::Background => 2 * H,
            Feature::Charge | Feature::Drive => 24 * H,
            Feature::Startup | Feature::Drivers => 7 * 24 * H,
            // Evenings: the day's summary (Sundays: the week's).
            Feature::Summary if hour >= 18 => {
                if sunday {
                    6 * 24 * H
                } else {
                    20 * H
                }
            }
            _ => return None,
        })
    };
    FEATURES
        .into_iter()
        .filter(|f| s.on(*f))
        .filter_map(|f| {
            let p = period(f)?;
            (now.saturating_sub(last(f)) >= p).then_some((last(f), f))
        })
        .min_by_key(|(t, f)| (*t, *f))
        .map(|(_, f)| f)
}

// ---- Suggest or Fully auto ----

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Mode {
    /// Each suggestion is a card with Do it and Not now.
    #[default]
    Suggest,
    /// Learns first, then does what the owner keeps accepting; risky things still ask.
    Auto,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Settings {
    pub mode: Mode,
    pub off: Vec<Feature>,
    /// Requests a day, all providers.
    pub cap: u32,
}
impl Default for Settings {
    fn default() -> Self {
        Self {
            mode: Mode::Suggest,
            off: Vec::new(),
            cap: ai::DAILY_CAP,
        }
    }
}
impl Settings {
    pub fn on(&self, f: Feature) -> bool {
        !self.off.contains(&f)
    }
}

/// Accept / decline per action kind (owner: "week 1 suggests and learns what is accepted").
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Learn {
    /// The day (since 1970) Fully auto was first switched on.
    pub since: Option<u64>,
    /// (day, accepted), oldest first, the last 40 per kind.
    pub votes: BTreeMap<Kind, Vec<(u64, bool)>>,
}
pub const LEARN_DAYS: u64 = 7;
impl Learn {
    pub fn vote(&mut self, k: Kind, day: u64, yes: bool) {
        let v = self.votes.entry(k).or_default();
        v.push((day, yes));
        if v.len() > 40 {
            v.remove(0);
        }
    }
    /// Days of the learning week left (None: Fully auto never switched on).
    pub fn days_left(&self, today: u64) -> Option<u64> {
        self.since.map(|s| (s + LEARN_DAYS).saturating_sub(today))
    }
    /// Fully auto may do this kind by itself: the learning week is over, the owner accepted it at
    /// least 3 times and declined it never in the last 14 days, and it isn't risky or tap-only.
    pub fn auto_ok(&self, mode: Mode, k: Kind, today: u64) -> bool {
        if mode != Mode::Auto || k.risky() || k.tap_only() || self.days_left(today) != Some(0) {
            return false;
        }
        let v = self.votes.get(&k).map_or(&[][..], Vec::as_slice);
        v.iter().filter(|x| x.1).count() >= 3 && !v.iter().any(|x| !x.1 && x.0 + 14 > today)
    }
    pub fn save(&self) -> Vec<(String, String)> {
        let mut out = vec![(
            "learn.since".to_owned(),
            self.since.map_or(String::new(), |s| s.to_string()),
        )];
        for (k, v) in &self.votes {
            let s: Vec<String> = v
                .iter()
                .map(|(d, y)| format!("{d}:{}", u8::from(*y)))
                .collect();
            out.push((format!("learn.{}", k.id()), s.join(",")));
        }
        out
    }
    pub fn load<'a>(values: impl Iterator<Item = (&'a str, &'a str)>) -> Self {
        let mut l = Self::default();
        for (k, v) in values {
            let Some(k) = k.strip_prefix("learn.") else {
                continue;
            };
            if k == "since" {
                l.since = v.parse().ok();
            } else if let Some(kind) = Kind::from_id(k) {
                let votes = v
                    .split(',')
                    .filter_map(|x| x.split_once(':'))
                    .filter_map(|(d, y)| Some((d.parse().ok()?, y == "1")))
                    .collect();
                l.votes.insert(kind, votes);
            }
        }
        l
    }
}

/// Does Fully auto run this suggestion itself? Never for Ask answers (the owner is there to
/// tap) and never for a risky or tap-only action.
pub fn automatic_action(
    s: &Settings,
    l: &Learn,
    feature: Feature,
    it: &Item,
    today: u64,
    facts: &Facts,
) -> Option<(Action, Action)> {
    let action = it.action.as_ref()?;
    if !s.on(feature) || feature == Feature::Ask || !l.auto_ok(s.mode, action.kind(), today) {
        return None;
    }
    // Missing or unsupported prior values must leave the suggestion for manual review.
    let undo = action.undo(facts)?;
    Some((action.clone(), undo))
}

// ---- What the panel shows ----

/// A suggestion waiting for Do it / Not now.
#[derive(Clone, Debug, PartialEq)]
pub struct Waiting {
    pub id: u32,
    pub feature: Feature,
    pub item: Item,
    pub by: Option<&'static str>,
}
/// A change Fully auto made, with what undoes it.
#[derive(Clone, Debug, PartialEq)]
pub struct Done {
    pub id: u32,
    pub feature: Feature,
    pub title: String,
    pub why: String,
    pub undo: Option<Action>,
}

#[derive(Clone, Debug, Default)]
pub struct Board {
    pub settings: Settings,
    pub learn_left: Option<u64>,
    pub waiting: Vec<Waiting>,
    /// Newest first, at most 5.
    pub done: Vec<Done>,
    /// The last explanation per feature, and who wrote it.
    pub notes: Vec<(Feature, String, Option<&'static str>)>,
    pub question: String,
    pub asking: bool,
    pub answer: Option<Advice>,
    pub used: u32,
    pub ready: bool,
    pub preview: bool,
}

/// Panel and card taps.
#[derive(Clone, Debug, PartialEq)]
pub enum Tap {
    /// A waiting suggestion's card.
    Show(u32),
    Do(u32),
    NotNow(u32),
    Undo(u32),
    Mode(Mode),
    Toggle(Feature),
    /// Daily cap: 50, 100, 150.
    Cap,
    Send,
    Clear,
    /// One of the answer's items.
    AskDo(usize),
}
