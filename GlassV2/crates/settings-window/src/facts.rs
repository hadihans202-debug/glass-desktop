//! What the Calendar and About pages show that is not a setting (read when the window opens and
//! after their buttons), and what those buttons do. The live window only; fixtures get samples.
use crate::store::Store;
use std::{
    path::PathBuf,
    time::{Duration, Instant, UNIX_EPOCH},
};
use windows::{
    Win32::{Foundation::CloseHandle, Security::Credentials::*, System::Threading::*},
    core::{HSTRING, w},
};

/// The calendar links' Credential Manager target: UTF-8, separated by spaces, https only
/// (V1 Calendar.cs; glass-sys agenda.rs reads it).
pub const CALENDAR: &str = "Glass/calendar_ics";
/// The About row's text while a staged build waits.
pub const WAITING: &str = "A new version is waiting";
const MAX_CALENDARS: usize = 8;

/// The stored links with the typed ones added (`webcal://` read as https); "" for "off" (removes
/// them all, as in V1). None when a typed link isn't an https address or there would be over 8.
pub fn merged(old: &str, typed: &str) -> Option<String> {
    let typed = typed.trim();
    if typed.eq_ignore_ascii_case("off") {
        return Some(String::new());
    }
    let mut links: Vec<String> = old.split_ascii_whitespace().map(str::to_owned).collect();
    for t in typed.split_ascii_whitespace() {
        let t = match t.get(..9) {
            Some(p) if p.eq_ignore_ascii_case("webcal://") => format!("https://{}", &t[9..]),
            _ => t.to_owned(),
        };
        if !t.starts_with("https://") || t.len() <= 8 || t.len() > 2048 {
            return None;
        }
        if !links.contains(&t) {
            links.push(t);
        }
    }
    (links.len() <= MAX_CALENDARS).then(|| links.join(" "))
}
/// "2 connected: calendar.google.com": the links are secret, so only their sites are shown.
pub fn summary(links: &str) -> String {
    let mut hosts: Vec<&str> = links.split_ascii_whitespace().filter_map(host).collect();
    let n = links.split_ascii_whitespace().count();
    hosts.sort_unstable();
    hosts.dedup();
    match n {
        0 => "Not connected".into(),
        _ => format!("{n} connected: {}", hosts.join(", ")),
    }
}
fn read_calendars() -> String {
    let mut c = std::ptr::null_mut();
    // SAFETY: the API-owned record is copied, its blob cleared, and freed once.
    unsafe {
        if CredReadW(&HSTRING::from(CALENDAR), CRED_TYPE_GENERIC, None, &mut c).is_err() {
            return String::new();
        }
        let r = &*c;
        let mut text = String::new();
        if !r.CredentialBlob.is_null() {
            let blob = std::slice::from_raw_parts_mut(r.CredentialBlob, r.CredentialBlobSize as _);
            text = String::from_utf8_lossy(blob).into_owned();
            blob.fill(0);
        }
        CredFree(c.cast());
        text
    }
}
/// Enter in the "Add a calendar" field. False (nothing changed) when a link isn't usable.
pub fn add_calendars(typed: &str) -> bool {
    let old = read_calendars();
    let new = merged(&old, typed);
    old.into_bytes().fill(0);
    match new {
        None => false,
        Some(v) => save_calendars(v),
    }
}

