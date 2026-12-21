//! The helper's Windows side: the pipe server (`--helper`), `--do` after a UAC prompt, the
//! client, the jobs themselves, the allow list and the task. Except for two fixed HUD signals
//! from the protected sibling Glass binary, the server answers only its own
//! exe, and only when no normal (unelevated) program of this user could change that exe or the
//! folders on its way ([`admin_only`]); dev and preview builds are refused.
use super::{Action, DISPLAY_CLASS, Power, Rate, Svc, parse};
use crate::extras::os::Gate;
use crate::planner::sys::Key;
use std::io::{Read as _, Write as _};
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use windows::Win32::{
    Foundation::*,
    Graphics::Gdi::{DISPLAY_DEVICE_ATTACHED_TO_DESKTOP, DISPLAY_DEVICEW, EnumDisplayDevicesW},
    Security::{Authorization::*, *},
    Storage::FileSystem::*,
    System::{
        Com::*,
        IO::*,
        Pipes::*,
        SystemInformation::{GetSystemDirectoryW, GetWindowsDirectoryW},
        Threading::*,
    },
    UI::{
        Shell::*,
        WindowsAndMessaging::{
            IDYES, MB_DEFBUTTON2, MB_ICONQUESTION, MB_SETFOREGROUND, MB_TOPMOST, MB_YESNO,
            MessageBoxW, SW_HIDE,
        },
    },
};
use windows::core::{BOOL, HSTRING, Interface, PCWSTR, PWSTR, w};

const TASK: &str = r"GlassV2\ModePicker Helper";
const ALLOW_FILE: &str = "admin-apps.txt";
/// How long the helper waits for a client's line, or for it to take the answer.
const PIPE_WAIT_MS: u32 = 5000;
const NO_WINDOW: u32 = 0x0800_0000;

// ---- Where things are ----

