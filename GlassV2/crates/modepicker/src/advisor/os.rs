//! The Windows side of the advisor: what it reads (files, drives, startup entries, Wi-Fi, drivers,
//! versions) and the few changes it makes (Recycle Bin, move to D:, OneDrive, startup flags).
//! Every change takes `Gate`, shut in preview and in tests. Nothing here logs names or paths.
use super::{File, Startup, Wifi};
use crate::extras::os::Gate;
use crate::planner::{check, sys};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};
use windows::Win32::Storage::FileSystem::{
    GetDiskFreeSpaceExW, GetDriveTypeW, MOVEFILE_COPY_ALLOWED, MOVEFILE_WRITE_THROUGH, MoveFileExW,
};
use windows::Win32::UI::Shell::{
    FO_DELETE, FOF_ALLOWUNDO, FOF_NOCONFIRMATION, FOF_NOERRORUI, FOF_SILENT, FOF_WANTNUKEWARNING,
    FOLDERID_Desktop, FOLDERID_Downloads, FOLDERID_Videos, FOLDERID_Windows, SHFILEOPSTRUCTW,
    SHFileOperationW,
};
use windows::core::{HSTRING, PCWSTR};

/// The folders the low drive advisor looks in (owner: Downloads, Desktop, Documents, Videos).
pub fn folders() -> Vec<PathBuf> {
    [
        sys::known_folder(&FOLDERID_Downloads),
        sys::known_folder(&FOLDERID_Desktop),
        sys::documents(),
        sys::known_folder(&FOLDERID_Videos),
    ]
    .into_iter()
    .flatten()
    .collect()
}

/// Is `p` a file inside one of `folders()` (checked again right before a change)?
pub fn in_folders(p: &Path) -> bool {
    let lower = |p: &Path| p.to_string_lossy().to_lowercase();
    let s = lower(p);
    p.is_file() && !s.contains("..") && folders().iter().any(|f| s.starts_with(&(lower(f) + "\\")))
}

const HIDDEN: u32 = 0x2;
const SYSTEM: u32 = 0x4;
const REPARSE: u32 = 0x400;

/// The biggest files (50 MB or more), and big old ones (10 MB, 90 days), three folders deep,
/// biggest first, at most 30. Hidden, system and linked items are skipped.
pub fn scan_files() -> Vec<File> {
    use std::os::windows::fs::MetadataExt;
    let now = SystemTime::now();
    let mut out: Vec<File> = Vec::new();
    let mut seen = 0usize;
    let mut stack: Vec<(PathBuf, u8)> = folders().into_iter().map(|f| (f, 0)).collect();
    while let Some((dir, depth)) = stack.pop() {
        let Ok(rd) = std::fs::read_dir(&dir) else {
            continue;
        };
        for e in rd.flatten() {
            seen += 1;
            if seen > 20_000 {
                break;
            }
            let Ok(md) = e.metadata() else { continue };
            if md.file_attributes() & (HIDDEN | SYSTEM | REPARSE) != 0 {
                continue;
            }
            if md.is_dir() {
                if depth < 3 {
                    stack.push((e.path(), depth + 1));
                }
                continue;
            }
            let days = md
                .modified()
                .ok()
                .and_then(|m| now.duration_since(m).ok())
                .map_or(0, |d| d.as_secs() / 86_400);
            let mb = md.len() / 1_048_576;
            if mb >= 50 || (mb >= 10 && days >= 90) {
                out.push(File {
                    path: e.path(),
                    bytes: md.len(),
                    days,
                });
            }
        }
    }
    out.sort_by_key(|f| std::cmp::Reverse(f.bytes));
    out.truncate(30);
    out
}

/// (free, total) bytes of a drive root like `C:\`.
pub fn space(root: &str) -> Option<(u64, u64)> {
    let (mut free, mut total) = (0u64, 0u64);
    // SAFETY: two u64 out-parameters for one synchronous call.
    unsafe {
        GetDiskFreeSpaceExW(
            &HSTRING::from(root),
            Some(&mut free),
            Some(&mut total),
            None,
        )
    }
    .ok()?;
    Some((free, total))
}

