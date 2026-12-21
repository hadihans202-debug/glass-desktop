//! ModePicker's state model: performance mode, GPU mode, charge limit and the automation around
//! them (game, power source, resume, session end). No Windows calls here: `hw::Hw` is the real
//! [`Backend`] and [`Fake`] the scriptable one the tests use.
//!
//! One worker thread owns a [`Picker`]. The UI pushes mode requests into the shared [`Requests`]
//! (newest wins) and forwards [`Event`]s; the worker calls [`Picker::work`] and [`Picker::tick`].

use std::collections::{BTreeMap, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Condvar, Mutex};
use std::time::Duration;

pub const UNKNOWN: i32 = -1;
pub const BALANCED: i32 = 0;
pub const TURBO: i32 = 1;
pub const SILENT: i32 = 2;
pub const ECO: i32 = 0;
pub const STANDARD: i32 = 1;
pub const ULTIMATE: i32 = 2;
pub const DEFAULT_LIMIT: i32 = 80;
pub const LIMITS: std::ops::RangeInclusive<i32> = 40..=100;
/// The limits the panel offers.
pub const CHARGES: [i32; 7] = [60, 75, 80, 85, 90, 95, 100];

// A plan-only switch gets 4.5 s. On this G14 a GPU hotplug took 6 s.
// Read immediately in both cases and stop at the first confirmed pair.
const CONFIRM_DELAYS: [u64; 5] = [0, 16, 34, 100, 100];
/// After a power change, G-Helper applies its own automatic mode first (V1 waited 3 s for it).
const AUTO_PLAN_MS: u64 = 3 * SEC;
const KEY_GAP_MS: u64 = 400;
const SEC: u64 = 1000;
const MIN: u64 = 60 * SEC;

/// G-Helper only has direct hotkeys for slots 0-4.
pub fn has_hotkey(mode: i32) -> bool {
    (0..=4).contains(&mode)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fault {
    /// No ASUS ACPI device or no such companion feature on this PC.
    Unsupported,
    /// It exists but this process may not use it.
    Denied,
    /// G-Helper isn't running, or its config is missing or mid-write.
    Unavailable,
    /// The device answered but refused the value.
    Rejected,
    /// Preview or test build: every write is refused.
    Preview,
}

/// G-Helper's own state, read fresh from its config. Missing values stay missing.
#[derive(Clone, Debug, PartialEq)]
pub struct Reading {
    pub mode: Option<i32>,
    /// [`UNKNOWN`] when the config has none.
    pub gpu: i32,
    pub charge_limit: Option<i32>,
    /// Custom mode names (`mode_name_<slot>`), by slot.
    pub names: Vec<(i32, String)>,
}

impl Reading {
    pub fn find_mode(&self, name: &str) -> Option<i32> {
        self.names.iter().find(|(_, n)| n == name).map(|(m, _)| *m)
    }
    pub fn name(&self, mode: i32) -> &str {
        match mode {
            BALANCED => "Balanced",
            TURBO => "Turbo",
            SILENT => "Silent",
            _ => self
                .names
                .iter()
                .find(|(m, _)| *m == mode)
                .map_or("Custom", |(_, n)| n.as_str()),
        }
    }
}

/// G-Helper's config.json, or None when it is cut off or not JSON (it is retried, never defaulted).
pub fn parse_config(text: &str) -> Option<Reading> {
    if !text.trim_end().ends_with('}') {
        return None;
    }
    let serde_json::Value::Object(map) = serde_json::from_str(text).ok()? else {
        return None;
    };
    let int = |k: &str| {
        map.get(k)
            .and_then(serde_json::Value::as_i64)
            .and_then(|v| i32::try_from(v).ok())
    };
    let mut names: Vec<(i32, String)> = map
        .iter()
        .filter_map(|(k, v)| {
            Some((
                k.strip_prefix("mode_name_")?.parse().ok()?,
                v.as_str()?.to_owned(),
            ))
        })
        .collect();
    names.sort();
    Some(Reading {
        mode: int("performance_mode").filter(|m| *m >= 0),
        gpu: int("gpu_mode").unwrap_or(UNKNOWN),
        charge_limit: int("charge_limit"),
        names,
    })
}

/// The battery right now. None = Windows didn't say.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Battery {
    pub percent: Option<i32>,
    pub ac: Option<bool>,
    pub charging: bool,
    pub remaining_mwh: Option<u32>,
    pub full_mwh: Option<u32>,
    /// Negative while discharging.
    pub rate_mw: Option<i32>,
}

