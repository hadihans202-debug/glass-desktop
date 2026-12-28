//! Battery, temperature, memory and busiest-app statistics (V1 BatteryStats, battery session,
//! Hogs, GpuWatch reads and Snap). A background thread does every OS read; the UI only calls
//! `Sampler::snapshot()`, which copies the last result under a short lock. Missing or stale
//! readings are `None` ("unavailable"), never zero.

mod health;
mod win;
pub(crate) use glass_sys::app_names::app_look;
pub use health::day_text;
pub use win::Windows;

use std::{
    collections::{BTreeMap, HashMap, VecDeque},
    fs, io,
    path::{Path, PathBuf},
    sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError},
    thread,
    time::{Duration, Instant, SystemTime},
};

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Timed<T> {
    pub value: T,
    pub at: Instant,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Battery {
    pub percent: Option<u8>,
    pub ac: Option<bool>,
    pub charging: Option<bool>,
    /// mW, negative while draining.
    pub rate_mw: Option<i32>,
    pub remaining_mwh: Option<u32>,
    /// Full-charge capacity now (wears down over the years).
    pub full_mwh: Option<u32>,
    /// What the processor package draws (mW), read only while the battery rests on the charger.
    pub chip_mw: Option<u32>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Memory {
    pub load_pct: u8,
    pub avail_bytes: u64,
    pub total_bytes: u64,
}

/// From Windows' battery report, read once in the background.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Report {
    pub design_mwh: u32,
    pub cycles: Option<u32>,
}

/// One app (all its processes with the same name together).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Hog {
    pub name: String,
    /// Friendly name from the exe's description, else `name`.
    pub label: String,
    pub path: Option<PathBuf>,
    /// % of the whole CPU.
    pub cpu: f64,
    /// Private memory (or dedicated GPU memory in `Apps::gpu`).
    pub bytes: u64,
    /// A normal windowed app in this session, not part of Windows.
    pub closable: bool,
    /// A normal app in this session with no window (tray apps).
    pub background: bool,
}
impl Hog {
    /// Not part of Windows: the panel may offer to end it.
    pub fn endable(&self) -> bool {
        self.closable || self.background
    }
}

/// V1 Snap: what's running, measured in the background.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Apps {
    /// % of the whole CPU used over the measured span.
    pub cpu_total: f64,
    /// Busiest first, Windows' own parts too (V1 TopCpu, 14).
    pub cpu: Vec<Hog>,
    /// Most private memory first; services and Windows' parts left out (V1 ByMemory, 14 names
    /// before filtering: the mem page shows the first 8 `endable`, Optimise the `closable`).
    pub memory: Vec<Hog>,
    /// Most dedicated memory on the discrete GPU first (V1 GpuWatch.Users, 8). `None`: the counter
    /// or adapter can't be read. Empty: nothing on it (Eco turns it off).
    pub gpu: Option<Vec<Hog>>,
    /// Busiest on a graphics chip first, while the GPU page is open: `cpu` is how much of its
    /// busiest engine it uses (%), `bytes` its memory on the discrete GPU.
    pub gpu_busy: Vec<Hog>,
    /// The other apps of this session, too quiet for `cpu` and `memory` (Windows' own left out).
    pub open: Vec<Hog>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BatteryPoint {
    pub when: SystemTime,
    pub percent: u8,
    pub mode: i32,
}

/// How a stretch on battery ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RunEnd {
    /// Seen happening, or the charger went in while the PC slept.
    Plugged,
    /// Last seen at 5 % or less, then the PC went off.
    Died,
    /// The PC was off or the app closed, and it came back on the charger: no end time.
    Unknown,
}

/// One stretch on battery, from unplugging to the charger (or empty), in real time, not projected.
/// `points[0]` is the unplug; later points are charge or mode changes.
#[derive(Clone, Debug, PartialEq)]
pub struct BatteryRun {
    pub points: Vec<BatteryPoint>,
    /// Last seen on battery: the end once it has ended.
    pub seen: SystemTime,
    /// Sleep and power-off inside the run (sampling gaps over 2 minutes): not counted as use.
    pub asleep: Duration,
    /// None: still on battery.
    pub end: Option<RunEnd>,
}
impl BatteryRun {
    /// Awake time on battery.
    pub fn lasted(&self) -> Duration {
        self.points
            .first()
            .and_then(|p| self.seen.duration_since(p.when).ok())
            .unwrap_or_default()
            .saturating_sub(self.asleep)
    }
}

/// The last stretch on battery, made when the charger goes back in (V1 Session.End).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Summary {
    pub minutes: f64,
    pub used_pct: u8,
    pub avg_watts: f64,
}

#[derive(Clone, Debug, Default)]
pub struct Stats {
    pub battery: Option<Timed<Battery>>,
    pub report: Option<Timed<Report>>,
    pub cpu_temp_c: Option<Timed<u8>>,
    pub memory: Option<Timed<Memory>>,
    /// What "why is it slow" may say, judged over time by the sampler.
    pub weak_charger: bool,
    pub cpu_hot: bool,
    pub memory_full: bool,
    /// Only sampled while wanted (`Sampler::want_apps`).
    pub apps: Option<Timed<Arc<Apps>>>,
    /// CPU temperature over the last 10 minutes, one reading per 10 s at most, oldest first.
    pub temps: Arc<Vec<u8>>,
    /// The last [`LOAD_KEPT`], oldest first: CPU (%) and memory (%).
    pub load: Arc<Vec<Load>>,
    /// The same for the discrete GPU and the built-in one, since the GPU page opened.
    pub gpu_load: Arc<Vec<Load>>,
    /// The last stretches on battery, oldest first; the last may still be running.
    pub runs: Arc<Vec<BatteryRun>>,
    pub summary: Option<Timed<Summary>>,
    /// Learned drain per mode, watts (V1 battery-stats.txt).
    pub watts: BTreeMap<i32, f64>,
    /// (Unix day, health percent), one a week, oldest first (`health_history`).
    pub health: Arc<Vec<(u32, u8)>>,
}

/// One sample of a page's graph: two lines, each in percent. None: it could not be read (the
/// discrete GPU is off).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Load {
    pub at: Instant,
    pub percent: [Option<u8>; 2],
}
/// How long the graphs of the CPU, memory and GPU pages go back.
pub const LOAD_KEPT: Duration = Duration::from_secs(300);
fn keep_load(ring: &mut VecDeque<Load>, now: Instant, percent: Option<[Option<u8>; 2]>) {
    ring.extend(percent.map(|percent| Load { at: now, percent }));
    while ring
        .front()
        .is_some_and(|l| now.duration_since(l.at) > LOAD_KEPT)
    {
        ring.pop_front();
    }
}
/// Percent of the processor used between two reads of (idle, total).
fn cpu_percent(before: (u64, u64), now: (u64, u64)) -> Option<u8> {
    let span = now.1.checked_sub(before.1).filter(|s| *s > 0)?;
    let busy = span.saturating_sub(now.0.saturating_sub(before.0));
    Some((busy as f64 * 100. / span as f64).round() as u8)
}
/// What one process does on one engine of a graphics chip.
#[derive(Clone, Debug, PartialEq)]
pub struct EngineUse {
    pub pid: u32,
    /// The discrete GPU, not the built-in one.
    pub rtx: bool,
    pub engine: String,
    pub percent: f64,
}
/// Each engine's load is what all these uses put on it; a chip (or an app) is as busy as its
/// busiest engine, as in Task Manager.
fn busiest<'a>(uses: impl Iterator<Item = &'a EngineUse>) -> f64 {
    let mut engines: HashMap<(bool, &str), f64> = HashMap::new();
    for u in uses {
        *engines.entry((u.rtx, &u.engine)).or_default() += u.percent;
    }
    engines.into_values().fold(0., f64::max).min(100.)
}

/// V1 Measured(): a measurement is used for 5 minutes.
const APPS_MAX_AGE: Duration = Duration::from_secs(300);

impl Stats {
    fn fresh(mut self, now: Instant, live: Duration) -> Self {
        fn keep<T>(v: &mut Option<Timed<T>>, now: Instant, max: Duration) {
            if v.as_ref().is_some_and(|t| now.duration_since(t.at) > max) {
                *v = None;
            }
        }
        keep(&mut self.battery, now, live);
        keep(&mut self.cpu_temp_c, now, live);
        keep(&mut self.memory, now, live);
        keep(&mut self.apps, now, APPS_MAX_AGE);
        self
    }

    /// Full-charge capacity as % of design.
    pub fn health_pct(&self) -> Option<u8> {
        let design = self.report?.value.design_mwh;
        let full = self.battery?.value.full_mwh?;
        (design > 0 && full > 0).then(|| (f64::from(full) * 100. / f64::from(design)).round() as u8)
    }

