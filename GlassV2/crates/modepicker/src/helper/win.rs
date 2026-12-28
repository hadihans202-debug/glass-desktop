//! The helper's Windows side: the pipe server (`--helper`), `--do` after a UAC prompt, the
//! jobs themselves, the allow list and the task (the client's side of the pipe is
//! `glass_sys::energy::helper`). Except for two fixed HUD signals and the energy log's two jobs
//! from the protected sibling Glass binary, the server answers only its own
//! exe, and only when no normal (unelevated) program of this user could change that exe or the
//! folders on its way ([`admin_only`]); dev and preview builds are refused.
use super::toast::{self, Toast};
use super::{Action, DISPLAY_CLASS, Power, Proc, Rate, Svc, Us, parse};
use crate::extras::os::Gate;
use crate::planner::sys::Key;
pub(super) use glass_sys::energy::helper::{image_of, same, user_of_pid};
use glass_sys::energy::{
    HELPER_TEMP, LOG_FILE,
    helper::{ask, pipe_name, real, sid_text, token},
};
use glass_sys::mission::force::{Failure, family, started_of, stop_all};
use std::io::{Read as _, Write as _};
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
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
        RemoteDesktop::ProcessIdToSessionId,
        SystemInformation::{GetSystemDirectoryW, GetWindowsDirectoryW},
        Threading::*,
    },
    UI::{
        Shell::*,
        WindowsAndMessaging::{
            EnumWindows, GA_ROOT, GetAncestor, GetWindowThreadProcessId, IDYES, IsWindowVisible,
            MB_DEFBUTTON2, MB_ICONQUESTION, MB_SETFOREGROUND, MB_TOPMOST, MB_YESNO, MessageBoxW,
            PostMessageW, SC_CLOSE, SW_HIDE, WM_SYSCOMMAND,
        },
    },
};
use windows::core::{BOOL, HSTRING, Interface, PCWSTR, w};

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

