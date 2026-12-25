//! The Windows side of extras v2. Reads are free; every change takes an [`os::Gate`] (shut in
//! preview and in tests). Slow calls (COM, the network, folder walks) run on the app's job threads.
use super::DAY;
use super::os::{self, Gate};
use super::v2::{self, Clean, OLD_DAYS};
use crate::planner::sys::{self, Key};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};
use windows::Win32::{
    Foundation::*,
    NetworkManagement::IpHelper::*,
    Storage::FileSystem::{GetDriveTypeW, GetLogicalDrives},
    System::{Com::*, LibraryLoader::*, Power::*, Threading::*},
    UI::{Input::KeyboardAndMouse::*, Shell::*, WindowsAndMessaging::*},
};
use windows::core::{GUID, HSTRING, PCWSTR, s, w};

// ---- Sound ----

/// Makes an output the default for every role (glass-sys does it). Call on a thread.
pub fn set_default_output(gate: Gate, id: &str) -> bool {
    gate.allow() && glass_sys::panel_data::set_default_output(id)
}

/// Equalizer APO's config folder, if it is installed.
pub fn eq_dir() -> Option<PathBuf> {
    let p = Key::open(false, r"SOFTWARE\EqualizerAPO")?.string("InstallPath")?;
    let d = PathBuf::from(p).join("config");
    d.is_dir().then_some(d)
}
/// (installed, the preset in force).
pub fn eq_read() -> (bool, Option<usize>) {
    let Some(d) = eq_dir() else {
        return (false, None);
    };
    let picked = std::fs::read_to_string(d.join(v2::EQ_FILE))
        .ok()
        .and_then(|t| v2::eq_picked(&t));
    (true, picked)
}
/// Writes the preset and includes it from config.txt (Equalizer APO reloads on its own).
pub fn eq_apply(gate: Gate, i: usize) -> bool {
    let (Some(d), Some(text)) = (eq_dir(), v2::eq_text(i)) else {
        return false;
    };
    if !os::save_atomic(gate, &d.join(v2::EQ_FILE), &text) {
        return false;
    }
    let cfg = d.join("config.txt");
    // A config that can't be read is never written over.
    let old = match std::fs::read_to_string(&cfg) {
        Ok(t) => t,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => String::new(),
        Err(_) => return false,
    };
    v2::eq_include(&old).is_none_or(|new| os::save_atomic(gate, &cfg, &new))
}

// ---- Stay awake ----

/// Keeps the PC (and the screen, if asked) awake from this thread, or lets it sleep again.
pub fn hold_awake(gate: Gate, on: bool, screen: bool) -> bool {
    if on && !gate.allow() {
        return false;
    }
    let mut f = ES_CONTINUOUS;
    if on {
        f |= ES_SYSTEM_REQUIRED;
        if screen {
            f |= ES_DISPLAY_REQUIRED;
        }
    }
    // SAFETY: flags only; this thread's request.
    unsafe { SetThreadExecutionState(f) }.0 != 0
}
/// An app has the microphone or camera open now (a call or a screen share), from Windows'
/// privacy records. No app names leave here.
pub fn call_now() -> bool {
    const STORE: &str =
        r"Software\Microsoft\Windows\CurrentVersion\CapabilityAccessManager\ConsentStore";
    let open = |k: &Key| {
        let start = k.qword("LastUsedTimeStart").unwrap_or(0);
        (start != 0 && k.qword("LastUsedTimeStop") == Some(0)).then_some(())
    };
    ["microphone", "webcam"].iter().any(|c| {
        !Key::each_sub(true, &format!(r"{STORE}\{c}"), open).is_empty()
            || !Key::each_sub(true, &format!(r"{STORE}\{c}\NonPackaged"), open).is_empty()
    })
}

// ---- Cleanup ----