    /// On battery: minutes left at this mode's learned drain (V1 BatteryStats.TimeLeft).
    pub fn time_left_minutes(&self, mode: i32, fallback_watts: f64) -> Option<f64> {
        let b = self.battery?.value;
        if b.ac != Some(false) {
            return None;
        }
        let w = self.watts.get(&mode).copied().unwrap_or(fallback_watts);
        let mwh = f64::from(b.remaining_mwh?);
        (mwh > 0. && w > 0.).then(|| mwh / 1000. / w * 60.)
    }
}

/// One process as the OS reports it. `name` is the exe name without extension.
#[derive(Clone, Debug, Default)]
pub struct Proc {
    pub pid: u32,
    pub name: String,
    pub cpu: Duration,
    pub private_bytes: u64,
    /// In this app's session.
    pub mine: bool,
    /// Session 0 (services) or unknown.
    pub service: bool,
    pub windowed: bool,
}

/// Every OS read the sampler makes; swapped for a fake in tests.
pub trait Os: Send + 'static {
    fn battery(&mut self) -> Option<Battery>;
    fn cpu_temp(&mut self) -> Option<u8>;
    /// mW of the processor package since the last call; the first call only starts the meter.
    fn chip_mw(&mut self) -> Option<u32>;
    fn memory(&mut self) -> Option<Memory>;
    fn processes(&mut self) -> Option<Vec<Proc>>;
    /// pid -> dedicated bytes on the discrete GPU.
    fn gpu_bytes(&mut self) -> Option<HashMap<u32, u64>>;
    /// (idle, total) processor time since start.
    fn cpu_ticks(&mut self) -> Option<(u64, u64)>;
    /// What runs on the graphics chips since the last call; the first call only starts it, and
    /// `on` false ends it.
    fn gpu_engines(&mut self, on: bool) -> Option<Vec<EngineUse>>;
    /// Exe path and its description.
    fn describe(&mut self, pid: u32) -> (Option<PathBuf>, Option<String>);
    /// Slow (seconds): only called from the sampler thread, rarely.
    fn battery_report(&mut self) -> Option<Report>;
}

/// `%LOCALAPPDATA%\GlassV2\ModePicker\battery-stats.txt`
pub fn default_store() -> Option<PathBuf> {
    Some(
        PathBuf::from(std::env::var_os("LOCALAPPDATA")?)
            .join(r"GlassV2\ModePicker\battery-stats.txt"),
    )
}

const PROTECTED: &[&str] = &[
    "System",
    "Registry",
    "Memory Compression",
    "smss",
    "csrss",
    "wininit",
    "winlogon",
    "services",
    "lsass",
    "svchost",
    "dwm",
    "explorer",
    "fontdrvhost",
    "sihost",
    "ctfmon",
    "audiodg",
    "RuntimeBroker",
    "SearchHost",
    "StartMenuExperienceHost",
    "ShellExperienceHost",
    "TextInputHost",
    "GHelper",
    "ModePicker",
    "Glass",
    "GlassV2",
    "ModePickerV2",
];

/// Windows' own parts and this app's family: never offered for ending.
pub fn is_protected(name: &str) -> bool {
    PROTECTED.iter().any(|p| p.eq_ignore_ascii_case(name))
}

/// Never offered for closing by Optimise or the planner (V1 Hogs.Spared): Windows' parts, ASUS and
/// NVIDIA helpers, FRIDAY, terminals (a session may be running in one) and Store apps.
pub fn spared(h: &Hog) -> bool {
    const SPARE: &[&str] = &[
        "asus",
        "armoury",
        "nvidia",
        "sharemouse",
        "claude",
        "friday",
        "powershell",
        "pwsh",
        "cmd",
        "terminal",
        "conhost",
        "bash",
        "node",
        "applicationframehost",
    ];
    let name = h.name.to_lowercase();
    let path = h
        .path
        .as_ref()
        .map(|p| p.to_string_lossy().to_lowercase())
        .unwrap_or_default();
    is_protected(&h.name)
        || SPARE.iter().any(|s| name.contains(s))
        || [r"\llms\", "friday", r"\windowsapps\"]
            .iter()
            .any(|s| path.contains(s))
}

// shortcut: names group case-sensitively (.NET grouped ignoring case); exe names rarely differ only
// by case, fold them if a split ever shows up.
fn sum_by<T: Copy + std::iter::Sum>(
    procs: &[Proc],
    f: impl Fn(&Proc) -> Option<T>,
) -> HashMap<&str, T> {
    let mut out: HashMap<&str, Vec<T>> = HashMap::new();
    for p in procs {
        if let Some(v) = f(p) {
            out.entry(&p.name).or_default().push(v);
        }
    }
    out.into_iter()
        .map(|(k, v)| (k, v.into_iter().sum()))
        .collect()
}

fn cpu_times(procs: &[Proc]) -> HashMap<String, Duration> {
    sum_by(procs, |p| (p.pid != 0).then_some(p.cpu))
        .into_iter()
        .map(|(k, v)| (k.to_owned(), v))
        .collect()
}

fn top(by: HashMap<&str, u64>, max: usize) -> Vec<(&str, u64)> {
    let mut v: Vec<_> = by.into_iter().collect();
    v.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(b.0)));
    v.truncate(max);
    v
}