/// This process runs elevated (as admin).
pub fn elevated() -> bool {
    token().is_some_and(|t| t.1)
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
        let d = own_dir()?.join(HELPER_TEMP);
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
/// A listed app inherits the helper's (the user's) environment, without what loads code and with
/// Windows' own folder from Windows.
fn app_env(c: &mut Command, names: impl Iterator<Item = std::ffi::OsString>) {
    for k in names {
        if k.to_str().is_some_and(super::risky_env) {
            c.env_remove(&k);
        }
    }
    let win = sys_dir(true);
    c.env("SystemRoot", &win).env("windir", &win);
}
#[test]
fn a_listed_app_gets_windows_own_folders() {
    let mut c = Command::new("x");
    app_env(&mut c, ["DOTNET_ROOT", "PATH"].map(Into::into).into_iter());
    let envs: std::collections::HashMap<_, _> = c.get_envs().collect();
    let win = sys_dir(true);
    for name in ["SystemRoot", "windir"] {
        assert_eq!(
            envs.get(std::ffi::OsStr::new(name)),
            Some(&Some(win.as_os_str()))
        );
    }
    assert_eq!(envs.get(std::ffi::OsStr::new("DOTNET_ROOT")), Some(&None));
    assert!(!envs.contains_key(std::ffi::OsStr::new("PATH")));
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

/// Counts the writes: only the latest one's timer deletes.
static LOG_WRITES: AtomicU32 = AtomicU32::new(0);
/// The caller asks for the delete. One that never does (killed, rate-limited, only asked for the
/// write) must not leave the app names on disk until the helper's next start.
const LOG_KEPT: Duration = Duration::from_secs(60);
fn expire(file: PathBuf, after: Duration) -> std::thread::JoinHandle<()> {
    let write = LOG_WRITES.fetch_add(1, Ordering::SeqCst) + 1;
    std::thread::spawn(move || {
        std::thread::sleep(after);
        if LOG_WRITES.load(Ordering::SeqCst) == write {
            let _ = std::fs::remove_file(file);
        }
    })
}
#[test]
fn a_log_nobody_asks_to_delete_goes_by_itself() {
    let dir = std::env::temp_dir();
    let file = dir.join(format!("glass-expire-{}.csv", std::process::id()));
    std::fs::write(&file, "x").expect("write");
    let first = expire(file.clone(), Duration::from_millis(50));
    let second = expire(file.clone(), Duration::from_millis(300));
    first.join().expect("timer");
    assert!(file.exists(), "an older timer leaves a newer log");
    second.join().expect("timer");
    assert!(!file.exists());
}
/// Windows' energy log as one fixed file for the caller to read; never opened or parsed here. It
/// can't be led elsewhere by a link: `helper_temp` is a folder only admins can add names to.
fn write_energy_log() -> bool {
    let Some(file) = helper_temp().map(|t| t.join(LOG_FILE)) else {
        return false;
    };
    let to = file.to_string_lossy();
    // An older timer must not delete the file while this one is being written.
    LOG_WRITES.fetch_add(1, Ordering::SeqCst);
    let ok = delete_energy_log()
        && run("powercfg.exe", &["/srumutil", "/output", &to, "/csv"], 60)
        && file.is_file();
    if ok {
        expire(file, LOG_KEPT);
    } else {
        delete_energy_log();
    }
    ok
}
/// True when the file is gone.
fn delete_energy_log() -> bool {
    helper_temp().is_some_and(|t| {
        let gone = std::fs::remove_file(t.join(LOG_FILE));
        gone.map_or_else(|e| e.kind() == std::io::ErrorKind::NotFound, |_| true)
    })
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

/// The answer to a written energy log: the file goes when nobody took it.
const LOG_WRITTEN: &str = "ok log";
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
        Action::Run(t) => {
            if !listed(t) {
                return Err("not on the list".into());
            }
            let (exe, args, dir) = launch_of(t).ok_or("not allowed")?;
            let mut c = Command::new(exe);
            c.raw_arg(args).current_dir(dir);
            app_env(&mut c, std::env::vars_os().map(|(k, _)| k));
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
        Action::EnergyLog(true) => ok(write_energy_log()).map(|_| LOG_WRITTEN.into()),
        Action::EnergyLog(false) => ok(delete_energy_log()),
        Action::EndTask(pid, start) => end_task(*pid, *start)
            .map(|_| "ok".into())
            .map_err(str::to_owned),
        Action::CloseWindow(pid, start, window) => close_one(*pid, *start, *window)
            .map(|_| "ok".into())
            .map_err(str::to_owned),
    }
}

// ---- Ending and closing an app ----

fn session_of(pid: u32) -> Option<u32> {
    let mut id = 0;
    // SAFETY: writes one u32.
    unsafe { ProcessIdToSessionId(pid, &mut id) }
        .ok()
        .map(|_| id)
}
fn us() -> Option<Us> {
    let pid = std::process::id();
    Some(Us {
        pid,
        user: token()?.0,
        session: session_of(pid)?,
        windows: real(&sys_dir(true))?,
        dir: own_dir()?,
    })
}
/// Critical, protected, or that can't be told.
fn guarded(h: HANDLE) -> bool {
    let mut critical = BOOL::default();
    let mut level = PROCESS_PROTECTION_LEVEL_INFORMATION::default();
    // SAFETY: a live query handle; each call writes one sized value.
    unsafe {
        IsProcessCritical(h, &mut critical).is_err()
            || critical.as_bool()
            || GetProcessInformation(
                h,
                ProcessProtectionLevelInfo,
                (&raw mut level).cast(),
                size_of_val(&level) as u32,
            )
            .is_err()
            || level.ProtectionLevel != PROTECTION_LEVEL_NONE
    }
}
fn shown_window_of(h: HWND, pid: u32) -> bool {
    let mut owner = 0;
    // SAFETY: read-only queries of a handle that may be stale (they then say no).
    unsafe {
        GetWindowThreadProcessId(h, Some(&mut owner)) != 0
            && owner == pid
            && IsWindowVisible(h).as_bool()
            && GetAncestor(h, GA_ROOT) == h
    }
}
fn has_window(pid: u32) -> bool {
    unsafe extern "system" fn each(h: HWND, p: LPARAM) -> BOOL {
        // SAFETY: EnumWindows is synchronous; the pair outlives it.
        let found = unsafe { &mut *(p.0 as *mut (u32, bool)) };
        found.1 = shown_window_of(h, found.0);
        (!found.1).into()
    }
    let mut found = (pid, false);
    // SAFETY: the callback keeps nothing. It stops early with an error that says nothing.
    unsafe {
        let _ = EnumWindows(Some(each), LPARAM((&raw mut found) as isize));
    }
    found.1
}
/// An opened process and everything [`super::refusal`] judges, read from that same handle.
fn read_proc(
    pid: u32,
    rights: PROCESS_ACCESS_RIGHTS,
    window: bool,
) -> Result<(Node, Proc), &'static str> {
    // SAFETY: a new handle, closed by `Node`.
    let h = unsafe { OpenProcess(rights | PROCESS_QUERY_LIMITED_INFORMATION, false, pid) };
    let h = Node(h.map_err(|e| open_refusal(e.code()))?);
    let proc = Proc {
        pid,
        started: started_of(h.0).ok_or("protected")?,
        user: user_of_pid(pid),
        session: session_of(pid),
        image: image_of(pid),
        critical: guarded(h.0),
        window,
    };
    Ok((h, proc))
}
/// Why a process could not be opened: "gone" only when there is no such process. Glass shows
/// "gone" as done, so a refusal must not pass for it.
fn open_refusal(code: windows::core::HRESULT) -> &'static str {
    if code == ERROR_INVALID_PARAMETER.to_hresult() {
        "gone"
    } else {
        "protected"
    }
}
/// Ends the app `pid` (started at `start`) belongs to. The other processes are found here, never
/// named by the caller, and each passes the same checks. The handles pin every process from its
/// check to its end.
// shortcut: the confirm step is in unelevated Glass, so another program of this user could fake
// it and end this user's own admin app; ask here (MessageBoxW, default No) if the owner wants
// that closed at the price of a second question.
fn end_task(pid: u32, start: u64) -> Result<(), &'static str> {
    let us = us().ok_or("failed")?;
    let (target, p) = read_proc(pid, PROCESS_TERMINATE, has_window(pid))?;
    if let Some(why) = super::refusal(&p, start, true, &us) {
        return Err(why);
    }
    let app = p.image.ok_or("protected")?.to_string_lossy().to_lowercase();
    // In the family's order, the first one first, so it starts nothing again. Each is checked
    // to be the app still: an id may have been taken over since the list was read.
    let mut others = Vec::new();
    let mut all: Vec<HANDLE> = Vec::new();
    for other in family(&app, pid) {
        if other == pid {
            all.push(target.0);
            continue;
        }
        let Ok((h, p)) = read_proc(other, PROCESS_TERMINATE, false) else {
            continue;
        };
        let same = p.image.as_ref().is_some_and(|image| {
            let image = image.to_string_lossy().to_lowercase();
            image == app || image.ends_with(r"\msedgewebview2.exe")
        });
        if same && super::refusal(&p, p.started, false, &us).is_none() {
            all.push(h.0);
            others.push(h);
        }
    }
    stop_all(&all).map_err(|why| match why {
        Failure::StillRunning => "still running",
        _ => "failed",
    })
}
/// Posts what the window's own X posts, after the same checks.
fn close_one(pid: u32, start: u64, window: u64) -> Result<(), &'static str> {
    let us = us().ok_or("failed")?;
    let h = HWND(window as usize as _);
    let (_pinned, p) = read_proc(pid, PROCESS_ACCESS_RIGHTS(0), shown_window_of(h, pid))?;
    if let Some(why) = super::refusal(&p, start, true, &us) {
        return Err(why);
    }
    // SAFETY: a scalar system command to the checked window.
    unsafe { PostMessageW(Some(h), WM_SYSCOMMAND, WPARAM(SC_CLOSE as usize), LPARAM(0)) }
        .map_err(|_| "failed")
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
        // Only the helper writes the energy log: it is the one that deletes it again. Ending and
        // closing apps is never asked with a UAC prompt.
        Ok(Action::EnergyLog(true) | Action::EndTask(..) | Action::CloseWindow(..)) => 2,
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
/// One line within 5 s.
fn read_line(h: HANDLE, ev: HANDLE) -> Option<String> {
    let end = Instant::now() + Duration::from_millis(PIPE_WAIT_MS.into());
    let mut buf = Vec::new();
    let mut chunk = [0u8; 256];
    while !buf.contains(&b'\n') && buf.len() <= super::MAX_LINE {
        let ms = end.saturating_duration_since(Instant::now()).as_millis();
        let mut ov = OVERLAPPED {
            hEvent: ev,
            ..Default::default()
        };
        // SAFETY: `finish` waits the read out before `chunk` and `ov` go.
        let r = unsafe { ReadFile(h, Some(&mut chunk), None, Some(&mut ov)) };
        let n = finish(h, &ov, r, u32::try_from(ms).unwrap_or(0))?;
        if n == 0 {
            break;
        }
        buf.extend_from_slice(&chunk[..n as usize]);
    }
    let end = buf.iter().position(|&b| b == b'\n')?;
    String::from_utf8(buf[..end].to_vec()).ok()
}
/// False when the client is gone or takes nothing for 5 s.
fn write_line(h: HANDLE, s: &str, ev: HANDLE) -> bool {
    let line = format!("{s}\n");
    let mut ov = OVERLAPPED {
        hEvent: ev,
        ..Default::default()
    };
    // SAFETY: `finish` waits the write out before `line` and `ov` go.
    let r = unsafe { WriteFile(h, Some(line.as_bytes()), None, Some(&mut ov)) };
    finish(h, &ov, r, PIPE_WAIT_MS).is_some()
}
/// Runs one job and logs its name; the answer's line.
fn answer(a: &Action) -> String {
    let res = execute(a);
    log(a.kind(), res.is_ok());
    res.unwrap_or_else(|e| format!("err {e}"))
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
    // One left behind when the helper or its caller was stopped half-way.
    delete_energy_log();
    let (mut rate, mut refused) = (Rate::default(), Rate::default());
    let long = Arc::new(AtomicBool::new(false));
    let glass = own.with_file_name("GlassV2.exe");
    let protected_glass = admin_only(&glass);
    let toast = Toast::start(glass.clone(), sid.clone());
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
                // The general parser is never reached for Glass, only its fixed words.
                let line = read_line(h, ev).unwrap_or_default();
                if let Some(a) = super::for_glass(&line) {
                    if rate.take(now) {
                        answer(&a)
                    } else {
                        "err busy".to_owned()
                    }
                } else if let Some(on) = toast::command(&line)
                    && toast.as_ref().is_some_and(|t| t.ask(pid, on))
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
                match read_line(h, ev).as_deref().map(parse) {
                    Some(Ok(a)) if a.pipe_ok() && a.long() => start_long(a, &long),
                    Some(Ok(a)) if a.pipe_ok() => {
                        let r = answer(&a);
                        bye = a == Action::HelperRemove && r.starts_with("ok");
                        r
                    }
                    Some(Ok(_)) => "err ask windows".to_owned(),
                    _ => {
                        log("refused-line", false);
                        "err refused".to_owned()
                    }
                }
            };
            if !write_line(h, &reply, ev) && reply == LOG_WRITTEN {
                delete_energy_log();
            }
            // Up to 5 s for the client to close its end: disconnecting first drops an unread answer.
            let _ = read_line(h, ev);
        }
        // SAFETY: our own pipe instance, ready for the next client.
        unsafe {
            let _ = DisconnectNamedPipe(h);
        }
        if bye {
            if let Some(t) = toast {
                t.stop();
            }
            return 0;
        }
    }
}

