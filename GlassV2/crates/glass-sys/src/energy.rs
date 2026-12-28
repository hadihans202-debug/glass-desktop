//! The Battery menu's extras (V1 Energy.cs and Charge.cs): G-Helper's charge limit (the menu's
//! "80 %" line) and the apps that used the most energy in the last hour, from Windows' own energy
//! log (SRUM). powercfg is the only reader that needs no extra library, but it takes ~8 s and writes
//! ~17 MB, so `top` reads it on its own thread, only when asked (the menu opening), at most every 5 min.
//! Windows gives the log to admins only: `log` asks ModePicker's admin helper when it is refused,
//! never Windows' own prompt. The app names in it stay in memory.
use std::{
    os::windows::process::CommandExt,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::{
        Mutex, OnceLock,
        atomic::{AtomicU32, Ordering},
    },
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

pub mod helper;

/// .NET UTC ticks (ModePicker's state.txt) at the Unix epoch.
const TICKS_AT_UNIX: i64 = 621_355_968_000_000_000;

/// ModePicker says charging rests because the laptop is hot (`heat_pause` in its state.txt).
/// A mark older than an hour is a leftover: no pause lasts that long. `heat_on` is there only
/// while the pause really runs (`heat_pause` alone: the limit is still being written back).
pub fn charging_paused() -> bool {
    std::env::var_os("LOCALAPPDATA")
        .map(|d| PathBuf::from(d).join(r"GlassV2\ModePicker\state.txt"))
        .and_then(|p| std::fs::read_to_string(p).ok())
        .is_some_and(|text| paused_in(&text, unix_now()))
}
fn unix_now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs() as i64)
}
fn paused_in(state: &str, now: i64) -> bool {
    if !state.lines().any(|l| l.trim_end() == "heat_on=1") {
        return false;
    }
    state
        .lines()
        .find_map(|l| l.strip_prefix("heat_pause="))
        .and_then(|v| v.trim().parse::<i64>().ok())
        .filter(|ticks| *ticks > TICKS_AT_UNIX)
        .is_some_and(|ticks| now.abs_diff((ticks - TICKS_AT_UNIX) / 10_000_000) < 3600)
}
#[test]
fn a_heat_pause_counts_for_an_hour() {
    let now = 1_800_000_000;
    let at = |secs: i64| {
        format!(
            "a=1\r\nheat_on=1\r\nheat_pause={}\r\n",
            TICKS_AT_UNIX + secs * 10_000_000
        )
    };
    assert!(paused_in(&at(now), now));
    assert!(paused_in(&at(now - 3599), now));
    assert!(!paused_in(&at(now - 3600), now));
    for none in ["", "heat_pause=", "heat_pause=0", "heat_pause=soon"] {
        assert!(!paused_in(&format!("heat_on=1\n{none}"), now), "{none}");
    }
    let ended = at(now).replace("heat_on=1", "");
    assert!(!paused_in(&ended, now), "only the note is left");
}

/// One app's share of the energy Windows counted in the last hour (Windows' own processes included).
#[derive(Clone, Debug, PartialEq)]
pub struct Use {
    pub display: Option<String>,
    /// A desktop app's exe path (C:\...), or None for a Store app.
    pub exe: Option<String>,
    /// A Store app's package family name (Name_PublisherId), or None.
    pub family: Option<String>,
    pub share: f32,
}

/// G-Helper's charge limit when one is set (40..=99), else None (charges to 100 %).
pub fn charge_limit() -> Option<u8> {
    let n = crate::system_toasts::config()?
        .get("charge_limit")?
        .as_u64()?;
    (40..100).contains(&n).then_some(n as u8)
}

/// unix seconds -> SRUM's UTC stamp "yyyy-mm-ddThh:mm:ss" (compared as text, as V1 did).
fn stamp(unix: i64) -> String {
    let (days, secs) = (unix.div_euclid(86_400), unix.rem_euclid(86_400));
    // Days to civil date (Howard Hinnant's algorithm).
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    format!(
        "{year:04}-{month:02}-{day:02}T{:02}:{:02}:{:02}",
        secs / 3600,
        secs / 60 % 60,
        secs % 60
    )
}