fn user_sid() -> Option<String> {
    use windows::Win32::Security::{Authorization::ConvertSidToStringSidW, *};
    // SAFETY: our own token, read into a sized buffer and closed; the SID string is freed.
    unsafe {
        let mut t = HANDLE::default();
        OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut t).ok()?;
        let mut need = 0;
        let _ = GetTokenInformation(t, TokenUser, None, 0, &mut need);
        let mut buf = vec![0u64; (need as usize).div_ceil(8).max(1)];
        let got = GetTokenInformation(t, TokenUser, Some(buf.as_mut_ptr().cast()), need, &mut need);
        let _ = CloseHandle(t);
        got.ok()?;
        let mut s = windows::core::PWSTR::null();
        ConvertSidToStringSidW((*buf.as_ptr().cast::<TOKEN_USER>()).User.Sid, &mut s).ok()?;
        let out = s.to_string().ok();
        let _ = LocalFree(Some(HLOCAL(s.0.cast())));
        out
    }
}
/// This user's Recycle Bin folders on every fixed drive.
fn recycle_dirs() -> Vec<PathBuf> {
    let Some(sid) = user_sid() else {
        return Vec::new();
    };
    // SAFETY: no arguments; a bit mask back.
    let mask = unsafe { GetLogicalDrives() };
    (0..26u8)
        .filter(|i| mask & (1 << i) != 0)
        .map(|i| format!("{}:\\", char::from(b'A' + i)))
        // SAFETY: a NUL-terminated root path.
        .filter(|root| unsafe { GetDriveTypeW(&HSTRING::from(root.as_str())) } == 3)
        .map(|root| PathBuf::from(root).join("$Recycle.Bin").join(&sid))
        .filter(|d| d.is_dir())
        .collect()
}
/// Recycle Bin items deleted over 30 days ago: ($I record, $R item, size).
fn recycled_old() -> Vec<(PathBuf, PathBuf, u64)> {
    let cut = crate::hw::now_ms().saturating_sub(OLD_DAYS * DAY);
    let mut out = Vec::new();
    for d in recycle_dirs() {
        let Ok(list) = std::fs::read_dir(&d) else {
            continue;
        };
        for e in list.flatten() {
            let name = e.file_name().to_string_lossy().into_owned();
            let Some(rest) = name.strip_prefix("$I") else {
                continue;
            };
            let Some(at) = std::fs::read(e.path())
                .ok()
                .and_then(|b| v2::recycled_at(&b))
            else {
                continue;
            };
            if at < cut {
                let r = d.join(format!("$R{rest}"));
                let size = if r.is_dir() {
                    super::folder_size(std::slice::from_ref(&r))
                } else {
                    std::fs::metadata(&r).map_or(0, |m| m.len())
                };
                out.push((e.path(), r, size));
            }
        }
    }
    out
}
fn known(id: &GUID) -> Option<PathBuf> {
    // SAFETY: the shell allocates the path; it is copied and freed once.
    unsafe {
        let p = SHGetKnownFolderPath(id, KNOWN_FOLDER_FLAG(0), None).ok()?;
        let out = p.to_string().ok().map(PathBuf::from);
        CoTaskMemFree(Some(p.0.cast()));
        out
    }
}
fn old(m: &std::fs::Metadata, days: u64) -> bool {
    let cut = SystemTime::now() - Duration::from_millis(days * DAY);
    m.modified().is_ok_and(|t| t <= cut) && m.created().is_ok_and(|t| t <= cut)
}
/// Setup files in Downloads (top level) over 30 days old.
fn old_installers() -> Vec<(PathBuf, u64)> {
    let Some(dl) = known(&FOLDERID_Downloads) else {
        return Vec::new();
    };
    let Ok(list) = std::fs::read_dir(dl) else {
        return Vec::new();
    };
    list.flatten()
        .filter(|e| v2::is_installer(&e.file_name().to_string_lossy()))
        .filter_map(|e| {
            let m = e.metadata().ok()?;
            (m.is_file() && old(&m, OLD_DAYS)).then(|| (e.path(), m.len()))
        })
        .collect()
}
fn browser_dirs() -> Vec<PathBuf> {
    os::local()
        .map(|l| v2::browser_cache_dirs(&l))
        .unwrap_or_default()
}
/// What a cleanup would free now (a walk of the folders: call on a thread).
pub fn clean_size(c: Clean) -> u64 {
    match c {
        // Windows\Temp (the admin helper's) is not counted: the card says "at least".
        Clean::Temp => {
            let ago = |days| SystemTime::now() - Duration::from_millis(days * DAY);
            super::temp_size(
                &std::env::temp_dir(),
                ago(super::TEMP_DAYS),
                ago(super::CLIP_DAYS),
            )
        }
        Clean::Shaders => super::folder_size(&os::shader_dirs()),
        Clean::Browsers => super::folder_size(&browser_dirs()),
        Clean::RecycleBin => recycled_old().iter().map(|x| x.2).sum(),
        Clean::Installers => old_installers().iter().map(|x| x.1).sum(),
    }
}
/// Moves files to the Recycle Bin (installers: you can still get them back).
fn to_recycle_bin(paths: &[PathBuf]) -> bool {
    if paths.is_empty() {
        return true;
    }
    // Double-NUL-terminated list.
    let mut from: Vec<u16> = Vec::new();
    for p in paths {
        from.extend(p.as_os_str().to_string_lossy().encode_utf16());
        from.push(0);
    }
    from.push(0);
    let mut op = SHFILEOPSTRUCTW {
        wFunc: FO_DELETE,
        pFrom: PCWSTR(from.as_ptr()),
        fFlags: crate::advisor::os::RECYCLE_FLAGS,
        ..Default::default()
    };
    // SAFETY: the list outlives the synchronous call.
    unsafe { SHFileOperationW(&mut op) == 0 && !op.fAnyOperationsAborted.as_bool() }
}
/// Runs one cleanup; bytes freed. Shader caches never while a game runs (the caller checks too).
pub fn clean_run(gate: Gate, c: Clean) -> u64 {
    if !gate.allow() {
        return 0;
    }
    let all = SystemTime::now() + Duration::from_secs(60);
    match c {
        Clean::Temp => os::optimize(gate),
        Clean::Shaders if crate::hw::game_screen() => 0,
        Clean::Shaders => os::clear_shaders(gate),
        Clean::Browsers => browser_dirs().iter().map(|d| sys::clean_tree(d, all)).sum(),
        Clean::RecycleBin => {
            let mut freed = 0;
            for (i, r, size) in recycled_old() {
                let gone = if r.is_dir() {
                    std::fs::remove_dir_all(&r).is_ok()
                } else {
                    std::fs::remove_file(&r).is_ok() || !r.exists()
                };
                if gone {
                    let _ = std::fs::remove_file(&i);
                    freed += size;
                }
            }
            freed
        }
        Clean::Installers => {
            let list = old_installers();
            let paths: Vec<PathBuf> = list.iter().map(|x| x.0.clone()).collect();
            if to_recycle_bin(&paths) {
                list.iter().map(|x| x.1).sum()
            } else {
                0
            }
        }
    }
}