// ---- The client (ModePicker, not elevated) ----

/// The helper answers on its pipe.
pub fn running() -> bool {
    // SAFETY: probes the name, then reads that call's own error; nothing is opened.
    pipe_name().is_some_and(|n| unsafe {
        // At work on another job is running too.
        WaitNamedPipeW(&HSTRING::from(n), 1).as_bool() || GetLastError() != ERROR_FILE_NOT_FOUND
    })
}
#[test]
fn busy_helper_never_elevates_again() {
    use glass_sys::energy::helper::pipe_unavailable;
    assert!(pipe_unavailable(ERROR_FILE_NOT_FOUND).is_none());
    for code in [ERROR_PIPE_BUSY, ERROR_SEM_TIMEOUT, ERROR_ACCESS_DENIED] {
        let result = launch_result(pipe_unavailable(code), || panic!("unexpected UAC"));
        assert!(result.is_err());
    }
}
fn ask_pipe(a: &Action) -> Option<Result<String, String>> {
    ask(&a.line(), &own_exe()?)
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

#[test]
fn run_as_admin_refuses_in_preview_before_touching_the_path() {
    // A path that does not exist: without the gate this is "missing", never a prompt.
    assert_eq!(
        run_as_admin(Gate::new(false), Path::new(r"C:\no-such-glass-test\x.exe")),
        Err("preview".into())
    );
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

    /// The end-task job reads what it judges: an ordinary process is not "guarded" (or every
    /// job would be refused), and the helper itself is never a target. Nothing is ended.
    #[test]
    fn a_process_reads_as_it_is() {
        // Only "no such process" may read as done.
        assert_eq!(open_refusal(ERROR_INVALID_PARAMETER.to_hresult()), "gone");
        assert_eq!(open_refusal(E_ACCESSDENIED), "protected");
        let me = std::process::id();
        let (_h, p) = read_proc(me, PROCESS_ACCESS_RIGHTS(0), has_window(me)).expect("self");
        assert!(!p.critical && !p.window && p.image.is_some() && p.started > 0);
        let us = us().expect("us");
        assert_eq!(
            super::super::refusal(&p, p.started, true, &us),
            Some("helper")
        );
        assert!(!shown_window_of(HWND::default(), me));
    }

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