/// Windows (`true`) or System32, from the API: never from the environment (the user's).
fn sys_dir(windows: bool) -> PathBuf {
    let mut b = [0u16; 260];
    // SAFETY: each writes at most the buffer's length.
    let n = unsafe {
        if windows {
            GetWindowsDirectoryW(Some(&mut b))
        } else {
            GetSystemDirectoryW(Some(&mut b))
        }
    } as usize;
    PathBuf::from(String::from_utf16_lossy(&b[..n.min(260)]))
}
fn real(p: &Path) -> Option<PathBuf> {
    let r = std::fs::canonicalize(p).ok()?;
    let s = r.to_string_lossy();
    Some(PathBuf::from(s.strip_prefix(r"\\?\").unwrap_or(&s)))
}
pub fn own_exe() -> Option<PathBuf> {
    real(&std::env::current_exe().ok()?)
}
/// ModePicker runs from where only admins can change it: the only build the helper serves.
pub fn installed() -> bool {
    own_exe().is_some_and(|e| admin_only(&e))
}
fn own_dir() -> Option<PathBuf> {
    Some(own_exe()?.parent()?.to_path_buf())
}

fn image_of(pid: u32) -> Option<PathBuf> {
    // SAFETY: a query-only handle, closed here; the name buffer is sized and its length used.
    unsafe {
        let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
        let mut b = [0u16; 1024];
        let mut n = b.len() as u32;
        let ok = QueryFullProcessImageNameW(h, PROCESS_NAME_WIN32, PWSTR(b.as_mut_ptr()), &mut n);
        let _ = CloseHandle(h);
        ok.ok()?;
        real(Path::new(&String::from_utf16_lossy(&b[..n as usize])))
    }
}

fn sid_text(sid: PSID) -> Option<String> {
    let mut s = PWSTR::null();
    // SAFETY: a valid SID in; the string is copied, then freed once.
    unsafe {
        ConvertSidToStringSidW(sid, &mut s).ok()?;
        let out = s.to_string().ok();
        let _ = LocalFree(Some(HLOCAL(s.0.cast())));
        out
    }
}
/// A process's user as an SID string, and whether it runs elevated.
fn token_of(process: HANDLE) -> Option<(String, bool)> {
    // SAFETY: the process's token, closed here; buffers sized by the first query.
    unsafe {
        let mut t = HANDLE::default();
        OpenProcessToken(process, TOKEN_QUERY, &mut t).ok()?;
        let mut need = 0;
        let _ = GetTokenInformation(t, TokenUser, None, 0, &mut need);
        let mut buf = vec![0u64; (need as usize).div_ceil(8).max(1)];
        let user =
            GetTokenInformation(t, TokenUser, Some(buf.as_mut_ptr().cast()), need, &mut need);
        let mut e = TOKEN_ELEVATION::default();
        let mut n = 0;
        let elevated = GetTokenInformation(
            t,
            TokenElevation,
            Some((&raw mut e).cast()),
            size_of::<TOKEN_ELEVATION>() as u32,
            &mut n,
        )
        .is_ok()
            && e.TokenIsElevated != 0;
        let _ = CloseHandle(t);
        user.ok()?;
        let sid = sid_text((*buf.as_ptr().cast::<TOKEN_USER>()).User.Sid)?;
        Some((sid, elevated))
    }
}
/// This process's user and elevation.
fn token() -> Option<(String, bool)> {
    // SAFETY: the pseudo handle of this process needs no closing.
    token_of(unsafe { GetCurrentProcess() })
}
/// This process runs elevated (as admin).
pub fn elevated() -> bool {
    token().is_some_and(|t| t.1)
}
/// Another process's user (the pipe's other end).
fn user_of_pid(pid: u32) -> Option<String> {
    // SAFETY: a query-only handle, closed here.
    unsafe {
        let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
        let t = token_of(h);
        let _ = CloseHandle(h);
        Some(t?.0)
    }
}
fn pipe_name() -> Option<String> {
    Some(format!(
        r"\\.\pipe\GlassV2.ModePicker.Helper.{}",
        token()?.0
    ))
}

// ---- Admin-only: what the user's normal programs can't change ----

/// The signed-in user's normal token (the linked one when this runs elevated), for AccessCheck.
fn user_token() -> Option<HANDLE> {
    // SAFETY: our own token, closed here; the one returned is closed by the caller.
    unsafe {
        let mut t = HANDLE::default();
        OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY | TOKEN_DUPLICATE, &mut t).ok()?;
        let mut kind = TOKEN_ELEVATION_TYPE::default();
        let mut n = 0;
        let full = GetTokenInformation(
            t,
            TokenElevationType,
            Some((&raw mut kind).cast()),
            size_of::<TOKEN_ELEVATION_TYPE>() as u32,
            &mut n,
        )
        .is_ok()
            && kind == TokenElevationTypeFull;
        let mut out = HANDLE::default();
        let ok = if full {
            let mut l = TOKEN_LINKED_TOKEN::default();
            let r = GetTokenInformation(
                t,
                TokenLinkedToken,
                Some((&raw mut l).cast()),
                size_of::<TOKEN_LINKED_TOKEN>() as u32,
                &mut n,
            );
            out = l.LinkedToken;
            r.is_ok()
        } else {
            DuplicateToken(t, SecurityIdentification, &mut out).is_ok()
        };
        let _ = CloseHandle(t);
        ok.then_some(out)
    }
}
/// The rights `token` has on `path`, from its owner, DACL and integrity label.
fn granted(token: HANDLE, path: &Path) -> Option<u32> {
    // SAFETY: the descriptor is freed once; AccessCheck reads it and writes the sized outputs.
    unsafe {
        let mut sd = PSECURITY_DESCRIPTOR::default();
        let info = OWNER_SECURITY_INFORMATION
            | GROUP_SECURITY_INFORMATION
            | DACL_SECURITY_INFORMATION
            | LABEL_SECURITY_INFORMATION;
        let path = HSTRING::from(path);
        if GetNamedSecurityInfoW(&path, SE_FILE_OBJECT, info, None, None, None, None, &mut sd)
            != ERROR_SUCCESS
        {
            return None;
        }
        let map = GENERIC_MAPPING {
            GenericRead: FILE_GENERIC_READ.0,
            GenericWrite: FILE_GENERIC_WRITE.0,
            GenericExecute: FILE_GENERIC_EXECUTE.0,
            GenericAll: FILE_ALL_ACCESS.0,
        };
        let mut privs = [0u64; 32];
        let mut plen = size_of_val(&privs) as u32;
        let (mut got, mut status) = (0u32, BOOL(0));
        let r = AccessCheck(
            sd,
            token,
            0x0200_0000, // MAXIMUM_ALLOWED
            &map,
            Some(privs.as_mut_ptr().cast()),
            &mut plen,
            &mut got,
            &mut status,
        );
        let _ = LocalFree(Some(HLOCAL(sd.0)));
        r.ok()?;
        Some(if status.as_bool() { got } else { 0 })
    }
}
/// No program the user runs unelevated can change `path` (a real path: an exe, shortcut, list
/// or ModePicker itself), add files beside it, or swap a folder on the way to it.
pub(crate) fn admin_only(path: &Path) -> bool {
    let Some(t) = user_token() else {
        return false;
    };
    let ok = path
        .ancestors()
        .filter(|a| !a.as_os_str().is_empty())
        .enumerate()
        .all(|(i, a)| granted(t, a).is_some_and(|g| g & super::write_mask(i) == 0));
    // SAFETY: the token from user_token, closed once.
    unsafe {
        let _ = CloseHandle(t);
    }
    ok
}

fn log(a: &str, ok: bool) {
    let Some(p) = own_dir().map(|d| d.join("helper.log")) else {
        return;
    };
    if std::fs::metadata(&p).is_ok_and(|m| m.len() > 64 * 1024) {
        // Kept one step back, so a flood can't wipe the record of what ran.
        let _ = std::fs::rename(&p, p.with_extension("log.1"));
    }
    if let Ok(mut f) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(p)
    {
        let _ = writeln!(
            f,
            "{} {a} {}",
            crate::hw::now_ms(),
            if ok { "ok" } else { "err" }
        );
    }
}

// ---- The jobs (elevated) ----

/// TEMP for the helper's tools and apps: a folder inside the admin-only install folder (other
/// users can pre-make names in C:\Windows\Temp or ProgramData).
fn helper_temp() -> Option<&'static Path> {
    static T: OnceLock<Option<PathBuf>> = OnceLock::new();
    T.get_or_init(|| {
        let d = own_dir()?.join("HelperTemp");
        let _ = std::fs::create_dir(&d);
        admin_only(&d).then_some(d)
    })
    .as_deref()
}
/// A System32 tool, hidden, with a clean environment: Windows' and Program Files' folders from
/// the API and an admin-only TEMP (the helper's own environment is the user's).
fn tool(exe: &str, args: &[&str], out: Stdio) -> std::io::Result<Child> {
    let (win, sys) = (sys_dir(true), sys_dir(false));
    let mut c = Command::new(sys.join(exe));
    c.env_clear()
        .env("SystemRoot", &win)
        .env("windir", &win)
        .env(
            "SystemDrive",
            win.to_string_lossy().get(..2).unwrap_or("C:"),
        )
        .env("PATH", &sys);
    // nvidia-smi finds NVML under Program Files ("Failed to initialize NVML" without it).
    if let Some(pf) = crate::planner::sys::known_folder(&FOLDERID_ProgramFiles) {
        c.env("ProgramFiles", &pf).env("ProgramW6432", &pf);
    }
    c.args(args)
        .creation_flags(NO_WINDOW)
        .stdin(Stdio::null())
        .stdout(out)
        .stderr(Stdio::null());
    if let Some(t) = helper_temp() {
        c.env("TEMP", t).env("TMP", t);
    }
    c.spawn()
}
/// True when it ends in time with exit code 0; ended after `secs`.
fn wait_child(mut c: Child, secs: u64) -> bool {
    let end = Instant::now() + Duration::from_secs(secs);
    loop {
        match c.try_wait() {
            Ok(Some(s)) => return s.success(),
            Ok(None) if Instant::now() < end => std::thread::sleep(Duration::from_millis(100)),
            _ => {
                let _ = c.kill();
                let _ = c.wait();
                return false;
            }
        }
    }
}
fn run(exe: &str, args: &[&str], secs: u64) -> bool {
    tool(exe, args, Stdio::null()).is_ok_and(|c| wait_child(c, secs))
}
/// A tool's output (`sc query`, `pnputil /enum-devices`); empty when it failed.
fn run_text(exe: &str, args: &[&str], secs: u64) -> String {
    let Ok(mut c) = tool(exe, args, Stdio::piped()) else {
        return String::new();
    };
    let out = c.stdout.take();
    let reader = std::thread::spawn(move || {
        let mut b = Vec::new();
        if let Some(mut o) = out {
            let _ = o.read_to_end(&mut b);
        }
        b
    });
    wait_child(c, secs);
    String::from_utf8_lossy(&reader.join().unwrap_or_default()).into_owned()
}

/// `sc query`'s state word (STOPPED, RUNNING, ...), empty if unknown.
fn svc_state(name: &str) -> String {
    run_text("sc.exe", &["query", name], 10)
        .lines()
        .find_map(|l| {
            let (k, v) = l.split_once(':')?;
            (k.trim() == "STATE").then(|| v.split_whitespace().nth(1).unwrap_or("").to_owned())
        })
        .unwrap_or_default()
}
/// One allow-listed user-mode service, with sc.exe: services that depend on it are never stopped
/// along with it. True when it ends in the asked state.
fn service(op: Svc, name: &str) -> bool {
    let ty = Key::open(false, &format!(r"SYSTEM\CurrentControlSet\Services\{name}"))
        .and_then(|k| k.dword("Type"));
    if !ty.is_some_and(super::svc_type_ok) {
        return false;
    }
    let reach = |want: &str| {
        let end = Instant::now() + Duration::from_secs(30);
        loop {
            if svc_state(name) == want {
                return true;
            }
            if Instant::now() >= end {
                return false;
            }
            std::thread::sleep(Duration::from_millis(250));
        }
    };
    // A refused command (1051: a dependent still runs) fails at once instead of waiting 30 s;
    // one already in the asked state (1062, 1056) counts as done.
    let stop =
        || (run("sc.exe", &["stop", name], 30) && reach("STOPPED")) || svc_state(name) == "STOPPED";
    let start = || {
        (run("sc.exe", &["start", name], 30) && reach("RUNNING")) || svc_state(name) == "RUNNING"
    };
    match op {
        Svc::Start => start(),
        Svc::Stop => stop(),
        Svc::Restart => stop() && start(),
    }
}

/// A display adapter may be switched off only when Windows lists it and it shows no desktop.
fn screen_free(id: &str) -> bool {
    let up = id.to_ascii_uppercase();
    let mut found = false;
    for i in 0..16 {
        let mut d = DISPLAY_DEVICEW {
            cb: size_of::<DISPLAY_DEVICEW>() as u32,
            ..Default::default()
        };
        // SAFETY: a sized struct for one call.
        if !unsafe { EnumDisplayDevicesW(PCWSTR::null(), i, &mut d, 0) }.as_bool() {
            break;
        }
        let dev = String::from_utf16_lossy(
            &d.DeviceID[..d.DeviceID.iter().position(|&c| c == 0).unwrap_or(0)],
        )
        .to_ascii_uppercase();
        if dev.is_empty() || !up.starts_with(&(dev + "\\")) {
            continue;
        }
        if (d.StateFlags & DISPLAY_DEVICE_ATTACHED_TO_DESKTOP).0 != 0 {
            return false;
        }
        found = true;
    }
    found
}

/// Power switches as `extras::os::set_tweak` sets them, with System32's powercfg.
fn power(p: Power, on: bool) -> bool {
    let set = |ac: bool, sub: &str, setting: &str, v: &str| {
        let verb = if ac {
            "/setacvalueindex"
        } else {
            "/setdcvalueindex"
        };
        run(
            "powercfg.exe",
            &[verb, "SCHEME_CURRENT", sub, setting, v],
            30,
        )
    };
    let ok = match p {
        Power::Hibernate => set(
            false,
            "SUB_SLEEP",
            "HIBERNATEIDLE",
            if on { "10800" } else { "0" },
        ),
        Power::ScreenOff => {
            let (ac, dc) = if on { ("60", "60") } else { ("600", "300") };
            set(true, "SUB_VIDEO", "VIDEOCONLOCK", ac)
                && set(false, "SUB_VIDEO", "VIDEOCONLOCK", dc)
        }
    };
    ok && run("powercfg.exe", &["/setactive", "SCHEME_CURRENT"], 30)
}

// ---- C:\Windows\Temp (other users can plant files, folders and links there) ----

const REPARSE: u32 = 0x400;
const DIRECTORY: u32 = 0x10;

/// One entry, opened without following a link at its own name; closed on drop.
struct Node(HANDLE);
impl Drop for Node {
    fn drop(&mut self) {
        // SAFETY: our own handle, closed once.
        unsafe {
            let _ = CloseHandle(self.0);
        }
    }
}
impl Node {
    fn open(p: &Path) -> Option<Self> {
        // SAFETY: opens for its attributes and owner only; closed on drop.
        unsafe {
            CreateFileW(
                &HSTRING::from(p),
                (READ_CONTROL | FILE_READ_ATTRIBUTES).0,
                FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
                None,
                OPEN_EXISTING,
                FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT,
                None,
            )
        }
        .ok()
        .map(Self)
    }
    fn info(&self) -> Option<BY_HANDLE_FILE_INFORMATION> {
        let mut i = BY_HANDLE_FILE_INFORMATION::default();
        // SAFETY: writes one sized struct.
        unsafe { GetFileInformationByHandle(self.0, &mut i) }.ok()?;
        Some(i)
    }
    /// Where it really is (`\\?\C:\...`), every link on the way followed.
    fn path(&self) -> Option<String> {
        let mut b = [0u16; 1024];
        // SAFETY: writes at most the buffer's length.
        let n = unsafe { GetFinalPathNameByHandleW(self.0, &mut b, FILE_NAME_NORMALIZED) } as usize;
        (n > 0 && n < b.len()).then(|| String::from_utf16_lossy(&b[..n]))
    }
    /// Owned by Administrators, SYSTEM or TrustedInstaller: no other user made it.
    fn trusted(&self) -> bool {
        let mut owner = PSID::default();
        let mut sd = PSECURITY_DESCRIPTOR::default();
        // SAFETY: reads the owner from our handle; the descriptor holding it is freed once.
        unsafe {
            if GetSecurityInfo(
                self.0,
                SE_FILE_OBJECT,
                OWNER_SECURITY_INFORMATION,
                Some(&mut owner),
                None,
                None,
                None,
                Some(&mut sd),
            ) != ERROR_SUCCESS
            {
                return false;
            }
            let ok = sid_text(owner).is_some_and(|s| super::admin_owner(&s));
            let _ = LocalFree(Some(HLOCAL(sd.0)));
            ok
        }
    }
    /// Deletes this same file or empty folder through its handle; no path is looked up again.
    fn delete(&self) -> bool {
        // SAFETY: reopens our handle for delete; the dispositions are sized structs; closed here.
        unsafe {
            let Ok(h) = ReOpenFile(
                self.0,
                DELETE.0,
                FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
                FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT,
            ) else {
                return false;
            };
            let ex = FILE_DISPOSITION_INFO_EX {
                Flags: FILE_DISPOSITION_INFO_EX_FLAGS(
                    FILE_DISPOSITION_FLAG_DELETE.0 | FILE_DISPOSITION_FLAG_POSIX_SEMANTICS.0,
                ),
            };
            let old = FILE_DISPOSITION_INFO { DeleteFile: true };
            let ok = SetFileInformationByHandle(
                h,
                FileDispositionInfoEx,
                (&raw const ex).cast(),
                size_of_val(&ex) as u32,
            )
            .is_ok()
                || SetFileInformationByHandle(
                    h,
                    FileDispositionInfo,
                    (&raw const old).cast(),
                    size_of_val(&old) as u32,
                )
                .is_ok();
            let _ = CloseHandle(h);
            ok
        }
    }
}
fn ft(t: FILETIME) -> u64 {
    u64::from(t.dwHighDateTime) << 32 | u64::from(t.dwLowDateTime)
}
fn filetime(t: SystemTime) -> u64 {
    t.duration_since(UNIX_EPOCH).map_or(0, |d| {
        d.as_secs() * 10_000_000 + u64::from(d.subsec_nanos() / 100) + 116_444_736_000_000_000
    })
}
/// `root` (C:\Windows\Temp) as admin: only what admins or Windows own is touched (other users'
/// files and folders are skipped whole), no link is followed, and each entry is deleted through
/// the handle that was checked. Files made and changed before `cutoff` go, then old empty
/// folders. Returns the bytes freed.
fn clean_admin_tree(root: &Path, cutoff: SystemTime) -> u64 {
    let Some(r) = Node::open(root) else { return 0 };
    let plain = r.info().is_some_and(|i| i.dwFileAttributes & REPARSE == 0);
    match r.path() {
        Some(top) if plain && r.trusted() => walk(&top, &top, filetime(cutoff), 0),
        _ => 0,
    }
}
fn walk(dir: &str, top: &str, cut: u64, depth: u32) -> u64 {
    let Ok(es) = std::fs::read_dir(dir) else {
        return 0;
    };
    let mut freed = 0;
    for e in es.flatten() {
        let Some(n) = Node::open(&e.path()) else {
            continue;
        };
        let (Some(i), Some(p)) = (n.info(), n.path()) else {
            continue;
        };
        if i.dwFileAttributes & REPARSE != 0 || !super::inside(&p, top) || !n.trusted() {
            continue;
        }
        let old = |t: FILETIME| ft(t) <= cut;
        if i.dwFileAttributes & DIRECTORY != 0 {
            if depth < 32 {
                freed += walk(&p, top, cut, depth + 1);
            }
            // Windows refuses it while anything is left inside.
            if old(i.ftCreationTime) {
                n.delete();
            }
        } else if old(i.ftLastWriteTime) && old(i.ftCreationTime) && n.delete() {
            freed += u64::from(i.nFileSizeHigh) << 32 | u64::from(i.nFileSizeLow);
        }
    }
    freed
}

const UPDATE_UX: &str = r"SOFTWARE\Microsoft\WindowsUpdate\UX\Settings";
const PAUSE_VALUES: [&str; 6] = [
    "PauseUpdatesStartTime",
    "PauseUpdatesExpiryTime",
    "PauseFeatureUpdatesStartTime",
    "PauseFeatureUpdatesEndTime",
    "PauseQualityUpdatesStartTime",
    "PauseQualityUpdatesEndTime",
];

/// Shortcut target, arguments and folder (IShellLink, read-only).
fn resolve_link(lnk: &Path) -> Option<(PathBuf, String, Option<PathBuf>)> {
    // SAFETY: COM on this thread for the call; owned interfaces; fixed-size buffers.
    unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER).ok()?;
        link.cast::<IPersistFile>()
            .ok()?
            .Load(&HSTRING::from(lnk), STGM_READ)
            .ok()?;
        let mut path = [0u16; 1024];
        link.GetPath(&mut path, std::ptr::null_mut(), 0).ok()?;
        let mut args = [0u16; 1024];
        let _ = link.GetArguments(&mut args);
        let mut dir = [0u16; 1024];
        let _ = link.GetWorkingDirectory(&mut dir);
        let s =
            |b: &[u16]| String::from_utf16_lossy(&b[..b.iter().position(|&c| c == 0).unwrap_or(0)]);
        let d = s(&dir);
        Some((
            PathBuf::from(s(&path)),
            s(&args),
            (!d.is_empty()).then(|| PathBuf::from(d)),
        ))
    }
}
fn is_lnk(p: &Path) -> bool {
    p.extension().is_some_and(|e| e.eq_ignore_ascii_case("lnk"))
}