// ---- Snippets ----

/// Types text into the app in front (Enter for new lines), as keyboard input.
pub fn type_text(gate: Gate, text: &str) {
    if !gate.allow() {
        return;
    }
    let mut v = Vec::new();
    for ch in text.encode_utf16() {
        match ch {
            13 => {}
            10 => {
                v.push(os::key_input(VK_RETURN.0, false));
                v.push(os::key_input(VK_RETURN.0, true));
            }
            c => {
                v.push(os::char_input(c, false));
                v.push(os::char_input(c, true));
            }
        }
    }
    os::send(&v);
}

// ---- Apps ----

/// (pid, parent) of every process.
pub fn parents() -> Vec<(u32, u32)> {
    use windows::Win32::System::Diagnostics::ToolHelp::*;
    let mut out = Vec::new();
    // SAFETY: an owned snapshot, closed before return; the entry is sized before use.
    unsafe {
        let Ok(snap) = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) else {
            return out;
        };
        let mut e = PROCESSENTRY32W {
            dwSize: size_of::<PROCESSENTRY32W>() as u32,
            ..Default::default()
        };
        if Process32FirstW(snap, &mut e).is_ok() {
            loop {
                out.push((e.th32ProcessID, e.th32ParentProcessID));
                if Process32NextW(snap, &mut e).is_err() {
                    break;
                }
            }
        }
        let _ = CloseHandle(snap);
    }
    out
}
fn may_pause(name: &str, on: bool, front: &str) -> bool {
    !(crate::stats::is_protected(name)
        || on && name.eq_ignore_ascii_case(front)
        || name.eq_ignore_ascii_case("ModePickerV2"))
}
/// The app in front can't be paused, but a paused one can be resumed while in front.
#[test]
fn a_front_app_can_still_be_resumed() {
    assert!(!may_pause("notepad", true, "Notepad"));
    assert!(may_pause("notepad", false, "Notepad"));
    assert!(may_pause("notepad", true, "explorer2"));
    assert!(!may_pause("ModePickerV2", false, ""));
}