/// `%LOCALAPPDATA%\GlassV2\Logs`: the sign-in task's working folder, where V2 writes v2-errors.txt.
fn logs() -> Option<PathBuf> {
    Some(PathBuf::from(std::env::var_os("LOCALAPPDATA")?).join(r"GlassV2\Logs"))
}
pub(crate) fn error_log() -> Option<PathBuf> {
    logs().map(|d| d.join("v2-errors.txt"))
}
/// update-v2.ps1 -StageOnly leaves the next build beside this one as GlassV2.exe.new.
fn staged() -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?;
    exe.with_extension("exe.new")
        .is_file()
        .then(|| exe.parent().unwrap_or(&exe).join(r"install\update-v2.ps1"))
}
/// "19 Dec 2026" (UTC) from Unix seconds.
pub fn day(secs: u64) -> String {
    // Days to civil date (H. Hinnant's algorithm).
    let z = (secs / 86_400) as i64 + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(m <= 2);
    const MONTHS: [&str; 12] = [
        "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
    ];
    format!("{d} {} {y}", MONTHS[(m - 1) as usize])
}
fn host(link: &str) -> Option<&str> {
    link.strip_prefix("https://")?.split(['/', '?', ':']).next()
}
/// The links without the `i`th one.
fn without(links: &str, i: usize) -> String {
    links
        .split_ascii_whitespace()
        .enumerate()
        .filter_map(|(n, l)| (n != i).then_some(l))
        .collect::<Vec<_>>()
        .join(" ")
}
fn save_calendars(links: String) -> bool {
    if links.is_empty() {
        return crate::extra::save_secret(CALENDAR, "");
    }
    let mut b = links.into_bytes();
    let ok = crate::extra::save_blob(CALENDAR, &mut b);
    b.fill(0);
    ok
}
/// Removes the `i`th calendar link (Settings > Calendar, one row a link).
fn remove_calendar(i: usize) {
    let old = read_calendars();
    save_calendars(without(&old, i));
    old.into_bytes().fill(0);
}
/// Now in .NET ticks, the unit of `focus_until` (control-center/src/focus.rs).
pub fn now_ticks() -> i64 {
    std::time::SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| (d.as_secs() as i64 + 62_135_596_800) * 10_000_000)
}
/// "On until 14:00" while a timed Focus is on.
pub fn focus_until(s: &Store, now: i64) -> Option<String> {
    s.get("focus").filter(|f| !f.is_empty())?;
    let until: i64 = s.get("focus_until")?.parse().ok()?;
    // control_center::focus::EPOCH: .NET ticks at the start of Windows file time.
    (until > now).then(|| {
        format!(
            "On until {}",
            glass_sys::widget_data::local_time(until - 504_911_232_000_000_000)
        )
    })
}
/// Computed rows and their text.
pub type Facts = Vec<(String, String)>;
pub fn put(s: &mut Store, facts: Facts) {
    for (key, value) in facts {
        s.show(&key, value);
    }
}
/// Fills the computed rows. Fixtures (`live` false) get fixed samples: nothing from this PC.
pub fn fill(s: &mut Store, live: bool) {
    if !live {
        for (k, v) in [
            ("about_build", "V2 \u{b7} built 19 Dec 2026"),
            ("about_log", "Nothing logged"),
            ("about_update", "No update waiting"),
            ("calendar_links", "Not connected"),
        ] {
            s.show(k, v.into());
        }
        return;
    }
    put(s, read());
}
/// The computed rows of this PC.
pub fn read() -> Facts {
    let mut facts = Facts::new();
    let mut show = |key: &str, value: String| facts.push((key.into(), value));
    let built = std::env::current_exe()
        .and_then(|e| e.metadata()?.modified())
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok());
    show(
        "about_build",
        built.map_or("V2".into(), |t| {
            format!("V2 \u{b7} built {}", day(t.as_secs()))
        }),
    );
    // Metadata only. Never execute a rollback from an About row or imply signature verification.
    if let Ok(exe) = std::env::current_exe()
        && let Some(dir) = exe.parent()
    {
        for (key, suffix) in [("about_pair", ".exe"), ("about_previous", ".previous.exe")] {
            let present = |name: &str| {
                dir.join(format!("{name}{suffix}"))
                    .metadata()
                    .is_ok_and(|m| m.is_file() && m.len() > 0)
            };
            let label = match (present("GlassV2"), present("ModePickerV2")) {
                (true, true) => "Both present",
                (true, false) => "Glass only",
                (false, true) => "ModePicker only",
                _ => "Unavailable",
            };
            show(key, label.into());
        }
    }
    let resident = glass_sys::sample()
        .ok()
        .map(|sample| glass_sys::memory::combined_resident(sample.resident));
    let hud = glass_sys::memory::HUD_WS.load(std::sync::atomic::Ordering::Relaxed);
    show(
        "about_memory",
        match resident {
            Some(bytes) if hud > 0 => format!("{:.1} MB", bytes as f64 / 1e6),
            _ => "Unavailable".into(),
        },
    );
    let size = error_log().and_then(|p| p.metadata().ok()).map(|m| m.len());
    show(
        "about_log",
        match size {
            Some(n) if n > 0 => format!("{} KB", n / 1024 + 1),
            _ => "Nothing logged".into(),
        },
    );
    show(
        "about_update",
        if staged().is_some() {
            WAITING.into()
        } else {
            "No update waiting".into()
        },
    );
    let links = read_calendars();
    show("calendar_links", summary(&links));
    let mut each = links.split_ascii_whitespace();
    for n in 1..=MAX_CALENDARS {
        let site = each.next().and_then(host).unwrap_or_default();
        show(&format!("calendar_{n}"), site.into());
    }
    links.into_bytes().fill(0);
    let ac = glass_sys::status::power().is_ok_and(|p| p.ac == Some(true));
    if let Some(level) = glass_sys::quick::keyboard_light(ac) {
        show("keyboard_light", level.to_string());
    }
    facts
}