/// What a listed target starts: an admin-only exe that is no shell, with arguments and folder
/// only from an admin-only shortcut (one the user can edit is refused).
fn launch_of(target: &Path) -> Option<(PathBuf, String, PathBuf)> {
    let t = real(target)?;
    let (exe, args, dir) = if is_lnk(&t) {
        if !admin_only(&t) {
            return None;
        }
        resolve_link(&t)?
    } else {
        (t, String::new(), None)
    };
    let exe = real(&exe)?;
    if !exe
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("exe"))
        || super::shell(&exe)
        || !admin_only(&exe)
    {
        return None;
    }
    let dir = dir
        .and_then(|d| real(&d))
        .or_else(|| exe.parent().map(Path::to_path_buf))?;
    Some((exe, args, dir))
}

/// The "Always run as admin" list: real paths, one a line, in the admin-only install folder. A
/// list a normal program could edit is ignored (it would make anything "always admin").
pub fn allowed() -> Vec<PathBuf> {
    own_dir()
        .map(|d| d.join(ALLOW_FILE))
        .filter(|f| admin_only(f))
        .and_then(|f| std::fs::read_to_string(f).ok())
        .map(|t| {
            t.lines()
                .filter(|l| !l.is_empty())
                .map(PathBuf::from)
                .collect()
        })
        .unwrap_or_default()
}
fn same(a: &Path, b: &Path) -> bool {
    a.to_string_lossy()
        .eq_ignore_ascii_case(&b.to_string_lossy())
}
fn listed(p: &Path) -> bool {
    real(p).is_some_and(|r| allowed().iter().any(|a| same(a, &r)))
}
fn save_allowed(list: &[PathBuf]) -> bool {
    let Some(d) = own_dir() else { return false };
    let text: String = list
        .iter()
        .map(|p| format!("{}\r\n", p.display()))
        .collect();
    std::fs::write(d.join(ALLOW_FILE), text).is_ok()
}