/// Energy per app over the hour before `now` (unix seconds). Paths can hold commas, so the columns
/// after AppId are counted from the right. EMI_ rows (the chip's own meters) and Windows' folder are left out.
pub fn parse<'a>(
    lines: impl Iterator<Item = &'a str>,
    now: i64,
    dos: impl Fn(&str) -> Option<String>,
    windows: &str,
) -> Vec<Use> {
    let from = stamp(now - 3600);
    let mut sum: Vec<(String, u64)> = Vec::new();
    let (mut total, mut cols) = (0u64, 0usize);
    for line in lines {
        let f: Vec<&str> = line.split(',').collect();
        if cols == 0 {
            cols = f.len();
            continue;
        }
        if f.len() < cols || cols < 3 {
            continue;
        }
        let n = f.len() - (cols - 1);
        let id = f[..n].join(",").trim().to_owned();
        let Ok(e) = f[f.len() - 1].trim().parse::<u64>() else {
            continue;
        };
        if f[n + 1].trim() < from.as_str() || id.starts_with("EMI_") {
            continue;
        }
        total += e;
        match sum.iter_mut().find(|(k, _)| k.eq_ignore_ascii_case(&id)) {
            Some((_, s)) => *s += e,
            None => sum.push((id, e)),
        }
    }
    sum.sort_by_key(|e| std::cmp::Reverse(e.1));
    let windows = windows.to_ascii_lowercase();
    sum.into_iter()
        .filter_map(|(id, e)| {
            let pkg: Vec<&str> = id.split('_').collect();
            let exe = id.starts_with(r"\Device\").then(|| dos(&id)).flatten();
            let family = (exe.is_none() && pkg.len() == 5 && pkg[4].len() == 13)
                .then(|| format!("{}_{}", pkg[0], pkg[4]));
            let system = exe
                .as_deref()
                .is_some_and(|p| p.to_ascii_lowercase().starts_with(&windows));
            ((exe.is_some() || family.is_some()) && !system).then(|| Use {
                display: None,
                exe,
                family,
                share: if total > 0 {
                    e as f32 / total as f32
                } else {
                    0.
                },
            })
        })
        .take(15)
        .collect()
}

/// \Device\HarddiskVolume3 -> C:, for every drive letter.
fn dos_paths() -> impl Fn(&str) -> Option<String> {
    use windows::{Win32::Storage::FileSystem::QueryDosDeviceW, core::HSTRING};
    let mut map = Vec::new();
    for letter in b'A'..=b'Z' {
        let drive = format!("{}:", letter as char);
        let mut buf = [0u16; 260];
        // SAFETY: a fixed drive name and a stack buffer of the length passed.
        let n = unsafe { QueryDosDeviceW(&HSTRING::from(drive.as_str()), Some(&mut buf)) };
        if n > 0 {
            let end = buf.iter().position(|&c| c == 0).unwrap_or(0);
            map.push((String::from_utf16_lossy(&buf[..end]), drive));
        }
    }
    move |p: &str| {
        let i = p.get(8..)?.find('\\')? + 8;
        let (device, rest) = p.split_at(i);
        map.iter()
            .find(|(d, _)| d.eq_ignore_ascii_case(device))
            .map(|(_, l)| format!("{l}{rest}"))
    }
}

/// Why there is no log to read.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Missing {
    /// Windows gives it to admins only.
    Denied,
    /// As `Denied`, and the admin helper is off.
    NeedsHelper,
    /// It hung, was stopped or could not be read.
    Failed,
}