/// A V2 shell (`GlassV2.exe --shell`) runs in this session: its claim marker exists.
fn shell_running() -> bool {
    // SAFETY: opens and closes a named event of this session; nothing is signalled.
    unsafe {
        OpenEventW(
            SYNCHRONIZATION_SYNCHRONIZE,
            false,
            w!(r"Local\GlassV2.Shell"),
        )
        .is_ok_and(|h| CloseHandle(h).is_ok())
    }
}
/// `--settings --restart-shell`, its own short process so closing Settings can't stop it half-way:
/// asks a running shell to quit, waits for it, then starts a new one as the sign-in task would.
/// Nothing happens when no shell runs (a preview session never gets a shell started).
pub fn restart_shell() -> Result<(), Box<dyn std::error::Error>> {
    if !shell_running() {
        return Ok(());
    }
    glass_sys::preview::Shell::quit()?;
    let end = Instant::now() + Duration::from_secs(20);
    while shell_running() {
        if Instant::now() > end {
            return Err("the shell did not stop".into());
        }
        std::thread::sleep(Duration::from_millis(200));
    }
    let dir = logs().ok_or("no profile")?;
    std::fs::create_dir_all(&dir)?;
    std::process::Command::new(std::env::current_exe()?)
        .arg("--shell")
        .current_dir(dir)
        .spawn()?;
    Ok(())
}
fn open(path: &std::path::Path) {
    let _ = std::process::Command::new("explorer.exe").arg(path).spawn();
}
/// The About and Calendar buttons. Live window only.
fn recovery_tool() -> Option<(PathBuf, PathBuf)> {
    let dir = PathBuf::from(std::env::var_os("ProgramFiles")?).join(r"G14 Tools\GlassV2");
    let ps = PathBuf::from(std::env::var_os("SystemRoot")?)
        .join(r"System32\WindowsPowerShell\v1.0\powershell.exe");
    let script = dir.join(r"install\update-v2.ps1");
    (script.is_file()
        && ps.is_file()
        && dir.join("pair.sha256").is_file()
        && std::env::current_exe().ok()?.parent()? == dir)
        .then_some((ps, script))
}
pub fn verify() -> std::sync::mpsc::Receiver<bool> {
    use std::os::windows::process::CommandExt;
    let (tx, rx) = std::sync::mpsc::channel();
    let _ = std::thread::Builder::new()
        .name("verify-pair".into())
        .spawn(move || {
            let verified = recovery_tool().is_some_and(|(ps, script)| {
                let Ok(mut child) = std::process::Command::new(ps)
                    .args([
                        "-NoProfile",
                        "-NonInteractive",
                        "-ExecutionPolicy",
                        "Bypass",
                        "-File",
                    ])
                    .arg(script)
                    .arg("-VerifyOnly")
                    .creation_flags(0x08000000)
                    .stdout(std::process::Stdio::null())
                    .stderr(std::process::Stdio::null())
                    .spawn()
                else {
                    return false;
                };
                let deadline = Instant::now() + Duration::from_secs(20);
                loop {
                    match child.try_wait() {
                        Ok(Some(status)) => return status.success(),
                        Ok(None) if Instant::now() < deadline => {
                            std::thread::sleep(Duration::from_millis(100))
                        }
                        _ => {
                            let _ = child.kill();
                            let _ = child.wait();
                            return false;
                        }
                    }
                }
            });
            let _ = tx.send(verified);
        });
    rx
}
pub fn rollback() -> &'static str {
    use windows::Win32::UI::{Shell::ShellExecuteW, WindowsAndMessaging::*};
    let Some((ps, script)) = recovery_tool() else {
        return "Unavailable";
    };
    let program = HSTRING::from(ps.as_os_str());
    let args = HSTRING::from(format!(
        "-NoProfile -NonInteractive -ExecutionPolicy Bypass -File \"{}\" -Rollback",
        script.display()
    ));
    // SAFETY: strings live through each call. No window or handle is owned.
    unsafe {
        if MessageBoxW(
            None,
            w!(
                "Restart Glass and ModePicker with the verified previous pair? Save your work first."
            ),
            w!("Restore previous build"),
            MB_YESNO | MB_DEFBUTTON2 | MB_ICONWARNING,
        ) != IDYES
        {
            return "Cancelled";
        }
        if ShellExecuteW(None, w!("runas"), &program, &args, None, SW_HIDE).0 as isize > 32 {
            "Restore requested"
        } else {
            "Restore not started"
        }
    }
}