fn xml(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}
/// The logon task: this user, highest privileges, no battery or time limits, hidden.
fn install_task() -> bool {
    let (Some(exe), Some(dir), Some((sid, _))) = (own_exe(), own_dir(), token()) else {
        return false;
    };
    // The task runs this exe as admin at every logon: only if the user can't swap it or its folder.
    if !admin_only(&exe) {
        return false;
    }
    let body = format!(
        r#"<?xml version="1.0" encoding="UTF-16"?>
<Task version="1.2" xmlns="http://schemas.microsoft.com/windows/2004/02/mit/task">
  <RegistrationInfo><Description>ModePicker V2 admin helper: a fixed list of admin jobs</Description></RegistrationInfo>
  <Triggers><LogonTrigger><Enabled>true</Enabled><UserId>{sid}</UserId></LogonTrigger></Triggers>
  <Principals><Principal id="Author"><UserId>{sid}</UserId><LogonType>InteractiveToken</LogonType><RunLevel>HighestAvailable</RunLevel></Principal></Principals>
  <Settings><MultipleInstancesPolicy>IgnoreNew</MultipleInstancesPolicy><DisallowStartIfOnBatteries>false</DisallowStartIfOnBatteries><StopIfGoingOnBatteries>false</StopIfGoingOnBatteries><ExecutionTimeLimit>PT0S</ExecutionTimeLimit><Hidden>true</Hidden><Priority>7</Priority></Settings>
  <Actions Context="Author"><Exec><Command>{}</Command><Arguments>--helper</Arguments></Exec></Actions>
</Task>"#,
        xml(&exe.to_string_lossy())
    );
    // Written in the admin-only install folder: nothing can be planted there for schtasks to read.
    let file = dir.join("helper-task.xml");
    let bytes: Vec<u8> = [0xFF, 0xFE]
        .into_iter()
        .chain(body.encode_utf16().flat_map(u16::to_le_bytes))
        .collect();
    if std::fs::write(&file, bytes).is_err() {
        return false;
    }
    let f = file.to_string_lossy().into_owned();
    let ok = run(
        "schtasks.exe",
        &["/Create", "/TN", TASK, "/XML", &f, "/F"],
        30,
    );
    let _ = std::fs::remove_file(&file);
    ok && run("schtasks.exe", &["/Run", "/TN", TASK], 30)
}

