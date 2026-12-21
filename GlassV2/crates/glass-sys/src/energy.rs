//! The Battery menu's extras (V1 Energy.cs and Charge.cs): G-Helper's charge limit (the menu's
//! "80 %" line) and the apps that used the most energy in the last hour, from Windows' own energy
//! log (SRUM). powercfg is the only reader that needs no extra library, but it takes ~8 s and writes
//! ~17 MB, so `top` reads it on its own thread, only when asked (the menu opening), at most every 5 min.
use std::{
    os::windows::process::CommandExt,
    process::Command,
    sync::{Mutex, OnceLock},
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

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

fn read() -> Option<Vec<Use>> {
    let now = SystemTime::now().duration_since(UNIX_EPOCH).ok()?;
    let csv = std::env::temp_dir().join(format!(
        "glass-srum-{}-{}.csv",
        std::process::id(),
        now.subsec_nanos()
    ));
    const NO_WINDOW: u32 = 0x0800_0000;
    let mut child = Command::new("powercfg.exe")
        .arg("/srumutil")
        .arg("/output")
        .arg(&csv)
        .arg("/csv")
        .creation_flags(NO_WINDOW)
        .stdout(std::process::Stdio::null())
        .spawn()
        .ok()?;
    let started = Instant::now();
    let done = loop {
        match child.try_wait() {
            Ok(Some(s)) => break s.success(),
            Ok(None) if started.elapsed() < Duration::from_secs(60) => {
                std::thread::sleep(Duration::from_millis(250))
            }
            _ => {
                let _ = child.kill(); // hung: the menu doesn't wait forever
                break false;
            }
        }
    };
    let text = done.then(|| std::fs::read_to_string(&csv).ok()).flatten();
    let _ = std::fs::remove_file(&csv);
    let windows = std::env::var("SystemRoot").unwrap_or_else(|_| r"C:\Windows".into()) + "\\";
    let mut rows = parse(text?.lines(), now.as_secs() as i64, dos_paths(), &windows);
    // File version resources are disk I/O. Resolve on the existing SRUM worker only.
    for row in rows.iter_mut().take(5) {
        row.display = row.exe.as_deref().and_then(crate::app_names::of_exe);
    }
    Some(rows)
}

#[derive(Default)]
struct Cache {
    top: Option<Vec<Use>>,
    at: Option<Instant>,
    busy: bool,
    waiting: Vec<Box<dyn FnOnce() + Send>>,
}
/// The cached list (None until the first read is in). A stale one is read again on its own thread;
/// `ready` runs there when the new list is in, so the caller can redraw.
pub fn top(ready: impl FnOnce() + Send + 'static) -> Option<Vec<Use>> {
    static CACHE: OnceLock<Mutex<Cache>> = OnceLock::new();
    let cache = CACHE.get_or_init(Mutex::default);
    let mut c = cache.lock().ok()?;
    let stale = c.at.is_none_or(|t| t.elapsed() >= Duration::from_secs(300));
    if stale {
        c.waiting.push(Box::new(ready));
    }
    if stale && !c.busy {
        c.busy = true;
        std::thread::spawn(move || {
            let fresh = read();
            if let Ok(mut c) = cache.lock() {
                c.top = fresh.or_else(|| c.top.take()).or_else(|| Some(Vec::new()));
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
}