fn each(pids: &[u32], on: bool, mut set: impl FnMut(u32, bool) -> bool) -> bool {
    // Nothing to pause is a failure; nothing to resume (the app has exited) is not.
    let mut ok = !on || !pids.is_empty();
    let mut done = Vec::new();
    for &pid in pids {
        if set(pid, on) {
            done.push(pid);
        } else {
            ok = false;
        }
    }
    // A half-paused app would stay frozen with no Resume button.
    if on && !ok {
        for pid in done {
            set(pid, false);
        }
    }
    ok
}
#[test]
fn a_pause_that_partly_fails_is_undone() {
    let mut frozen = Vec::new();
    let refuse_2 = |pid: u32, on: bool| {
        if pid == 2 {
            return false;
        }
        if on {
            frozen.push(pid);
        } else {
            frozen.retain(|&p| p != pid);
        }
        true
    };
    assert!(!each(&[1, 2, 3], true, refuse_2));
    assert!(frozen.is_empty(), "left frozen: {frozen:?}");
    // Nothing left to resume (the app has exited) is a resume that worked.
    assert!(each(&[], false, |_, _| true));
    assert!(!each(&[], true, |_, _| true));
}
/// Pauses or resumes every process of an app (ntdll's NtSuspendProcess), never a protected one or
/// this app; the one in front is never paused.
pub fn pause(gate: Gate, name: &str, on: bool, front: &str) -> bool {
    if !gate.allow() || !may_pause(name, on, front) {
        return false;
    }
    let pids = os::pids_named(name);
    // SAFETY: ntdll's documented-by-use exports take one process handle; handles are closed.
    unsafe {
        let Ok(nt) = GetModuleHandleW(w!("ntdll.dll")) else {
            return false;
        };
        let (Some(suspend), Some(resume)) = (
            GetProcAddress(nt, s!("NtSuspendProcess")),
            GetProcAddress(nt, s!("NtResumeProcess")),
        ) else {
            return false;
        };
        type Nt = unsafe extern "system" fn(HANDLE) -> i32;
        let suspend: Nt = std::mem::transmute(suspend);
        let resume: Nt = std::mem::transmute(resume);
        each(&pids, on, |pid, on| {
            let Ok(h) = OpenProcess(PROCESS_SUSPEND_RESUME, false, pid) else {
                return false;
            };
            let ok = if on { suspend(h) } else { resume(h) } >= 0;
            let _ = CloseHandle(h);
            ok
        })
    }
}
/// Ends an app and everything it started (children first), same rules as `end_task`.
pub fn end_tree(gate: Gate, name: &str, front: &str) -> bool {
    if !gate.allow() {
        return false;
    }
    let all = parents();
    let mut ok = true;
    let mut any = false;
    for root in os::pids_named(name) {
        for pid in v2::tree(&all, root, started) {
            any = true;
            let n = exe_of(pid);
            if pid == root || !n.is_empty() && !crate::stats::is_protected(&n) {
                ok &= os::end_task(gate, pid, if pid == root { name } else { &n }, front)
                    || !pid_alive(pid);
            }
        }
    }
    any && ok
}
/// When a process started (100 ns ticks).
fn started(pid: u32) -> Option<u64> {
    // SAFETY: a limited query handle, closed before returning; four writable FILETIMEs.
    unsafe {
        let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
        let mut t = [FILETIME::default(); 4];
        let [made, exit, kernel, user] = &mut t;
        let ok = GetProcessTimes(h, made, exit, kernel, user).is_ok();
        let _ = CloseHandle(h);
        ok.then(|| u64::from(t[0].dwHighDateTime) << 32 | u64::from(t[0].dwLowDateTime))
    }
}
fn exe_of(pid: u32) -> String {
    // SAFETY: a limited query handle, closed before returning; the buffer is sized for the call.
    unsafe {
        let Ok(h) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) else {
            return String::new();
        };
        let mut buf = [0u16; 520];
        let mut n = buf.len() as u32;
        let ok = QueryFullProcessImageNameW(
            h,
            PROCESS_NAME_WIN32,
            windows::core::PWSTR(buf.as_mut_ptr()),
            &mut n,
        )
        .is_ok();
        let _ = CloseHandle(h);
        if !ok {
            return String::new();
        }
        Path::new(&String::from_utf16_lossy(&buf[..n as usize]))
            .file_stem()
            .map_or(String::new(), |s| s.to_string_lossy().into_owned())
    }
}
fn pid_alive(pid: u32) -> bool {
    // SAFETY: a query handle, closed at once.
    unsafe {
        OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).is_ok_and(|h| {
            let mut code = 0;
            let alive = GetExitCodeProcess(h, &mut code).is_ok() && code == 259;
            let _ = CloseHandle(h);
            alive
        })
    }
}