/// One job, elevated. `Ok` carries a short answer ("ok", "ok <bytes>").
fn execute(a: &Action) -> Result<String, String> {
    let ok = |b: bool| {
        if b {
            Ok("ok".to_owned())
        } else {
            Err("failed".to_owned())
        }
    };
    match a {
        Action::RestartAudio => {
            // The builder won't stop under its dependents (never forced): Windows Audio and the
            // MIDI service go first. Only services that were running come back or restart.
            let running = |n: &str| svc_state(n) == "RUNNING";
            let (midi, rtk) = (running("midisrv"), running("RtkAudioUniversalService"));
            service(Svc::Stop, "Audiosrv");
            if midi {
                service(Svc::Stop, "midisrv");
            }
            service(Svc::Stop, "AudioEndpointBuilder");
            let up = service(Svc::Start, "AudioEndpointBuilder") & service(Svc::Start, "Audiosrv");
            if midi {
                service(Svc::Start, "midisrv");
            }
            if rtk {
                service(Svc::Restart, "RtkAudioUniversalService");
            }
            ok(up || running("Audiosrv"))
        }
        Action::RestartRealtek => {
            let list = run_text(
                "pnputil.exe",
                &["/enum-devices", "/class", "Media", "/connected"],
                15,
            );
            let id = list.lines().find_map(|l| {
                let v = l.split_once(':')?.1.trim();
                v.to_ascii_uppercase()
                    .starts_with(r"HDAUDIO\FUNC_01&VEN_10EC")
                    .then(|| v.to_owned())
            });
            ok(id.is_some_and(|id| run("pnputil.exe", &["/restart-device", &id], 30)))
        }
        Action::CleanWindowsTemp => {
            let cut = SystemTime::now()
                - Duration::from_millis(crate::extras::TEMP_DAYS * crate::extras::DAY);
            let freed = clean_admin_tree(&sys_dir(true).join("Temp"), cut);
            Ok(format!("ok {freed}"))
        }
        Action::Service(op, name) => ok(service(*op, name)),
        Action::Device(on, id) => {
            let class = Key::open(false, &format!(r"SYSTEM\CurrentControlSet\Enum\{id}"))
                .and_then(|k| k.string("ClassGUID"))
                .unwrap_or_default();
            let display = class.trim().eq_ignore_ascii_case(DISPLAY_CLASS);
            if !super::device_class_ok(&class) || (!on && display && !screen_free(id)) {
                return Err("device refused".into());
            }
            let verb = if *on {
                "/enable-device"
            } else {
                "/disable-device"
            };
            ok(run("pnputil.exe", &[verb, id], 60))
        }
        Action::NetReset => ok(run("netsh.exe", &["winsock", "reset"], 60)
            & run("netsh.exe", &["int", "ip", "reset"], 60))
        .map(|_| "ok restart".into()),
        Action::WifiRenew => {
            let alias = glass_sys::controls::renew_alias().ok_or("no wireless adapter")?;
            // Always attempt renewal, even if release failed or timed out.
            let released = run("ipconfig.exe", &["/release", &alias], 25);
            let renewed = run("ipconfig.exe", &["/renew", &alias], 60);
            ok(released && renewed)
        }
        Action::WinsockReset => ok(run("netsh.exe", &["winsock", "reset"], 60)),
        Action::GlassStartup(on) => ok(run(
            "schtasks.exe",
            &[
                "/Change",
                "/TN",
                r"\GlassV2\Glass V2",
                if *on { "/ENABLE" } else { "/DISABLE" },
            ],
            30,
        )),
        Action::DnsFlush => ok(run("ipconfig.exe", &["/flushdns"], 30)),
        Action::Dns(i, ip) => {
            let fam = if ip.is_some_and(|a| a.is_ipv6()) {
                "ipv6"
            } else {
                "ipv4"
            };
            let name = format!("name={i}");
            let r = match ip {
                None => run(
                    "netsh.exe",
                    &["interface", fam, "set", "dnsservers", &name, "source=dhcp"],
                    30,
                ),
                Some(a) => {
                    let a = a.to_string();
                    run(
                        "netsh.exe",
                        &[
                            "interface",
                            fam,
                            "set",
                            "dnsservers",
                            &name,
                            "static",
                            &a,
                            "primary",
                            "validate=no",
                        ],
                        30,
                    )
                }
            };
            ok(r)
        }
        Action::PauseUpdates(days) => {
            let now = crate::hw::now_ms();
            let (from, to) = (
                super::iso_utc(now),
                super::iso_utc(now + u64::from(*days) * crate::extras::DAY),
            );
            let k = Key::create(false, UPDATE_UX).ok_or("no key")?;
            // A pause can't be renewed while it runs: updates can't be held off for good.
            if super::pause_active(k.string("PauseUpdatesExpiryTime").as_deref(), &from) {
                return Err("already paused".into());
            }
            ok(PAUSE_VALUES
                .iter()
                .all(|v| k.set_string(v, if v.contains("Start") { &from } else { &to })))
        }
        Action::ResumeUpdates => {
            let k = Key::create(false, UPDATE_UX).ok_or("no key")?;
            PAUSE_VALUES.iter().for_each(|v| {
                k.delete_value(v);
            });
            Ok("ok".into())
        }
        Action::Power(p, on) => ok(power(*p, *on)),
        Action::DismCleanup => ok(run(
            "Dism.exe",
            &["/Online", "/Cleanup-Image", "/StartComponentCleanup"],
            3600,
        )),
        Action::GpuClock(c) => {
            let lim = format!("0,{c}");
            let args: &[&str] = if *c == 0 { &["-rgc"] } else { &["-lgc", &lim] };
            ok(run("nvidia-smi.exe", args, 30))
        }
        Action::FanCurve(f, c) => ok(crate::hw::write_fan_curve(*f, c).is_ok()),
        Action::Charge(p) => ok(crate::hw::write_charge(*p).is_ok()),
        Action::Run(t) => {
            if !listed(t) {
                return Err("not on the list".into());
            }
            let (exe, args, dir) = launch_of(t).ok_or("not allowed")?;
            let mut c = Command::new(exe);
            c.raw_arg(args).current_dir(dir);
            for (k, _) in std::env::vars_os() {
                if k.to_str().is_some_and(super::risky_env) {
                    c.env_remove(&k);
                }
            }
            if let Some(t) = helper_temp() {
                c.env("TEMP", t).env("TMP", t);
            }
            ok(c.spawn().is_ok())
        }
        Action::AllowRemove(t) => {
            let r = real(t).unwrap_or_else(|| t.clone());
            let list: Vec<PathBuf> = allowed()
                .into_iter()
                .filter(|a| !same(a, &r) && !same(a, t))
                .collect();
            ok(save_allowed(&list))
        }
        Action::AllowAdd(t) => {
            let mut r = real(t).ok_or("missing")?;
            // A shortcut the user can edit is kept as the app it starts, without its arguments.
            if is_lnk(&r) && !admin_only(&r) {
                let exe = resolve_link(&r).ok_or("bad shortcut")?.0;
                r = real(&exe).ok_or("missing")?;
            }
            launch_of(&r).ok_or("only apps that only admins can change")?;
            let mut list = allowed();
            if !list.iter().any(|a| same(a, &r)) {
                list.push(r);
            }
            ok(save_allowed(&list))
        }
        Action::HelperRemove => ok(run("schtasks.exe", &["/Delete", "/TN", TASK, "/F"], 30)),
        Action::HelperInstall => ok(install_task()),
    }
}

/// Refused outright: tests, preview, a build the user could change.
fn shut() -> bool {
    cfg!(test) || crate::hw::preview_requested() || !installed()
}

/// `--do <job>`: one job after Windows' own UAC prompt. Exit code 0 ok, 1 failed, 2 refused.
pub fn cli(line: &str) -> i32 {
    if shut() || !token().is_some_and(|t| t.1) {
        return 2;
    }
    match parse(line) {
        Ok(a) => {
            let r = execute(&a);
            log(a.kind(), r.is_ok());
            i32::from(r.is_err())
        }
        Err(_) => 2,
    }
}

// ---- The pipe ----

