//! Numeric-only telemetry. Idle CPU is process time as a percentage of one core.
use std::{
    fs::{self, OpenOptions},
    io::{self, Write},
    path::Path,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};
use windows::{Win32::Graphics::Dxgi::IDXGIAdapter3, core::Result};

/// Last supervisor sample. The HUD is a child of the shell only.
/// Keeping the counter here gives prewarm, retirement and telemetry one budget.
pub static HUD_WS: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

/// A discarded high-pressure menu requests one delayed heap cleanup.
pub static MENU_RETIRED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
pub fn combined_resident(shell: usize) -> u64 {
    shell.saturating_add(HUD_WS.load(std::sync::atomic::Ordering::Relaxed)) as u64
}

/// Keep the companion separate from the shell/HUD display in Settings.
/// Only the supervisor samples processes. Panel paths read one atomic.
static COMPANION: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

pub fn budget_resident(shell: usize) -> u64 {
    combined_resident(shell)
        .saturating_add(COMPANION.load(std::sync::atomic::Ordering::Relaxed) as u64)
}

#[derive(Default)]
pub struct CompanionSample {
    next: Option<Instant>,
    peers: Vec<std::os::windows::io::OwnedHandle>,
}

impl CompanionSample {
    pub fn refresh(&mut self) {
        use std::os::windows::io::{FromRawHandle, OwnedHandle};
        use windows::Win32::System::Threading::{OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION};
        let now = Instant::now();
        if self.next.is_none_or(|due| now >= due) {
            self.next = Some(now + Duration::from_secs(30));
            if let Some(ids) = std::env::current_exe()
                .ok()
                .map(|p| p.with_file_name("ModePickerV2.exe"))
                .and_then(|p| crate::desktop::image_pids(p.to_str()?).ok())
            {
                self.peers.clear();
                for pid in ids {
                    if !same_session(pid) {
                        continue;
                    }
                    // SAFETY: a successful read-only query handle transfers to OwnedHandle once.
                    unsafe {
                        if let Ok(h) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) {
                            self.peers.push(OwnedHandle::from_raw_handle(h.0));
                        }
                    }
                }
            }
        }
        let mut total = 0usize;
        self.peers.retain(|p| {
            if let Ok(ws) = crate::process_resident(p) {
                total = total.saturating_add(ws);
                true
            } else {
                false
            }
        });
        COMPANION.store(total, std::sync::atomic::Ordering::Relaxed);
    }
}

fn same_session(pid: u32) -> bool {
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn ProcessIdToSessionId(pid: u32, session: *mut u32) -> i32;
    }
    let (mut ours, mut theirs) = (0, 0);
    // SAFETY: each session output points to a live DWORD for this call.
    unsafe {
        ProcessIdToSessionId(std::process::id(), &mut ours) != 0
            && ProcessIdToSessionId(pid, &mut theirs) != 0
            && ours == theirs
    }
}

impl Drop for CompanionSample {
    fn drop(&mut self) {
        COMPANION.store(0, std::sync::atomic::Ordering::Relaxed);
    }
}

#[test]
fn companion_counts_once_for_eviction_only() {
    use std::sync::atomic::Ordering::Relaxed;
    assert!(same_session(std::process::id()));
    let sample = CompanionSample::default();
    let shell = 75_000_000;
    let original = combined_resident(shell);
    COMPANION.store(20_000_000, Relaxed);
    assert_eq!(combined_resident(shell), original);
    assert_eq!(budget_resident(shell), original + 20_000_000);
    assert!(budget_resident(shell) > WS_LIMIT);
    drop(sample);
    assert_eq!(budget_resident(shell), original);
}