// ---- Wi-Fi check ----

fn wifi_up() -> Option<bool> {
    use windows::Win32::NetworkManagement::Ndis::IfOperStatusUp;
    let mut t: *mut MIB_IF_TABLE2 = std::ptr::null_mut();
    // SAFETY: Windows allocates the table; read within its count, then freed once.
    unsafe {
        if GetIfTable2(&mut t).is_err() || t.is_null() {
            return None;
        }
        let rows = std::slice::from_raw_parts((*t).Table.as_ptr(), (*t).NumEntries as usize);
        let wifi: Vec<bool> = rows
            .iter()
            .filter(|r| r.Type == 71)
            .map(|r| r.OperStatus == IfOperStatusUp)
            .collect();
        FreeMibTable(t.cast());
        (!wifi.is_empty()).then(|| wifi.contains(&true))
    }
}
/// (router, our address) of the Wi-Fi adapter (else the first with a router), IPv4, as
/// IcmpSendEcho wants them (network order in memory).
fn route() -> Option<(u32, u32)> {
    let ip = |s: &[i8; 16]| -> u32 {
        let b: Vec<u8> = s
            .iter()
            .take_while(|c| **c != 0)
            .map(|c| *c as u8)
            .collect();
        std::str::from_utf8(&b)
            .ok()
            .and_then(|t| t.parse::<std::net::Ipv4Addr>().ok())
            .map_or(0, |a| u32::from_le_bytes(a.octets()))
    };
    let mut size = 0u32;
    // SAFETY: sized by the first call; the list is walked inside the buffer that holds it.
    unsafe {
        let _ = GetAdaptersInfo(None, &mut size);
        let mut buf = vec![0u64; (size as usize).div_ceil(8).max(1)];
        let first = buf.as_mut_ptr().cast::<IP_ADAPTER_INFO>();
        if GetAdaptersInfo(Some(first), &mut size) != 0 {
            return None;
        }
        let mut best = None;
        let mut p = first as *const IP_ADAPTER_INFO;
        while !p.is_null() {
            let a = &*p;
            let (gw, me) = (
                ip(&a.GatewayList.IpAddress.String),
                ip(&a.IpAddressList.IpAddress.String),
            );
            if a.Type == 71 {
                return Some((gw, me));
            }
            if best.is_none() && gw != 0 {
                best = Some((gw, me));
            }
            p = a.Next;
        }
        best
    }
}
fn ping(addr: u32) -> bool {
    // SAFETY: an ICMP handle closed after one echo into a sized buffer.
    unsafe {
        let Ok(h) = IcmpCreateFile() else {
            return false;
        };
        let data = [0u8; 8];
        let mut reply = vec![0u8; size_of::<ICMP_ECHO_REPLY>() + 64];
        let n = IcmpSendEcho(
            h,
            addr,
            data.as_ptr().cast(),
            data.len() as u16,
            None,
            reply.as_mut_ptr().cast(),
            reply.len() as u32,
            1500,
        );
        let _ = IcmpCloseHandle(h);
        n > 0 && (*reply.as_ptr().cast::<ICMP_ECHO_REPLY>()).Status == 0
    }
}
const PROBE: &str = "www.msftconnecttest.com";
/// Windows' own connectivity probe: Some(true) online, Some(false) a sign-in page answered.
fn probe() -> Option<bool> {
    use std::io::{Read, Write};
    use std::net::{TcpStream, ToSocketAddrs};
    let addr = (PROBE, 80).to_socket_addrs().ok()?.next()?;
    let mut s = TcpStream::connect_timeout(&addr, Duration::from_secs(4)).ok()?;
    s.set_read_timeout(Some(Duration::from_secs(4))).ok()?;
    s.write_all(
        format!("GET /connecttest.txt HTTP/1.1\r\nHost: {PROBE}\r\nConnection: close\r\n\r\n")
            .as_bytes(),
    )
    .ok()?;
    let mut body = Vec::new();
    let _ = s.take(4096).read_to_end(&mut body);
    Some(String::from_utf8_lossy(&body).contains("Microsoft Connect Test"))
}
/// Each step in order; later steps aren't tried once one fails. Blocks up to ~10 s.
pub fn net_check() -> [Option<bool>; 5] {
    use std::net::ToSocketAddrs;
    let mut r = [None; 5];
    r[0] = Some(wifi_up().unwrap_or(false));
    if r[0] != Some(true) {
        return r;
    }
    let route = route();
    let addr = route.map_or(0, |x| x.1);
    let apipa = addr & 0xffff == u32::from_le_bytes([169, 254, 0, 0]);
    r[1] = Some(addr != 0 && !apipa);
    if r[1] != Some(true) {
        return r;
    }
    r[2] = Some(route.is_some_and(|x| x.0 != 0 && ping(x.0)));
    if r[2] != Some(true) {
        return r;
    }
    r[3] = Some(
        (PROBE, 80)
            .to_socket_addrs()
            .is_ok_and(|mut a| a.next().is_some()),
    );
    if r[3] != Some(true) {
        return r;
    }
    r[4] = Some(probe() == Some(true));
    r
}
/// A sign-in page (hotel, café) is answering instead of the internet.
pub fn captive() -> bool {
    probe() == Some(false)
}
/// The page that shows a network's sign-in.
pub const SIGN_IN: &str = "http://www.msftconnecttest.com/redirect";