pub fn admin_task(key: &str) -> std::sync::mpsc::Receiver<String> {
    let (tx, rx) = std::sync::mpsc::channel();
    let job = key.to_owned();
    std::thread::spawn(move || {
        let result = glass_sys::app_actions::maintenance(&job);
        let _ = tx.send(admin_result(&job, result).into());
    });
    rx
}

fn admin_result(job: &str, code: Option<i32>) -> &'static str {
    match (job, code) {
        ("admin_probe", Some(0)) => "Available",
        ("admin_probe", Some(3)) => "Offline · Windows approval",
        ("admin_audio", Some(0)) => "Audio task completed",
        ("admin_dns", Some(0)) => "DNS cache flushed",
        ("admin_temp", Some(0)) => "Cleanup finished",
        (_, Some(4)) => "Blocked · preview or fullscreen",
        (_, Some(5)) => "Cancelled",
        (_, None) => "ModePicker unavailable",
        _ => "Declined or failed",
    }
}
#[test]
fn admin_results_require_explicit_success() {
    assert_eq!(admin_result("admin_dns", Some(0)), "DNS cache flushed");
    assert_eq!(admin_result("admin_dns", Some(5)), "Cancelled");
    assert_eq!(admin_result("admin_temp", None), "ModePicker unavailable");
    assert_eq!(admin_result("admin_audio", Some(5)), "Cancelled");
    assert_eq!(admin_result("unknown", Some(0)), "Declined or failed");
    assert_eq!(
        admin_result("admin_probe", Some(3)),
        "Offline · Windows approval"
    );
}