pub const WS_PREFERRED: u64 = 50_000_000;
/// Whole Glass V2 at rest (owner budget); screens retire above it.
// One cleanup after a burst. Keep the working set warm across quick reopens.
pub const WS_LIMIT: u64 = 90_000_000;
pub const QUIET_SECS: u64 = 12;
/// Whole Glass V2 while Apps, Spotlight or Mission is open (owner budget).
pub const WS_ACTIVE: u64 = 150_000_000;
// Advisory commit target, never used as a resident-memory limit.
pub const COMMIT_SOFT: u64 = 150_000_000;
pub const GROWTH: i64 = 500_000;
pub const STEP: i64 = 64 * 1024;
#[derive(Clone, Copy, Default)]
pub struct Reading {
    /// This process's private resident bytes, used for growth diagnostics.
    pub ws: u64,
    /// Total resident bytes for the shell and its HUD (includes shared pages).
    pub resident: u64,
    pub commit: u64,
    pub local: u64,
    pub shared: u64,
    pub cpu: Duration,
}
impl Reading {
    pub fn capture(adapter: &IDXGIAdapter3) -> Result<Self> {
        let p = crate::sample()?;
        let (local, shared) = crate::gpu_bytes(adapter)?;
        Ok(Self {
            ws: p.private_working_set as u64,
            resident: combined_resident(p.resident),
            commit: p.private_commit as u64,
            local,
            shared,
            cpu: p.cpu,
        })
    }
    pub fn cpu_pct(self, previous: Self, elapsed: Duration) -> Option<f64> {
        if elapsed.is_zero() {
            return None;
        }
        Some(self.cpu.checked_sub(previous.cpu)?.as_secs_f64() * 100. / elapsed.as_secs_f64())
    }
    pub fn write(self, out: &mut impl Write) -> io::Result<()> {
        write!(
            out,
            "private_ws={} commit={} gpu_local={} gpu_shared={} cpu_us={} resident_with_hud_bytes={}",
            self.ws,
            self.commit,
            self.local,
            self.shared,
            self.cpu.as_micros(),
            self.resident
        )
    }
}
#[derive(Default)]
pub struct Trend {
    first: Option<u64>,
    previous: u64,
    pub peak: u64,
    pub steps: usize,
}
impl Trend {
    pub fn add(&mut self, value: u64) {
        if self.first.is_some() && value.saturating_sub(self.previous) >= STEP as u64 {
            self.steps += 1
        }
        self.first.get_or_insert(value);
        self.previous = value;
        self.peak = self.peak.max(value);
    }
    pub fn delta(&self) -> i64 {
        self.previous as i64 - self.first.unwrap_or(self.previous) as i64
    }
    pub fn review(&self, units: f64) -> bool {
        self.first.is_none()
            || units <= 0.
            || self.delta() as f64 / units > GROWTH as f64
            || self.steps >= 2
    }
}