/// Completes one overlapped call on the pipe within `ms`; cancelled (and waited out) after.
fn finish(h: HANDLE, ov: &OVERLAPPED, started: windows::core::Result<()>, ms: u32) -> Option<u32> {
    let mut n = 0;
    // SAFETY: `ov` and the call's buffer outlive the call: it completes or is cancelled here.
    unsafe {
        if let Err(e) = started {
            if e.code() != ERROR_IO_PENDING.to_hresult() {
                return None;
            }
            if WaitForSingleObject(ov.hEvent, ms) != WAIT_OBJECT_0 {
                let _ = CancelIoEx(h, Some(ov));
                let _ = GetOverlappedResult(h, ov, &mut n, true);
                return None;
            }
        }
        GetOverlappedResult(h, ov, &mut n, false).ok()?;
    }
    Some(n)
}
/// Waits for the next client on our pipe.
fn connect(h: HANDLE, ev: HANDLE) -> bool {
    let mut ov = OVERLAPPED {
        hEvent: ev,
        ..Default::default()
    };
    // SAFETY: `finish` waits the call out before `ov` goes.
    match unsafe { ConnectNamedPipe(h, Some(&mut ov)) } {
        Err(e) if e.code() == ERROR_PIPE_CONNECTED.to_hresult() => true,
        r => finish(h, &ov, r, INFINITE).is_some(),
    }
}
/// One line: plain (`ev` None, the client) or overlapped within 5 s (the helper).
fn read_line(h: HANDLE, ev: Option<HANDLE>) -> Option<String> {
    let end = Instant::now() + Duration::from_millis(PIPE_WAIT_MS.into());
    let mut buf = Vec::new();
    let mut chunk = [0u8; 256];
    while !buf.contains(&b'\n') && buf.len() <= super::MAX_LINE {
        let n = match ev {
            None => {
                let mut n = 0;
                // SAFETY: reads into a local buffer of its own length.
                unsafe { ReadFile(h, Some(&mut chunk), Some(&mut n), None) }.ok()?;
                n
            }
            Some(ev) => {
                let ms = end.saturating_duration_since(Instant::now()).as_millis();
                let mut ov = OVERLAPPED {
                    hEvent: ev,
                    ..Default::default()
                };
                // SAFETY: `finish` waits the read out before `chunk` and `ov` go.
                let r = unsafe { ReadFile(h, Some(&mut chunk), None, Some(&mut ov)) };
                finish(h, &ov, r, u32::try_from(ms).unwrap_or(0))?
            }
        };
        if n == 0 {
            break;
        }
        buf.extend_from_slice(&chunk[..n as usize]);
    }
    let end = buf.iter().position(|&b| b == b'\n')?;
    String::from_utf8(buf[..end].to_vec()).ok()
}
fn write_line(h: HANDLE, s: &str, ev: Option<HANDLE>) {
    let line = format!("{s}\n");
    match ev {
        // SAFETY: writes a local buffer.
        None => unsafe {
            let _ = WriteFile(h, Some(line.as_bytes()), None, None);
            let _ = FlushFileBuffers(h);
        },
        Some(ev) => {
            let mut ov = OVERLAPPED {
                hEvent: ev,
                ..Default::default()
            };
            // SAFETY: `finish` waits the write out before `line` and `ov` go.
            let r = unsafe { WriteFile(h, Some(line.as_bytes()), None, Some(&mut ov)) };
            let _ = finish(h, &ov, r, PIPE_WAIT_MS);
        }
    }
}
/// Starts a job that runs for minutes beside the pipe; one at a time.
fn start_long(a: Action, busy: &Arc<AtomicBool>) -> String {
    if busy.swap(true, Ordering::SeqCst) {
        return "err busy".into();
    }
    let b = busy.clone();
    std::thread::spawn(move || {
        let r = execute(&a);
        log(a.kind(), r.is_ok());
        b.store(false, Ordering::SeqCst);
    });
    "ok started".into()
}

// Only the installed sibling may relay the two HUD messages. The general
// parser is never reached for Glass and no HWND, path or PID comes over IPC.
fn hud_command(line: &str) -> Option<bool> {
    match line {
        "hud-mask" => Some(true),
        "hud-restore" => Some(false),
        _ => None,
    }
}

#[test]
fn hud_commands_cannot_name_a_target_or_call_admin_jobs() {
    assert_eq!(hud_command("hud-mask"), Some(true));
    assert_eq!(hud_command("hud-restore"), Some(false));
    for line in ["hud-mask 123", "hud-restore\nother", "admin_temp", "launch"] {
        assert_eq!(hud_command(line), None);
    }
}

fn exclusive_game() -> bool {
    // SAFETY: shell state query, no window is raised.
    unsafe { SHQueryUserNotificationState() }.is_ok_and(|s| s == QUNS_RUNNING_D3D_FULL_SCREEN)
}

fn gh_region(empty: bool, sid: &str) -> bool {
    use windows::Win32::{Graphics::Gdi::*, UI::WindowsAndMessaging::*};
    // SAFETY: Find only a local top-level popup. Check its class, image, user
    // and thread ownership again before changing the region. No input or focus.
    unsafe {
        let Ok(h) = FindWindowExW(None, None, None, w!("FloatingNativeWindow")) else {
            return false;
        };
        let mut pid = 0;
        let thread = GetWindowThreadProcessId(h, Some(&mut pid));
        let mut class = [0u16; 128];
        let n = GetClassNameW(h, &mut class);
        if thread == 0
            || n <= 0
            || !String::from_utf16_lossy(&class[..n as usize]).starts_with("WindowsForms10.")
            || !image_of(pid)
                .and_then(|p| p.file_name().map(|n| n.eq_ignore_ascii_case("GHelper.exe")))
                .unwrap_or(false)
            || user_of_pid(pid).as_deref() != Some(sid)
        {
            return false;
        }
        let mut r = RECT::default();
        let kind = GetWindowRgnBox(h, &mut r).0;
        let mut check = 0;
        if GetWindowThreadProcessId(h, Some(&mut check)) != thread || check != pid || kind > 1 {
            return false;
        }
        if empty && exclusive_game() {
            return false;
        }
        if empty && kind == 0 {
            let area = CreateRectRgn(0, 0, 0, 0);
            if area.is_invalid() {
                return false;
            }
            if SetWindowRgn(h, Some(area), true) == 0 {
                let _ = DeleteObject(area.into());
                return false;
            }
        } else if !empty && kind == 1 {
            SetWindowRgn(h, None, true);
        }
        (GetWindowRgnBox(h, &mut r).0 == 1) == empty
    }
}