/// Ranks apps between two CPU-time snapshots `secs` apart (V1 Hogs.TopCpu, ByMemory, GpuWatch.Users).
fn rank(
    before: &HashMap<String, Duration>,
    procs: &[Proc],
    secs: f64,
    cpus: usize,
    gpu: Option<&HashMap<u32, u64>>,
    engines: &[EngineUse],
    describe: &mut impl FnMut(&str) -> (Option<PathBuf>, String),
) -> Apps {
    let capacity = secs.max(0.001) * 1000. * cpus.max(1) as f64;
    let mut used: Vec<(String, f64)> = cpu_times(procs)
        .into_iter()
        .map(|(n, t)| {
            let ms = t
                .saturating_sub(before.get(&n).copied().unwrap_or_default())
                .as_secs_f64()
                * 1000.;
            (n, ms)
        })
        .collect();
    used.sort_by(|a, b| b.1.total_cmp(&a.1).then(a.0.cmp(&b.0)));
    let mine_bytes = sum_by(procs, |p| p.mine.then_some(p.private_bytes));
    let mut hog = |name: &str| {
        let protected = is_protected(name);
        let own = || {
            procs
                .iter()
                .filter(|p| p.name == name && p.mine && !protected)
        };
        let (path, label) = describe(name);
        Hog {
            name: name.to_owned(),
            label,
            path,
            closable: own().any(|p| p.windowed),
            background: own().any(|p| !p.windowed),
            ..Hog::default()
        }
    };
    let cpu: Vec<Hog> = used
        .iter()
        .take_while(|u| u.1 > 0.)
        .take(14)
        .map(|(n, ms)| Hog {
            cpu: ms / capacity * 100.,
            bytes: mine_bytes.get(n.as_str()).copied().unwrap_or(0),
            ..hog(n)
        })
        .collect();
    let mem = sum_by(procs, |p| {
        (!p.service && !is_protected(&p.name)).then_some(p.private_bytes)
    });
    let memory: Vec<Hog> = top(mem, 14)
        .into_iter()
        .map(|(n, bytes)| Hog {
            bytes,
            cpu: cpu.iter().find(|c| c.name == n).map_or(0., |c| c.cpu),
            ..hog(n)
        })
        .collect();
    let gpu: Option<Vec<Hog>> = gpu.map(|g| {
        let by = sum_by(procs, |p| {
            if p.service {
                None
            } else {
                g.get(&p.pid).copied()
            }
        });
        top(by, 8)
            .into_iter()
            .map(|(n, bytes)| Hog { bytes, ..hog(n) })
            .collect()
    });
    // All processes of an app together, engine by engine.
    let mut on_gpu: HashMap<&str, Vec<&EngineUse>> = HashMap::new();
    for u in engines {
        if let Some(p) = procs.iter().find(|p| p.pid == u.pid) {
            on_gpu.entry(&p.name).or_default().push(u);
        }
    }
    let mut gpu_busy: Vec<Hog> = (on_gpu.into_iter())
        .map(|(n, uses)| Hog {
            cpu: busiest(uses.into_iter()),
            bytes: gpu
                .iter()
                .flatten()
                .find(|h| h.name == n)
                .map_or(0, |h| h.bytes),
            ..hog(n)
        })
        .filter(|h| h.cpu >= 0.5)
        .collect();
    gpu_busy.sort_by(|a, b| b.cpu.total_cmp(&a.cpu).then_with(|| a.name.cmp(&b.name)));
    gpu_busy.truncate(14);
    // Not `gpu`: its bytes are graphics memory, so such an app would show none of its own.
    let listed = |n: &str| cpu.iter().chain(&memory).any(|h| h.name == n);
    let windows = |h: &Hog| {
        let path = h.path.as_ref().map(|p| p.to_string_lossy().to_lowercase());
        path.is_none_or(|p| p.contains(r":\windows\"))
    };
    let rest = mine_bytes.iter().filter(|(n, _)| !listed(n));
    let rest = top(rest.map(|(n, b)| (*n, *b)).collect(), usize::MAX).into_iter();
    let open = rest
        .map(|(n, bytes)| Hog { bytes, ..hog(n) })
        .filter(|h| h.endable() && !windows(h))
        .take(40)
        .collect();
    Apps {
        cpu_total: used.iter().map(|u| u.1).sum::<f64>() / capacity * 100.,
        cpu,
        memory,
        gpu,
        gpu_busy,
        open,
    }
}

/// V1 RecordBatterySession: one point per change, 288 at most, the unplugged baseline kept.
/// `force` keeps a repeat (a run's end time). True when the point was added.
fn record(points: &mut Vec<BatteryPoint>, p: BatteryPoint, force: bool) -> bool {
    if p.percent > 100
        || (!force
            && points
                .last()
                .is_some_and(|l| l.mode == p.mode && l.percent == p.percent))
    {
        return false;
    }
    if points.len() >= 288 {
        points.remove(1);
    }
    points.push(p);
    true
}

/// Runs kept: the last 7 finished ones and the one running now.
const RUNS_KEPT: usize = 8;
/// A sampling gap longer than this is sleep, power-off or the app closed.
const SLEEP_GAP: Duration = Duration::from_secs(120);

fn unix_ms(t: SystemTime) -> u64 {
    t.duration_since(SystemTime::UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as u64)
}
fn from_ms(s: &str) -> Option<SystemTime> {
    Some(SystemTime::UNIX_EPOCH + Duration::from_millis(s.parse().ok()?))
}

/// `run <end> <asleep s> <seen ms>`, then `<ms> <percent> <mode>` per point.
fn format_runs(runs: &[BatteryRun]) -> String {
    let mut s = String::new();
    for r in runs {
        let end = match r.end {
            None => "open",
            Some(RunEnd::Plugged) => "plugged",
            Some(RunEnd::Died) => "died",
            Some(RunEnd::Unknown) => "unknown",
        };
        s += &format!("run {end} {} {}\r\n", r.asleep.as_secs(), unix_ms(r.seen));
        for p in &r.points {
            s += &format!("{} {} {}\r\n", unix_ms(p.when), p.percent, p.mode);
        }
    }
    s
}
fn parse_runs(text: &str) -> Vec<BatteryRun> {
    let mut runs: Vec<BatteryRun> = Vec::new();
    for l in text.lines() {
        match l.split_whitespace().collect::<Vec<_>>().as_slice() {
            ["run", end, asleep, seen] => {
                let (Some(seen), Ok(asleep)) = (from_ms(seen), asleep.parse()) else {
                    continue;
                };
                runs.push(BatteryRun {
                    points: Vec::new(),
                    seen,
                    asleep: Duration::from_secs(asleep),
                    end: match *end {
                        "plugged" => Some(RunEnd::Plugged),
                        "died" => Some(RunEnd::Died),
                        "open" => None,
                        _ => Some(RunEnd::Unknown),
                    },
                });
            }
            [when, pct, mode] => {
                if let (Some(r), Some(when), Ok(percent), Ok(mode)) =
                    (runs.last_mut(), from_ms(when), pct.parse(), mode.parse())
                {
                    record(
                        &mut r.points,
                        BatteryPoint {
                            when,
                            percent,
                            mode,
                        },
                        true,
                    );
                }
            }
            _ => {}
        }
    }
    runs.retain(|r| !r.points.is_empty());
    // Only the newest can still be running.
    let n = runs.len();
    for r in runs.iter_mut().take(n.saturating_sub(1)) {
        r.end.get_or_insert(RunEnd::Unknown);
    }
    runs.drain(..n.saturating_sub(RUNS_KEPT));
    runs
}

fn tmp(path: &Path) -> PathBuf {
    let mut s = path.as_os_str().to_owned();
    s.push(".tmp");
    s.into()
}
/// Written to a copy, then swapped in: a crash leaves the old file or the whole new one.
fn write_atomic(path: &Path, text: &str) -> io::Result<()> {
    let tmp = tmp(path);
    path.parent().map_or(Ok(()), fs::create_dir_all)?;
    fs::write(&tmp, text)?;
    fs::rename(&tmp, path)
}
/// The file, or the .tmp a save that failed halfway left. None: it exists but can't be read.
fn read_saved(path: &Path) -> Option<String> {
    let tmp = tmp(path);
    let file = if !path.exists() && tmp.exists() {
        tmp
    } else {
        path.to_owned()
    };
    match fs::read_to_string(file) {
        Ok(t) => Some(t),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Some(String::new()),
        Err(_) => None,
    }
}

/// `mode=watts` lines, one decimal (V1 battery-stats.txt).
fn parse_watts(text: &str) -> BTreeMap<i32, f64> {
    text.lines()
        .filter_map(|l| {
            let (m, w) = l.split_once('=')?;
            Some((m.trim().parse().ok()?, w.trim().parse().ok()?))
        })
        .collect()
}
fn format_watts(w: &BTreeMap<i32, f64>) -> String {
    w.iter().map(|(m, w)| format!("{m}={w:.1}\r\n")).collect()
}

/// V1 BatteryStats: learns each mode's real drain from samples taken on battery.
struct Learned {
    /// None: preview, never written.
    path: Option<PathBuf>,
    /// None until read; stays None while the file exists but can't be read, so a later sample
    /// can't overwrite what was learned.
    watts: Option<BTreeMap<i32, f64>>,
}
impl Learned {
    fn load(&mut self) -> Option<&mut BTreeMap<i32, f64>> {
        if self.watts.is_none() {
            self.watts = match &self.path {
                None => Some(BTreeMap::new()),
                Some(path) => read_saved(path).map(|t| parse_watts(&t)),
            };
        }
        self.watts.as_mut()
    }
    fn sample(&mut self, mode: i32, w: f64) {
        if mode < 0 || !(1. ..=200.).contains(&w) {
            return;
        }
        let Some(watts) = self.load() else { return };
        let v = watts.get(&mode).map_or(w, |old| old * 0.8 + w * 0.2);
        watts.insert(mode, v);
        let text = format_watts(watts);
        if let Some(path) = &self.path {
            let _ = write_atomic(path, &text);
        }
    }
}

/// The sampler thread's own state; everything slow happens here.
struct Run<O: Os> {
    os: O,
    cpus: usize,
    learned: Learned,
    health: health::Health,
    last: Stats,
    prev_ac: Option<bool>,
    prev_pct: Option<u8>,
    start: Option<(SystemTime, Option<u32>, Option<u8>)>,
    runs: Vec<BatteryRun>,
    /// None: preview, or the file exists but can't be read (never overwritten then).
    runs_path: Option<PathBuf>,
    runs_saved: SystemTime,
    runs_retry: Option<Instant>,
    /// The open run came from the file: what happened while the app was closed is unknown.
    resumed: bool,
    temps: VecDeque<(Instant, u8)>,
    load: VecDeque<Load>,
    /// The processor's time at the last sample.
    ticks: Option<(u64, u64)>,
    /// The GPU page is open.
    want_gpu: bool,
    gpu_load: VecDeque<Load>,
    ticked: Option<Instant>,
    /// Since when the charger has been too weak, and the CPU very hot.
    weak_since: Option<Instant>,
    hot_since: Option<Instant>,
    baseline: Option<(Instant, HashMap<String, Duration>)>,
    names: HashMap<String, (Option<PathBuf>, String)>,
    report_at: Instant,
    report_failures: u32,
}

impl<O: Os> Run<O> {
    fn new(os: O, store: Option<PathBuf>, now: Instant, first_report: Duration) -> Self {
        let health = health::Health::open(store.as_deref());
        let runs_path = store.as_ref().map(|s| s.with_file_name("battery-runs.txt"));
        let saved = runs_path.as_deref().map(read_saved);
        let readable = !matches!(saved, Some(None));
        let runs = saved.flatten().map_or_else(Vec::new, |t| parse_runs(&t));
        Self {
            os,
            cpus: thread::available_parallelism().map_or(1, |n| n.get()),
            learned: Learned {
                path: store,
                watts: None,
            },
            last: Stats {
                health: Arc::new(health.percents()),
                ..Stats::default()
            },
            health,
            prev_ac: None,
            prev_pct: None,
            start: None,
            resumed: runs.last().is_some_and(|r| r.end.is_none()),
            runs,
            runs_path: runs_path.filter(|_| readable),
            runs_saved: SystemTime::UNIX_EPOCH,
            runs_retry: None,
            temps: VecDeque::new(),
            load: VecDeque::new(),
            ticks: None,
            want_gpu: false,
            gpu_load: VecDeque::new(),
            ticked: None,
            weak_since: None,
            hot_since: None,
            baseline: None,
            names: HashMap::new(),
            report_at: now + first_report,
            report_failures: 0,
        }
    }

    /// "Why is it slow": each cause has to last, or clear by a margin, so the line does not flicker.
    fn slow_causes(&mut self, now: Instant, b: Option<Battery>, temp: Option<u8>) {
        // A long gap is sleep: what was true before it does not count.
        if self
            .ticked
            .replace(now)
            .is_some_and(|t| now.duration_since(t) > Duration::from_secs(30))
        {
            (self.weak_since, self.hot_since) = (None, None);
            (self.last.cpu_hot, self.last.memory_full) = (false, false);
        }
        fn lasted(since: &mut Option<Instant>, on: bool, now: Instant, secs: u64) -> bool {
            if !on {
                *since = None;
                return false;
            }
            now.duration_since(*since.get_or_insert(now)) >= Duration::from_secs(secs)
        }
        let draining =
            b.is_some_and(|b| b.ac == Some(true) && b.rate_mw.is_some_and(|r| r < -1000));
        self.last.weak_charger = lasted(&mut self.weak_since, draining, now, 10);
        let hot = crate::extras::hot_at(crate::extras::CPU_LIMIT);
        let need = if self.last.cpu_hot { hot - 4 } else { hot };
        let is_hot = temp.is_some_and(|t| t >= need);
        // Once said, it stays until the temperature clears the lower value.
        self.last.cpu_hot =
            lasted(&mut self.hot_since, is_hot, now, 20) || (self.last.cpu_hot && is_hot);
        let need = if self.last.memory_full { 87 } else { 90 };
        self.last.memory_full = self.last.memory.is_some_and(|m| m.value.load_pct >= need);
    }

    /// The graphs' next sample, and what runs on the graphics chips while that page is open.
    fn graphs(&mut self, now: Instant) -> Vec<EngineUse> {
        let ticks = self.os.cpu_ticks();
        let before = std::mem::replace(&mut self.ticks, ticks);
        let cpu = before.zip(ticks).and_then(|(b, t)| cpu_percent(b, t));
        let memory = self.last.memory.map(|m| m.value.load_pct);
        keep_load(&mut self.load, now, cpu.map(|c| [Some(c), memory]));
        self.last.load = Arc::new(self.load.iter().copied().collect());
        let engines = self.os.gpu_engines(self.want_gpu);
        if self.want_gpu {
            let chip = |rtx| {
                let uses = engines.iter().flatten().filter(|u| u.rtx == rtx);
                (uses.clone().count() > 0).then(|| busiest(uses).round() as u8)
            };
            // (A chip that is off, or that no program has open, has nothing listed at all.)
            let percent = engines.as_ref().map(|_| [true, false].map(chip));
            keep_load(&mut self.gpu_load, now, percent);
        } else {
            self.gpu_load.clear();
        }
        self.last.gpu_load = Arc::new(self.gpu_load.iter().copied().collect());
        engines.unwrap_or_default()
    }

    /// One sample. Returns true when only an app baseline was taken (sample again soon).
    fn tick(&mut self, now: Instant, wall: SystemTime, mode: i32, want_apps: bool) -> bool {
        let mut b = self.os.battery();
        if let Some(b) = b.as_mut().filter(|b| b.ac == Some(true))
            && crate::ui::battery_flow(*b).is_none()
        {
            b.chip_mw = self.os.chip_mw();
        }
        self.last.battery = b.map(|value| Timed { value, at: now });
        self.battery_history(b.unwrap_or_default(), wall, now, mode);
        let temp = self.os.cpu_temp();
        self.last.cpu_temp_c = temp.map(|value| Timed { value, at: now });
        if let Some(t) = temp
            && self
                .temps
                .back()
                .is_none_or(|l| now.duration_since(l.0) >= Duration::from_secs(10))
        {
            self.temps.push_back((now, t));
        }
        while self
            .temps
            .front()
            .is_some_and(|f| now.duration_since(f.0) > Duration::from_secs(600))
        {
            self.temps.pop_front();
        }
        self.last.temps = Arc::new(self.temps.iter().map(|t| t.1).collect());
        self.last.memory = self.os.memory().map(|value| Timed { value, at: now });
        let engines = self.graphs(now);
        self.slow_causes(now, b, temp);
        let mut baseline_only = false;
        if !want_apps {
            self.baseline = None;
            self.names.clear();
        } else if let Some(procs) = self.os.processes() {
            let times = cpu_times(&procs);
            match self.baseline.replace((now, times)) {
                Some((t0, before)) => {
                    let gpu = self.os.gpu_bytes();
                    let (os, names) = (&mut self.os, &mut self.names);
                    let mut describe = |name: &str| {
                        names
                            .entry(name.to_owned())
                            .or_insert_with(|| {
                                procs
                                    .iter()
                                    .filter(|p| p.name == name)
                                    .find_map(|p| match os.describe(p.pid) {
                                        (Some(path), label) => Some((
                                            Some(path),
                                            label.unwrap_or_else(|| name.to_owned()),
                                        )),
                                        _ => None,
                                    })
                                    .unwrap_or_else(|| (None, name.to_owned()))
                            })
                            .clone()
                    };
                    let secs = now.duration_since(t0).as_secs_f64();
                    let apps = rank(
                        &before,
                        &procs,
                        secs,
                        self.cpus,
                        gpu.as_ref(),
                        &engines,
                        &mut describe,
                    );
                    self.last.apps = Some(Timed {
                        value: Arc::new(apps),
                        at: now,
                    });
                }
                None => baseline_only = true,
            }
        }
        if self.last.report.is_none() && now >= self.report_at {
            match self.os.battery_report() {
                Some(r) => self.last.report = Some(Timed { value: r, at: now }),
                None => {
                    // V1: retry after 1 h, 2 h, 4 h... up to 32 h.
                    self.report_at = now + Duration::from_secs(3600 << self.report_failures.min(5));
                    self.report_failures += 1;
                }
            }
        }
        if let (Some(r), Some(full)) = (self.last.report, b.and_then(|b| b.full_mwh))
            && self.health.add(wall, full, r.value.design_mwh)
        {
            self.last.health = Arc::new(self.health.percents());
        }
        self.last.watts = self.learned.load().cloned().unwrap_or_default();
        baseline_only
    }

    /// V1 OnSource / OnPulse / OnPercent: session points, learned drain and the plug-in summary.
    fn battery_history(&mut self, b: Battery, wall: SystemTime, now: Instant, mode: i32) {
        self.track_run(&b, wall, mode, now);
        match (self.prev_ac, b.ac) {
            (prev, Some(false)) if prev != Some(false) => {
                self.start = Some((wall, b.remaining_mwh, b.percent));
            }
            (Some(false), Some(true)) => {
                let summary = self.start.take().and_then(|(t0, mwh, pct)| {
                    let minutes = wall.duration_since(t0).ok()?.as_secs_f64() / 60.;
                    let used_mwh = f64::from(mwh?) - f64::from(b.remaining_mwh?);
                    let used_pct = pct?.checked_sub(b.percent?)?;
                    (minutes >= 10. && used_mwh > 0. && used_pct >= 1).then(|| Summary {
                        minutes,
                        used_pct,
                        avg_watts: used_mwh / 1000. / (minutes / 60.),
                    })
                });
                self.last.summary = summary.map(|value| Timed { value, at: now });
            }
            _ => {}
        }
        if b.ac == Some(false)
            && let Some(rate) = b.rate_mw
            && rate < 0
            && b.percent.is_some()
            && b.percent != self.prev_pct
        {
            self.learned.sample(mode, -f64::from(rate) / 1000.);
        }
        if b.ac.is_some() {
            self.prev_ac = b.ac;
        }
        self.prev_pct = b.percent;
        self.last.runs = Arc::new(self.runs.clone());
    }

    /// The battery log: a run starts at the unplug and ends at the charger, or when the PC comes
    /// back after it was off (died at 5 % or less, else unknown). Gaps are sleep, not use.
    fn track_run(&mut self, b: &Battery, wall: SystemTime, mode: i32, sampled: Instant) {
        let (Some(ac), Some(percent)) = (b.ac, b.percent) else {
            return;
        };
        let resumed = std::mem::take(&mut self.resumed);
        // -1: G-Helper not read yet, so the open run's mode still holds.
        let open = self.runs.last().filter(|r| r.end.is_none());
        let mode = match open.and_then(|r| r.points.last()) {
            Some(p) if mode < 0 => p.mode,
            _ => mode,
        };
        let now = BatteryPoint {
            when: wall,
            percent,
            mode,
        };
        let mut changed = false;
        if let Some(run) = self.runs.last_mut().filter(|r| r.end.is_none()) {
            let last = run.points.last().map_or(percent, |p| p.percent);
            let gap = wall.duration_since(run.seen).unwrap_or_default();
            let away = gap > SLEEP_GAP;
            if ac || (away && percent > last.saturating_add(1)) {
                run.end = Some(if !away {
                    run.seen = wall;
                    record(&mut run.points, now, true);
                    RunEnd::Plugged
                } else if last <= 5 {
                    RunEnd::Died
                } else if resumed {
                    RunEnd::Unknown
                } else {
                    RunEnd::Plugged
                });
                // Unplugged for a moment: not a run.
                let used = run.points[0].percent > run.points.last().map_or(0, |p| p.percent);
                if !used && run.lasted() < Duration::from_secs(60) {
                    self.runs.pop();
                }
                changed = true;
            } else if away {
                run.asleep += gap;
                changed = true;
            }
        }
        if !ac {
            match self.runs.last_mut().filter(|r| r.end.is_none()) {
                Some(run) => {
                    run.seen = wall;
                    changed |= record(&mut run.points, now, false);
                }
                None => {
                    if self.runs.len() >= RUNS_KEPT {
                        self.runs.remove(0);
                    }
                    self.runs.push(BatteryRun {
                        points: vec![now],
                        seen: wall,
                        asleep: Duration::ZERO,
                        end: None,
                    });
                    changed = true;
                }
            }
        }
        // The open run's last-seen time is saved once a minute: it is the end if the PC dies.
        let stale = !ac
            && wall
                .duration_since(self.runs_saved)
                .is_ok_and(|d| d >= Duration::from_secs(60));
        if self
            .runs_retry
            .map_or(changed || stale, |until| sampled >= until)
            && let Some(path) = &self.runs_path
        {
            if write_atomic(path, &format_runs(&self.runs)).is_ok() {
                self.runs_saved = wall;
                self.runs_retry = None;
            } else {
                // Retry even on AC without hammering a locked or full disk.
                self.runs_retry = Some(sampled + Duration::from_secs(5));
            }
        }
    }
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

struct Control {
    stop: bool,
    mode: i32,
    apps_until: Option<Instant>,
    /// A panel or popup is on screen.
    watched: bool,
    /// The GPU page is.
    want_gpu: bool,
}
struct Shared {
    stats: Mutex<Stats>,
    control: Mutex<Control>,
    wake: Condvar,
}

/// Background sampler. Dropping it stops the thread (without waiting for a slow read).
pub struct Sampler {
    shared: Arc<Shared>,
    interval: Duration,
    /// Wakes the thread when the screen comes back.
    _screen: glass_sys::screen::Watch,
}

/// V1 Measure(): CPU needs two readings a moment apart.
const APP_BASELINE: Duration = Duration::from_millis(1500);
const UNSEEN: Duration = Duration::from_secs(20);
/// How long the sampler sleeps.
fn wait_for(soon: bool, screen_off: bool, watched: bool, interval: Duration) -> Duration {
    if soon {
        APP_BASELINE.min(interval)
    } else if screen_off {
        // Nobody sees the numbers; 30 s or more would break the hot-CPU and weak-charger alerts.
        interval.max(UNSEEN)
    } else if watched {
        interval
    } else {
        // Only the tray tip and the alerts read it: a fifth as often (10 s for the app's 2 s).
        interval * 5
    }
}
/// V1 rescanned a page after 30 s; keep sampling apps a while after the last request.
const APPS_WANTED: Duration = Duration::from_secs(60);

impl Sampler {
    /// `store`: the learned-drain file (`default_store()`), or None in preview (nothing written).
    pub fn start(os: impl Os, interval: Duration, store: Option<PathBuf>) -> Self {
        let shared = Arc::new(Shared {
            stats: Mutex::default(),
            control: Mutex::new(Control {
                stop: false,
                mode: -1,
                apps_until: None,
                watched: false,
                want_gpu: false,
            }),
            wake: Condvar::new(),
        });
        let s = shared.clone();
        thread::spawn(move || {
            let mut run = Run::new(os, store, Instant::now(), interval);
            loop {
                let (mode, want) = {
                    let c = lock(&s.control);
                    if c.stop {
                        return;
                    }
                    run.want_gpu = c.want_gpu;
                    (c.mode, c.apps_until.is_some_and(|u| Instant::now() < u))
                };
                let soon = run.tick(Instant::now(), SystemTime::now(), mode, want);
                *lock(&s.stats) = run.last.clone();
                let c = lock(&s.control);
                if c.stop {
                    return;
                }
                let wait = wait_for(soon, glass_sys::screen::off(), c.watched, interval);
                let _ = s.wake.wait_timeout(c, wait);
            }
        });
        let s = shared.clone();
        Self {
            shared,
            interval,
            _screen: glass_sys::screen::subscribe(move || s.wake.notify_all()),
        }
    }

    /// The last sample, with stale readings dropped. Cheap: a clone under a short lock.
    pub fn snapshot(&self) -> Stats {
        let s = lock(&self.shared.stats).clone();
        // A reading is stale after three waits, so this follows the interval.
        s.fresh(
            Instant::now(),
            wait_for(false, glass_sys::screen::off(), false, self.interval) * 3,
        )
    }

    /// The last readings whatever their age, for the first frame of an opening panel: the next
    /// `snapshot` (at most 2 s later) drops one that stays stale.
    pub fn last(&self) -> Stats {
        lock(&self.shared.stats)
            .clone()
            .fresh(Instant::now(), Duration::MAX)
    }

    /// The active mode (V1 GHelper.ActiveMode), used to label battery points and learned drain.
    pub fn set_mode(&self, mode: i32) {
        lock(&self.shared.control).mode = mode;
    }

    /// A panel or popup is on screen: sample at the full rate, starting now.
    pub fn watch(&self, watched: bool) {
        let mut c = lock(&self.shared.control);
        if std::mem::replace(&mut c.watched, watched) != watched && watched {
            self.shared.wake.notify_all();
        }
    }

    /// The GPU page opened or went: only while it is there does anything read the chips' load.
    pub fn want_gpu(&self, on: bool) {
        let mut c = lock(&self.shared.control);
        if std::mem::replace(&mut c.want_gpu, on) != on {
            self.shared.wake.notify_all();
        }
    }

    /// Sample now: the PC woke or the power source changed.
    pub fn poke(&self) {
        self.shared.wake.notify_all();
    }

    /// A page listing apps (or Optimise) is open: sample apps for the next minute, starting now.
    pub fn want_apps(&self) {
        let mut c = lock(&self.shared.control);
        let was = c.apps_until.is_some_and(|u| Instant::now() < u);
        c.apps_until = Some(Instant::now() + APPS_WANTED);
        if !was {
            self.shared.wake.notify_all();
        }
    }
}
impl Drop for Sampler {
    fn drop(&mut self) {
        lock(&self.shared.control).stop = true;
        self.shared.wake.notify_all();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc;

    #[derive(Default)]
    pub(super) struct Fake {
        battery: Option<Battery>,
        temp: Option<u8>,
        memory: Option<Memory>,
        procs: Option<Vec<Proc>>,
        gpu: Option<HashMap<u32, u64>>,
        ticks: Option<(u64, u64)>,
        engines: Vec<EngineUse>,
        /// The GPU counter: None closed, `Some(false)` opened by the last call.
        counter: Option<bool>,
        report: Option<Report>,
        gate: Option<(mpsc::Sender<()>, Arc<Mutex<()>>)>,
    }
    impl Os for Fake {
        fn battery(&mut self) -> Option<Battery> {
            if let Some((entered, gate)) = &self.gate {
                let _ = entered.send(());
                drop(gate.lock());
            }
            self.battery
        }
        fn cpu_temp(&mut self) -> Option<u8> {
            self.temp
        }
        fn chip_mw(&mut self) -> Option<u32> {
            Some(14_000)
        }
        fn memory(&mut self) -> Option<Memory> {
            self.memory
        }
        fn processes(&mut self) -> Option<Vec<Proc>> {
            self.procs.clone()
        }
        fn gpu_bytes(&mut self) -> Option<HashMap<u32, u64>> {
            self.gpu.clone()
        }
        fn cpu_ticks(&mut self) -> Option<(u64, u64)> {
            self.ticks
        }
        fn gpu_engines(&mut self, on: bool) -> Option<Vec<EngineUse>> {
            let open = self.counter.is_some();
            self.counter = on.then_some(open);
            (on && open).then(|| self.engines.clone())
        }
        fn describe(&mut self, pid: u32) -> (Option<PathBuf>, Option<String>) {
            (
                Some(PathBuf::from(format!(r"C:\app{pid}.exe"))),
                Some(format!("App {pid}")),
            )
        }
        fn battery_report(&mut self) -> Option<Report> {
            self.report
        }
    }

    fn proc(pid: u32, name: &str, cpu_ms: u64, mb: u64, mine: bool, windowed: bool) -> Proc {
        Proc {
            pid,
            name: name.into(),
            cpu: Duration::from_millis(cpu_ms),
            private_bytes: mb << 20,
            mine,
            service: !mine,
            windowed,
        }
    }

    #[test]
    fn slow_causes_need_time_and_do_not_flicker() {
        let weak = |rate_mw| {
            Some(Battery {
                ac: Some(true),
                rate_mw: Some(rate_mw),
                ..Battery::default()
            })
        };
        let memory = |load_pct| {
            Some(Memory {
                load_pct,
                avail_bytes: 0,
                total_bytes: 1,
            })
        };
        let t = Instant::now();
        let mut run = Run::new(Fake::default(), None, t, Duration::ZERO);
        let at = |run: &mut Run<Fake>, s: u64| {
            run.tick(t + Duration::from_secs(s), SystemTime::now(), 0, false);
            (
                run.last.weak_charger,
                run.last.cpu_hot,
                run.last.memory_full,
            )
        };
        run.os.battery = weak(-5000);
        run.os.temp = Some(92);
        run.os.memory = memory(90);
        assert_eq!(at(&mut run, 0), (false, false, true));
        assert_eq!(at(&mut run, 8), (false, false, true));
        assert_eq!(at(&mut run, 10), (true, false, true), "10 s of draining");
        assert_eq!(at(&mut run, 20), (true, true, true), "20 s hot");
        run.os.battery = weak(-500);
        run.os.temp = Some(88);
        run.os.memory = memory(87);
        assert_eq!(at(&mut run, 22), (false, true, true), "a small dip stays");
        run.os.temp = Some(87);
        run.os.memory = memory(86);
        assert_eq!(at(&mut run, 24), (false, false, false));
        run.os.battery = weak(-5000);
        run.os.temp = Some(95);
        assert_eq!(at(&mut run, 26), (false, false, false));
        assert_eq!(at(&mut run, 600), (false, false, false), "a sleep restarts");
        assert_eq!(at(&mut run, 610), (true, false, false));
    }

    #[test]
    fn unavailable_is_not_zero() {
        let t = Instant::now();
        let mut run = Run::new(Fake::default(), None, t, Duration::ZERO);
        run.tick(t, SystemTime::now(), 0, false);
        let s = run.last.clone().fresh(t, Duration::from_secs(5));
        assert!(s.battery.is_none() && s.cpu_temp_c.is_none() && s.memory.is_none());
        assert!(s.report.is_none() && s.apps.is_none() && s.health_pct().is_none());
        assert!(s.time_left_minutes(0, 12.).is_none() && s.temps.is_empty());

        let fake = Fake {
            battery: Some(Battery {
                percent: Some(0),
                ac: Some(false),
                ..Battery::default()
            }),
            memory: Some(Memory {
                load_pct: 0,
                avail_bytes: 0,
                total_bytes: 0,
            }),
            ..Fake::default()
        };
        let mut run = Run::new(fake, None, t, Duration::ZERO);
        run.tick(t, SystemTime::now(), 0, false);
        let s = run.last.clone().fresh(t, Duration::from_secs(5));
        let b = s.battery.expect("battery").value;
        assert_eq!(
            (b.percent, b.rate_mw, b.remaining_mwh),
            (Some(0), None, None)
        );
        assert_eq!(s.memory.expect("memory").value.load_pct, 0);
        // An opening panel shows the last reading, however old (`last`).
        let old = run.last.clone().fresh(t + APPS_MAX_AGE * 9, Duration::MAX);
        assert!(old.battery.is_some() && old.memory.is_some());
        assert!(s.cpu_temp_c.is_none() && s.time_left_minutes(0, 12.).is_none());
    }

    #[test]
    fn stale_values_expire() {
        let t = Instant::now();
        let fake = Fake {
            battery: Some(Battery::default()),
            temp: Some(50),
            memory: Some(Memory {
                load_pct: 40,
                avail_bytes: 1,
                total_bytes: 2,
            }),
            procs: Some(vec![proc(5, "a", 10, 1, true, true)]),
            ..Fake::default()
        };
        let mut run = Run::new(fake, None, t, Duration::ZERO);
        assert!(
            run.tick(t, SystemTime::now(), 0, true),
            "first app tick is a baseline"
        );
        run.tick(t + Duration::from_secs(1), SystemTime::now(), 0, true);
        let live = Duration::from_secs(6);
        let s = run.last.clone().fresh(t + Duration::from_secs(6), live);
        assert!(
            s.battery.is_some() && s.cpu_temp_c.is_some() && s.memory.is_some() && s.apps.is_some()
        );
        let s = run.last.clone().fresh(t + Duration::from_secs(8), live);
        assert!(s.battery.is_none() && s.cpu_temp_c.is_none() && s.memory.is_none());
        assert!(s.apps.is_some(), "apps last 5 minutes");
        assert!(
            run.last
                .clone()
                .fresh(t + Duration::from_secs(302), live)
                .apps
                .is_none()
        );
    }

    #[test]
    fn history_append_trim_and_file_round_trip() {
        let start = SystemTime::UNIX_EPOCH;
        let mut points = Vec::new();
        for i in 0..400u64 {
            let when = start + Duration::from_secs(i * 60);
            record(
                &mut points,
                BatteryPoint {
                    when,
                    percent: 99 - (i % 90) as u8,
                    mode: (i % 3) as i32,
                },
                false,
            );
        }
        assert_eq!(points.len(), 288);
        assert_eq!(
            (points[0].when, points[0].percent),
            (start, 99),
            "unplugged baseline kept"
        );
        let last = *points.last().expect("points");
        assert!(!record(&mut points, last, false));
        record(
            &mut points,
            BatteryPoint {
                percent: 101,
                ..last
            },
            true,
        );
        assert_eq!(points.len(), 288, "repeats and bad percents skipped");

        let dir = std::env::temp_dir().join(format!("mp-stats-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let path = dir.join("battery-stats.txt");
        let mut l = Learned {
            path: Some(path.clone()),
            watts: None,
        };
        l.sample(2, 10.);
        l.sample(2, 20.);
        l.sample(0, 0.5);
        l.sample(-1, 10.);
        l.sample(1, 33.33);
        let text = fs::read_to_string(&path).expect("written");
        assert_eq!(text, "1=33.3\r\n2=12.0\r\n");
        assert_eq!(format_watts(&parse_watts(&text)), text);
        // Only the .tmp left by a half-finished save: still read.
        fs::rename(&path, tmp(&path)).expect("rename");
        let mut l = Learned {
            path: Some(path),
            watts: None,
        };
        assert_eq!(l.load().map(|w| w.len()), Some(2));
        let _ = fs::remove_dir_all(&dir);
        let mut preview = Learned {
            path: None,
            watts: None,
        };
        preview.sample(1, 10.);
        assert_eq!(preview.load().and_then(|w| w.get(&1).copied()), Some(10.));
    }

    #[test]
    fn session_learns_drain_and_summarises() {
        let t = Instant::now();
        let w0 = SystemTime::UNIX_EPOCH;
        let on = |pct, mwh| Battery {
            percent: Some(pct),
            ac: Some(false),
            rate_mw: Some(-15000),
            remaining_mwh: Some(mwh),
            full_mwh: Some(80000),
            ..Battery::default()
        };
        let fake = Fake {
            battery: Some(on(80, 60000)),
            report: Some(Report {
                design_mwh: 90000,
                cycles: Some(12),
            }),
            ..Fake::default()
        };
        let mut run = Run::new(fake, None, t, Duration::ZERO);
        run.tick(t, w0, 2, false);
        run.os.battery = Some(on(70, 50000));
        run.tick(t, w0 + Duration::from_secs(1800), 2, false);
        let s = &run.last;
        assert_eq!(
            s.runs.last().map(|r| (r.points.len(), r.end)),
            Some((2, None))
        );
        assert_eq!(s.health_pct(), Some(89));
        assert_eq!(s.watts.get(&2).copied(), Some(15.));
        let left = s.time_left_minutes(2, 12.).expect("time left");
        assert!((left - 200.).abs() < 1e-9, "50 Wh at 15 W");
        run.os.battery = Some(Battery {
            ac: Some(true),
            rate_mw: Some(20000),
            ..on(70, 50000)
        });
        run.tick(t, w0 + Duration::from_secs(1800), 2, false);
        let sum = run.last.summary.expect("summary").value;
        assert_eq!(sum.used_pct, 10);
        assert!((sum.avg_watts - 20.).abs() < 1e-9 && (sum.minutes - 30.).abs() < 1e-9);
        let r = run.last.runs.last().expect("run kept once plugged in");
        assert_eq!((r.points.len(), r.end), (3, Some(RunEnd::Plugged)));
        assert_eq!(r.asleep, Duration::from_secs(1800), "a 30 min gap is sleep");
        assert!(
            run.last.time_left_minutes(2, 12.).is_none(),
            "no time left on AC"
        );
    }

    /// The health log is fed by the sampler's own tick, on the charger and off it, once a week.
    #[test]
    fn the_sampler_logs_battery_health_once_a_week() {
        let dir = std::env::temp_dir().join(format!("mp-health-tick-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let store = Some(dir.join("battery-stats.txt"));
        let t = Instant::now();
        let battery = Battery {
            percent: Some(80),
            ac: Some(true),
            full_mwh: Some(72_000),
            ..Battery::default()
        };
        let fake = Fake {
            battery: Some(battery),
            report: Some(Report {
                design_mwh: 90_000,
                cycles: None,
            }),
            ..Fake::default()
        };
        let mut run = Run::new(fake, store.clone(), t, Duration::ZERO);
        for day in [20_000u64, 20_001, 20_007] {
            let wall = SystemTime::UNIX_EPOCH + Duration::from_secs(day * 86_400);
            run.tick(t, wall, 2, false);
        }
        let logged = [(20_000, 80), (20_007, 80)];
        assert_eq!(*run.last.health, logged);
        let again = Run::new(Fake::default(), store, t, Duration::ZERO);
        assert_eq!(*again.last.health, logged, "shown at once after a restart");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn battery_runs_survive_restarts_and_end_honestly() {
        let dir = std::env::temp_dir().join(format!("mp-runs-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let store = Some(dir.join("battery-stats.txt"));
        let file = dir.join("battery-runs.txt");
        let w0 = SystemTime::UNIX_EPOCH + Duration::from_secs(1_700_000_000);
        let at = |s: u64| w0 + Duration::from_secs(s);
        let bat = |pct: u8, ac: bool| Battery {
            percent: Some(pct),
            ac: Some(ac),
            ..Battery::default()
        };
        let start = |b: Battery| {
            let fake = Fake {
                battery: Some(b),
                ..Fake::default()
            };
            Run::new(
                fake,
                store.clone(),
                Instant::now(),
                Duration::from_secs(9999),
            )
        };
        let tick = |r: &mut Run<Fake>, b: Battery, s: u64| {
            r.os.battery = Some(b);
            r.tick(Instant::now(), at(s), 2, false);
            r.last.runs.last().cloned()
        };
        // Unplugged at 80 %, one point a minute later, saved.
        let mut r = start(bat(80, false));
        tick(&mut r, bat(80, false), 0);
        tick(&mut r, bat(79, false), 60);
        assert!(fs::read_to_string(&file).is_ok_and(|t| t.starts_with("run open 0 ")));
        // The app restarts 30 s later, still on battery: the same run goes on, no sleep.
        let mut r = start(bat(78, false));
        let run = tick(&mut r, bat(78, false), 90).expect("run");
        assert_eq!(
            (run.points.len(), run.asleep, run.end),
            (3, Duration::ZERO, None)
        );
        // An hour asleep: not counted.
        let run = tick(&mut r, bat(75, false), 3690).expect("run");
        assert_eq!(
            (run.asleep, run.lasted()),
            (Duration::from_secs(3600), Duration::from_secs(90))
        );
        // Off, then back on the charger: the end is unknown, the last-seen time stays.
        let mut r = start(bat(20, true));
        let run = tick(&mut r, bat(20, true), 10_000).expect("run");
        assert_eq!((run.end, run.seen), (Some(RunEnd::Unknown), at(3690)));
        // Down to 4 %, then the PC went off: it died.
        tick(&mut r, bat(50, false), 20_000);
        tick(&mut r, bat(4, false), 20_100);
        let mut r = start(bat(30, true));
        let run = tick(&mut r, bat(30, true), 30_000).expect("run");
        assert_eq!(
            (run.end, run.lasted()),
            (Some(RunEnd::Died), Duration::from_secs(100))
        );
        // Plugged in while watching: ends now. A few seconds unplugged is no run.
        tick(&mut r, bat(90, false), 40_000);
        tick(&mut r, bat(89, false), 40_100);
        let saved_before_plug = r.runs_saved;
        fs::create_dir(tmp(&file)).expect("block atomic write");
        let run = tick(&mut r, bat(88, true), 40_200).expect("run");
        assert_eq!(
            (run.end, run.lasted()),
            (Some(RunEnd::Plugged), Duration::from_secs(200))
        );
        assert_eq!(r.runs_saved, saved_before_plug);
        let retry = r.runs_retry.expect("retry on AC");
        fs::remove_dir(tmp(&file)).expect("allow atomic write");
        r.track_run(&bat(88, true), at(40_205), 2, retry);
        assert!(r.runs_retry.is_none());
        assert_eq!(
            start(bat(88, true)).runs.last().and_then(|v| v.end),
            Some(RunEnd::Plugged)
        );
        tick(&mut r, bat(88, false), 40_700);
        tick(&mut r, bat(88, true), 40_710);
        assert_eq!(r.last.runs.len(), 3, "the blip was dropped");
        // Eight kept; the file reads back the same.
        for i in 0..10 {
            tick(&mut r, bat(90, false), 50_000 + i * 1000);
            tick(&mut r, bat(80, true), 50_100 + i * 1000);
        }
        assert_eq!(r.last.runs.len(), RUNS_KEPT);
        let text = fs::read_to_string(&file).expect("saved");
        assert_eq!(parse_runs(&text), *r.last.runs);
        assert_eq!(format_runs(&parse_runs(&text)), text);
        let _ = fs::remove_dir_all(&dir);
        // Preview: nothing written.
        let mut p = Run::new(Fake::default(), None, Instant::now(), Duration::ZERO);
        tick(&mut p, bat(60, false), 0);
        assert_eq!(p.last.runs.len(), 1);
        assert!(!dir.exists());
    }

    #[test]
    fn the_graphs_keep_five_minutes_and_read_the_gpu_only_on_its_page() {
        let t = Instant::now();
        let at = |run: &mut Run<Fake>, s: u64| {
            run.tick(t + Duration::from_secs(s), SystemTime::now(), 0, false);
        };
        let mut run = Run::new(Fake::default(), None, t, Duration::ZERO);
        run.os.memory = Some(Memory {
            load_pct: 40,
            avail_bytes: 0,
            total_bytes: 1,
        });
        run.os.ticks = Some((100, 200));
        at(&mut run, 0);
        assert!(run.last.load.is_empty(), "one read is no load yet");
        run.os.ticks = Some((175, 300));
        at(&mut run, 2);
        assert_eq!(run.last.load[0].percent, [Some(25), Some(40)]);
        at(&mut run, 4);
        assert_eq!(run.last.load.len(), 1, "no time went by: no number");
        run.os.ticks = Some((175, 400));
        at(&mut run, 303);
        let kept: Vec<_> = run.last.load.iter().map(|l| l.percent[0]).collect();
        assert_eq!(kept, [Some(100)], "the first one is too old");
        assert_eq!(cpu_percent((5, 5), (4, 4)), None, "a clock that went back");

        run.os.engines = vec![EngineUse {
            pid: 1,
            rtx: false,
            engine: "3d".into(),
            percent: 12.4,
        }];
        at(&mut run, 304);
        assert_eq!(run.os.counter, None, "closed while no page wants it");
        run.want_gpu = true;
        at(&mut run, 306);
        assert!(
            run.last.gpu_load.is_empty(),
            "the first read only starts it"
        );
        at(&mut run, 308);
        assert_eq!(run.last.gpu_load[0].percent, [None, Some(12)], "RTX off");
        run.want_gpu = false;
        at(&mut run, 310);
        assert!(run.last.gpu_load.is_empty() && run.os.counter.is_none());
    }

    #[test]
    fn hogs_rank() {
        let before: HashMap<String, Duration> = [
            ("chrome".into(), Duration::from_millis(1000)),
            ("game".into(), Duration::from_millis(0)),
        ]
        .into();
        let procs = vec![
            proc(1, "chrome", 1600, 300, true, true),
            proc(2, "chrome", 400, 200, true, false),
            proc(3, "game", 2000, 900, true, true),
            proc(4, "svchost", 100, 50, false, false),
            proc(5, "dwm", 50, 80, true, true),
            proc(6, "tray", 0, 100, true, false),
            proc(0, "Idle", 999_999, 0, false, false),
        ];
        let gpu: HashMap<u32, u64> = [(3, 500 << 20), (1, 100 << 20), (4, 900 << 20)].into();
        let mut calls = 0;
        let mut describe = |n: &str| {
            calls += 1;
            (None, n.to_uppercase())
        };
        let on = |pid, rtx, engine: &str, percent| EngineUse {
            pid,
            rtx,
            engine: engine.into(),
            percent,
        };
        // Two processes of one app add up on one engine; another engine of theirs does not.
        let engines = [
            on(1, false, "3d", 20.),
            on(2, false, "3d", 15.),
            on(2, false, "video", 30.),
            on(3, true, "3d", 60.),
            on(3, false, "3d", 10.),
            on(6, true, "3d", 0.),
            on(99, true, "3d", 5.),
        ];
        assert_eq!(busiest(engines.iter().filter(|u| u.rtx)), 65.);
        assert_eq!(busiest(engines.iter().filter(|u| !u.rtx)), 45.);
        let a = rank(&before, &procs, 1., 2, Some(&gpu), &engines, &mut describe);
        let busy: Vec<_> = (a.gpu_busy.iter())
            .map(|h| (h.name.as_str(), h.cpu, h.bytes >> 20))
            .collect();
        assert_eq!(busy, [("game", 60., 500), ("chrome", 35., 100)]);
        let cpu: Vec<_> = a
            .cpu
            .iter()
            .map(|h| (h.name.as_str(), h.cpu.round()))
            .collect();
        assert_eq!(
            cpu,
            [
                ("game", 100.),
                ("chrome", 50.),
                ("svchost", 5.),
                ("dwm", 3.)
            ]
        );
        assert!((a.cpu_total - 157.5).abs() < 1e-9);
        assert_eq!(a.cpu[1].bytes, 500 << 20);
        let mem: Vec<_> = a.memory.iter().map(|h| h.name.as_str()).collect();
        assert_eq!(
            mem,
            ["game", "chrome", "tray"],
            "services and Windows' parts left out"
        );
        let chrome = &a.memory[1];
        assert!(
            chrome.closable && chrome.background && chrome.label == "CHROME" && chrome.cpu == 50.
        );
        assert!(!a.memory[2].closable && a.memory[2].endable());
        assert!(!a.cpu[3].endable(), "dwm is protected");
        let gpu: Vec<_> = a
            .gpu
            .iter()
            .flatten()
            .map(|h| (h.name.as_str(), h.bytes >> 20))
            .collect();
        assert_eq!(
            gpu,
            [("game", 500), ("chrome", 100)],
            "service pids left out"
        );
        assert!(calls >= 4);
        // Quiet and small, but open: listed apart, Windows' own programs left out.
        let mut many: Vec<_> = (10..30)
            .map(|i| proc(i, &format!("big{i}"), 0, 100, true, true))
            .collect();
        many.push(proc(40, "quiet", 0, 1, true, false));
        many.push(proc(41, "part", 0, 1, true, true));
        many.push(proc(42, "service", 0, 1, false, false));
        // On the RTX too: that list says nothing of its own memory.
        let rtx: HashMap<u32, u64> = [(40, 9 << 20)].into();
        let a = rank(&before, &many, 1., 2, Some(&rtx), &[], &mut |n| {
            let dir = if n == "part" { "Windows" } else { "Apps" };
            (Some(format!(r"C:\{dir}\{n}.exe").into()), n.into())
        });
        let open: Vec<_> = a.open.iter().map(|h| h.name.as_str()).collect();
        assert_eq!((a.memory.len(), open.len()), (14, 7));
        assert_eq!(open.last(), Some(&"quiet"));
        assert_eq!(a.open.last().map(|h| h.bytes), Some(1 << 20));
        let none = rank(&before, &procs, 1., 2, None, &[], &mut |n| (None, n.into()));
        assert!(
            none.gpu.is_none(),
            "counter unavailable is not an empty list"
        );
        assert!(spared(&Hog {
            name: "WindowsTerminal".into(),
            ..Hog::default()
        }));
        assert!(spared(&Hog {
            name: "x".into(),
            path: Some(r"C:\Program Files\WindowsApps\x.exe".into()),
            ..Hog::default()
        }));
        assert!(!spared(&Hog {
            name: "chrome".into(),
            ..Hog::default()
        }));
    }

    #[test]
    fn sampler_does_not_block_reader() {
        let gate = Arc::new(Mutex::new(()));
        let held = gate.lock().expect("gate");
        let (tx, rx) = mpsc::channel();
        let fake = Fake {
            gate: Some((tx, gate.clone())),
            ..Fake::default()
        };
        let sampler = Sampler::start(fake, Duration::from_millis(50), None);
        rx.recv_timeout(Duration::from_secs(5))
            .expect("sampler reading");
        let t = Instant::now();
        let s = sampler.snapshot();
        assert!(t.elapsed() < Duration::from_millis(100));
        assert!(s.battery.is_none());
        sampler.want_apps();
        sampler.set_mode(1);
        drop(held);
        rx.recv_timeout(Duration::from_secs(5))
            .expect("next sample");
        drop(sampler);
    }

    #[test]
    #[ignore = "reads this machine"]
    fn real_reads() {
        let mut w = Windows::default();
        let b = w.battery();
        println!(
            "battery pct {:?} ac {:?} rate {:?} mWh {:?}/{:?}",
            b.and_then(|b| b.percent),
            b.and_then(|b| b.ac),
            b.and_then(|b| b.rate_mw),
            b.and_then(|b| b.remaining_mwh),
            b.and_then(|b| b.full_mwh)
        );
        println!(
            "cpu temp {:?} memory {:?}",
            (w.cpu_temp(), w.chip_mw(), {
                thread::sleep(Duration::from_secs(1));
                w.chip_mw()
            }),
            w.memory().map(|m| m.load_pct)
        );
        let procs = w.processes().expect("processes");
        let windowed = procs.iter().filter(|p| p.windowed).count();
        let described = procs
            .iter()
            .take(20)
            .filter(|p| w.describe(p.pid).0.is_some())
            .count();
        println!(
            "processes {} windowed {windowed} described {described}/20",
            procs.len()
        );
        println!("gpu pids {:?}", w.gpu_bytes().map(|g| g.len()));
        println!("report {:?}", w.battery_report());
    }

    #[test]
    fn the_sampler_slows_only_with_the_screen_off() {
        let two = Duration::from_secs(2);
        assert_eq!(wait_for(false, false, true, two), two);
        assert_eq!(wait_for(true, false, true, two), APP_BASELINE);
        assert_eq!(wait_for(false, true, true, two), Duration::from_secs(20));
    }
}

#[test]
fn sampling_rests_while_nothing_is_on_screen() {
    let two = Duration::from_secs(2);
    assert_eq!(wait_for(false, false, true, two), two);
    assert_eq!(wait_for(false, false, false, two), Duration::from_secs(10));
    assert_eq!(wait_for(false, true, false, two), UNSEEN);
    assert_eq!(wait_for(true, false, false, two), APP_BASELINE);
}

/// The sampler starts before G-Helper was read (mode -1): the log keeps the run's mode.
#[test]
fn an_unread_mode_is_not_logged_as_a_change() {
    let mut run = Run::new(
        tests::Fake::default(),
        None,
        Instant::now(),
        Duration::from_secs(9999),
    );
    let t0 = SystemTime::UNIX_EPOCH + Duration::from_secs(1_700_000_000);
    let steps = [(-1, 80), (2, 80), (-1, 80), (-1, 79), (2, 79), (0, 79)];
    for (i, (mode, pct)) in steps.into_iter().enumerate() {
        let b = Battery {
            percent: Some(pct),
            ac: Some(false),
            ..Battery::default()
        };
        run.track_run(&b, t0 + Duration::from_secs(i as u64), mode, Instant::now());
    }
    let logged: Vec<_> = run.runs[0]
        .points
        .iter()
        .map(|p| (p.mode, p.percent))
        .collect();
    assert_eq!(logged, [(-1, 80), (2, 80), (2, 79), (0, 79)]);
}