// ---- Hotkeys ----

/// The combo held right now (for recording): (MOD_*, vk) once a letter, digit or F key is down.
pub fn keys_down() -> Option<(u32, u32)> {
    // SAFETY: key state reads.
    let down = |vk: u16| unsafe { GetAsyncKeyState(i32::from(vk)) } < 0;
    let mut mods = 0;
    for (vk, bit) in [
        (VK_CONTROL, 2),
        (VK_MENU, 1),
        (VK_SHIFT, 4),
        (VK_LWIN, 8),
        (VK_RWIN, 8),
    ] {
        if down(vk.0) {
            mods |= bit;
        }
    }
    let vk = (0x30..=0x39u16)
        .chain(0x41..=0x5A)
        .chain(0x70..=0x87)
        .find(|v| down(*v))?;
    Some((mods, u32::from(vk)))
}

// ---- Game clips (Game Bar keeps the last 30 s; Win+Alt+G saves them) ----

const GAMEDVR: &str = r"Software\Microsoft\Windows\CurrentVersion\GameDVR";
const GAMECFG: &str = r"System\GameConfigStore";
pub fn clips30() -> bool {
    let d = |p: &str, n: &str| Key::open(true, p).and_then(|k| k.dword(n));
    d(GAMECFG, "GameDVR_Enabled").unwrap_or(1) != 0
        && d(GAMEDVR, "AppCaptureEnabled").unwrap_or(1) != 0
        && d(GAMEDVR, "HistoricalCaptureEnabled") == Some(1)
}
/// Background recording on with a 30 s buffer, or off.
pub fn set_clips30(gate: Gate, on: bool) -> bool {
    if !gate.allow() {
        return false;
    }
    let v = u32::from(on);
    let a = Key::create(true, GAMEDVR).is_some_and(|k| {
        k.set_dword("HistoricalCaptureEnabled", v)
            & (!on
                || k.set_dword("AppCaptureEnabled", 1)
                    & k.set_dword("HistoricalBufferLength", 30)
                    & k.set_dword("HistoricalBufferLengthUnit", 1))
    });
    let b = !on || Key::create(true, GAMECFG).is_some_and(|k| k.set_dword("GameDVR_Enabled", 1));
    a && b
}
/// Where Game Bar saves clips.
pub fn captures_dir() -> Option<PathBuf> {
    known(&FOLDERID_Videos).map(|v| v.join("Captures"))
}