/// D:'s free bytes when it is a fixed drive (not a card or a USB stick).
pub fn d_free() -> Option<u64> {
    // SAFETY: a constant root path. 3 = DRIVE_FIXED.
    let fixed = unsafe { GetDriveTypeW(&HSTRING::from(r"D:\")) } == 3;
    fixed.then(|| space(r"D:\").map(|s| s.0)).flatten()
}

/// Where Move puts a file: `D:\From C\<its folder>\<its name>`.
pub fn moved_to(p: &Path) -> Option<PathBuf> {
    let name = p.file_name()?;
    let folder = p.parent()?.file_name()?;
    Some(Path::new(r"D:\From C").join(folder).join(name))
}

/// Moves a file to `to` (never over an existing one). Copies across drives.
pub fn move_file(gate: Gate, from: &Path, to: &Path) -> bool {
    if !gate.allow() || !from.is_file() || to.exists() {
        return false;
    }
    if let Some(dir) = to.parent()
        && std::fs::create_dir_all(dir).is_err()
    {
        return false;
    }
    // SAFETY: two paths that live for the call.
    unsafe {
        MoveFileExW(
            &HSTRING::from(from.as_os_str()),
            &HSTRING::from(to.as_os_str()),
            MOVEFILE_COPY_ALLOWED | MOVEFILE_WRITE_THROUGH,
        )
    }
    .is_ok()
}

/// Both Recycle Bin moves: quiet, but Windows still asks before it would delete for good.
pub(crate) const RECYCLE_FLAGS: u16 = (FOF_ALLOWUNDO.0
    | FOF_NOCONFIRMATION.0
    | FOF_SILENT.0
    | FOF_NOERRORUI.0
    | FOF_WANTNUKEWARNING.0) as u16;

#[test]
fn recycling_warns_before_a_permanent_delete() {
    assert_ne!(RECYCLE_FLAGS & FOF_WANTNUKEWARNING.0 as u16, 0);
    assert_ne!(RECYCLE_FLAGS & FOF_ALLOWUNDO.0 as u16, 0);
}

/// To the Recycle Bin (restorable), never a permanent delete; one of `folders()` files only.
pub fn recycle(gate: Gate, p: &Path) -> bool {
    if !gate.allow() || !in_folders(p) {
        return false;
    }
    // The list ends with two NULs.
    let from: Vec<u16> = p
        .as_os_str()
        .to_string_lossy()
        .encode_utf16()
        .chain([0, 0])
        .collect();
    let mut op = SHFILEOPSTRUCTW {
        wFunc: FO_DELETE,
        pFrom: PCWSTR(from.as_ptr()),
        fFlags: RECYCLE_FLAGS,
        ..Default::default()
    };
    // SAFETY: `op` and `from` outlive the synchronous call.
    unsafe { SHFileOperationW(&mut op) == 0 && !op.fAnyOperationsAborted.as_bool() }
}

fn onedrive_exe() -> Option<PathBuf> {
    [
        std::env::var_os("LOCALAPPDATA").map(|d| PathBuf::from(d).join(r"Microsoft\OneDrive")),
        std::env::var_os("ProgramFiles").map(|d| PathBuf::from(d).join("Microsoft OneDrive")),
    ]
    .into_iter()
    .flatten()
    .map(|d| d.join("OneDrive.exe"))
    .find(|p| p.is_file())
}

pub fn onedrive_running() -> bool {
    sys::tool_text(
        "tasklist.exe",
        &["/FI", "IMAGENAME eq OneDrive.exe", "/NH"],
        5000,
    )
    .to_lowercase()
    .contains("onedrive.exe")
}

/// Pauses OneDrive by closing it (`/shutdown`), and starts it again (`/background`). True only
/// once OneDrive really stopped or runs (up to 15 s). Never started elevated: from an admin
/// ModePicker the shell (explorer.exe, the user's normal token) starts it.
pub fn onedrive(gate: Gate, on: bool) -> bool {
    let Some(exe) = onedrive_exe().filter(|_| gate.allow()) else {
        return false;
    };
    let started = if on && crate::helper::win::elevated() {
        let Some(shell) = sys::known_folder(&FOLDERID_Windows) else {
            return false;
        };
        std::process::Command::new(shell.join("explorer.exe"))
            .arg(&exe)
            .spawn()
    } else {
        std::process::Command::new(exe)
            .arg(if on { "/background" } else { "/shutdown" })
            .spawn()
    };
    started.is_ok() && wait_for(Duration::from_secs(15), || onedrive_running() == on)
}
/// Polls `done` every 500 ms until it holds or `limit` runs out.
fn wait_for(limit: Duration, done: impl Fn() -> bool) -> bool {
    let end = std::time::Instant::now() + limit;
    loop {
        if done() {
            return true;
        }
        if std::time::Instant::now() >= end {
            return false;
        }
        std::thread::sleep(Duration::from_millis(500));
    }
}

/// The Run entries with whether each may be turned off (one place only, not security).
pub fn startup() -> Vec<Startup> {
    let all = check::startup_entries();
    all.iter()
        .map(|(place, name, cmd, on)| Startup {
            place: *place,
            name: name.clone(),
            command: cmd.chars().take(160).collect(),
            on: *on,
            ok: check::startup_ok(name, cmd)
                && all
                    .iter()
                    .filter(|e| e.1.eq_ignore_ascii_case(name))
                    .count()
                    == 1,
        })
        .collect()
}

pub fn set_startup(gate: Gate, place: usize, name: &str, on: bool) -> bool {
    gate.allow() && check::set_startup(place, name, on)
}

/// `netsh wlan show interfaces`, read.
pub fn wifi() -> Option<Wifi> {
    parse_wifi(&sys::tool_text(
        "netsh.exe",
        &["wlan", "show", "interfaces"],
        5000,
    ))
}
pub fn parse_wifi(text: &str) -> Option<Wifi> {
    let get = |label: &str| {
        text.lines().find_map(|l| {
            let (k, v) = l.split_once(':')?;
            (k.trim() == label).then(|| v.trim().to_owned())
        })
    };
    let num = |s: Option<String>| {
        s.and_then(|s| s.trim_end_matches('%').trim().parse::<f64>().ok())
            .unwrap_or(0.)
    };
    Some(Wifi {
        ssid: get("SSID").filter(|s| !s.is_empty())?,
        signal: num(get("Signal")).clamp(0., 100.) as u8,
        rx_mbps: num(get("Receive rate (Mbps)")),
        tx_mbps: num(get("Transmit rate (Mbps)")),
        radio: get("Radio type").unwrap_or_default(),
        band: get("Band").unwrap_or_default(),
        channel: get("Channel").unwrap_or_default(),
    })
}

pub fn windows_version() -> String {
    let Some(k) = sys::Key::open(false, r"SOFTWARE\Microsoft\Windows NT\CurrentVersion") else {
        return String::new();
    };
    let s = |n: &str| k.string(n).unwrap_or_default();
    // ProductName still says "Windows 10" on 11: the build tells.
    let build: u32 = s("CurrentBuild").parse().unwrap_or(0);
    let name = if build >= 22000 {
        s("ProductName").replace("Windows 10", "Windows 11")
    } else {
        s("ProductName")
    };
    format!("{name} {} (build {build})", s("DisplayVersion"))
}

pub fn laptop() -> String {
    let Some(k) = sys::Key::open(false, r"HARDWARE\DESCRIPTION\System\BIOS") else {
        return String::new();
    };
    let s = |n: &str| k.string(n).unwrap_or_default();
    format!(
        "{} {} (BIOS {})",
        s("SystemManufacturer"),
        s("SystemProductName"),
        s("BIOSVersion")
    )
}

pub fn time_zone() -> String {
    sys::Key::open(
        false,
        r"SYSTEM\CurrentControlSet\Control\TimeZoneInformation",
    )
    .and_then(|k| k.string("TimeZoneKeyName"))
    .unwrap_or_default()
}

/// Installed programs' names (Apps & features), at most 150.
pub fn installed() -> Vec<String> {
    let mut names: Vec<String> = Vec::new();
    for (user, path) in [
        (true, r"Software\Microsoft\Windows\CurrentVersion\Uninstall"),
        (
            false,
            r"SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall",
        ),
        (
            false,
            r"SOFTWARE\WOW6432Node\Microsoft\Windows\CurrentVersion\Uninstall",
        ),
    ] {
        names.extend(sys::Key::each_sub(user, path, |k| {
            k.string("DisplayName")
                .filter(|n| !n.trim().is_empty() && k.dword("SystemComponent") != Some(1))
        }));
    }
    names.sort_by_key(|n| n.to_lowercase());
    names.dedup_by(|a, b| a.eq_ignore_ascii_case(b));
    names.truncate(150);
    names
}

/// Display, audio, network, Bluetooth, storage and chipset drivers and devices with errors
/// (the System check's lines; about 10 s).
pub fn drivers() -> Vec<String> {
    sys::powershell(check::DRIVER_SCRIPT, 40_000)
        .unwrap_or_default()
        .lines()
        .map(str::trim)
        .filter(|l| l.starts_with("DRV|") || l.starts_with("PROBLEM|"))
        .map(str::to_owned)
        .collect()
}