#[derive(Default)]
pub struct Hourly {
    start: Option<Instant>,
    last: Option<(Instant, Reading)>,
    previous_load: Option<f64>,
    ws: Trend,
    commit: Trend,
    gpu: Trend,
}
impl Hourly {
    pub fn remaining(&self, now: Instant) -> Duration {
        self.last
            .map(|(t, _)| Duration::from_secs(3600).saturating_sub(now.duration_since(t)))
            .unwrap_or(Duration::ZERO)
    }
    pub fn observe(&mut self, now: Instant, r: Reading) -> Option<(f64, bool)> {
        if !self.remaining(now).is_zero() {
            return None;
        }
        let start = *self.start.get_or_insert(now);
        self.ws.add(r.ws);
        self.commit.add(r.commit);
        self.gpu.add(r.local.saturating_add(r.shared));
        let (t, prior) = self.last.replace((now, r))?;
        let cpu = r.cpu_pct(prior, now.duration_since(t))?;
        let cpu_growth = self
            .previous_load
            .replace(cpu)
            .is_some_and(|old| cpu > old + 0.1);
        let hours = now.duration_since(start).as_secs_f64() / 3600.;
        let review = cpu_growth
            || r.resident > WS_LIMIT
            || r.commit > COMMIT_SOFT
            || self.ws.review(hours)
            || self.commit.review(hours)
            || self.gpu.review(hours);
        Some((cpu, review))
    }
    pub fn record(&mut self, now: Instant, r: Reading, dir: &Path) -> io::Result<()> {
        let Some((cpu, review)) = self.observe(now, r) else {
            return Ok(());
        };
        fs::create_dir_all(dir)?;
        let path = dir.join("glass-v2-memory.log");
        if fs::metadata(&path).is_ok_and(|m| m.len() >= 256 * 1024) {
            fs::rename(&path, dir.join("glass-v2-memory.old"))?;
        }
        let mut out = OpenOptions::new().create(true).append(true).open(path)?;
        let stamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs();
        write!(out, "time={stamp} ")?;
        r.write(&mut out)?;
        writeln!(
            out,
            " cpu_pct={cpu:.4} private_ws_delta={} commit_delta={} gpu_delta={} review={review}",
            self.ws.delta(),
            self.commit.delta(),
            self.gpu.delta()
        )
    }
}
#[test]
fn simulated_hours() {
    let t = Instant::now();
    let mut log = Hourly::default();
    let mut r = Reading {
        ws: WS_PREFERRED,
        ..Default::default()
    };
    assert!(log.observe(t, r).is_none());
    assert!(log.observe(t + Duration::from_secs(3599), r).is_none());
    assert_eq!(
        log.observe(t + Duration::from_secs(3600), r),
        Some((0., false))
    );
    r.cpu = Duration::from_secs(9);
    assert_eq!(
        log.observe(t + Duration::from_secs(7200), r),
        Some((0.25, true))
    );
    r.ws += 1_600_000;
    assert!(
        log.observe(t + Duration::from_secs(10800), r)
            .is_some_and(|v| v.1)
    );
}
#[test]
fn growth() {
    for (delta, bad) in [(499999, false), (500000, false), (500001, true)] {
        let mut t = Trend::default();
        t.add(0);
        t.add(delta);
        assert_eq!(t.review(1.), bad);
    }
    let mut t = Trend::default();
    for x in [65_000_000, 0, 65536, 131072] {
        t.add(x)
    }
    assert_eq!(t.peak, 65_000_000);
    assert!(t.review(2.));
}

/// The UI only checks the deadline and hands off its current adapter. No idle
/// timer thread, no blocking join, no queue of samples behind a stalled driver.
#[derive(Default)]
pub struct Recorder {
    next: Option<Instant>,
    job: Option<std::thread::JoinHandle<Hourly>>,
}
impl Recorder {
    pub fn remaining(&self, now: Instant) -> Duration {
        self.next
            .map(|d| d.saturating_duration_since(now))
            .unwrap_or_default()
    }
    pub fn poll(&mut self, now: Instant, adapter: impl FnOnce() -> Result<IDXGIAdapter3>) {
        if !self.remaining(now).is_zero() {
            return;
        }
        // Reserve a retry deadline before any fallible operation.
        self.next = Some(now + Duration::from_secs(60));
        if self.job.as_ref().is_some_and(|j| !j.is_finished()) {
            return;
        }
        let Ok(adapter) = adapter() else { return };
        let mut log = self
            .job
            .take()
            .and_then(|j| j.join().ok())
            .unwrap_or_default();
        let job = std::thread::Builder::new()
            .name("glass-memory".into())
            .spawn(move || {
                if let Some(dir) = std::env::var_os("LOCALAPPDATA")
                    && let Ok(reading) = Reading::capture(&adapter)
                {
                    let _ =
                        log.record(now, reading, &std::path::PathBuf::from(dir).join("GlassV2"));
                }
                log
            });
        if let Ok(job) = job {
            self.job = Some(job);
            self.next = Some(now + Duration::from_secs(3600));
        }
    }
}
#[test]
fn unavailable_adapter_has_backoff() {
    let mut recorder = Recorder::default();
    let t = Instant::now();
    let mut reads = 0;
    for dt in [0, 0, 1, 59, 60] {
        recorder.poll(t + Duration::from_secs(dt), || {
            reads += 1;
            Err(windows::Win32::Foundation::E_FAIL.into())
        });
    }
    assert_eq!(reads, 2);
}
#[test]
fn passive_log_is_numeric_and_rotates() -> io::Result<()> {
    let dir = std::env::temp_dir().join(format!("glass-memory-{}", std::process::id()));
    std::fs::create_dir(&dir)?;
    let mut log = Hourly::default();
    let t = Instant::now();
    let r = Reading {
        ws: 100,
        resident: 190,
        commit: 200,
        local: 300,
        shared: 400,
        cpu: Duration::ZERO,
    };
    let path = dir.join("glass-v2-memory.log");
    log.record(t, r, &dir)?;
    log.record(t + Duration::from_secs(3599), r, &dir)?;
    assert!(!path.exists());
    log.record(t + Duration::from_secs(3600), r, &dir)?;
    let text = std::fs::read_to_string(&path)?;
    assert_eq!(text.lines().count(), 1);
    assert!(text.contains("ws=100 commit=200 gpu_local=300 gpu_shared=400"));
    std::fs::File::create(&path)?.set_len(256 * 1024)?;
    log.record(t + Duration::from_secs(7200), r, &dir)?;
    assert_eq!(
        std::fs::metadata(dir.join("glass-v2-memory.old"))?.len(),
        256 * 1024
    );
    std::fs::remove_file(path)?;
    std::fs::remove_file(dir.join("glass-v2-memory.old"))?;
    std::fs::remove_dir(dir)
}