// ---- Snap layouts ----

/// The app window you were in (the panel and other ModePicker windows skipped).
pub fn top_window() -> Option<HWND> {
    use windows::Win32::Graphics::Dwm::{DWMWA_CLOAKED, DwmGetWindowAttribute};
    // SAFETY: a read-only z-order walk, bounded against windows changing under it.
    unsafe {
        let me = GetCurrentProcessId();
        let mut h = GetTopWindow(None).ok();
        for _ in 0..300 {
            let w = h?;
            h = GetWindow(w, GW_HWNDNEXT).ok();
            let mut pid = 0;
            GetWindowThreadProcessId(w, Some(&mut pid));
            let mut class = [0u16; 64];
            let n = GetClassNameW(w, &mut class).max(0) as usize;
            let mut cloaked = 0u32;
            let skip = pid == me
                || !IsWindowVisible(w).as_bool()
                || IsIconic(w).as_bool()
                || GetWindow(w, GW_OWNER).is_ok()
                || GetWindowTextLengthW(w) == 0
                || GetWindowLongW(w, GWL_EXSTYLE) as u32 & WS_EX_TOOLWINDOW.0 != 0
                || matches!(
                    String::from_utf16_lossy(&class[..n]).as_str(),
                    "Progman" | "WorkerW" | "Shell_TrayWnd" | "Shell_SecondaryTrayWnd"
                )
                || (DwmGetWindowAttribute(w, DWMWA_CLOAKED, (&raw mut cloaked).cast(), 4).is_ok()
                    && cloaked != 0);
            if !skip {
                return Some(w);
            }
        }
        None
    }
}
/// Puts a window into a layout on its screen's work area (restored first if maximised).
pub fn snap(gate: Gate, h: HWND, f: [f32; 4]) -> bool {
    use windows::Win32::Graphics::Gdi::*;
    if !gate.allow() {
        return false;
    }
    // SAFETY: a window handle from the z-order; sized structs for one call each.
    unsafe {
        let mon = MonitorFromWindow(h, MONITOR_DEFAULTTONEAREST);
        let mut mi = MONITORINFO {
            cbSize: size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        if !GetMonitorInfoW(mon, &mut mi).as_bool() {
            return false;
        }
        let w = mi.rcWork;
        let [x, y, cw, ch] = v2::place([w.left, w.top, w.right, w.bottom], f);
        if IsZoomed(h).as_bool() {
            let _ = ShowWindow(h, SW_RESTORE);
        }
        SetWindowPos(h, None, x, y, cw, ch, SWP_NOZORDER | SWP_NOACTIVATE).is_ok() && {
            let _ = SetForegroundWindow(h);
            true
        }
    }
}

/// Minutes of the day, local (quiet hours).
pub fn local_minute() -> u32 {
    // SAFETY: no arguments; returns a value.
    let t = unsafe { windows::Win32::System::SystemInformation::GetLocalTime() };
    u32::from(t.wHour) * 60 + u32::from(t.wMinute)
}
/// "19 Dec 2026" and "14:05" for snippets.
pub fn date_time() -> (String, String) {
    let t = sys::local_time();
    let months = [
        "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
    ];
    let m: usize = t.get(5..7).and_then(|m| m.parse().ok()).unwrap_or(1);
    let date = format!(
        "{} {} {}",
        t.get(8..10).unwrap_or("").trim_start_matches('0'),
        months[m.clamp(1, 12) - 1],
        t.get(..4).unwrap_or("")
    );
    (date, t.get(11..).unwrap_or("").to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn changes_refuse_with_the_gate_shut() {
        let g = Gate::new(true);
        assert!(!set_default_output(g, "x"));
        assert!(!eq_apply(g, 1));
        assert!(!hold_awake(g, true, true));
        assert_eq!(clean_run(g, Clean::RecycleBin), 0);
        assert_eq!(clean_run(g, Clean::Installers), 0);
        assert!(!pause(g, "notepad", true, ""));
        assert!(!end_tree(g, "notepad", ""));
        assert!(!set_clips30(g, true));
        assert!(!snap(g, HWND::default(), [0., 0., 0.5, 1.]));
        type_text(g, "nothing typed");
        let (d, t) = date_time();
        assert!(d.len() >= 10 && t.len() == 5);
    }
}