const FILE: &str = "glass-run-";
/// The export holds app names: gone when this drops, whatever happened in between.
struct Export(PathBuf);
impl Export {
    fn new() -> Self {
        let dir = std::env::temp_dir();
        // One a crash left behind: older than any read can run, in Glass or in ModePicker.
        let old = |f: &std::fs::DirEntry| {
            let changed = f.metadata().and_then(|m| m.modified()).ok();
            changed
                .and_then(|t| t.elapsed().ok())
                .is_some_and(|t| t > Duration::from_secs(120))
        };
        for f in std::fs::read_dir(&dir).into_iter().flatten().flatten() {
            if f.file_name().to_string_lossy().starts_with(FILE) && old(&f) {
                let _ = std::fs::remove_file(f.path());
            }
        }
        // A name per read: a second tap stops the first while it still writes.
        static READS: AtomicU32 = AtomicU32::new(0);
        let (pid, read) = (std::process::id(), READS.fetch_add(1, Ordering::Relaxed));
        Self(dir.join(format!("{FILE}{pid}-{read}.csv")))
    }
}
impl Drop for Export {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}
/// (a path in another code page costs that one name, not the whole log)
fn text_of(file: &Path) -> Option<String> {
    let text = String::from_utf8_lossy(&std::fs::read(file).ok()?).into_owned();
    (!text.trim().is_empty()).then_some(text)
}

/// Windows' log from powercfg itself, for a program that runs as admin.
fn direct(stop: &dyn Fn() -> bool) -> Result<String, Missing> {
    const NO_WINDOW: u32 = 0x0800_0000;
    let file = Export::new();
    let mut child = Command::new("powercfg.exe")
        .args(["/srumutil", "/output"])
        .arg(&file.0)
        .arg("/csv")
        .creation_flags(NO_WINDOW)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|_| Missing::Failed)?;
    let started = Instant::now();
    let ended = loop {
        match child.try_wait() {
            Ok(Some(s)) => break s.success(),
            Ok(None) if started.elapsed() < Duration::from_secs(60) && !stop() => {
                std::thread::sleep(Duration::from_millis(100))
            }
            _ => {
                let _ = child.kill();
                let _ = child.wait(); // it lets go of the file
                return Err(Missing::Failed);
            }
        }
    };
    let text = ended.then(|| text_of(&file.0)).flatten();
    // Its words follow Windows' language: no log without admin rights is a refusal.
    text.ok_or_else(|| refusal(helper::token().is_some_and(|t| t.1)))
}
fn refusal(elevated: bool) -> Missing {
    if elevated {
        Missing::Failed
    } else {
        Missing::Denied
    }
}

/// The helper's own folder beside ModePicker's exe, and the one file it writes the log to.
pub const HELPER_TEMP: &str = "HelperTemp";
pub const LOG_FILE: &str = "energy-log.csv";
/// The helper's two jobs for it, as they cross the pipe: write it (`true`), delete it.
pub fn log_job(write: bool) -> &'static str {
    if write {
        "energy-log-on"
    } else {
        "energy-log-off"
    }
}
/// The log through the helper: written, read, and deleted again whether or not it could be read.
fn by_helper(
    ask: impl Fn(bool) -> Option<Result<String, String>>,
    file: &Path,
) -> Result<String, Missing> {
    ask(true)
        .ok_or(Missing::NeedsHelper)?
        .map_err(|_| Missing::Failed)?;
    let text = text_of(file);
    // Asked again when the helper was busy with another job; it also deletes a leftover itself.
    let _ = (0..3).any(|_| matches!(ask(false), Some(Ok(_))));
    text.ok_or(Missing::Failed)
}
fn or_helper(
    direct: Result<String, Missing>,
    helper: impl FnOnce() -> Result<String, Missing>,
) -> Result<String, Missing> {
    match direct {
        Err(Missing::Denied) => helper(),
        other => other,
    }
}
/// Windows' energy log as text. Blocks for about 8 s: on a worker only. `stop` ends it early,
/// but for a log the helper is already writing.
pub(crate) fn log(stop: &dyn Fn() -> bool) -> Result<String, Missing> {
    or_helper(direct(stop), || {
        // The helper has one file: one reader at a time, in Glass and ModePicker together.
        let turn = std::fs::File::create(std::env::temp_dir().join("glass-energy.lock"));
        let _ = turn.as_ref().map(std::fs::File::lock);
        if stop() {
            return Err(Missing::Failed);
        }
        let picker = std::env::current_exe().map(|e| e.with_file_name("ModePickerV2.exe"));
        let picker = picker.map_err(|_| Missing::Failed)?;
        by_helper(
            |write| helper::ask(log_job(write), &picker),
            &picker.with_file_name(HELPER_TEMP).join(LOG_FILE),
        )
    })
}