pub trait Backend {
    /// G-Helper's state read fresh from its file, never from a cache.
    fn read(&mut self) -> Result<Reading, Fault>;
    fn battery(&mut self) -> Battery;
    /// Asks G-Helper for a mode slot. Only a later [`Backend::read`] confirms it.
    fn send_mode(&mut self, mode: i32) -> Result<(), Fault>;
    /// Eco/Standard through G-Helper; Ultimate (or leaving it) through the MUX, after a restart.
    fn send_gpu(&mut self, target: i32, current: i32) -> Result<(), Fault>;
    fn set_charge(&mut self, percent: i32) -> Result<(), Fault>;
    fn game_running(&mut self) -> bool;
    fn screen_on_rtx(&mut self) -> bool;
    /// Apps holding discrete-GPU memory, biggest first; None when it can't be measured.
    fn rtx_apps(&mut self) -> Option<Vec<(String, u64)>>;
    fn wait(&mut self, ms: u64);
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Origin {
    Manual,
    Game,
    Restore,
    /// The plan last picked for this power source, after a plug or unplug.
    Power,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Request {
    pub mode: Option<i32>,
    pub gpu: Option<i32>,
    pub origin: Origin,
    /// Only for this power source: skipped if it changed before the request ran.
    pub ac: Option<bool>,
}

impl Request {
    pub fn manual(mode: Option<i32>, gpu: Option<i32>) -> Self {
        Self {
            mode,
            gpu,
            origin: Origin::Manual,
            ac: None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Outcome {
    /// Read back from G-Helper.
    Confirmed,
    /// Already in that state: nothing sent.
    Already,
    /// A newer request took over.
    Replaced,
    /// The power source changed first.
    Skipped,
    /// A GPU change during a game, or Eco while a screen hangs off the RTX.
    Blocked,
    /// The MUX accepted it; it takes effect after a restart.
    RestartNeeded,
    /// Sent but never confirmed. Not a success.
    TimedOut,
    Failed(Fault),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Done {
    pub id: u64,
    pub request: Request,
    pub outcome: Outcome,
    /// The last mode read back.
    pub actual: Option<i32>,
}

/// One pending request, shared by the UI (push) and the worker (take). A push replaces any request
/// not yet started and makes an in-flight one stop at its next read.
#[derive(Default)]
pub struct Requests {
    slot: Mutex<(u64, Option<Request>)>,
    ready: Condvar,
}

impl Requests {
    pub fn push(&self, r: Request) -> u64 {
        let mut s = self.slot.lock().unwrap_or_else(|e| e.into_inner());
        s.0 += 1;
        s.1 = Some(r);
        self.ready.notify_one();
        s.0
    }
    pub fn latest(&self) -> u64 {
        self.slot.lock().unwrap_or_else(|e| e.into_inner()).0
    }
    pub fn take(&self, wait: Duration) -> Option<(u64, Request)> {
        let s = self.slot.lock().unwrap_or_else(|e| e.into_inner());
        let (mut s, _) = self
            .ready
            .wait_timeout_while(s, wait, |s| s.1.is_none())
            .unwrap_or_else(|e| e.into_inner());
        let r = s.1.take()?;
        Some((s.0, r))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Plan {
    /// G-Helper's custom mode named "Plugged In".
    Work,
    Gaming,
    GamingOnBattery,
    Silent,
    /// G-Helper's custom mode named "Max Battery".
    MaxBattery,
    Turbo,
    /// Silent for a weak USB-C charger. The desktop worker owns the 60 Hz change.
    LowPowerCharging,
}

impl Plan {
    /// Its slot, None when this G-Helper has no such custom mode.
    pub fn mode(self, r: &Reading) -> Option<i32> {
        match self {
            Plan::Work => r.find_mode("Plugged In").filter(|m| has_hotkey(*m)),
            Plan::MaxBattery => r.find_mode("Max Battery").filter(|m| has_hotkey(*m)),
            Plan::Gaming | Plan::GamingOnBattery => Some(BALANCED),
            Plan::Turbo => Some(TURBO),
            Plan::Silent | Plan::LowPowerCharging => Some(SILENT),
        }
    }
}

fn listed(plans: &[Plan], r: &Reading) -> Vec<(Plan, i32)> {
    plans
        .iter()
        .filter_map(|p| Some((*p, p.mode(r)?)))
        .collect()
}

/// The state key of the plan last picked for a power source (V1's `last_pick_` keys).
fn pick_key(ac: bool) -> &'static str {
    if ac {
        "last_pick_ac"
    } else {
        "last_pick_battery"
    }
}
fn plan_named(name: &str) -> Option<Plan> {
    use Plan::*;
    [
        Work,
        Gaming,
        GamingOnBattery,
        Silent,
        MaxBattery,
        Turbo,
        LowPowerCharging,
    ]
    .into_iter()
    .find(|p| format!("{p:?}") == name)
}

/// The panel's mode list.
pub fn panel_plans(ac: bool, r: &Reading) -> Vec<(Plan, i32)> {
    use Plan::*;
    listed(
        if ac {
            &[Work, Gaming, Turbo]
        } else {
            &[Silent, GamingOnBattery, Turbo]
        },
        r,
    )
}

/// Every plan worth offering in the plug/unplug popups.
pub fn hero_plans(ac: bool, r: &Reading) -> Vec<(Plan, i32)> {
    use Plan::*;
    listed(
        if ac {
            &[Work, Gaming, Turbo, LowPowerCharging]
        } else {
            &[Silent, MaxBattery, GamingOnBattery]
        },
        r,
    )
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GpuAction {
    PlanOnly,
    PlanAndGpu,
    /// Plan only: Eco would turn off a screen that hangs off the RTX.
    ScreenOnRtx,
}

/// Does a plan switch also change the GPU? Silent / Max Battery pair with Eco, Balanced / Turbo with
/// Standard; the GPU stays during a game and while an app uses the RTX.
pub fn gpu_action(eco: bool, standard: bool, game: bool, apps: bool, screen: bool) -> GpuAction {
    if (!eco && !standard) || game {
        GpuAction::PlanOnly
    } else if eco && screen {
        GpuAction::ScreenOnRtx
    } else if eco && apps {
        GpuAction::PlanOnly
    } else {
        GpuAction::PlanAndGpu
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GpuStep {
    Same,
    CloseGameFirst,
    /// Name the apps on the RTX first ([`Picker::rtx_apps`]).
    ConfirmEco,
    Switch,
    /// Ultimate, or leaving it: needs a restart, so explain first.
    ConfirmRestart,
}

pub fn gpu_step(current: i32, target: i32, game: bool) -> GpuStep {
    if target == current {
        GpuStep::Same
    } else if game {
        GpuStep::CloseGameFirst
    } else if target == ECO && current != ULTIMATE {
        GpuStep::ConfirmEco
    } else if target != ULTIMATE && current != ULTIMATE {
        GpuStep::Switch
    } else {
        GpuStep::ConfirmRestart
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Event {
    /// Power source changed (true = plugged in).
    Ac(bool),
    /// Battery percent changed (old, new).
    Percent(i32, i32),
    Resume,
    /// G-Helper rewrote its config.
    ConfigChanged,
    /// Glass's Games "Gaming" button.
    GameStart,
    GameStop,
    /// Windows session ending or the app quitting.
    Exit,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Notice {
    Plugged {
        limit_back: bool,
        session: Option<SessionStats>,
    },
    Unplugged,
    BatteryLow(i32),
    BatteryCritical(i32),
    WeakCharger(i32),
    /// Calibration moved to this step (1-3).
    Calibration(i32),
    /// Calibration finished; health before it started (-1 unknown).
    CalibrationDone {
        before: i32,
    },
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SessionStats {
    pub minutes: u32,
    pub used_pct: i32,
    pub watts: f64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Reason {
    Selected,
    Game,
    Restored,
    External,
    Power,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Change {
    pub mode: i32,
    pub reason: Reason,
    pub at_ms: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LimitError {
    /// A trip charge or calibration holds it at 100 %.
    Held,
    Device(Fault),
}

/// V1's state.txt: key=value lines, written to a copy and swapped in. Same keys and format.
pub struct State {
    path: Option<PathBuf>,
    values: BTreeMap<String, String>,
    read_only: bool,
}

const TICKS_AT_UNIX: i64 = 621_355_968_000_000_000;

impl State {
    /// In memory only (tests).
    pub fn memory() -> Self {
        Self {
            path: None,
            values: BTreeMap::new(),
            read_only: false,
        }
    }
    /// `dir\state.txt`; read_only never writes (preview).
    pub fn open(dir: &Path, read_only: bool) -> Self {
        Self::open_file(dir, "state.txt", read_only)
    }
    /// Another key=value file in `dir` (the UI's extras.txt: core owns state.txt).
    pub fn open_file(dir: &Path, name: &str, read_only: bool) -> Self {
        let path = dir.join(name);
        let tmp = path.with_extension("txt.tmp");
        // A save that failed halfway can leave only the .tmp.
        let from = if !path.exists() && tmp.exists() {
            &tmp
        } else {
            &path
        };
        let (text, read_only) = match std::fs::read_to_string(from) {
            Ok(t) => (t, read_only),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => (String::new(), read_only),
            // shortcut: unreadable now = read-only for this run (never saved over); V1 merged later.
            Err(_) => (String::new(), true),
        };
        if !read_only {
            let _ = std::fs::create_dir_all(dir);
        }
        let values = text
            .lines()
            .filter_map(|l| l.split_once('='))
            .filter(|(k, _)| !k.is_empty())
            .map(|(k, v)| (k.to_owned(), v.to_owned()))
            .collect();
        Self {
            path: Some(path),
            values,
            read_only,
        }
    }
    pub fn values(&self) -> &BTreeMap<String, String> {
        &self.values
    }
    pub fn get(&self, key: &str) -> Option<&str> {
        self.values.get(key).map(String::as_str)
    }
    pub fn long(&self, key: &str) -> i64 {
        self.get(key).and_then(|v| v.parse().ok()).unwrap_or(0)
    }
    /// Stored as .NET UTC ticks, like V1; Unix milliseconds out.
    pub fn time(&self, key: &str) -> Option<u64> {
        let t = self.long(key);
        (t > TICKS_AT_UNIX).then(|| ((t - TICKS_AT_UNIX) / 10_000) as u64)
    }
    pub fn set(&mut self, key: &str, value: impl ToString) {
        self.values.insert(key.to_owned(), value.to_string());
        self.save();
    }
    pub fn set_time(&mut self, key: &str, ms: u64) {
        self.set(key, ms as i64 * 10_000 + TICKS_AT_UNIX);
    }
    pub fn remove(&mut self, key: &str) {
        if self.values.remove(key).is_some() {
            self.save();
        }
    }
    fn save(&self) {
        let (Some(path), false) = (&self.path, self.read_only) else {
            return;
        };
        let text: String = self
            .values
            .iter()
            .map(|(k, v)| format!("{k}={v}\r\n"))
            .collect();
        let tmp = path.with_extension("txt.tmp");
        let written = (|| {
            use std::io::Write;
            let mut f = std::fs::File::create(&tmp)?;
            f.write_all(text.as_bytes())?;
            f.sync_all()?; // on disk before the swap, so a power cut can't leave it empty
            drop(f);
            std::fs::rename(&tmp, path)
        })();
        if let Err(e) = written {
            self.log("state_save", e.raw_os_error().unwrap_or(-1).into());
        }
    }
    /// errors.log beside state.txt: a fixed kind and a number only, never names or paths.
    pub fn log(&self, kind: &'static str, code: i64) {
        let (Some(path), false) = (&self.path, self.read_only) else {
            return;
        };
        let file = path.with_file_name("errors.log");
        if std::fs::metadata(&file).is_ok_and(|m| m.len() > 256 * 1024) {
            let _ = std::fs::remove_file(&file);
        }
        let secs = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_secs());
        let _ = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(file)
            .and_then(|mut f| {
                use std::io::Write;
                writeln!(f, "{secs} {kind} {code}")
            });
    }
}

/// "1h 05m" / "45m".
pub fn duration(minutes: f64) -> String {
    let m = minutes as i64;
    if m >= 60 {
        format!("{}h {:02}m", m / 60, m % 60)
    } else {
        format!("{m}m")
    }
}

/// Time until the charge limit is reached; None when unknown or already there.
pub fn charge_eta(full_mwh: f64, now_mwh: f64, limit: i32, rate_mw: f64) -> Option<String> {
    let to_go = full_mwh * f64::from(limit) / 100.0 - now_mwh;
    (to_go > 0.0 && rate_mw > 0.0).then(|| duration(to_go / rate_mw * 60.0))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct GameRecord {
    before_mode: i32,
    before_gpu: i32,
    set_mode: i32,
    /// The request this record last queued (the game switch, then the way back).
    id: u64,
    /// GameStop came: the way back is retried every tick until G-Helper confirms it.
    ended: bool,
    /// Left by the last run (no GameStop will come): ticks in a row with no game seen.
    misses: Option<u8>,
}

/// Ticks in a row with no game before a record left by the last run is restored.
const CRASH_MISSES: u8 = 3;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Job {
    ChargeSoon,
    ChargeLate,
    /// Switch to the plan last picked for the new power source.
    AutoPlan,
}

pub struct Picker<B: Backend> {
    pub backend: B,
    pub state: State,
    queue: Arc<Requests>,
    live: Option<Reading>,
    ac: Option<bool>,
    known: Option<i32>,
    history: VecDeque<Change>,
    game: Option<GameRecord>,
    jobs: Vec<(u64, Job)>,
    /// The last request [`Picker::work`] took; a newer one is still queued.
    taken: u64,
    reasserted: u64,
    warned_low: bool,
    warned_critical: bool,
    warned_weak: bool,
}

impl<B: Backend> Picker<B> {
    /// Reads G-Helper and the battery, picks up a game restore left by a crash.
    pub fn new(backend: B, state: State, queue: Arc<Requests>, now: u64) -> Self {
        let mut p = Self {
            backend,
            state,
            queue,
            live: None,
            ac: None,
            known: None,
            history: VecDeque::new(),
            game: None,
            jobs: Vec::new(),
            taken: 0,
            reasserted: now,
            warned_low: false,
            warned_critical: false,
            warned_weak: false,
        };
        p.refresh(now);
        let b = p.backend.battery();
        p.ac = b.ac;
        match b.ac {
            Some(true) => p.state.remove("session_start"),
            Some(false) if p.state.get("session_start").is_none() => p.session_start(now, &b),
            _ => {}
        }
        // G-Helper applies its saved limit at startup and again a little later
        if p.charge_target().is_some() {
            p.schedule(Job::ChargeSoon, now + 30 * SEC);
            p.schedule(Job::ChargeLate, now + 90 * SEC);
        }
        let record: Option<Vec<i32>> = p
            .state
            .get("game_restore")
            .map(|v| v.split(',').filter_map(|n| n.parse().ok()).collect());
        if let Some([before_mode, before_gpu, set_mode]) = record.as_deref() {
            p.game = Some(GameRecord {
                before_mode: *before_mode,
                before_gpu: *before_gpu,
                set_mode: *set_mode,
                id: p.queue.latest(),
                ended: false,
                misses: Some(0),
            });
        }
        p
    }

    pub fn queue(&self) -> &Arc<Requests> {
        &self.queue
    }
    /// The last good read; None while G-Helper is unreadable.
    pub fn reading(&self) -> Option<&Reading> {
        self.live.as_ref()
    }
    pub fn mode(&self) -> Option<i32> {
        self.live.as_ref()?.mode
    }
    pub fn gpu(&self) -> i32 {
        self.live.as_ref().map_or(UNKNOWN, |r| r.gpu)
    }
    pub fn ac(&self) -> Option<bool> {
        self.ac
    }
    /// Up to five confirmed changes this session, newest first.
    pub fn history(&self) -> &VecDeque<Change> {
        &self.history
    }
    pub fn game_active(&self) -> bool {
        self.game.is_some()
    }
    /// When [`Picker::tick`] next has a job due.
    pub fn next_job(&self) -> Option<u64> {
        self.jobs.iter().map(|j| j.0).min()
    }

    /// Re-reads G-Helper; a mode it changed by itself goes into the history.
    pub fn refresh(&mut self, now: u64) {
        match self.backend.read() {
            Ok(r) => {
                self.see(r.mode, Reason::External, now);
                self.live = Some(r);
                // A limit chosen while G-Helper was unreadable stands against the limit it has now.
                if self.state.get("limit_ghelper").is_none()
                    && self.state.get("limit_chosen").is_some()
                    && let Some(c) = self.companion_limit()
                {
                    self.state.set("limit_ghelper", c);
                }
            }
            Err(f) => {
                self.live = None;
                self.state.log("read", f as i64);
            }
        }
    }

    fn see(&mut self, mode: Option<i32>, reason: Reason, now: u64) {
        let Some(m) = mode else { return };
        if self.known == Some(m) {
            return;
        }
        let baseline = self.known.is_none();
        self.known = Some(m);
        if !baseline {
            self.history.push_front(Change {
                mode: m,
                reason,
                at_ms: now,
            });
            self.history.truncate(5);
        }
    }

    fn schedule(&mut self, job: Job, at: u64) {
        self.jobs.retain(|j| j.1 != job);
        self.jobs.push((at, job));
    }

    /// Runs the newest pending request, waiting up to `wait` for one.
    pub fn work(&mut self, wait: Duration, now: u64) -> Option<Done> {
        let (id, r) = self.queue.take(wait)?;
        self.taken = id;
        Some(self.run(id, r, now))
    }

    /// A manual choice that reached G-Helper is never undone by automation.
    fn took(&mut self, origin: Origin) {
        if origin == Origin::Manual {
            self.drop_game();
        }
    }

    fn run(&mut self, id: u64, r: Request, now: u64) -> Done {
        let done = |outcome, actual| Done {
            id,
            request: r,
            outcome,
            actual,
        };
        let before = match self.backend.read() {
            Ok(b) => b,
            Err(f) => {
                self.live = None;
                self.state.log("request", f as i64);
                return done(Outcome::Failed(f), None);
            }
        };
        self.see(before.mode, Reason::External, now);
        self.live = Some(before.clone());
        if r.ac.is_some() && self.backend.battery().ac != r.ac {
            return done(Outcome::Skipped, before.mode);
        }
        if self.queue.latest() != id {
            return done(Outcome::Replaced, before.mode);
        }
        let mode = r.mode.filter(|m| before.mode != Some(*m));
        let mut gpu = r.gpu.filter(|g| *g != before.gpu);
        let mux = gpu.is_some_and(|g| g == ULTIMATE) || (gpu.is_some() && before.gpu == ULTIMATE);
        if mux && r.mode.is_some() {
            gpu = None; // a plan never touches the MUX: from Ultimate, Standard/Eco asks for a restart
        } else if gpu.is_some()
            && r.mode.is_none()
            && (self.backend.game_running()
                || (gpu == Some(ECO) && !mux && self.backend.screen_on_rtx()))
        {
            return done(Outcome::Blocked, before.mode);
        }
        if mode.is_none() && gpu.is_none() {
            if r.origin != Origin::Game {
                self.drop_game(); // already where the user or the way back wanted it
            }
            return done(Outcome::Already, before.mode);
        }
        if let Some(m) = mode {
            if let Err(f) = self.backend.send_mode(m) {
                self.state.log("send_mode", f as i64);
                return done(Outcome::Failed(f), before.mode);
            }
            self.took(r.origin);
        }
        if let Some(g) = gpu {
            if mode.is_some() {
                self.backend.wait(KEY_GAP_MS);
                if self.queue.latest() != id {
                    return done(Outcome::Replaced, before.mode);
                }
            }
            if let Err(f) = self.backend.send_gpu(g, before.gpu) {
                self.state.log("send_gpu", f as i64);
                return done(Outcome::Failed(f), before.mode);
            }
            self.took(r.origin);
            if mux {
                return done(Outcome::RestartNeeded, before.mode);
            }
        }
        let mut actual = before.mode;
        for delay in CONFIRM_DELAYS.into_iter().chain(std::iter::repeat_n(
            250,
            if gpu.is_some() { 33 } else { 17 },
        )) {
            if delay != 0 {
                self.backend.wait(delay);
            }
            if self.queue.latest() != id {
                return done(Outcome::Replaced, actual);
            }
            let Ok(after) = self.backend.read() else {
                continue; // mid-write: look again
            };
            actual = after.mode;
            // G-Helper publishes the mode and GPU in separate config writes.
            let ok =
                r.mode.is_none_or(|m| after.mode == Some(m)) && gpu.is_none_or(|g| after.gpu == g);
            self.live = Some(after);
            if ok {
                let reason = match r.origin {
                    Origin::Manual => Reason::Selected,
                    Origin::Game => Reason::Game,
                    Origin::Restore => Reason::Restored,
                    Origin::Power => Reason::Power,
                };
                if r.origin == Origin::Restore {
                    self.drop_game();
                }
                self.see(actual, reason, now);
                return done(Outcome::Confirmed, actual);
            }
        }
        self.see(actual, Reason::External, now);
        done(Outcome::TimedOut, actual)
    }

    /// Queues a plan; true = Eco was skipped because a screen hangs off the RTX (tell the user).
    /// A pick for a power source is remembered and comes back on the next switch to it.
    pub fn choose(&mut self, plan: Plan, ac: Option<bool>) -> Option<(u64, bool)> {
        let queued = self.queue_plan(plan, ac, Origin::Manual)?;
        self.jobs.retain(|j| j.1 != Job::AutoPlan); // the user's pick wins
        if let Some(ac) = ac {
            self.state.set(pick_key(ac), format!("{plan:?}"));
        }
        Some(queued)
    }

    fn queue_plan(&mut self, plan: Plan, ac: Option<bool>, origin: Origin) -> Option<(u64, bool)> {
        let mode = plan.mode(self.live.as_ref()?)?;
        let (gpu, note) = match plan {
            Plan::Work | Plan::Gaming | Plan::GamingOnBattery | Plan::Turbo => {
                (Some(STANDARD), false)
            }
            Plan::Silent | Plan::MaxBattery | Plan::LowPowerCharging => self.auto_gpu(mode),
        };
        let r = Request {
            ac,
            origin,
            ..Request::manual(Some(mode), gpu)
        };
        Some((self.queue.push(r), note))
    }

    /// The plan last picked for this power source, unless a game, a calibration or the user's own
    /// newer pick is in charge. Skipped by the worker if the source changed again.
    fn auto_plan(&mut self, now: u64) {
        let Some(ac) = self.ac else { return };
        let Some(plan) = self.state.get(pick_key(ac)).and_then(plan_named) else {
            return;
        };
        if self.game.is_some() || self.calib_step() > 0 || self.backend.game_running() {
            return;
        }
        self.refresh(now);
        let offered = self
            .live
            .as_ref()
            .is_some_and(|r| hero_plans(ac, r).iter().any(|p| p.0 == plan));
        if offered {
            self.queue_plan(plan, Some(ac), Origin::Power);
        }
    }

    /// A mode slot with the GPU that pairs with it (V1 `--mode`), same return as [`Picker::choose`].
    pub fn switch(&mut self, mode: i32) -> (u64, bool) {
        let (gpu, note) = self.auto_gpu(mode);
        (self.queue.push(Request::manual(Some(mode), gpu)), note)
    }

    fn auto_gpu(&mut self, mode: i32) -> (Option<i32>, bool) {
        let max = self.live.as_ref().and_then(|r| r.find_mode("Max Battery"));
        let eco = mode == SILENT || Some(mode) == max;
        let standard = mode == BALANCED
            || mode == TURBO
            || self.live.as_ref().and_then(|r| Plan::Work.mode(r)) == Some(mode);
        // Already there: nothing to ask the slow GPU and process checks.
        if (eco && self.gpu() == ECO) || (standard && self.gpu() == STANDARD) {
            return (None, false);
        }
        let game = (eco || standard) && self.backend.game_running();
        let screen = eco && !game && self.backend.screen_on_rtx();
        let apps =
            eco && !game && !screen && self.backend.rtx_apps().is_some_and(|a| !a.is_empty());
        match gpu_action(eco, standard, game, apps, screen) {
            GpuAction::PlanAndGpu => (Some(if eco { ECO } else { STANDARD }), false),
            GpuAction::PlanOnly => (None, false),
            GpuAction::ScreenOnRtx => (None, true),
        }
    }

    /// The GPU page. Queues the change unless the step asks the user first; then call
    /// [`Picker::gpu_request`] after they agree.
    pub fn set_gpu(&mut self, target: i32) -> GpuStep {
        let game = self.backend.game_running();
        let step = match gpu_step(self.gpu(), target, game) {
            GpuStep::ConfirmEco if self.rtx_apps().is_none_or(|a| a.is_empty()) => GpuStep::Switch,
            s => s,
        };
        if step == GpuStep::Switch {
            self.gpu_request(target);
        }
        step
    }
    pub fn gpu_request(&mut self, target: i32) -> u64 {
        self.queue.push(Request::manual(None, Some(target)))
    }
    pub fn rtx_apps(&mut self) -> Option<Vec<(String, u64)>> {
        self.backend.rtx_apps()
    }

    pub fn on(&mut self, event: Event, now: u64) -> Vec<Notice> {
        match event {
            Event::Ac(ac) => return self.on_ac(ac, now),
            Event::Percent(old, pct) => {
                return self.on_percent(old, pct, now).into_iter().collect();
            }
            Event::Resume => {
                self.refresh(now);
                if self.charge_target().is_some() {
                    self.schedule(Job::ChargeSoon, now + 10 * SEC);
                }
            }
            Event::ConfigChanged => self.refresh(now),
            Event::GameStart => self.game_start(),
            Event::GameStop => self.game_stop(),
            Event::Exit => {
                // A game still running keeps its record: the next start restores once it ends.
                if !self.backend.game_running() {
                    self.game_stop();
                }
                while self.work(Duration::ZERO, now).is_some() {}
                let _ = self.reapply();
            }
        }
        Vec::new()
    }

    /// Every 30 s: due jobs, the way back from a game, the 5-minute charge re-apply, trip and
    /// calibration.
    pub fn tick(&mut self, now: u64) -> Vec<Notice> {
        let due: Vec<Job> = self
            .jobs
            .iter()
            .filter(|j| j.0 <= now)
            .map(|j| j.1)
            .collect();
        self.jobs.retain(|j| j.0 > now);
        if due.iter().any(|j| *j != Job::AutoPlan) {
            let _ = self.reapply();
        }
        if due.contains(&Job::AutoPlan) {
            self.auto_plan(now);
        }
        if let Some(mut g) = self.game {
            if g.ended {
                self.restore();
            } else if let Some(n) = g.misses {
                // Only a record left by the last run guesses the end (this run's games wait for
                // GameStop), and only after several ticks in a row with none: alt-tab is one.
                g.misses = Some(if self.backend.game_running() {
                    0
                } else {
                    n + 1
                });
                self.game = Some(g);
                if g.misses >= Some(CRASH_MISSES) {
                    self.game_stop();
                }
            }
        }
        // G-Helper puts its own limit back now and then
        if now.saturating_sub(self.reasserted) >= 5 * MIN {
            self.reasserted = now;
            let _ = self.reapply();
        }
        if self.trip_active()
            && self.ac == Some(true)
            && self
                .state
                .time("trip_start")
                .is_some_and(|t| now.saturating_sub(t) > 36 * 60 * MIN)
        {
            let _ = self.end_trip();
        }
        self.calib_advance(now).into_iter().collect()
    }

    fn game_start(&mut self) {
        let gaming = Request {
            origin: Origin::Game,
            ..Request::manual(Some(BALANCED), Some(STANDARD))
        };
        if let Some(g) = self.game {
            if !g.ended && g.misses.is_none() {
                return; // the same game reported twice
            }
            // The last game's way back hasn't landed: its record holds the true pre-game state.
            self.state.set(
                "game_restore",
                format!("{},{},{BALANCED}", g.before_mode, g.before_gpu),
            );
            let id = self.queue.push(gaming);
            self.game = Some(GameRecord {
                set_mode: BALANCED,
                id,
                ended: false,
                misses: None,
                ..g
            });
            return;
        }
        let Ok(r) = self.backend.read() else {
            self.queue.push(gaming); // nothing known to restore to
            return;
        };
        let Some(before_mode) = r.mode else {
            self.queue.push(gaming);
            return;
        };
        self.state.set(
            "game_restore",
            format!("{before_mode},{},{BALANCED}", r.gpu),
        );
        let id = self.queue.push(gaming);
        self.game = Some(GameRecord {
            before_mode,
            before_gpu: r.gpu,
            set_mode: BALANCED,
            id,
            ended: false,
            misses: None,
        });
    }

    fn drop_game(&mut self) {
        self.state.remove("game_restore");
        self.game = None;
    }

    fn game_stop(&mut self) {
        let Some(g) = self.game.as_mut() else { return };
        g.ended = true;
        self.restore();
    }

    /// Queues the way back to the pre-game mode. The record stays (and this is retried every tick)
    /// until G-Helper confirms it, so a crash or a failed send can't lose it.
    fn restore(&mut self) {
        let Some(g) = self.game else { return };
        let latest = self.queue.latest();
        let queued = latest != self.taken;
        if queued && latest != g.id {
            return; // the user's pick is queued: it decides
        }
        let Ok(r) = self.backend.read() else {
            return; // G-Helper unreadable: next tick
        };
        // Changed by G-Helper or a power change during the game: theirs now. Unless our own
        // request hasn't run yet (the way back simply replaces it).
        if r.mode != Some(g.set_mode) && !queued {
            self.drop_game();
            return;
        }
        let gpu = match g.before_gpu {
            ECO if self.auto_gpu(SILENT).0 == Some(ECO) => Some(ECO),
            STANDARD => Some(STANDARD),
            _ => None,
        };
        let id = self.queue.push(Request {
            origin: Origin::Restore,
            ..Request::manual(Some(g.before_mode), gpu)
        });
        self.game = Some(GameRecord { id, ..g });
    }

    fn on_ac(&mut self, ac: bool, now: u64) -> Vec<Notice> {
        if self.ac == Some(ac) {
            return Vec::new(); // the same change reported twice
        }
        self.ac = Some(ac);
        self.warned_weak = false;
        let b = self.backend.battery();
        let mut out = Vec::new();
        if ac {
            self.warned_low = false;
            self.warned_critical = false;
            let session = self.session_end(now, &b);
            let limit_back = self.trip_on_plug(now);
            out.push(Notice::Plugged {
                limit_back,
                session,
            });
            if self.calib_step() == 2 {
                if b.percent.is_some_and(|p| p <= 8) {
                    self.state.set("calib_step", 3);
                }
                out.push(Notice::Calibration(self.calib_step()));
            }
        } else {
            self.session_start(now, &b);
            if self.trip_active() {
                self.state.set_time("trip_unplug", now);
            }
            out.push(Notice::Unplugged);
        }
        // G-Helper puts its own limit back on every power change
        if self.charge_target().is_some() {
            self.schedule(Job::ChargeSoon, now + 6 * SEC);
            self.schedule(Job::ChargeLate, now + 20 * SEC);
        }
        self.schedule(Job::AutoPlan, now + AUTO_PLAN_MS);
        out
    }

    fn on_percent(&mut self, old: i32, pct: i32, now: u64) -> Option<Notice> {
        if let Some(n) = self.calib_advance(now) {
            return Some(n);
        }
        let b = self.backend.battery();
        match b.ac {
            Some(false) if self.calib_step() != 2 && (0..=100).contains(&pct) => {
                if !self.warned_critical && old > 10 && pct <= 10 {
                    self.warned_low = true;
                    self.warned_critical = true;
                    Some(Notice::BatteryCritical(pct))
                } else if !self.warned_low && old > 20 && pct <= 20 {
                    self.warned_low = true;
                    Some(Notice::BatteryLow(pct))
                } else {
                    None
                }
            }
            Some(true) if !self.warned_weak && pct < old && b.rate_mw.is_some_and(|r| r < 0) => {
                self.warned_weak = true;
                Some(Notice::WeakCharger(pct))
            }
            _ => None,
        }
    }

    // ---- Charge limit ----

    fn companion_limit(&self) -> Option<i32> {
        self.live
            .as_ref()
            .map(|r| r.charge_limit.unwrap_or(DEFAULT_LIMIT))
    }
    /// A limit picked here. It stands until G-Helper's own limit changes; unknown while G-Helper
    /// is unreadable.
    pub fn chosen_limit(&self) -> Option<i32> {
        let chosen = i32::try_from(self.state.long("limit_chosen")).ok()?;
        let companion = self.companion_limit()?;
        let base = self.state.get("limit_ghelper");
        (LIMITS.contains(&chosen)
            && (base.is_none() || self.state.long("limit_ghelper") == i64::from(companion)))
        .then_some(chosen)
    }
    pub fn saved_limit(&self) -> i32 {
        self.chosen_limit().unwrap_or_else(|| {
            self.companion_limit()
                .filter(|l| LIMITS.contains(l))
                .unwrap_or(DEFAULT_LIMIT)
        })
    }
    pub fn trip_active(&self) -> bool {
        self.state.get("trip_start").is_some()
    }
    pub fn calib_step(&self) -> i32 {
        self.state.long("calib_step") as i32
    }
    pub fn held(&self) -> bool {
        self.trip_active() || self.calib_step() > 0
    }
    fn charge_target(&self) -> Option<i32> {
        if self.held() {
            Some(100)
        } else {
            self.chosen_limit()
        }
    }
    /// Writes the held or chosen limit again (G-Helper re-applies its own on power changes).
    pub fn reapply(&mut self) -> Result<(), Fault> {
        let Some(t) = self.charge_target() else {
            return Ok(());
        };
        self.backend
            .set_charge(t)
            .inspect_err(|f| self.state.log("charge", *f as i64))
    }
    fn release(&mut self) -> Result<(), Fault> {
        if self.held() {
            return Ok(());
        }
        let l = self.saved_limit();
        self.backend
            .set_charge(l)
            .inspect_err(|f| self.state.log("charge", *f as i64))
    }
    /// Clamped to 40-100 and kept after power changes and restarts.
    pub fn set_limit(&mut self, pct: i32) -> Result<i32, LimitError> {
        let pct = pct.clamp(*LIMITS.start(), *LIMITS.end());
        if self.held() {
            return Err(LimitError::Held);
        }
        self.backend.set_charge(pct).map_err(LimitError::Device)?;
        self.state.set("limit_chosen", pct);
        match self.companion_limit() {
            Some(c) => self.state.set("limit_ghelper", c),
            None => self.state.remove("limit_ghelper"), // learnt at the next good read
        }
        Ok(pct)
    }
    /// Charge to 100 % once; the limit returns on the first plug-in after 30 min away, or after 36 h.
    pub fn start_trip(&mut self, now: u64) -> Result<(), Fault> {
        self.state.set_time("trip_start", now);
        self.state.remove("trip_unplug");
        self.reapply()
    }
    pub fn end_trip(&mut self) -> Result<(), Fault> {
        self.state.remove("trip_start");
        self.state.remove("trip_unplug");
        self.release()
    }
    fn trip_on_plug(&mut self, now: u64) -> bool {
        let Some(unplugged) = self.state.time("trip_unplug") else {
            return false;
        };
        if !self.trip_active() {
            return false;
        }
        if now.saturating_sub(unplugged) >= 30 * MIN {
            let _ = self.end_trip();
            return true;
        }
        self.state.remove("trip_unplug");
        false
    }

    // ---- Calibration: charge to 100 %, run down to ~5 %, charge to 100 % ----

    /// `health` = battery health % before (from the stats), -1 unknown.
    pub fn calib_start(&mut self, health: i32, now: u64) -> Option<Notice> {
        self.state.remove("trip_start");
        self.state.remove("trip_unplug");
        self.state.set("calib_before", health);
        self.state.remove("calib_full");
        self.state.set("calib_step", 1);
        let _ = self.reapply();
        Some(self.calib_advance(now).unwrap_or(Notice::Calibration(1)))
    }
    pub fn calib_cancel(&mut self) {
        self.state.remove("calib_step");
        self.state.remove("calib_full");
        let _ = self.release();
    }
    fn calib_advance(&mut self, now: u64) -> Option<Notice> {
        let step = self.calib_step();
        if step == 0 {
            return None;
        }
        let b = self.backend.battery();
        let (Some(pct), Some(ac)) = (b.percent, b.ac) else {
            return None; // unknown is not empty or full
        };
        let full = ac && (pct >= 100 || (pct >= 99 && !b.charging));
        if (step == 1 && full) || (step == 2 && !ac && pct <= 6) {
            self.state.set("calib_step", step + 1);
            return Some(Notice::Calibration(step + 1));
        }
        if step != 3 {
            return None;
        }
        if full && self.state.time("calib_full").is_none() {
            self.state.set_time("calib_full", now);
        }
        // Give the gauge 15 minutes at full to settle its new capacity
        let settled = self
            .state
            .time("calib_full")
            .is_some_and(|t| !ac || now.saturating_sub(t) >= 15 * MIN);
        if !settled {
            return None;
        }
        let before = self.state.long("calib_before") as i32;
        self.state.remove("calib_step");
        self.state.remove("calib_full");
        let _ = self.release();
        Some(Notice::CalibrationDone { before })
    }

    // ---- One stretch on battery, from unplug to plug-in ----

    fn session_start(&mut self, now: u64, b: &Battery) {
        if let (Some(mwh), Some(pct)) = (b.remaining_mwh, b.percent) {
            self.state.set_time("session_start", now);
            self.state.set("session_mwh", mwh);
            self.state.set("session_pct", pct);
        }
    }
    fn session_end(&mut self, now: u64, b: &Battery) -> Option<SessionStats> {
        let start = self.state.time("session_start")?;
        self.state.remove("session_start");
        let minutes = now.saturating_sub(start) as f64 / MIN as f64;
        let used_mwh = self.state.long("session_mwh") as f64 - f64::from(b.remaining_mwh?);
        let used_pct = self.state.long("session_pct") as i32 - b.percent?;
        if minutes < 10.0 || used_mwh <= 0.0 || used_pct < 1 {
            return None;
        }
        let watts = used_mwh / 1000.0 / (minutes / 60.0);
        self.state.set(
            "last_session",
            format!(
                "{} · {used_pct}% used · {watts:.0} W avg",
                duration(minutes)
            ),
        );
        Some(SessionStats {
            minutes: minutes as u32,
            used_pct,
            watts,
        })
    }
}

/// Scriptable [`Backend`] for tests and previews: never touches hardware.
pub struct Fake {
    /// None = G-Helper unavailable (reads fail with `read_fault`).
    pub config: Option<Reading>,
    pub read_fault: Fault,
    pub write_fault: Option<Fault>,
    pub charge_fault: Option<Fault>,
    pub battery: Battery,
    pub game: bool,
    pub screen_on_rtx: bool,
    pub rtx_apps: Option<Vec<(String, u64)>>,
    /// Reads after a send before G-Helper shows it; None = it never does (a stuck companion).
    pub lag: Option<u32>,
    /// Called with the read count on every read (e.g. to push a newer request mid-flight).
    pub on_read: Option<Box<dyn FnMut(u32) + Send>>,
    pub modes_sent: Vec<i32>,
    pub gpus_sent: Vec<i32>,
    pub charges_set: Vec<i32>,
    pub reads: u32,
    pub waited_ms: u64,
    pending: Vec<(u32, bool, i32)>,
}

impl Fake {
    pub fn new(mode: i32, gpu: i32) -> Self {
        Self {
            config: Some(Reading {
                mode: Some(mode),
                gpu,
                charge_limit: Some(DEFAULT_LIMIT),
                names: vec![(3, "Plugged In".into()), (4, "Max Battery".into())],
            }),
            read_fault: Fault::Unavailable,
            write_fault: None,
            charge_fault: None,
            battery: Battery {
                percent: Some(50),
                ac: Some(true),
                charging: true,
                remaining_mwh: Some(40_000),
                full_mwh: Some(80_000),
                rate_mw: Some(20_000),
            },
            game: false,
            screen_on_rtx: false,
            rtx_apps: Some(Vec::new()),
            lag: Some(0),
            on_read: None,
            modes_sent: Vec::new(),
            gpus_sent: Vec::new(),
            charges_set: Vec::new(),
            reads: 0,
            waited_ms: 0,
            pending: Vec::new(),
        }
    }
    fn sent(&mut self, gpu: bool, v: i32) -> Result<(), Fault> {
        if let Some(f) = self.write_fault {
            return Err(f);
        }
        let list = if gpu {
            &mut self.gpus_sent
        } else {
            &mut self.modes_sent
        };
        list.push(v);
        if let Some(lag) = self.lag {
            self.pending.push((lag, gpu, v));
        }
        Ok(())
    }
}

impl Backend for Fake {
    fn read(&mut self) -> Result<Reading, Fault> {
        self.reads += 1;
        if let Some(f) = self.on_read.as_mut() {
            f(self.reads);
        }
        let config = self.config.as_mut().ok_or(self.read_fault)?;
        for p in &mut self.pending {
            if p.0 == 0 {
                if p.1 {
                    config.gpu = p.2;
                } else {
                    config.mode = Some(p.2);
                }
            }
            p.0 = p.0.wrapping_sub(1);
        }
        self.pending.retain(|p| p.0 != u32::MAX);
        Ok(config.clone())
    }
    fn battery(&mut self) -> Battery {
        self.battery
    }
    fn send_mode(&mut self, mode: i32) -> Result<(), Fault> {
        self.sent(false, mode)
    }
    fn send_gpu(&mut self, target: i32, _current: i32) -> Result<(), Fault> {
        self.sent(true, target)
    }
    fn set_charge(&mut self, percent: i32) -> Result<(), Fault> {
        if let Some(f) = self.charge_fault {
            return Err(f);
        }
        self.charges_set.push(percent);
        Ok(())
    }
    fn game_running(&mut self) -> bool {
        self.game
    }
    fn screen_on_rtx(&mut self) -> bool {
        self.screen_on_rtx
    }
    fn rtx_apps(&mut self) -> Option<Vec<(String, u64)>> {
        self.rtx_apps.clone()
    }
    fn wait(&mut self, ms: u64) {
        self.waited_ms += ms;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const T0: u64 = 1_800_000_000_000;

    fn picker(fake: Fake) -> Picker<Fake> {
        Picker::new(fake, State::memory(), Arc::default(), T0)
    }
    fn work(p: &mut Picker<Fake>) -> Done {
        p.work(Duration::ZERO, T0).expect("a request")
    }
    #[test]
    fn config_parsing() {
        let r = parse_config(
            r#"{"performance_mode":2,"gpu_mode":0,"charge_limit":75,"mode_name_3":"Plugged In"}"#,
        )
        .expect("complete");
        assert_eq!((r.mode, r.gpu, r.charge_limit), (Some(2), ECO, Some(75)));
        assert_eq!(r.find_mode("Plugged In"), Some(3));
        assert_eq!(
            (r.name(2), r.name(3), r.name(4)),
            ("Silent", "Plugged In", "Custom")
        );
        assert_eq!(parse_config(r#"{"performance_mode":2,"#), None);
        assert_eq!(parse_config(r#"{"performance_mode":2,"nested":{}"#), None);
        let r = parse_config(r#"{"performance_mode":-1}"#).expect("json");
        assert_eq!((r.mode, r.gpu, r.charge_limit), (None, UNKNOWN, None));
    }

    #[test]
    fn repeated_requests_coalesce() {
        let mut p = picker(Fake::new(BALANCED, STANDARD));
        for m in [TURBO, SILENT, BALANCED, 3, SILENT] {
            p.queue().push(Request::manual(Some(m), None));
        }
        let d = work(&mut p);
        assert_eq!((d.outcome, d.actual), (Outcome::Confirmed, Some(SILENT)));
        assert_eq!(p.backend.modes_sent, [SILENT]);
        assert!(p.work(Duration::ZERO, T0).is_none());
        assert_eq!(p.history()[0].reason, Reason::Selected);
    }

    #[test]
    fn newest_wins_after_slow_completion() {
        let mut fake = Fake::new(BALANCED, STANDARD);
        fake.lag = Some(3);
        let q: Arc<Requests> = Arc::default();
        let late = q.clone();
        fake.on_read = Some(Box::new(move |n| {
            if n == 3 {
                late.push(Request::manual(Some(TURBO), None));
            }
        }));
        let mut p = Picker::new(fake, State::memory(), q, T0);
        p.queue().push(Request::manual(Some(SILENT), None));
        assert_eq!(work(&mut p).outcome, Outcome::Replaced);
        let d = work(&mut p);
        assert_eq!((d.outcome, d.actual), (Outcome::Confirmed, Some(TURBO)));
        assert_eq!(p.backend.modes_sent, [SILENT, TURBO]);
    }

    #[test]
    fn prompt_confirmation_keeps_the_paired_key_gap() {
        for (gpu, expected) in [(None, 0), (Some(ECO), KEY_GAP_MS)] {
            let mut p = picker(Fake::new(BALANCED, STANDARD));
            p.queue().push(Request::manual(Some(SILENT), gpu));
            assert_eq!(work(&mut p).outcome, Outcome::Confirmed);
            assert_eq!(p.backend.waited_ms, expected);
            assert_eq!(p.backend.modes_sent, [SILENT]);
        }
    }

    #[test]
    fn timeout_is_not_success() {
        let mut fake = Fake::new(BALANCED, STANDARD);
        fake.lag = None;
        let mut p = picker(fake);
        p.queue().push(Request::manual(Some(SILENT), None));
        let d = work(&mut p);
        assert_eq!((d.outcome, d.actual), (Outcome::TimedOut, Some(BALANCED)));
        assert!(p.history().is_empty());
        assert_eq!(p.backend.waited_ms, 4500);
    }

    #[test]
    fn no_double_apply() {
        let mut p = picker(Fake::new(SILENT, ECO));
        p.queue().push(Request::manual(Some(SILENT), Some(ECO)));
        assert_eq!(work(&mut p).outcome, Outcome::Already);
        assert!(p.backend.modes_sent.is_empty() && p.backend.gpus_sent.is_empty());
    }

    #[test]
    fn unavailable_and_unsupported() {
        let mut fake = Fake::new(BALANCED, STANDARD);
        fake.config = None;
        let mut p = picker(fake);
        assert_eq!((p.mode(), p.gpu()), (None, UNKNOWN));
        p.queue().push(Request::manual(Some(SILENT), None));
        assert_eq!(work(&mut p).outcome, Outcome::Failed(Fault::Unavailable));
        assert!(p.backend.modes_sent.is_empty());
        assert_eq!(p.choose(Plan::Silent, None), None);

        let mut fake = Fake::new(BALANCED, STANDARD);
        fake.write_fault = Some(Fault::Denied);
        fake.charge_fault = Some(Fault::Unsupported);
        let mut p = picker(fake);
        p.queue().push(Request::manual(Some(SILENT), None));
        assert_eq!(work(&mut p).outcome, Outcome::Failed(Fault::Denied));
        assert_eq!(p.set_limit(60), Err(LimitError::Device(Fault::Unsupported)));
        assert_eq!((p.chosen_limit(), p.saved_limit()), (None, 80));
    }

    #[test]
    fn work_restores_standard_and_requires_both_readbacks() {
        let mut p = picker(Fake::new(SILENT, ECO));
        p.choose(Plan::Work, Some(true));
        assert_eq!(work(&mut p).outcome, Outcome::Confirmed);
        assert_eq!(p.backend.gpus_sent, [STANDARD]);
        let mut cli = picker(Fake::new(SILENT, ECO));
        cli.switch(3);
        assert_eq!(work(&mut cli).outcome, Outcome::Confirmed);
        assert_eq!(cli.backend.gpus_sent, [STANDARD]);
        let mut fake = Fake::new(3, ECO);
        fake.lag = None;
        let mut p = picker(fake);
        p.choose(Plan::Work, Some(true));
        assert_eq!(work(&mut p).outcome, Outcome::TimedOut);
        assert_eq!(p.backend.gpus_sent, [STANDARD]);
    }

    #[test]
    fn gpu_hotplug_may_finish_after_the_old_timeout() {
        let mut fake = Fake::new(SILENT, STANDARD);
        // Performance mode is already Silent when the late GPU answer arrives.
        fake.lag = Some(27);
        let mut p = picker(fake);
        p.queue().push(Request::manual(Some(SILENT), Some(ECO)));
        let answer = work(&mut p);
        assert_eq!(answer.outcome, Outcome::Confirmed);
        assert!(p.backend.waited_ms > 4500 && p.backend.waited_ms < 8000);
        assert_eq!(p.backend.gpus_sent, [ECO]);
        assert_eq!(p.gpu(), ECO);
    }

    #[test]
    fn gpu_modes() {
        let mut p = picker(Fake::new(BALANCED, UNKNOWN));
        assert_eq!(p.gpu(), UNKNOWN);
        p.choose(Plan::Turbo, None);
        assert_eq!(work(&mut p).outcome, Outcome::Confirmed);
        assert_eq!(p.backend.gpus_sent, [STANDARD]);

        let mut p = picker(Fake::new(BALANCED, ULTIMATE));
        p.choose(Plan::Silent, None);
        work(&mut p);
        assert!(
            p.backend.gpus_sent.is_empty(),
            "a plan never touches the MUX"
        );
        assert_eq!(p.set_gpu(STANDARD), GpuStep::ConfirmRestart);
        p.gpu_request(STANDARD);
        assert_eq!(work(&mut p).outcome, Outcome::RestartNeeded);
        p.backend.game = true;
        assert_eq!(p.set_gpu(ECO), GpuStep::CloseGameFirst);
        p.gpu_request(ECO);
        assert_eq!(work(&mut p).outcome, Outcome::Blocked);

        let mut p = picker(Fake::new(BALANCED, STANDARD));
        p.backend.rtx_apps = Some(vec![("app".into(), 1)]);
        assert_eq!(p.set_gpu(ECO), GpuStep::ConfirmEco);
        p.backend.rtx_apps = None;
        assert_eq!(p.set_gpu(ECO), GpuStep::Switch);
        assert_eq!(work(&mut p).outcome, Outcome::Confirmed);
        assert_eq!(p.gpu(), ECO);
        // Already on Eco: no GPU step, and none of the slow GPU checks.
        p.backend.screen_on_rtx = true;
        let (_, note) = p.choose(Plan::Silent, None).expect("known");
        assert!(!note);
        assert_eq!(work(&mut p).request.gpu, None);

        let mut p = picker(Fake::new(BALANCED, STANDARD));
        p.backend.screen_on_rtx = true;
        let (_, note) = p.choose(Plan::Silent, None).expect("known");
        assert!(note);
        assert_eq!(work(&mut p).request.gpu, None);
    }

    #[test]
    fn gpu_action_table() {
        use GpuAction::*;
        assert_eq!(gpu_action(true, false, false, false, false), PlanAndGpu);
        assert_eq!(gpu_action(true, false, false, false, true), ScreenOnRtx);
        assert_eq!(gpu_action(false, true, false, false, true), PlanAndGpu);
        assert_eq!(gpu_action(true, false, true, false, true), PlanOnly);
        assert_eq!(gpu_action(true, false, false, true, false), PlanOnly);
        assert_eq!(gpu_action(false, false, false, false, true), PlanOnly);
    }

    #[test]
    fn plans_follow_power_source_and_names() {
        let r = parse_config(r#"{"performance_mode":0,"mode_name_3":"Plugged In"}"#).expect("json");
        let ids = |v: Vec<(Plan, i32)>| v.into_iter().map(|p| p.0).collect::<Vec<_>>();
        assert_eq!(
            ids(panel_plans(true, &r)),
            [Plan::Work, Plan::Gaming, Plan::Turbo]
        );
        assert_eq!(
            ids(hero_plans(false, &r)),
            [Plan::Silent, Plan::GamingOnBattery]
        );
        assert_eq!(Plan::Work.mode(&r), Some(3));
    }

    #[test]
    fn charge_limits() {
        let mut p = picker(Fake::new(BALANCED, STANDARD));
        assert_eq!(p.saved_limit(), DEFAULT_LIMIT);
        assert_eq!(p.set_limit(30), Ok(40));
        assert_eq!(p.set_limit(150), Ok(100));
        assert_eq!(p.set_limit(60), Ok(60));
        assert_eq!(p.backend.charges_set, [40, 100, 60]);
        assert_eq!(p.saved_limit(), 60);
        // G-Helper's own limit changed: the local choice is stale
        p.backend.config.as_mut().expect("config").charge_limit = Some(90);
        p.refresh(T0);
        assert_eq!((p.chosen_limit(), p.saved_limit()), (None, 90));
        p.backend.config.as_mut().expect("config").charge_limit = Some(120);
        p.refresh(T0);
        assert_eq!(p.saved_limit(), DEFAULT_LIMIT);

        let mut p = picker(Fake::new(BALANCED, STANDARD));
        p.start_trip(T0).expect("trip");
        assert_eq!(p.set_limit(70), Err(LimitError::Held));
        p.end_trip().expect("end");
        assert_eq!(p.backend.charges_set, [100, 80]);
    }

    #[test]
    fn ac_changes_reconcile_once() {
        let mut fake = Fake::new(BALANCED, STANDARD);
        fake.battery.ac = Some(true);
        let mut p = picker(fake);
        p.set_limit(70).expect("set");
        p.backend.charges_set.clear();
        assert!(p.on(Event::Ac(true), T0).is_empty(), "already on AC");
        p.backend.battery.ac = Some(false);
        assert_eq!(p.on(Event::Ac(false), T0), [Notice::Unplugged]);
        assert!(p.on(Event::Ac(false), T0 + 1).is_empty());
        p.tick(T0 + 6 * SEC);
        p.tick(T0 + 20 * SEC);
        p.tick(T0 + 60 * SEC);
        assert_eq!(p.backend.charges_set, [70, 70]);
        // a popup's choice for the old power source is dropped
        p.queue().push(Request {
            ac: Some(true),
            ..Request::manual(Some(SILENT), None)
        });
        assert_eq!(work(&mut p).outcome, Outcome::Skipped);
    }

    #[test]
    fn power_change_brings_back_the_last_pick_for_that_source() {
        let mut fake = Fake::new(3, STANDARD);
        fake.battery.ac = Some(false);
        let mut p = picker(fake);
        // Picked on battery, then on AC: each is remembered for its source.
        p.choose(Plan::Silent, Some(false));
        assert_eq!(work(&mut p).outcome, Outcome::Confirmed);
        p.backend.battery.ac = Some(true);
        p.on(Event::Ac(true), T0);
        let before = p.queue().latest();
        p.tick(T0 + AUTO_PLAN_MS);
        assert_eq!(p.queue().latest(), before, "nothing picked for AC yet");
        p.choose(Plan::Work, Some(true));
        assert_eq!(work(&mut p).actual, Some(3));
        // Unplugged: G-Helper gets its 3 s first, then the battery pick comes back.
        p.backend.battery.ac = Some(false);
        p.on(Event::Ac(false), T0 + 10 * SEC);
        p.tick(T0 + 11 * SEC);
        assert!(p.work(Duration::ZERO, T0).is_none(), "not before 3 s");
        p.tick(T0 + 13 * SEC);
        let d = work(&mut p);
        assert_eq!(
            (d.outcome, d.request.origin),
            (Outcome::Confirmed, Origin::Power)
        );
        assert_eq!(d.request.ac, Some(false));
        assert_eq!(p.history()[0].reason, Reason::Power);
        // The user's own pick right after plugging in wins.
        p.backend.battery.ac = Some(true);
        p.on(Event::Ac(true), T0 + 20 * SEC);
        p.choose(Plan::Turbo, Some(true));
        work(&mut p);
        p.tick(T0 + 25 * SEC);
        assert!(p.work(Duration::ZERO, T0).is_none());
        // Not during a game.
        p.backend.game = true;
        p.backend.battery.ac = Some(false);
        p.on(Event::Ac(false), T0 + 30 * SEC);
        p.tick(T0 + 35 * SEC);
        assert!(p.work(Duration::ZERO, T0).is_none());
        assert_eq!(p.state.get("last_pick_ac"), Some("Turbo"));
    }

    #[test]
    fn double_resume_applies_once() {
        let mut p = picker(Fake::new(BALANCED, STANDARD));
        p.set_limit(70).expect("set");
        p.backend.charges_set.clear();
        p.on(Event::Resume, T0);
        p.on(Event::Resume, T0 + 2 * SEC);
        p.tick(T0 + 15 * SEC);
        p.tick(T0 + 30 * SEC);
        assert_eq!(p.backend.charges_set, [70]);
        assert!(p.backend.modes_sent.is_empty());
    }

    #[test]
    fn trip_ends_on_plug_after_30_minutes() {
        let mut p = picker(Fake::new(BALANCED, STANDARD));
        p.start_trip(T0).expect("trip");
        p.backend.battery.ac = Some(false);
        p.on(Event::Ac(false), T0);
        p.backend.battery.ac = Some(true);
        let n = p.on(Event::Ac(true), T0 + 31 * MIN);
        assert!(matches!(
            n[0],
            Notice::Plugged {
                limit_back: true,
                ..
            }
        ));
        assert!(!p.trip_active());
        assert_eq!(p.backend.charges_set, [100, 80]);
    }

    #[test]
    fn game_restores_exact_mode_once() {
        let mut p = picker(Fake::new(SILENT, ECO));
        p.on(Event::GameStart, T0);
        p.on(Event::GameStart, T0);
        assert_eq!(work(&mut p).outcome, Outcome::Confirmed);
        assert_eq!((p.mode(), p.gpu()), (Some(BALANCED), STANDARD));
        p.backend.game = true;
        p.tick(T0);
        p.backend.game = false;
        p.tick(T0 + 30 * SEC);
        p.on(Event::GameStop, T0);
        let d = work(&mut p);
        assert_eq!(
            (d.outcome, d.request.origin),
            (Outcome::Confirmed, Origin::Restore)
        );
        assert_eq!((p.mode(), p.gpu()), (Some(SILENT), ECO));
        assert!(p.work(Duration::ZERO, T0).is_none());
        assert_eq!(p.backend.modes_sent, [BALANCED, SILENT]);
        assert!(p.state.get("game_restore").is_none());
    }

    #[test]
    fn manual_choice_beats_automation() {
        let mut p = picker(Fake::new(SILENT, ECO));
        p.on(Event::GameStart, T0);
        work(&mut p);
        p.choose(Plan::Turbo, None);
        work(&mut p);
        p.on(Event::GameStop, T0);
        assert!(p.work(Duration::ZERO, T0).is_none());
        assert_eq!(p.mode(), Some(TURBO));

        // changed by G-Helper itself (e.g. its own AC rule) during the game
        let mut p = picker(Fake::new(SILENT, ECO));
        p.on(Event::GameStart, T0);
        work(&mut p);
        p.backend.config.as_mut().expect("config").mode = Some(TURBO);
        p.on(Event::GameStop, T0);
        assert!(p.work(Duration::ZERO, T0).is_none());
    }

    #[test]
    fn crash_recovery_and_exit_restore_once() {
        let mut state = State::memory();
        state.set("game_restore", "2,0,0");
        let mut p = Picker::new(Fake::new(BALANCED, STANDARD), state, Arc::default(), T0);
        assert!(p.game_active());
        // alt-tabbed across a tick: the misses start again
        for game in [false, false, true, false, false] {
            p.backend.game = game;
            p.tick(T0);
        }
        assert!(p.work(Duration::ZERO, T0).is_none() && p.game_active());
        p.tick(T0);
        assert_eq!(work(&mut p).request.mode, Some(SILENT));
        assert!(p.work(Duration::ZERO, T0).is_none() && !p.game_active());

        let mut p = picker(Fake::new(SILENT, ECO));
        p.on(Event::GameStart, T0);
        work(&mut p);
        p.backend.game = true;
        p.on(Event::Exit, T0);
        assert!(
            p.game_active(),
            "kept for the next start while the game runs"
        );
        p.backend.game = false;
        p.on(Event::Exit, T0);
        p.on(Event::Exit, T0);
        assert_eq!(p.backend.modes_sent, [BALANCED, SILENT]);
    }

    #[test]
    fn game_end_waits_for_game_stop() {
        let mut p = picker(Fake::new(SILENT, ECO));
        p.on(Event::GameStart, T0);
        work(&mut p);
        for _ in 0..5 {
            p.tick(T0); // alt-tabbed: no game in front
        }
        assert!(p.work(Duration::ZERO, T0).is_none() && p.game_active());
    }

    #[test]
    fn failed_restore_is_retried_and_survives_a_crash() {
        let mut p = picker(Fake::new(SILENT, ECO));
        p.on(Event::GameStart, T0);
        work(&mut p);
        p.on(Event::GameStop, T0);
        let config = p.backend.config.take();
        assert_eq!(work(&mut p).outcome, Outcome::Failed(Fault::Unavailable));
        assert!(p.state.get("game_restore").is_some());
        p.backend.config = config;
        p.tick(T0);
        let d = work(&mut p);
        assert_eq!(
            (d.outcome, d.request.origin),
            (Outcome::Confirmed, Origin::Restore)
        );
        assert!(!p.game_active() && p.state.get("game_restore").is_none());

        // crash between the stop and the way back: the next start restores
        let mut p = picker(Fake::new(SILENT, ECO));
        p.on(Event::GameStart, T0);
        work(&mut p);
        p.backend.write_fault = Some(Fault::Unavailable);
        p.on(Event::GameStop, T0);
        work(&mut p);
        let state = std::mem::replace(&mut p.state, State::memory());
        let mut p = Picker::new(Fake::new(BALANCED, STANDARD), state, Arc::default(), T0);
        for _ in 0..CRASH_MISSES {
            p.tick(T0);
        }
        assert_eq!(work(&mut p).outcome, Outcome::Confirmed);
        assert_eq!((p.mode(), p.gpu()), (Some(SILENT), ECO));
        assert!(!p.game_active());
    }

    #[test]
    fn manual_pick_that_never_ran_keeps_the_game() {
        let mut p = picker(Fake::new(SILENT, ECO));
        p.on(Event::GameStart, T0);
        work(&mut p);
        p.queue().push(Request {
            ac: Some(false),
            ..Request::manual(Some(TURBO), None)
        });
        assert_eq!(work(&mut p).outcome, Outcome::Skipped);
        assert!(p.game_active());
        p.on(Event::GameStop, T0);
        assert_eq!(work(&mut p).request.origin, Origin::Restore);
        assert_eq!(p.mode(), Some(SILENT));
    }

    #[test]
    fn game_start_takes_over_a_waiting_record() {
        let mut state = State::memory();
        state.set("game_restore", "2,0,0");
        let mut p = Picker::new(Fake::new(BALANCED, STANDARD), state, Arc::default(), T0);
        p.on(Event::GameStart, T0);
        assert_eq!(work(&mut p).request.origin, Origin::Game);
        for _ in 0..CRASH_MISSES + 1 {
            p.tick(T0); // a live game now: only GameStop ends it
        }
        assert!(p.game_active() && p.work(Duration::ZERO, T0).is_none());
        p.on(Event::GameStop, T0);
        assert_eq!(work(&mut p).outcome, Outcome::Confirmed);
        assert_eq!((p.mode(), p.gpu()), (Some(SILENT), ECO));
    }

    #[test]
    fn eco_blocked_while_a_screen_is_on_the_rtx() {
        let mut p = picker(Fake::new(BALANCED, STANDARD));
        p.backend.screen_on_rtx = true;
        assert_eq!(p.set_gpu(ECO), GpuStep::Switch);
        assert_eq!(work(&mut p).outcome, Outcome::Blocked);
        assert!(p.backend.gpus_sent.is_empty());
    }

    #[test]
    fn limit_chosen_while_unreadable_is_kept() {
        let mut fake = Fake::new(BALANCED, STANDARD);
        let config = fake.config.take();
        let mut p = picker(fake);
        assert_eq!(p.set_limit(60), Ok(60));
        assert_eq!(p.state.get("limit_ghelper"), None);
        p.backend.config = config;
        p.refresh(T0);
        assert_eq!(p.chosen_limit(), Some(60));
        p.backend.config.as_mut().expect("config").charge_limit = Some(90);
        p.refresh(T0);
        assert_eq!(p.chosen_limit(), None, "G-Helper's own limit changed");
    }

    #[test]
    fn battery_alerts_once() {
        let mut fake = Fake::new(SILENT, ECO);
        fake.battery.ac = Some(false);
        let mut p = picker(fake);
        assert_eq!(p.on(Event::Percent(21, 20), T0), [Notice::BatteryLow(20)]);
        assert!(p.on(Event::Percent(21, 20), T0).is_empty());
        assert_eq!(
            p.on(Event::Percent(11, 10), T0),
            [Notice::BatteryCritical(10)]
        );
        assert!(p.on(Event::Percent(11, 9), T0).is_empty());
        p.backend.battery.ac = Some(true);
        p.backend.battery.rate_mw = Some(-5_000);
        p.on(Event::Ac(true), T0);
        assert_eq!(p.on(Event::Percent(30, 29), T0), [Notice::WeakCharger(29)]);
        assert!(p.on(Event::Percent(29, 28), T0).is_empty());
    }

    #[test]
    fn calibration_steps() {
        let mut p = picker(Fake::new(BALANCED, STANDARD));
        assert_eq!(p.calib_start(91, T0), Some(Notice::Calibration(1)));
        p.backend.battery.percent = Some(100);
        assert_eq!(p.tick(T0), [Notice::Calibration(2)]);
        p.backend.battery = Battery {
            percent: Some(5),
            ac: Some(false),
            ..p.backend.battery
        };
        assert_eq!(p.tick(T0), [Notice::Calibration(3)]);
        p.backend.battery = Battery {
            percent: Some(100),
            ac: Some(true),
            ..p.backend.battery
        };
        assert!(p.tick(T0).is_empty());
        assert_eq!(
            p.tick(T0 + 15 * MIN),
            [Notice::CalibrationDone { before: 91 }]
        );
        // start, the 5-minute re-apply, then the release
        assert_eq!(p.backend.charges_set, [100, 100, 80]);
        assert!(!p.held());
    }

    #[test]
    fn history_keeps_five_and_skips_the_baseline() {
        let mut p = picker(Fake::new(BALANCED, STANDARD));
        for m in [1, 2, 3, 4, 0, 1] {
            p.backend.config.as_mut().expect("config").mode = Some(m);
            p.refresh(T0);
        }
        assert_eq!(p.history().len(), 5);
        assert_eq!(p.history()[0].mode, 1);
        assert!(p.history().iter().all(|c| c.reason == Reason::External));
    }

    #[test]
    fn eta_and_duration() {
        assert_eq!(
            charge_eta(70000.0, 35000.0, 80, 42000.0).as_deref(),
            Some("30m")
        );
        assert_eq!(charge_eta(70000.0, 57000.0, 80, 42000.0), None);
        assert_eq!(charge_eta(70000.0, 35000.0, 80, 0.0), None);
        assert_eq!(duration(65.0), "1h 05m");
    }

    #[test]
    fn state_file_is_atomic_and_v1_shaped() {
        let dir = std::env::temp_dir().join(format!("modepicker-state-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let mut s = State::open(&dir, false);
        s.set("limit_chosen", 70);
        s.set_time("trip_start", T0);
        s.remove("missing");
        let text = std::fs::read_to_string(dir.join("state.txt")).expect("saved");
        assert!(text.contains("limit_chosen=70\r\n"));
        assert!(!dir.join("state.txt.tmp").exists());
        // a save cut off after the rename removed the original leaves only the .tmp
        std::fs::rename(dir.join("state.txt"), dir.join("state.txt.tmp")).expect("move");
        let s = State::open(&dir, true);
        assert_eq!(
            (s.long("limit_chosen"), s.time("trip_start")),
            (70, Some(T0))
        );
        let mut ro = State::open(&dir, true);
        ro.set("x", 1);
        assert!(!dir.join("state.txt").exists(), "read-only never writes");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