// Keep cross-process window messages off the administrator pipe thread.
// A lease ends with the shell even if it dies without sending restore.
fn hud_worker(rx: std::sync::mpsc::Receiver<(u32, bool)>, glass: PathBuf, sid: String) {
    let mut lease = None;
    loop {
        let request = if lease.is_some() {
            rx.recv_timeout(Duration::from_secs(1))
        } else {
            rx.recv()
                .map_err(|_| std::sync::mpsc::RecvTimeoutError::Disconnected)
        };
        match request {
            Ok((pid, true)) => {
                if image_of(pid).is_some_and(|p| same(&p, &glass)) && gh_region(true, &sid) {
                    lease = Some(pid)
                }
            }
            Err(std::sync::mpsc::RecvTimeoutError::Timeout)
                if lease.is_some_and(|pid| image_of(pid).is_some_and(|p| same(&p, &glass)))
                    && !exclusive_game() => {}
            other => {
                if lease.take().is_some() || other.is_ok() {
                    gh_region(false, &sid);
                }
                if matches!(other, Err(std::sync::mpsc::RecvTimeoutError::Disconnected)) {
                    break;
                }
            }
        }
    }
}
/// `--helper`: serves jobs, one per connection, until the task is removed or the user signs out.
pub fn serve() -> i32 {
    if shut() {
        return 2;
    }
    let (Some(own), Some(name), Some((sid, true))) = (own_exe(), pipe_name(), token()) else {
        return 3;
    };
    // Only this user (elevated or not); medium integrity may write to it.
    let sddl = HSTRING::from(format!("D:P(A;;GA;;;{sid})S:(ML;;NW;;;ME)"));
    let mut sd = PSECURITY_DESCRIPTOR::default();
    // SAFETY: converts our own string; the descriptor lives until the process ends.
    if unsafe {
        ConvertStringSecurityDescriptorToSecurityDescriptorW(&sddl, SDDL_REVISION_1, &mut sd, None)
    }
    .is_err()
    {
        return 3;
    }
    let sa = SECURITY_ATTRIBUTES {
        nLength: size_of::<SECURITY_ATTRIBUTES>() as u32,
        lpSecurityDescriptor: sd.0,
        bInheritHandle: false.into(),
    };
    // Made once and reused for every client. FIRST_PIPE_INSTANCE: if another program made this
    // name first, stop instead of sharing it. Overlapped, so a silent client times out.
    // SAFETY: our descriptor and name outlive the call; the handle lives until the process ends.
    let h = unsafe {
        CreateNamedPipeW(
            &HSTRING::from(name),
            PIPE_ACCESS_DUPLEX | FILE_FLAG_FIRST_PIPE_INSTANCE | FILE_FLAG_OVERLAPPED,
            PIPE_TYPE_BYTE | PIPE_READMODE_BYTE | PIPE_WAIT | PIPE_REJECT_REMOTE_CLIENTS,
            1,
            4096,
            4096,
            0,
            Some(&sa),
        )
    };
    // SAFETY: an unnamed manual-reset event for the overlapped calls, kept until exit.
    let ev = unsafe { CreateEventW(None, true, false, None) };
    let Some(ev) = ev.ok().filter(|_| !h.is_invalid()) else {
        return 4;
    };
    let (mut rate, mut refused) = (Rate::default(), Rate::default());
    let long = Arc::new(AtomicBool::new(false));
    let glass = own.with_file_name("GlassV2.exe");
    let protected_glass = admin_only(&glass);
    let (hud, rx) = std::sync::mpsc::sync_channel(8);
    let worker_path = glass.clone();
    let worker_sid = sid.clone();
    let worker = std::thread::Builder::new().spawn(move || hud_worker(rx, worker_path, worker_sid));
    loop {
        let mut bye = false;
        if connect(h, ev) {
            let mut pid = 0;
            // SAFETY: writes one u32.
            let client = unsafe { GetNamedPipeClientProcessId(h, &mut pid) }
                .ok()
                .and_then(|_| image_of(pid));
            let now = crate::hw::now_ms();
            let reply = if protected_glass
                && client.as_ref().is_some_and(|c| same(c, &glass))
                && user_of_pid(pid).as_deref() == Some(sid.as_str())
            {
                if let Some(mask) = read_line(h, Some(ev)).as_deref().and_then(hud_command)
                    && hud.try_send((pid, mask)).is_ok()
                {
                    "ok".to_owned()
                } else {
                    "err hud".to_owned()
                }
            } else if !client.is_some_and(|c| same(&c, &own)) {
                // Capped apart from real jobs, so a flood neither blocks them nor fills the log.
                if refused.take(now) {
                    log("refused-client", false);
                }
                "err client".to_owned()
            } else if !rate.take(now) {
                "err busy".to_owned()
            } else {
                match read_line(h, Some(ev)).as_deref().map(parse) {
                    Some(Ok(a)) if a.pipe_ok() && a.long() => start_long(a, &long),
                    Some(Ok(a)) if a.pipe_ok() => {
                        let res = execute(&a);
                        log(a.kind(), res.is_ok());
                        bye = a == Action::HelperRemove && res.is_ok();
                        res.unwrap_or_else(|e| format!("err {e}"))
                    }
                    Some(Ok(_)) => "err ask windows".to_owned(),
                    _ => {
                        log("refused-line", false);
                        "err refused".to_owned()
                    }
                }
            };
            write_line(h, &reply, Some(ev));
            // Up to 5 s for the client to close its end: disconnecting first drops an unread answer.
            let _ = read_line(h, Some(ev));
        }
        // SAFETY: our own pipe instance, ready for the next client.
        unsafe {
            let _ = DisconnectNamedPipe(h);
        }
        if bye {
            drop(hud);
            if let Ok(worker) = worker {
                let _ = worker.join();
            }
            return 0;
        }
    }
}

// ---- The client (ModePicker, not elevated) ----

/// The helper answers on its pipe.
pub fn running() -> bool {
    // SAFETY: probes the name; nothing is opened.
    pipe_name().is_some_and(|n| unsafe { WaitNamedPipeW(&HSTRING::from(n), 1) }.as_bool())
}
// Only an absent pipe means the optional helper is offline. A busy instance
// or an access failure must not turn an ordinary request into another UAC prompt.
fn pipe_unavailable(error: WIN32_ERROR) -> Option<Result<String, String>> {
    match error {
        ERROR_FILE_NOT_FOUND => None,
        ERROR_PIPE_BUSY | ERROR_SEM_TIMEOUT => Some(Err("helper busy".into())),
        _ => Some(Err("helper unavailable".into())),
    }
}
#[test]
fn busy_helper_never_elevates_again() {
    assert!(pipe_unavailable(ERROR_FILE_NOT_FOUND).is_none());
    for code in [ERROR_PIPE_BUSY, ERROR_SEM_TIMEOUT, ERROR_ACCESS_DENIED] {
        let result = launch_result(pipe_unavailable(code), || panic!("unexpected UAC"));
        assert!(result.is_err());
    }
}
fn ask_pipe(a: &Action) -> Option<Result<String, String>> {
    let name = HSTRING::from(pipe_name()?);
    // SAFETY: waits up to 2 s for a free instance of an existing pipe.
    if !unsafe { WaitNamedPipeW(&name, 2000) }.as_bool() {
        // SAFETY: read the calling thread's error immediately after the failed wait.
        return pipe_unavailable(unsafe { GetLastError() });
    }
    // Identification only: the helper can't act as us with our token.
    // SAFETY: opens the pipe; the handle is closed below.
    let h = unsafe {
        CreateFileW(
            &name,
            (GENERIC_READ | GENERIC_WRITE).0,
            FILE_SHARE_NONE,
            None,
            OPEN_EXISTING,
            SECURITY_SQOS_PRESENT | SECURITY_IDENTIFICATION,
            None,
        )
    };
    // The single instance can have been claimed by another caller since the wait.
    let Ok(h) = h else {
        return Some(Err("helper unavailable".into()));
    };
    let mut pid = 0;
    // SAFETY: writes one u32.
    let got_pid = unsafe { GetNamedPipeServerProcessId(h, &mut pid) }.is_ok();
    // The other end must be our own exe run by this same user, not a program (or another
    // user's copy of ModePicker) that took the name.
    let ours = got_pid
        && image_of(pid)
            .zip(own_exe())
            .is_some_and(|(s, o)| same(&s, &o))
        && user_of_pid(pid).is_some_and(|u| token().is_some_and(|t| t.0 == u));
    let r = if ours {
        write_line(h, &a.line(), None);
        Some(match read_line(h, None) {
            Some(l) if l.starts_with("ok") => Ok(l),
            Some(l) => Err(l),
            None => Err("no answer".into()),
        })
    } else {
        Some(Err("not our helper".into()))
    };
    // SAFETY: our own handle.
    unsafe {
        let _ = CloseHandle(h);
    }
    r
}

/// Runs `exe` (with `args`) through Windows' UAC prompt and waits up to an hour.
fn elevate(exe: &Path, args: &str, show: bool) -> Result<String, String> {
    let file = HSTRING::from(exe);
    let params = HSTRING::from(args);
    let mut info = SHELLEXECUTEINFOW {
        cbSize: size_of::<SHELLEXECUTEINFOW>() as u32,
        fMask: SEE_MASK_NOCLOSEPROCESS | SEE_MASK_FLAG_NO_UI,
        lpVerb: w!("runas"),
        lpFile: PCWSTR(file.as_ptr()),
        lpParameters: PCWSTR(params.as_ptr()),
        nShow: if show { 1 } else { SW_HIDE.0 },
        ..Default::default()
    };
    // SAFETY: the strings outlive the call; the process handle is waited on and closed.
    unsafe {
        ShellExecuteExW(&mut info).map_err(|_| "declined".to_owned())?;
        if info.hProcess.is_invalid() || show {
            if !info.hProcess.is_invalid() {
                let _ = CloseHandle(info.hProcess);
            }
            return Ok("ok".into());
        }
        let _ = WaitForSingleObject(info.hProcess, 3_600_000);
        let mut code = 1;
        let _ = GetExitCodeProcess(info.hProcess, &mut code);
        let _ = CloseHandle(info.hProcess);
        if code == 0 {
            Ok("ok".into())
        } else {
            Err(format!("exit {code}"))
        }
    }
}