fn read() -> Top {
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(|_| Missing::Failed)?;
    let text = log(&|| false)?;
    let windows = std::env::var("SystemRoot").unwrap_or_else(|_| r"C:\Windows".into()) + "\\";
    let mut rows = parse(text.lines(), now.as_secs() as i64, dos_paths(), &windows);
    // File version resources are disk I/O. Resolve on the existing SRUM worker only.
    for row in rows.iter_mut().take(5) {
        row.display = row.exe.as_deref().and_then(crate::app_names::of_exe);
    }
    Ok(rows)
}

/// The apps that used the most, or why Windows' log could not be read.
pub type Top = Result<Vec<Use>, Missing>;
#[derive(Default)]
struct Cache {
    top: Option<Top>,
    at: Option<Instant>,
    busy: bool,
    waiting: Vec<Box<dyn FnOnce() + Send>>,
}
/// How long a list stays; a missing helper may be turned on any moment.
fn keep(top: &Option<Top>) -> Duration {
    Duration::from_secs(if *top == Some(Err(Missing::NeedsHelper)) {
        10
    } else {
        300
    })
}
/// The cached list (None until the first read is in). A stale one is read again on its own thread;
/// `ready` runs there when the new list is in, so the caller can redraw.
pub fn top(ready: impl FnOnce() + Send + 'static) -> Option<Top> {
    static CACHE: OnceLock<Mutex<Cache>> = OnceLock::new();
    let cache = CACHE.get_or_init(Mutex::default);
    let mut c = cache.lock().ok()?;
    let stale = c.at.is_none_or(|t| t.elapsed() >= keep(&c.top));
    if stale {
        c.waiting.push(Box::new(ready));
    }
    if stale && !c.busy {
        c.busy = true;
        std::thread::spawn(move || {
            let fresh = read();
            if let Ok(mut c) = cache.lock() {
                // A list that was read stays over a later failure.
                if fresh.is_ok() || !matches!(c.top, Some(Ok(_))) {
                    c.top = Some(fresh);
                }
                c.at = Some(Instant::now());
                c.busy = false;
                let waiting = std::mem::take(&mut c.waiting);
                drop(c);
                for callback in waiting {
                    callback();
                }
            }
        });
    }
    if stale { None } else { c.top.clone() }
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::Foundation::{ERROR_FILE_NOT_FOUND, ERROR_PIPE_BUSY};
    #[test]
    fn utc_stamps() {
        assert_eq!(stamp(0), "1970-01-01T00:00:00");
        assert_eq!(stamp(1_796_472_000), "2026-12-05T12:00:00");
        assert_eq!(stamp(951_782_400), "2000-02-29T00:00:00");
    }
    #[test]
    fn energy_like_v1() {
        let lines = [
            "AppId, UserId, TimeStamp, OnBattery, TotalEnergyConsumption",
            r"\Device\V1\Apps\A, Inc\a.exe, S, 2026-12-05T12:30:00.0000, FALSE, 300",
            r"\Device\V1\Apps\A, Inc\a.exe, S, 2026-12-05T12:50:00.0000, FALSE, 300",
            "Claude_1.0.0.0_x64__pzs8sxrjxfjjc, S, 2026-12-05T12:50:00.0000, FALSE, 200",
            r"\Device\V1\Old.exe, S, 2026-12-05T10:00:00.0000, FALSE, 9999",
            "EMI_Socket Power, S, 2026-12-05T12:50:00.0000, FALSE, 9999",
            r"\Device\V1\Windows\System32\svchost.exe, S, 2026-12-05T12:50:00.0000, FALSE, 100",
            "System, S, 2026-12-05T12:50:00.0000, FALSE, 100",
        ];
        let dos = |p: &str| Some(p.replace(r"\Device\V1", "D:"));
        let l = parse(lines.into_iter(), 1_796_475_600, dos, r"D:\Windows\");
        assert_eq!(l.len(), 2);
        assert_eq!(l[0].exe.as_deref(), Some(r"D:\Apps\A, Inc\a.exe"));
        assert!((l[0].share - 0.6).abs() < 1e-6);
        assert_eq!(l[1].family.as_deref(), Some("Claude_pzs8sxrjxfjjc"));
    }

    /// What a fake helper was asked, with `file` written on "write".
    fn asked(
        body: Option<&str>,
        reply: Option<Result<String, String>>,
    ) -> (Result<String, Missing>, Vec<bool>) {
        static N: AtomicU32 = AtomicU32::new(0);
        let n = N.fetch_add(1, Ordering::Relaxed);
        let name = format!("glass-energy-test-{}-{n}", std::process::id());
        let file = std::env::temp_dir().join(name);
        let asks = std::cell::RefCell::new(Vec::new());
        let got = by_helper(
            |write| {
                asks.borrow_mut().push(write);
                if !write {
                    let _ = std::fs::remove_file(&file);
                } else if let Some(b) = body {
                    std::fs::write(&file, b).expect("write");
                }
                reply.clone()
            },
            &file,
        );
        assert!(!file.exists());
        (got, asks.into_inner())
    }
    #[test]
    fn the_helpers_file_goes_after_a_good_and_a_bad_read() {
        let ok = || Some(Ok("ok".to_owned()));
        let (text, asks) = asked(Some("AppId, B, C\r\na, 1, 2"), ok());
        assert_eq!((text.is_ok(), asks), (true, vec![true, false]));
        // Nothing that parses, an empty file, no file at all.
        let (text, asks) = asked(Some("not a log"), ok());
        let text = text.expect("read");
        assert!(parse(text.lines(), 0, |_| None, "x").is_empty());
        assert_eq!(asks, [true, false]);
        for body in [Some(""), None] {
            let (text, asks) = asked(body, ok());
            assert_eq!((text, asks), (Err(Missing::Failed), vec![true, false]));
        }
    }
    #[test]
    fn a_missing_helper_is_not_a_refusing_one() {
        assert_eq!(asked(None, None), (Err(Missing::NeedsHelper), vec![true]));
        let refused = Some(Err("err refused".to_owned()));
        assert_eq!(asked(None, refused), (Err(Missing::Failed), vec![true]));
        // No pipe: no answer, and nothing else is tried.
        assert_eq!(helper::pipe_unavailable(ERROR_FILE_NOT_FOUND), None);
        assert!(helper::pipe_unavailable(ERROR_PIPE_BUSY).is_some_and(|r| r.is_err()));
        // Asked for again soon: it may be on by then.
        assert!(keep(&Some(Err(Missing::NeedsHelper))) < keep(&Some(Ok(vec![]))));
    }
    #[test]
    fn only_a_refusal_goes_to_the_helper() {
        let text = || Ok("log".to_owned());
        assert_eq!(or_helper(Err(Missing::Denied), text), text());
        assert_eq!(or_helper(text(), || panic!("asked")), text());
        let failed = or_helper(Err(Missing::Failed), || panic!("asked"));
        assert_eq!(failed, Err(Missing::Failed));
        // An admin's failed read is no refusal.
        assert_eq!(refusal(false), Missing::Denied);
        assert_eq!(refusal(true), Missing::Failed);
    }

    #[test]
    fn the_export_never_stays() {
        let left = std::env::temp_dir().join(format!("{FILE}left.csv"));
        std::fs::write(&left, "x").expect("write");
        drop(Export::new());
        assert!(left.exists(), "another program's read may still run");
        let old = std::fs::File::options().write(true).open(&left);
        let hour = SystemTime::now() - Duration::from_secs(3600);
        old.and_then(|f| f.set_modified(hour)).expect("time");
        let e = Export::new();
        assert!(!left.exists(), "one from a crash");
        std::fs::write(&e.0, "x").expect("write");
        let path = e.0.clone();
        // A second read while the first still runs: its own file.
        let second = Export::new();
        assert_ne!(second.0, path);
        std::fs::write(&second.0, "y").expect("write");
        assert!(path.exists(), "the first read's file is still in use");
        drop(e);
        assert!(!path.exists() && second.0.exists());
    }
}
