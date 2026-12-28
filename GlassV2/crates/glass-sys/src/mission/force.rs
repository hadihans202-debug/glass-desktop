//! One explicit, confirmed foreground app and its own processes. No privilege changes here: an
//! elevated app is ended (or asked to close) by ModePicker's admin helper, never by a UAC prompt.
use super::*;
use windows::Win32::{
    Security::*,
    System::{
        RemoteDesktop::ProcessIdToSessionId, SystemInformation::GetWindowsDirectoryW, Threading::*,
    },
};

struct Owned(HANDLE);
impl Drop for Owned {
    fn drop(&mut self) {
        // SAFETY: unique handle returned by OpenProcess or OpenProcessToken.
        unsafe {
            let _ = CloseHandle(self.0);
        }
    }
}
fn token(process: HANDLE) -> Result<Owned> {
    let mut h = HANDLE::default();
    // SAFETY: valid borrowed process, output handle transferred immediately.
    unsafe {
        OpenProcessToken(process, TOKEN_QUERY, &mut h)?;
    }
    Ok(Owned(h))
}
fn scalar(token: &Owned, kind: TOKEN_INFORMATION_CLASS) -> Result<u32> {
    let mut n = 0;
    let mut v = 0u32;
    // SAFETY: only DWORD fields and the single-DWORD TOKEN_ELEVATION are requested.
    unsafe {
        GetTokenInformation(token.0, kind, Some((&raw mut v).cast()), 4, &mut n)?;
    }
    if n != 4 {
        return Err(E_INVALIDARG.into());
    }
    Ok(v)
}
fn user(h: &Owned, storage: &mut [usize; 64]) -> Result<PSID> {
    let mut size = 0;
    // SAFETY: aligned storage holds TOKEN_USER plus a SID. The caller owns
    // both buffers for the duration of EqualSid, including the pointed-to data.
    unsafe {
        GetTokenInformation(
            h.0,
            TokenUser,
            Some(storage.as_mut_ptr().cast()),
            size_of_val(storage) as u32,
            &mut size,
        )?;
        Ok((*storage.as_ptr().cast::<TOKEN_USER>()).User.Sid)
    }
}