#[test]
fn idle_limits_and_counters() {
    let t = Instant::now();
    let base = Reading {
        resident: WS_LIMIT,
        commit: COMMIT_SOFT,
        ..Default::default()
    };
    assert_eq!(base.cpu_pct(base, Duration::ZERO), None);
    assert_eq!(
        base.cpu_pct(
            Reading {
                cpu: Duration::from_millis(1),
                ..base
            },
            Duration::from_secs(60)
        ),
        None
    );
    for (ws, commit, flagged) in [(0, 0, false), (1, 0, true), (0, 1, true)] {
        let mut log = Hourly::default();
        log.observe(t, base);
        let r = Reading {
            resident: base.resident + ws,
            commit: base.commit + commit,
            ..base
        };
        assert_eq!(
            log.observe(t + Duration::from_secs(3600), r),
            Some((0., flagged))
        );
    }
}

/// How long a closed panel is kept ready, by the `memory` setting: "fast" (the default) for as
/// long as it is today, else it is let go after this.
pub fn keep(settings: &str) -> Option<Duration> {
    match crate::quick::value(settings, "memory") {
        Some("balanced") => Some(Duration::from_secs(600)),
        Some("small") => Some(Duration::from_secs(30)),
        _ => None,
    }
}
#[test]
fn memory_is_fast_unless_asked() {
    let secs = |text| keep(text).map(|d| d.as_secs());
    assert_eq!(secs(""), None);
    assert_eq!(secs("memory=fast"), None);
    assert_eq!(secs("memory=junk"), None);
    assert_eq!(secs("memory=balanced"), Some(600));
    assert_eq!(secs("a=1\nmemory=small"), Some(30));
}

/// Release unused heap cache pages without evicting live code or artwork.
pub fn release_idle_heap() -> Result<()> {
    use windows::Win32::System::Memory::{HeapOptimizeResources, HeapSetInformation};
    // HEAP_OPTIMIZE_RESOURCES_INFORMATION: version 1, no flags.
    let info = [1u32, 0];
    // SAFETY: Windows synchronously reads two DWORDs. None limits the operation
    // to eligible low-fragmentation heaps in the calling process.
    unsafe {
        HeapSetInformation(
            None,
            HeapOptimizeResources,
            Some(info.as_ptr().cast()),
            size_of_val(&info),
        )
    }
}

/// V1's delayed trim, scoped to the caller. This releases residency only,
/// never the live surfaces, decoded icons, or allocations used to reopen them.
pub fn trim_own_pages() -> Result<()> {
    use windows::Win32::System::{ProcessStatus::K32EmptyWorkingSet, Threading::GetCurrentProcess};
    // SAFETY: pseudo-handle for this process only. No other process is opened.
    unsafe { K32EmptyWorkingSet(GetCurrentProcess()).ok() }
}
