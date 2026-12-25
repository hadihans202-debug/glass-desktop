//! One explicit, confirmed foreground app. No process trees, privilege changes or retries.
use super::*;
use windows::Win32::{
    Security::*,
    System::{SystemInformation::GetWindowsDirectoryW, Threading::*},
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
                | "startmenuexperiencehost.exe"
                | "shellexperiencehost.exe"
                | "runtimebroker.exe"
                | "taskhostw.exe"
                | "applicationframehost.exe"
        )
}
fn check(app: &AppWindow, rights: PROCESS_ACCESS_RIGHTS) -> Result<Owned> {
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
        let process = Owned(OpenProcess(
            PROCESS_QUERY_LIMITED_INFORMATION | rights,
            false,
            app.pid,
        )?);
        let mut critical = windows::core::BOOL::default();
        IsProcessCritical(process.0, &mut critical)?;
        if critical.as_bool()
            || (app.hidden()? && !IsHungAppWindow(HWND(app.id as _)).as_bool())
            || HWND(app.id as _) == GetShellWindow()
        {
            return Err(E_ACCESSDENIED.into());
        }
        let me = token(GetCurrentProcess())?;
        let them = token(process.0)?;
        let session = scalar(&me, TokenSessionId)?;
        if session == 0
            || session != scalar(&them, TokenSessionId)?
            || scalar(&them, TokenElevation)? != 0
            || scalar(&them, TokenUIAccess)? != 0
            || scalar(&me, TokenElevation)? != 0
        {
            return Err(E_ACCESSDENIED.into());
        }
        let (mut a, mut b) = ([0usize; 64], [0usize; 64]);
        EqualSid(user(&me, &mut a)?, user(&them, &mut b)?)?;
        Ok(process)
    }
}
pub fn status(app: &AppWindow) -> Option<bool> {
    let _process = check(app, PROCESS_QUERY_LIMITED_INFORMATION).ok()?;
    // SAFETY: window identity has just been checked and this is a read-only query.
    Some(unsafe { IsHungAppWindow(HWND(app.id as _)).as_bool() })
}
/// Hold the original process object across confirmation so PID reuse cannot redirect the action.
pub struct Pending {
    app: AppWindow,
    original: Owned,
}
impl Pending {
    pub fn select(app: &AppWindow) -> Result<Self> {
        Ok(Self {
            app: app.clone(),
            original: check(app, PROCESS_QUERY_LIMITED_INFORMATION)?,
        })
    }
    pub fn confirm(self, owner: HWND) -> Result<()> {
        let process = check(&self.app, PROCESS_TERMINATE)?;
        // SAFETY: single-use confirmation against an owned, still focused prompt.
        // The original object stays alive, and the new handle is checked again.
        unsafe {
            let mut pid = 0;
            GetWindowThreadProcessId(owner, Some(&mut pid));
            if pid != std::process::id()
                || owner != GetForegroundWindow()
                || !CompareObjectHandles(self.original.0, process.0).as_bool()
            {
                return Err(E_ACCESSDENIED.into());
            }
            // Electron/Chrome helpers outlive the main process: end them too (V1 L99).
            let helpers = helpers(&self.app.path, self.app.pid, &processes(), started, |pid| {
                crate::desktop::process_file(pid).ok()
            });
            TerminateProcess(process.0, 1)?;
            for pid in helpers {
                if let Ok(h) = OpenProcess(PROCESS_TERMINATE, false, pid) {
                    let h = Owned(h);
                    let _ = TerminateProcess(h.0, 1);
                }
            }
            Ok(())
        }
    }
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
fn started(pid: u32) -> Option<u64> {
    let mut t = [FILETIME::default(); 4];
    // SAFETY: query-only handle closed by `Owned`, four writable FILETIMEs.
    unsafe {
        let h = Owned(OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?);
        let [a, b, c, d] = &mut t;
        GetProcessTimes(h.0, a, b, c, d).ok()?;
    }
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