/// Asks for one admin job: the helper if it runs, else (when `ask`, i.e. the user clicked)
/// Windows' UAC prompt for `ModePickerV2.exe --do <job>`. Refused in preview and tests.
pub fn request(gate: Gate, a: &Action, ask: bool) -> Result<String, String> {
    if !gate.allow() {
        return Err("preview".into());
    }
    if a.pipe_ok()
        && let Some(r) = ask_pipe(a)
    {
        return r;
    }
    if !ask {
        return Err("helper off".into());
    }
    let exe = own_exe().ok_or("no exe")?;
    elevate(&exe, &format!("--do \"{}\"", a.line()), false)
}

/// "Run as admin" from Glass or ModePicker: silently through the helper for a listed app,
/// otherwise Windows' own UAC prompt for that app.
pub fn run_as_admin(gate: Gate, target: &Path) -> Result<String, String> {
    if !gate.allow() {
        return Err("preview".into());
    }
    let p = real(target).ok_or("missing")?;
    let reply = if listed(&p) {
        ask_pipe(&Action::Run(p.clone()))
    } else {
        None
    };
    launch_result(reply, || elevate(&p, "", true))
}

// A missing reply after dispatch is ambiguous. A second UAC launch could start
// the app twice. Fall back only if no job was submitted.
fn launch_result(
    reply: Option<Result<String, String>>,
    prompt: impl FnOnce() -> Result<String, String>,
) -> Result<String, String> {
    reply.unwrap_or_else(prompt)
}

#[test]
fn lost_launch_reply_does_not_dispatch_twice() {
    let lost = Err("no answer".to_owned());
    assert_eq!(
        launch_result(Some(lost.clone()), || panic!("duplicate launch")),
        lost
    );
    assert_eq!(
        launch_result(None, || Ok("prompt".into())),
        Ok("prompt".into())
    );
}

/// Fixed jobs only. Never accept command lines from the settings panel.
pub fn glass_job(args: &[String]) -> i32 {
    let [key] = args else { return 2 };
    let task = match key.as_str() {
        "admin_probe" => return if running() { 0 } else { 3 },
        "glass-start-on" => Action::GlassStartup(true),
        "glass-start-off" => Action::GlassStartup(false),
        "admin_audio" => Action::RestartAudio,
        "admin_temp" => Action::CleanWindowsTemp,
        "admin_dns" => Action::DnsFlush,
        "admin_renew" => Action::WifiRenew,
        "admin_winsock" => Action::WinsockReset,
        _ => return 2,
    };
    let gate = Gate::new(!crate::hw::preview_requested());
    if !gate.allow() || crate::hw::game_screen() {
        return 4;
    }
    // Only the fixed, limited Glass sign-in task. Never accept task names or commands.
    if matches!(task, Action::GlassStartup(_)) {
        return i32::from(request(gate, &task, true).is_err());
    }
    let message = match task {
        Action::WifiRenew => w!("Renew the Wi-Fi address? The connection may drop briefly."),
        Action::WinsockReset => {
            w!("Reset Winsock? A restart is required for the change to take effect.")
        }
        Action::DnsFlush => w!("Clear the Windows DNS cache?"),
        Action::RestartAudio => {
            w!("Restart Windows Audio? This will interrupt audio and may disconnect calls.")
        }
        _ => w!("Delete eligible old files in Windows Temp? This cannot be undone."),
    };
    // SAFETY: static strings, no borrowed handles. Default to No.
    if unsafe {
        MessageBoxW(
            None,
            message,
            w!("Glass · Administrator actions"),
            MB_YESNO | MB_ICONQUESTION | MB_DEFBUTTON2 | MB_SETFOREGROUND | MB_TOPMOST,
        )
    } != IDYES
    {
        return 5;
    }
    if crate::hw::game_screen() {
        return 4;
    }
    i32::from(request(gate, &task, true).is_err())
}
#[test]
fn glass_jobs_reject_extra_arguments_and_preview_writes() {
    assert_eq!(glass_job(&["admin_audio".into(), "extra".into()]), 2);
    assert_eq!(glass_job(&["other".into()]), 2);
    for key in [
        "glass-start-on",
        "glass-start-off",
        "admin_audio",
        "admin_temp",
        "admin_dns",
        "admin_renew",
        "admin_winsock",
    ] {
        assert_eq!(glass_job(&[key.into()]), 4);
    }
}

/// ModePicker's own question before `--always-admin`: Windows' prompt that follows names
/// ModePicker, not the app being added.
fn confirm_always(p: &Path) -> bool {
    let name = p.file_stem().map_or_else(
        || p.display().to_string(),
        |s| s.to_string_lossy().into_owned(),
    );
    let text = HSTRING::from(format!(
        "Always run {name} as admin, with no Windows prompt?\n\n{}\n\nWindows asks for admin \
         rights next. Always-admin apps read your own settings files, so add only apps you trust.",
        p.display()
    ));
    // SAFETY: our strings outlive the modal call.
    let r = unsafe {
        MessageBoxW(
            None,
            &text,
            w!("ModePicker V2"),
            MB_YESNO | MB_ICONQUESTION | MB_DEFBUTTON2 | MB_SETFOREGROUND | MB_TOPMOST,
        )
    };
    r == IDYES
}

/// `ModePickerV2.exe --run-admin <path>` and `--always-admin <path>` (for Glass's menus).
pub fn cli_client(flag: &str, path: &str) -> i32 {
    let gate = Gate::new(!crate::hw::preview_requested());
    let r = match flag {
        "--run-admin" => run_as_admin(gate, Path::new(path)),
        _ => match parse(&format!("allow-add {path}")) {
            Ok(_) if gate.allow() && !confirm_always(Path::new(path)) => Err("declined".into()),
            Ok(a) => request(gate, &a, true),
            Err(e) => Err(e.into()),
        },
    };
    i32::from(r.is_err())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn admin_only_reads_real_rights() {
        // Windows' own tools: the user's normal programs can't change them or their folders.
        assert!(admin_only(&sys_dir(false).join("cmd.exe")));
        // This test's exe and a file the user just made are the user's.
        let me = own_exe().expect("test exe");
        assert!(!admin_only(&me) && !installed());
        let dir = std::env::temp_dir().join(format!("mp-helper-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("temp dir");
        let f = dir.join("old.tmp");
        std::fs::write(&f, b"x").expect("write");
        assert!(!admin_only(&f));
        // The admin clean deletes an old file (through its handle) only when admins own it and
        // its folder: made by this test elevated, Administrators do; unelevated, the user does.
        let old = SystemTime::now() - Duration::from_secs(30 * 86_400);
        {
            use std::os::windows::fs::FileTimesExt;
            let h = std::fs::File::options().write(true).open(&f).expect("open");
            h.set_times(std::fs::FileTimes::new().set_modified(old).set_created(old))
                .expect("times");
        }
        let owned = |p: &Path| Node::open(p).is_some_and(|n| n.trusted());
        let admins = owned(&dir) && owned(&f);
        let freed = clean_admin_tree(&dir, SystemTime::now());
        assert_eq!(
            (freed, f.exists()),
            if admins { (1, false) } else { (0, true) }
        );
        // A new file stays either way.
        std::fs::write(&f, b"x").expect("write");
        assert_eq!(clean_admin_tree(&dir, old), 0);
        assert!(f.exists());
        // A handle shows Windows' own folder as SYSTEM- or TrustedInstaller-owned.
        let win = Node::open(&sys_dir(true)).expect("open Windows");
        assert!(win.trusted() && win.path().is_some_and(|p| p.starts_with(r"\\?\")));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