pub(super) fn interactive(app: &AppWindow) -> bool {
    if app.pid == std::process::id() || !matches!(app.hidden(), Ok(false)) {
        return false;
    }
    // SAFETY: query-only process and token handles with RAII cleanup.
    unsafe {
        OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, app.pid)
            .map(Owned)
            .and_then(|p| token(p.0))
            .and_then(|t| scalar(&t, TokenElevation))
            .is_ok_and(|e| e == 0)
    }
}
fn class(hwnd: HWND, name: &str) -> bool {
    let mut buf = [0; 100];
    // SAFETY: writable buffer with length supplied by windows-rs.
    let n = unsafe { GetClassNameW(hwnd, &mut buf) } as usize;
    buf[..n].iter().copied().eq(name.encode_utf16())
}
#[link(name = "kernel32")]
unsafe extern "system" {
    fn GetApplicationUserModelId(process: HANDLE, len: *mut u32, id: *mut u16) -> u32;
}
fn package_id(pid: u32) -> Option<String> {
    let mut id = [0u16; 256];
    let mut len = id.len() as u32;
    // SAFETY: read-only process handle, and a bounded output buffer in UTF-16 units.
    unsafe {
        let h = Owned(OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?);
        if GetApplicationUserModelId(h.0, &mut len, id.as_mut_ptr()) != 0 {
            return None;
        }
    }
    let value = String::from_utf16(id.get(..len.checked_sub(1)? as usize)?).ok()?;
    (value.contains('!') && !value.contains(['\\', '/', '\0'])).then_some(value)
}
pub(super) fn display_name(id: &str) -> Option<String> {
    use windows::Win32::{System::Com::CoTaskMemFree, UI::Shell::*};
    let path = windows::core::HSTRING::from(format!("shell:AppsFolder\\{id}"));
    // SAFETY: called on the metadata worker's COM apartment, release the task-allocated name.
    unsafe {
        let item: IShellItem = SHCreateItemFromParsingName(&path, None).ok()?;
        let name = item.GetDisplayName(SIGDN_NORMALDISPLAY).ok()?;
        if name.is_null() {
            return None;
        }
        let result = name.to_string().ok().filter(|s| !s.is_empty());
        CoTaskMemFree(Some(name.0.cast()));
        result
    }
}
fn verified_host(app: &AppWindow, windows: &str) -> bool {
    let h = HWND(app.id as _);
    if !class(h, "Windows.UI.Core.CoreWindow") {
        return false;
    }
    // SAFETY: borrowed root and child, the identity is checked again at confirmation.
    unsafe {
        let frame = GetAncestor(h, GA_ROOT);
        let mut pid = 0;
        if !class(frame, "ApplicationFrameWindow")
            || GetWindowThreadProcessId(frame, Some(&mut pid)) == 0
            || pid == app.pid
        {
            return false;
        }
        let expected = std::path::Path::new(windows)
            .join("System32")
            .join("ApplicationFrameHost.exe");
        crate::desktop::process_file(pid)
            .is_ok_and(|p| p.eq_ignore_ascii_case(&expected.to_string_lossy()))
            && app
                .aumid
                .as_ref()
                .is_some_and(|id| package_id(app.pid).as_ref() == Some(id))
    }
}
fn resolve(mut h: HWND) -> Option<AppWindow> {
    use windows::Win32::System::LibraryLoader::*;
    // SAFETY: optional system export accepts and returns a borrowed HWND.
    unsafe {
        let ghost = class(h, "Ghost");
        if ghost {
            let module = GetModuleHandleW(w!("user32.dll")).ok()?;
            let addr = GetProcAddress(module, windows::core::s!("HungWindowFromGhostWindow"))?;
            let resolve: unsafe extern "system" fn(HWND) -> HWND = std::mem::transmute(addr);
            h = resolve(h);
            if h.is_invalid() || !IsHungAppWindow(h).as_bool() {
                return None;
            }
        }
        if class(h, "ApplicationFrameWindow") {
            h = FindWindowExW(Some(h), None, w!("Windows.UI.Core.CoreWindow"), None).ok()?;
        } else if !ghost {
            return None;
        }
        let mut pid = 0;
        GetWindowThreadProcessId(h, Some(&mut pid));
        let app = AppWindow {
            id: h.0 as isize,
            pid,
            path: crate::desktop::process_file(pid).ok()?,
            aumid: package_id(pid),
            minimized: false,
            foreground: false,
            tucked: false,
        };
        status(&app)?;
        Some(app)
    }
}
pub(super) fn hosted() -> Vec<AppWindow> {
    unsafe extern "system" fn callback(h: HWND, p: LPARAM) -> windows::core::BOOL {
        // SAFETY: synchronous EnumWindows owns this vector for the duration.
        unsafe {
            if IsWindowVisible(h).as_bool()
                && let Some(app) = resolve(h)
            {
                (&mut *(p.0 as *mut Vec<AppWindow>)).push(app);
            }
        }
        true.into()
    }
    let mut out = vec![];
    // SAFETY: callback does not retain its argument.
    unsafe {
        let _ = EnumWindows(Some(callback), LPARAM((&raw mut out) as isize));
    }
    out
}
fn allowed_image(app: &AppWindow, windows: &str, hosted: bool) -> bool {
    let path = app.path.to_lowercase();
    let name = path.rsplit('\\').next().unwrap_or("");
    let root = format!("{}\\", windows.trim_end_matches('\\').to_lowercase());
    if let Some(relative) = path.strip_prefix(&root) {
        // Windows executables are excluded unless a verified frame owns the packaged child.
        let Some((family, _)) = app.aumid.as_deref().and_then(|id| id.split_once('!')) else {
            return false;
        };
        let settings = relative == r"immersivecontrolpanel\systemsettings.exe"
            && family.eq_ignore_ascii_case("windows.immersivecontrolpanel_cw5n1h2txyewy");
        let packaged = relative
            .strip_prefix("systemapps\\")
            .and_then(|s| s.split_once('\\'))
            .is_some_and(|(folder, _)| folder.eq_ignore_ascii_case(family));
        if !hosted || !(settings || packaged) {
            return false;
        }
    }
    app.id != 0
        && app.pid > 4
        && app.pid != std::process::id()
        && !app.tucked
        && !windows.is_empty()
        && std::path::Path::new(&path).is_absolute()
        && name.ends_with(".exe")
        && !matches!(
            name,
            "explorer.exe"
                | "csrss.exe"
                | "wininit.exe"
                | "winlogon.exe"
                | "services.exe"
                | "lsass.exe"
                | "smss.exe"
                | "svchost.exe"
                | "dwm.exe"
                | "fontdrvhost.exe"
                | "sihost.exe"
                | "ctfmon.exe"
                | "glass.exe"
                | "glassv2.exe"
                | "modepicker.exe"
                | "modepickerv2.exe"
                | "glassv2grab.exe"
                | "startmenuexperiencehost.exe"
                | "shellexperiencehost.exe"
                | "runtimebroker.exe"
                | "taskhostw.exe"
                | "applicationframehost.exe"
        )
}
/// Who may act on a checked app: this process, or only the admin helper (elevated target).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Way {
    Direct,
    Helper,
}
/// `elevated` None: the token would not open, as an elevated app's may not. The helper checks
/// the user itself; here such an app is only listed and handed on.
fn way(elevated: Option<bool>, ui_access: bool, same_user: bool) -> Option<Way> {
    match elevated {
        None | Some(true) => Some(Way::Helper),
        Some(false) => (!ui_access && same_user).then_some(Way::Direct),
    }
}
fn session(pid: u32) -> Result<u32> {
    let mut id = 0;
    // SAFETY: writes one u32.
    unsafe { ProcessIdToSessionId(pid, &mut id)? };
    Ok(id)
}
fn check(app: &AppWindow, rights: PROCESS_ACCESS_RIGHTS) -> Result<(Owned, Way)> {
    let mut dir = [0u16; 512];
    // SAFETY: system API receives a bounded writable slice. Fail closed on truncation.
    let n = unsafe { GetWindowsDirectoryW(Some(&mut dir)) } as usize;
    if n == 0 || n >= dir.len() {
        return Err(E_ACCESSDENIED.into());
    }
    let windows = String::from_utf16_lossy(&dir[..n]);
    let hosted = app.aumid.is_some() && verified_host(app, &windows);
    if !allowed_image(app, &windows, hosted) {
        return Err(E_ACCESSDENIED.into());
    }
    // SAFETY: inspect the actual handle that will be used. No privilege adjustment.
    unsafe {
        let query = Owned(OpenProcess(
            PROCESS_QUERY_LIMITED_INFORMATION,
            false,
            app.pid,
        )?);
        let mut critical = windows::core::BOOL::default();
        IsProcessCritical(query.0, &mut critical)?;
        if critical.as_bool()
            || (app.hidden()? && !IsHungAppWindow(HWND(app.id as _)).as_bool())
            || HWND(app.id as _) == GetShellWindow()
        {
            return Err(E_ACCESSDENIED.into());
        }
        let me = token(GetCurrentProcess())?;
        let mine = session(std::process::id())?;
        if mine == 0 || mine != session(app.pid)? || scalar(&me, TokenElevation)? != 0 {
            return Err(E_ACCESSDENIED.into());
        }
        let them = token(query.0).ok();
        let elevated = them
            .as_ref()
            .and_then(|t| scalar(t, TokenElevation).ok())
            .map(|e| e != 0);
        let (mut ui_access, mut same_user) = (true, false);
        if let Some(them) = &them {
            ui_access = scalar(them, TokenUIAccess)? != 0;
            let (mut a, mut b) = ([0usize; 64], [0usize; 64]);
            same_user = EqualSid(user(&me, &mut a)?, user(them, &mut b)?).is_ok();
        }
        let mut way = way(elevated, ui_access, same_user).ok_or(E_ACCESSDENIED)?;
        if way == Way::Direct && rights.0 != 0 {
            match OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION | rights, false, app.pid) {
                Ok(h) => return Ok((Owned(h), way)),
                Err(e) if e.code() == E_ACCESSDENIED => way = Way::Helper,
                Err(e) => return Err(e),
            }
        }
        Ok((query, way))
    }
}
pub fn status(app: &AppWindow) -> Option<bool> {
    let _process = check(app, PROCESS_QUERY_LIMITED_INFORMATION).ok()?;
    // SAFETY: window identity has just been checked and this is a read-only query.
    Some(unsafe { IsHungAppWindow(HWND(app.id as _)).as_bool() })
}
/// Why an app is still there, in the owner's words.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Failure {
    HelperOff,
    Busy,
    Protected,
    StillRunning,
    Failed,
}
impl Failure {
    pub fn text(self) -> &'static str {
        match self {
            Self::HelperOff => "Turn on the admin helper in ModePicker to end this app",
            Self::Busy => "The admin helper is busy. Try again.",
            Self::Protected => "Windows protects this app, so it can't be ended here.",
            Self::StillRunning => "The app is still running.",
            Self::Failed => "The app could not be stopped.",
        }
    }
}
/// The admin helper's two jobs, exactly as ModePicker's `Action::line` writes them.
pub fn end_job(pid: u32, started: u64) -> String {
    format!("end-task {pid} {started}")
}
pub fn close_job(pid: u32, started: u64, window: isize) -> String {
    format!("close-window {pid} {started} {}", window as usize)
}
/// The helper's reply (None: it is not running).
fn replied(reply: Option<std::result::Result<String, String>>) -> std::result::Result<(), Failure> {
    let Some(reply) = reply else {
        return Err(Failure::HelperOff);
    };
    let Err(e) = reply else {
        return Ok(());
    };
    match e.as_str() {
        "err gone" => Ok(()),
        "helper busy" | "err busy" => Err(Failure::Busy),
        "err still running" => Err(Failure::StillRunning),
        "err protected" | "err other user" | "err no window" | "err critical" | "err windows"
        | "err helper" | "err glass" => Err(Failure::Protected),
        _ => Err(Failure::Failed),
    }
}
/// Blocks while the helper works: not for a UI thread.
fn helper(job: &str) -> std::result::Result<(), Failure> {
    let picker = std::env::current_exe()
        .map_err(|_| Failure::Failed)?
        .with_file_name("ModePickerV2.exe");
    replied(crate::energy::helper::ask(job, &picker))
}
/// Closes one window as its own X would; an elevated window through the admin helper. May wait
/// for the helper, so call it off the UI thread.
pub fn close_window(app: &AppWindow) -> std::result::Result<(), Failure> {
    close_with(app.perform(crate::desktop::dock::Command::Close), || {
        let start = started(app.pid).ok_or(Failure::Failed)?;
        helper(&close_job(app.pid, start, app.id))
    })
}
/// The Dock's X, "Close window" and "Quit": off this thread, and a window that stayed is said.
pub fn close_off_thread(apps: Vec<AppWindow>) {
    std::thread::spawn(move || {
        let mut told = None;
        for app in &apps {
            if let Err(f) = close_window(app)
                // SAFETY: only asks whether the id still names a window.
                && unsafe { IsWindow(Some(HWND(app.id as _))) }.as_bool()
            {
                told = Some(f);
            }
        }
        // Never over a game.
        if let Some(f) = told
            && matches!(crate::desktop::Fullscreen::default().active(&[]), Ok(false))
        {
            let body = windows::core::HSTRING::from(f.text());
            // SAFETY: two terminated UTF-16 strings that outlive the call.
            unsafe {
                MessageBoxW(None, &body, windows::core::w!("Glass"), MB_ICONINFORMATION);
            }
        }
    });
}
/// Windows refuses a message to an elevated window with "access denied": only then the helper.
fn close_with(
    posted: Result<()>,
    elevated: impl FnOnce() -> std::result::Result<(), Failure>,
) -> std::result::Result<(), Failure> {
    match posted {
        Ok(()) => Ok(()),
        Err(e) if e.code() == E_ACCESSDENIED => elevated(),
        Err(_) => Err(Failure::Failed),
    }
}
/// Carries the picked app's process ids to a new Force Quit window.
pub const END_PIDS: &str = "GLASS_END_PIDS";
/// Opens Force Quit already asking about this app (the Dock's "End task").
pub fn ask_end(apps: &[AppWindow]) -> std::io::Result<()> {
    let pids: Vec<String> = apps.iter().map(|a| a.pid.to_string()).collect();
    std::process::Command::new(std::env::current_exe()?)
        .arg("--force-quit")
        .env(END_PIDS, pids.join(","))
        .spawn()
        .map(drop)
}
/// The process has exited (its handle keeps the id from being reused meanwhile).
fn exited(process: HANDLE) -> bool {
    let mut code = 0;
    // SAFETY: a borrowed live handle with query rights, one writable u32.
    unsafe { GetExitCodeProcess(process, &mut code).is_ok() && code != STILL_ACTIVE.0 as u32 }
}
/// Ends every process in `all` (the app's first one first, so it restarts nothing) and waits
/// up to two seconds for them to go. Handles need terminate and query rights.
pub fn stop_all(all: &[HANDLE]) -> std::result::Result<(), Failure> {
    let mut refused = false;
    for &h in all {
        // SAFETY: the caller's live handle, checked by the caller.
        refused |= unsafe { TerminateProcess(h, 1) }.is_err() && !exited(h);
    }
    let end = std::time::Instant::now() + std::time::Duration::from_secs(2);
    while !all.iter().all(|&h| exited(h)) {
        if refused {
            return Err(Failure::Failed);
        }
        if std::time::Instant::now() >= end {
            return Err(Failure::StillRunning);
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    Ok(())
}
/// Hold the original process object across confirmation so PID reuse cannot redirect the action.
pub struct Pending {
    app: AppWindow,
    original: Owned,
    started: u64,
}
// SAFETY: a process handle and plain data; kernel handles work from any thread.
unsafe impl Send for Pending {}
impl Pending {
    pub fn select(app: &AppWindow) -> Result<Self> {
        let original = check(app, PROCESS_ACCESS_RIGHTS(0))?.0;
        let started = started_of(original.0).ok_or(E_ACCESSDENIED)?;
        Ok(Self {
            app: app.clone(),
            original,
            started,
        })
    }
    /// Waits for the app to go (and for the helper): call it off the UI thread.
    pub fn confirm(self, owner: isize) -> std::result::Result<(), Failure> {
        // SAFETY: single-use confirmation against an owned, still focused prompt.
        unsafe {
            let owner = HWND(owner as _);
            let mut pid = 0;
            GetWindowThreadProcessId(owner, Some(&mut pid));
            if pid != std::process::id() || owner != GetForegroundWindow() {
                return Err(Failure::Failed);
            }
        }
        if exited(self.original.0) {
            return Ok(());
        }
        let (process, way) = check(&self.app, PROCESS_TERMINATE).map_err(|_| Failure::Protected)?;
        if way == Way::Helper {
            return helper(&end_job(self.app.pid, self.started));
        }
        // SAFETY: both handles are owned and alive.
        if !unsafe { CompareObjectHandles(self.original.0, process.0) }.as_bool() {
            return Err(Failure::Failed);
        }
        // Electron/Chrome helpers outlive the main process: end them too (V1 L99).
        let family = family(&self.app.path, self.app.pid);
        let others: Vec<(u32, Owned)> = family
            .iter()
            .copied()
            .filter_map(|pid| {
                if pid == self.app.pid {
                    return None;
                }
                // SAFETY: a new handle, closed by `Owned`.
                unsafe {
                    OpenProcess(
                        PROCESS_TERMINATE | PROCESS_QUERY_LIMITED_INFORMATION,
                        false,
                        pid,
                    )
                }
                .ok()
                .map(|h| (pid, Owned(h)))
            })
            .collect();
        // In the family's order, the first one first.
        let all: Vec<HANDLE> = family
            .iter()
            .filter_map(|&pid| {
                if pid == self.app.pid {
                    return Some(process.0);
                }
                others.iter().find(|o| o.0 == pid).map(|(_, h)| h.0)
            })
            .collect();
        stop_all(&all)
    }
}
/// Every process of the app that `pid` belongs to, its first one first: up through parents that
/// are the same program, then down to its own descendants. Includes `pid`.
pub fn family(app: &str, pid: u32) -> Vec<u32> {
    family_of(app, pid, &processes(), started, |p| {
        crate::desktop::process_file(p).ok()
    })
}
fn family_of(
    app: &str,
    pid: u32,
    all: &[(u32, u32)],
    started: impl Fn(u32) -> Option<u64>,
    path: impl Fn(u32) -> Option<String>,
) -> Vec<u32> {
    let mut top = pid;
    // A parent never started after its child: a recycled id is not followed.
    for _ in 0..16 {
        let Some(&(_, parent)) = all.iter().find(|p| p.0 == top) else {
            break;
        };
        let older = started(parent)
            .zip(started(top))
            .is_some_and(|(p, c)| p <= c);
        if parent == top || !older || !path(parent).is_some_and(|p| p.eq_ignore_ascii_case(app)) {
            break;
        }
        top = parent;
    }
    let mut out = vec![top];
    out.extend(helpers(app, top, all, started, path));
    if !out.contains(&pid) {
        out.push(pid);
    }
    out
}
/// Every running process as (id, parent id).
fn processes() -> Vec<(u32, u32)> {
    use windows::Win32::System::Diagnostics::ToolHelp::*;
    let mut all = vec![];
    // SAFETY: owned snapshot, walked with a sized entry, closed by `Owned`.
    unsafe {
        let Ok(snap) = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) else {
            return all;
        };
        let snap = Owned(snap);
        let mut e = PROCESSENTRY32W {
            dwSize: size_of::<PROCESSENTRY32W>() as u32,
            ..Default::default()
        };
        let mut more = Process32FirstW(snap.0, &mut e).is_ok();
        while more {
            all.push((e.th32ProcessID, e.th32ParentProcessID));
            more = Process32NextW(snap.0, &mut e).is_ok();
        }
    }
    all
}
/// When a process started (100 ns units), or None if it can't be read.
pub fn started(pid: u32) -> Option<u64> {
    // SAFETY: query-only handle closed by `Owned`.
    let h = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) };
    started_of(Owned(h.ok()?).0)
}
/// The same, from a handle with query rights.
pub fn started_of(process: HANDLE) -> Option<u64> {
    let mut t = [FILETIME::default(); 4];
    let [a, b, c, d] = &mut t;
    // SAFETY: a borrowed handle, four writable FILETIMEs.
    unsafe { GetProcessTimes(process, a, b, c, d).ok()? };
    Some(u64::from(t[0].dwHighDateTime) << 32 | u64::from(t[0].dwLowDateTime))
}
/// The descendants that are the chosen app's own: the same program, or the web view it runs.
/// Anything else it started (a browser opened from a link) is left alone, with its children.
fn helpers(
    app: &str,
    root: u32,
    all: &[(u32, u32)],
    started: impl Fn(u32) -> Option<u64>,
    path: impl Fn(u32) -> Option<String>,
) -> Vec<u32> {
    let own: Vec<_> = all
        .iter()
        .copied()
        .filter(|&(pid, _)| {
            path(pid).is_some_and(|p| {
                p.eq_ignore_ascii_case(app)
                    || p.rsplit('\\')
                        .next()
                        .is_some_and(|n| n.eq_ignore_ascii_case("msedgewebview2.exe"))
            })
        })
        .collect();
    // A foreign child is out of the list, so nothing under it is reached either.
    tree(root, &own, started)
}
/// `root`'s children and their children. A recycled parent id is not followed: a child
/// never started before its parent.
fn tree(root: u32, all: &[(u32, u32)], started: impl Fn(u32) -> Option<u64>) -> Vec<u32> {
    let mut out = vec![root];
    let mut i = 0;
    while let Some(&parent) = out.get(i) {
        if let Some(born) = started(parent) {
            for &(pid, ppid) in all {
                if ppid == parent && !out.contains(&pid) && started(pid).is_some_and(|t| t >= born)
                {
                    out.push(pid)
                }
            }
        }
        i += 1;
    }
    out.remove(0);
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn helpers_are_children_never_older_than_their_parent() {
        // 10 started at 5; 11 and 12 its children, 13 a child of 11; 20 a recycled-id
        // "child" of 10 that started before it; 30 unrelated.
        let all = [
            (10, 1),
            (11, 10),
            (12, 10),
            (13, 11),
            (20, 10),
            (30, 2),
            (10, 10),
        ];
        let born = |pid| {
            Some(
                [(10, 5), (11, 6), (12, 7), (13, 8), (20, 1), (30, 9)]
                    .iter()
                    .find(|p| p.0 == pid)?
                    .1,
            )
        };
        assert_eq!(tree(10, &all, born), [11, 12, 13]);
        assert!(tree(99, &all, born).is_empty());
        assert!(!processes().is_empty());
        assert!(started(std::process::id()).is_some());
    }
    #[test]
    fn several_processes_end_together_from_the_first_one() {
        // Explorer 1 -> App 10 -> App 11 (owns the window) -> web view 12; App 20 is a second,
        // separate launch; 30 is a "parent" that started after its child (a recycled id).
        let all = [(10, 1), (11, 10), (12, 11), (20, 1), (40, 30), (30, 2)];
        let path = |pid| {
            Some(
                match pid {
                    1 => r"C:\Windows\explorer.exe",
                    12 => r"C:\Edge\msedgewebview2.exe",
                    _ => r"D:\App\app.exe",
                }
                .to_string(),
            )
        };
        let born = |pid| Some(if pid == 30 { 99 } else { u64::from(pid) });
        let family = |pid| family_of(r"D:\App\app.exe", pid, &all, born, path);
        assert_eq!(family(11), [10, 11, 12]);
        assert_eq!(family(10), [10, 11, 12]);
        assert_eq!(family(20), [20]);
        assert_eq!(family(40), [40]);
    }
    #[test]
    fn an_elevated_app_is_handed_to_the_helper() {
        assert_eq!(way(Some(true), false, true), Some(Way::Helper));
        assert_eq!(way(None, true, false), Some(Way::Helper));
        assert_eq!(way(Some(false), false, true), Some(Way::Direct));
        assert_eq!(way(Some(false), true, true), None);
        assert_eq!(way(Some(false), false, false), None);
    }
    #[test]
    fn every_failure_has_plain_words() {
        assert_eq!(replied(None), Err(Failure::HelperOff));
        assert_eq!(
            Failure::HelperOff.text(),
            "Turn on the admin helper in ModePicker to end this app"
        );
        assert_eq!(replied(Some(Ok("ok".into()))), Ok(()));
        assert_eq!(replied(Some(Err("err gone".into()))), Ok(()));
        for (reply, why) in [
            ("err busy", Failure::Busy),
            ("err windows", Failure::Protected),
            ("err other user", Failure::Protected),
            ("err still running", Failure::StillRunning),
            ("no answer", Failure::Failed),
        ] {
            assert_eq!(replied(Some(Err(reply.into()))), Err(why), "{reply}");
        }
    }
    #[test]
    fn only_a_refused_close_goes_to_the_helper() {
        let no = || panic!("helper asked");
        assert_eq!(close_with(Ok(()), no), Ok(()));
        assert_eq!(
            close_with(Err(E_INVALIDARG.into()), no),
            Err(Failure::Failed)
        );
        assert_eq!(
            close_with(Err(E_ACCESSDENIED.into()), || Err(Failure::HelperOff)),
            Err(Failure::HelperOff)
        );
    }
    #[test]
    fn end_task_spares_other_programs_the_app_started() {
        // Chat 10: its own helper 11 and web view 12, a browser 13 from a link (with its
        // child 14 and a web view 15 of its own), and 16 whose path can't be read.
        let all = [
            (11, 10),
            (12, 10),
            (13, 10),
            (14, 13),
            (15, 13),
            (16, 10),
            (17, 11),
        ];
        let path = |pid| {
            Some(
                match pid {
                    11 | 17 => r"d:\apps\CHAT.exe",
                    12 | 15 => r"C:\Edge\msedgewebview2.exe",
                    13 => r"D:\Apps\Browser.exe",
                    14 => r"D:\Apps\Chat.exe",
                    _ => return None,
                }
                .to_string(),
            )
        };
        let got = helpers(r"D:\Apps\Chat.exe", 10, &all, |_| Some(1), path);
        assert_eq!(got, [11, 12, 17]);
    }
    #[test]
    fn rejects_missing_system_self_and_shell() {
        let mut app = AppWindow {
            id: 0,
            pid: 10001,
            path: r"D:\Apps\Studio.exe".into(),
            aumid: None,
            minimized: false,
            foreground: false,
            tucked: false,
        };
        let allowed = |v: &AppWindow| allowed_image(v, r"C:\Windows", false);
        assert!(!allowed(&app));
        app.id = 30;
        app.pid = std::process::id();
        assert!(!allowed(&app));
        app.pid = 4;
        assert!(!allowed(&app));
        app.pid = if std::process::id() == 10001 {
            10002
        } else {
            10001
        };
        assert!(allowed(&app));
        app.path = r"C:\Windows\ImmersiveControlPanel\SystemSettings.exe".into();
        assert!(!allowed(&app));
        app.aumid = Some("example!Settings".into());
        assert!(!allowed(&app));
        assert!(!allowed_image(&app, r"C:\Windows", true));
        app.aumid = Some(
            "windows.immersivecontrolpanel_cw5n1h2txyewy!microsoft.windows.immersivecontrolpanel"
                .into(),
        );
        assert!(allowed_image(&app, r"C:\Windows", true));
        app.path = r"C:\Windows\SystemApps\Example_1234\Example.exe".into();
        assert!(!allowed_image(&app, r"C:\Windows", true));
        app.aumid = Some("Example_1234!App".into());
        assert!(!allowed(&app));
        assert!(allowed_image(&app, r"C:\Windows", true));
        app.path = r"C:\Windows\SystemApps\Example_1234\ShellExperienceHost.exe".into();
        assert!(!allowed_image(&app, r"C:\Windows", true));
        for p in [
            r"C:\WINDOWS\System32\Example.exe",
            r"D:\Apps\explorer.exe",
            r"D:\Apps\GlassV2.exe",
            r"D:\Apps\services.exe",
            "",
        ] {
            app.path = p.into();
            assert!(!allowed(&app))
        }
    }
}