pub fn act(key: &str) {
    match key {
        "open_log" => match (error_log(), logs()) {
            (Some(f), _) if f.is_file() => open(&f),
            (_, Some(d)) => {
                let _ = std::fs::create_dir_all(&d);
                open(&d)
            }
            _ => {}
        },
        "clear_log" => {
            if let Some(f) = error_log().filter(|f| f.is_file()) {
                let _ = std::fs::write(f, "");
            }
        }
        "calendar_1" | "calendar_2" | "calendar_3" | "calendar_4" | "calendar_5" | "calendar_6"
        | "calendar_7" | "calendar_8" => {
            if let Ok(n) = key["calendar_".len()..].parse::<usize>() {
                remove_calendar(n - 1);
            }
        }
        "calendar_clear" => {
            crate::extra::save_secret(CALENDAR, "");
        }
        "restart_glass" => {
            if let Ok(exe) = std::env::current_exe() {
                let _ = std::process::Command::new(exe)
                    .args(["--settings", "--restart-shell"])
                    .spawn();
            }
        }
        "quit_glass" if shell_running() => {
            let _ = glass_sys::preview::Shell::quit();
        }
        "install_update" => {
            // Program Files needs admin: Windows asks first. The script stops V2, swaps, restarts.
            if let Some(script) = staged().filter(|p| p.is_file())
                && !script.to_string_lossy().contains(['\'', '"'])
            {
                let cmd = format!(
                    "Start-Process powershell.exe -Verb RunAs -ArgumentList '-NoProfile','-ExecutionPolicy','Bypass','-File','\"{}\"','-Apply'",
                    script.display()
                );
                let utf16: Vec<u8> = cmd.encode_utf16().flat_map(u16::to_le_bytes).collect();
                let _ = std::process::Command::new("powershell.exe")
                    .args(["-NoProfile", "-WindowStyle", "Hidden", "-EncodedCommand"])
                    .arg(crate::extra::base64(&utf16))
                    .spawn();
            }
        }
        _ => {}
    }
}

#[test]
fn calendar_links_merge_and_show_only_sites() {
    let a = "https://calendar.google.com/calendar/ical/a/basic.ics";
    assert_eq!(merged("", a).as_deref(), Some(a));
    // webcal is https; a repeat is kept once; "off" removes all; blank keeps them.
    let both = merged(a, "webcal://outlook.live.com/owa/b.ics").expect("two");
    assert_eq!(both, format!("{a} https://outlook.live.com/owa/b.ics"));
    assert_eq!(merged(&both, a).as_deref(), Some(both.as_str()));
    assert_eq!(merged(&both, " OFF ").as_deref(), Some(""));
    assert_eq!(merged(a, "  ").as_deref(), Some(a));
    // Not https, a bare scheme, or a ninth link: refused.
    assert!(merged("", "http://x.test/a.ics").is_none());
    assert!(merged("", "https://").is_none());
    let eight = (0..8)
        .map(|i| format!("https://h{i}.test/c.ics"))
        .collect::<Vec<_>>();
    assert!(merged(&eight.join(" "), "https://nine.test/c.ics").is_none());
    assert_eq!(summary(""), "Not connected");
    assert_eq!(
        summary(&format!("{both} https://calendar.google.com/x.ics")),
        "3 connected: calendar.google.com, outlook.live.com"
    );
    assert_eq!(day(0), "1 Jan 1970");
    assert_eq!(day(1_797_638_400), "19 Dec 2026");
    assert_eq!(day(951_782_400), "29 Feb 2000");
}
#[test]
fn removing_one_calendar_keeps_the_rest() {
    let l = "https://a.test/1 https://b.test/2 https://c.test/3";
    assert_eq!(without(l, 0), "https://b.test/2 https://c.test/3");
    assert_eq!(without(l, 1), "https://a.test/1 https://c.test/3");
    assert_eq!(without(l, 2), "https://a.test/1 https://b.test/2");
    assert_eq!(without(l, 3), l);
    assert_eq!(without("https://a.test/1", 0), "");
    assert_eq!(host("https://a.test:8/x?k=1"), Some("a.test"));
}
#[test]
fn focus_says_until_when() -> Result<(), Box<dyn std::error::Error>> {
    let root = crate::fixture_root("focus-until")?;
    let mut s = Store::open(&root, None)?;
    // 1 Jan 2030 in .NET ticks, and a moment before it.
    let until = 640_292_256_000_000_000_i64;
    s.show("focus_until", until.to_string());
    assert!(focus_until(&s, until - 1).is_none(), "no Focus on");
    s.show("focus", "work".into());
    let text = focus_until(&s, until - 1).ok_or("caption")?;
    assert!(
        text.starts_with("On until ") && text.contains(':'),
        "{text}"
    );
    assert!(focus_until(&s, until).is_none());
    drop(s);
    let _ = std::fs::remove_dir_all(root);
    Ok(())
}
