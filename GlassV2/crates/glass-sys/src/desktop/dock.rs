//! Dock worker state. No titles, paths or IDs are written to disk.
use super::*;
mod drop;
mod genie;
pub mod jump;
pub mod player;
pub mod shell;
mod trash;
pub use drop::{Carries, Carry, Tile, open_in, openers_of};
pub use genie::{
    Flight, MinimiseWatch, glass_flies, recover_animation, remember_front, take_minimised,
    windows_animates,
};
pub use trash::*;

use std::{
    collections::HashMap,
    time::{Duration, Instant},
};
use windows::{
    Win32::{System::Com::StructuredStorage::*, UI::Shell::PropertiesSystem::*},
    core::GUID,
};

#[derive(Clone, PartialEq, Eq)]
pub struct AppWindow {
    pub id: isize,
    pub pid: u32,
    pub path: String,
    pub aumid: Option<String>,
    pub minimized: bool,
    pub foreground: bool,
    pub tucked: bool,
}
#[derive(Clone, Eq, Hash, PartialEq)]
pub enum Identity {
    App(String),
    Exe(String),
}
impl AppWindow {
    pub fn identity(&self) -> Identity {
        match self.aumid.as_deref().filter(|s| !s.is_empty()) {
            Some(id) => Identity::App(id.to_lowercase()),
            None => Identity::Exe(self.path.to_lowercase()),
        }
    }
}

pub struct Group {
    pub identity: Identity,
    pub windows: Vec<AppWindow>,
}

// Preserve EnumWindows Z order. A visible sibling supersedes a tray placeholder.
fn groups(items: Vec<AppWindow>) -> Vec<Group> {
    let mut positions = HashMap::new();
    let mut result = Vec::new();
    for item in items {
        let identity = item.identity();
        let index: usize = *positions.entry(identity.clone()).or_insert_with(|| {
            result.push(Group {
                identity,
                windows: Vec::new(),
            });
            result.len() - 1
        });
        let members = &mut result[index].windows;
        if !item.tucked || members.is_empty() {
            members.push(item)
        }
    }
    result
}
pub(crate) fn app_id(hwnd: HWND) -> Option<String> {
    // SAFETY: read-only property store, retained only for this lookup.
    let store: IPropertyStore = unsafe { SHGetPropertyStoreForWindow(hwnd).ok()? };
    window_prop(&store, 5)
}
fn window_prop(store: &IPropertyStore, pid: u32) -> Option<String> {
    let key = PROPERTYKEY {
        fmtid: GUID::from_u128(0x9f4c2855_9f79_4b39_a8d0_e1d42de1d5f3),
        pid,
    };
    let mut buf = [0u16; 1024];
    // SAFETY: read a borrowed window property and clear its owned variant on both outcomes.
    unsafe {
        let mut value = store.GetValue(&key).ok()?;
        let read = PropVariantToString(&value, &mut buf);
        let _ = PropVariantClear(&mut value);
        read.ok()?;
    }
    let len = buf.iter().position(|&v| v == 0)?;
    (len > 0).then(|| String::from_utf16_lossy(&buf[..len]))
}

// Chromium's RelaunchIconResource is an ICO path optionally followed by ",0".
// A window property is untrusted. Only use the named local profile icon,
// never shell URLs, network locations, indirect resources or parent traversals.
fn profile_icon_file<'a>(resource: &'a str, local: &std::path::Path) -> Option<&'a str> {
    use std::path::{Component, Path, Prefix};
    let file = resource
        .trim()
        .strip_suffix(",0")
        .unwrap_or(resource.trim())
        .trim()
        .trim_matches('"');
    let path = Path::new(file);
    if !matches!(path.components().next(),Some(Component::Prefix(p)) if matches!(p.kind(),Prefix::Disk(_)))
        || !path.is_absolute()
        || !path.extension()?.eq_ignore_ascii_case("ico")
        || file.get(2..)?.contains(':')
        || path.components().any(|part| part == Component::ParentDir)
    {
        return None;
    }
    let root = local.join(r"Google\Chrome\User Data");
    if !path
        .parent()?
        .parent()?
        .as_os_str()
        .eq_ignore_ascii_case(root.as_os_str())
    {
        return None;
    }
    Some(file)
}
fn profile_name(name: Option<&str>) -> Option<String> {
    name.map(str::trim)
        .filter(|v| !v.is_empty() && !v.starts_with('@') && !v.chars().any(char::is_control))
        .map(str::to_owned)
}
/// Exclude standalone Chrome web apps; those retain their own Start entries.
pub fn is_chrome_profile(id: &str) -> bool {
    let mut parts = id.split('.');
    if !parts
        .next()
        .is_some_and(|p| p.eq_ignore_ascii_case("Chrome"))
    {
        return false;
    }
    let profile = match parts.next() {
        Some(p) if p.eq_ignore_ascii_case("UserData") => parts.next(),
        Some(p)
            if p.get(..7)
                .is_some_and(|start| start.eq_ignore_ascii_case("Profile")) =>
        {
            Some(p)
        }
        _ => None,
    };
    profile.is_some_and(|p| !p.is_empty() && !p.starts_with('_')) && parts.next().is_none()
}
impl AppWindow {
    pub fn chrome_profile_id(&self) -> Option<&str> {
        let id = self.aumid.as_deref()?;
        (std::path::Path::new(&self.path)
            .file_name()?
            .eq_ignore_ascii_case("chrome.exe")
            && is_chrome_profile(id))
        .then_some(id)
    }
    /// Match V1's profile tooltip and badged taskbar icon without touching browser history.
    /// Called only on a Dock worker cache miss, never on the animation thread.
    pub fn chrome_profile(&self) -> Option<(String, Option<crate::pilot_data::Image>)> {
        let id = self.chrome_profile_id()?;
        let hwnd = self.checked().ok()?;
        // SAFETY: retain this window's property store only for the duration of this call.
        let store: IPropertyStore = unsafe { SHGetPropertyStoreForWindow(hwnd).ok()? };
        if !window_prop(&store, 5)?.eq_ignore_ascii_case(id) {
            return None;
        }
        let name = profile_name(window_prop(&store, 4).as_deref())
            .unwrap_or_else(|| "Google Chrome".into());
        let icon = window_prop(&store, 3)
            .and_then(|res| {
                let local = std::env::var_os("LOCALAPPDATA")?;
                let file = profile_icon_file(&res, std::path::Path::new(&local))?;
                if !std::path::Path::new(file).is_file() {
                    return None;
                }
                shell::icon(file).or_else(|| crate::pilot_data::icon(file).ok())
            })
            .or_else(|| {
                if !matches_pid(hwnd, self.pid) {
                    return None;
                }
                crate::pilot_data::window_icon(hwnd)
            });
        Some((name, icon))
    }
}
#[test]
fn chrome_profile_relaunch_properties_are_local_and_literal() {
    assert!(is_chrome_profile("Chrome.UserData.Profile1"));
    assert!(is_chrome_profile("chrome.userdata.default"));
    assert!(!is_chrome_profile("Chrome._crx_app"));
    assert!(!is_chrome_profile("Chrome.UserData.Profile1._crx_app"));
    let local = std::path::Path::new(r"C:\Local");
    let file = r"C:\Local\Google\Chrome\User Data\Profile 2\Google Profile.ico";
    assert_eq!(
        profile_icon_file(&format!("\"{file}\",0"), local),
        Some(file)
    );
    for rejected in [
        r"\\host\share\profile.ico",
        r"C:\Local\Google\Chrome\User Data\..\x.ico",
        r"C:\Local\Other\image.ico",
        r"C:\Local\Google\Chrome\User Data\Default\icons.dll,2",
    ] {
        assert!(profile_icon_file(rejected, local).is_none());
    }
    assert_eq!(
        profile_name(Some("Work - Chrome")).as_deref(),
        Some("Work - Chrome")
    );
    assert!(profile_name(Some("@indirect")).is_none());
}
fn matches_pid(hwnd: HWND, pid: u32) -> bool {
    let mut current = 0;
    // SAFETY: writable PID. Stale handles are rejected.
    unsafe { pid != 0 && GetWindowThreadProcessId(hwnd, Some(&mut current)) != 0 && current == pid }
}
/// Some app has a window on screen (not minimized).
pub(crate) fn any_open_window() -> bool {
    windows().is_ok_and(|all| all.iter().any(|w| !w.minimized && eligible(w.hwnd)))
}
fn eligible(hwnd: HWND) -> bool {
    let mut cloaked = 0u32;
    // SAFETY: borrowed top-level HWND and size-matched cloak attribute.
    unsafe {
        let ex = GetWindowLongW(hwnd, GWL_EXSTYLE) as u32;
        hwnd != GetShellWindow()
            && ex & WS_EX_NOACTIVATE.0 == 0
            && (ex & WS_EX_APPWINDOW.0 != 0 || GetWindow(hwnd, GW_OWNER).is_err())
            && GetWindowTextLengthW(hwnd) > 0
            && DwmGetWindowAttribute(
                hwnd,
                DWMWA_CLOAKED,
                (&raw mut cloaked).cast(),
                size_of::<u32>() as u32,
            )
            .is_ok()
            && cloaked == 0
    }
}

#[test]
#[ignore = "read-only count of real Chrome profile labels and badges"]
fn installed_profile_check() -> Result<()> {
    use windows::Win32::System::Com::{COINIT_MULTITHREADED, CoInitializeEx, CoUninitialize};
    assert!(!super::game_holds_screen());
    // SAFETY: balance the successful initialization on this test thread.
    unsafe {
        CoInitializeEx(None, COINIT_MULTITHREADED).ok()?;
    }
    let result = Tracker::default().scan(false);
    let mut profiles = std::collections::HashSet::new();
    let mut labels = std::collections::HashSet::new();
    let mut badges = 0;
    let mut count = 0;
    if let Ok(items) = &result {
        for w in items {
            if !std::path::Path::new(&w.path)
                .file_name()
                .is_some_and(|v| v.eq_ignore_ascii_case("chrome.exe"))
            {
                continue;
            }
            count += 1;
            if w.chrome_profile_id().is_some()
                && profiles.insert(w.identity())
                && let Some((name, icon)) = w.chrome_profile()
            {
                if name != "Google Chrome" {
                    labels.insert(name);
                }
                badges += usize::from(icon.is_some());
            }
        }
    }
    // SAFETY: no references to a property store escape chrome_profile.
    unsafe {
        CoUninitialize();
    }
    result?;
    println!(
        "windows={count} profiles={} unique_labels={} icons={badges}",
        profiles.len(),
        labels.len()
    );
    assert!(!labels.is_empty() && badges > 0);
    Ok(())
}

#[derive(Default)]
pub struct Tracker {
    seen: HashMap<isize, (Instant, AppWindow)>,
    /// What the last full read saw; `None` while the next one may read more of the same windows.
    last: Option<Vec<Sight>>,
}
/// All a slot takes from a window without opening its process: handle, process, minimised, front.
type Sight = (isize, u32, bool, bool);
/// An app may name its window (its taskbar id) a moment after it shows, with no event.
const SETTLED: Duration = Duration::from_secs(4);
/// The windows that can have a place in the Dock, front to back.
fn listed(include_self: bool) -> Result<Vec<Window>> {
    let mut all = windows()?;
    all.retain(|w| include_self == (w.pid == std::process::id()) && eligible(w.hwnd));
    Ok(all)
}
fn sights(all: &[Window]) -> Vec<Sight> {
    // SAFETY: borrowed foreground HWND used only for comparison.
    let fg = unsafe { GetForegroundWindow() };
    (all.iter())
        .map(|w| (w.hwnd.0 as isize, w.pid, w.minimized, w.hwnd == fg))
        .collect()
}
impl Tracker {
    /// The cheap look before `snapshot`: the same windows in the same order and state as at the
    /// last one, the same one in front, and every app put away in the tray still there.
    pub fn unchanged(&self) -> bool {
        let Some(last) = &self.last else { return false };
        // SAFETY: read-only visibility query on the last known handle.
        let away = |id: isize| unsafe { !IsWindowVisible(HWND(id as _)).as_bool() };
        (self.seen.iter())
            .all(|(&id, (_, app))| !app.tucked || (matches_pid(HWND(id as _), app.pid) && away(id)))
            && listed(false).is_ok_and(|now| sights(&now) == *last)
    }
    /// Call on a COM worker after WindowEvents changes, never per animation frame.
    pub fn snapshot(&mut self) -> Result<Vec<Group>> {
        self.scan(false).map(groups)
    }
    fn scan(&mut self, include_self: bool) -> Result<Vec<AppWindow>> {
        let mut result = Vec::new();
        let mut paths = HashMap::new();
        let mut visible = std::collections::HashSet::new();
        let mut hidden = Vec::new();
        let now = Instant::now();
        self.last = None;
        let all = listed(include_self)?;
        let sights = sights(&all);
        for (w, &(.., foreground)) in all.into_iter().zip(&sights) {
            let Some(path) = paths
                .entry(w.pid)
                .or_insert_with(|| process_file(w.pid).ok())
            else {
                continue;
            };
            let id = w.hwnd.0 as isize;
            let app = AppWindow {
                id,
                pid: w.pid,
                path: path.clone(),
                aumid: app_id(w.hwnd),
                minimized: w.minimized,
                foreground,
                tucked: false,
            };
            if !matches_pid(w.hwnd, w.pid) {
                continue;
            }
            let entry = self.seen.entry(id).or_insert_with(|| (now, app.clone()));
            if entry.1.pid != app.pid || entry.1.tucked {
                entry.0 = now
            }
            entry.1 = app.clone();
            visible.insert(id);
            result.push(app);
        }
        self.seen.retain(|&id, (start, app)| {
            if visible.contains(&id) {
                return true;
            }
            let hwnd = HWND(id as _);

            if (!app.tucked && now.duration_since(*start) < SETTLED)
                || !matches_pid(hwnd, app.pid)
                // SAFETY: read-only visibility query on the last known handle.
                || unsafe { IsWindowVisible(hwnd).as_bool() }
            {
                return false;
            }
            if !app.tucked {
                *start = now;
            }
            app.tucked = true;
            app.minimized = true;
            app.foreground = false;
            hidden.push((*start, app.clone()));
            true
        });
        let settled = |(start, _): &(Instant, AppWindow)| now.duration_since(*start) >= SETTLED;
        self.last = self.seen.values().all(settled).then_some(sights);
        hidden.sort_by_key(|(time, w)| (std::cmp::Reverse(*time), w.id));
        result.extend(hidden.into_iter().map(|(_, w)| w));
        Ok(result)
    }
}

/// A window event that changes no slot costs a look at the handles, never another full read.
#[test]
fn the_same_windows_are_not_read_again() -> Result<()> {
    let mut t = Tracker::default();
    assert!(!t.unchanged(), "nothing read yet");
    // (the desktop may change between two looks while this runs)
    let held = (0..20).any(|_| {
        let _ = t.scan(false);
        for (start, _) in t.seen.values_mut() {
            *start = start.checked_sub(SETTLED).unwrap_or(*start);
        }
        t.scan(false).is_ok() && t.unchanged()
    });
    assert!(held, "the same windows were read again");
    // A window more, one gone, one minimised, another in front, another order: all differ.
    let last = t.last.clone().unwrap_or_default();
    t.last.get_or_insert_default().push((1, 1, false, false));
    assert!(!t.unchanged());
    // An app in the tray that ended: no window on the list changes, its dot must still go.
    let gone = |tucked| AppWindow {
        id: 1,
        pid: 1,
        path: String::new(),
        aumid: None,
        minimized: true,
        foreground: false,
        tucked,
    };
    t.last = Some(last);
    t.seen.insert(1, (Instant::now(), gone(true)));
    assert!(!t.unchanged());
    // A window that just came is read again on the next event: it may only now have its name.
    let mut young = Tracker::default();
    young.scan(false)?;
    assert!(young.seen.is_empty() || !young.unchanged());
    Ok(())
}
/// A sign-in launch can start hidden, before the tracker ever sees the main window.
pub fn pin_window(path: &str) -> Result<Option<AppWindow>> {
    let pids = image_pids(path)?;
    if pids.is_empty() {
        return Ok(None);
    }
    let mut hidden = None;
    // SAFETY: bounded read-only walk, process and image revalidated at use.
    unsafe {
        let mut h = GetTopWindow(None).ok();
        for _ in 0..2048 {
            let Some(hwnd) = h else { break };
            h = GetWindow(hwnd, GW_HWNDNEXT).ok();
            let mut pid = 0;
            if GetWindowThreadProcessId(hwnd, Some(&mut pid)) == 0
                || !pids.contains(&pid)
                || GetWindow(hwnd, GW_OWNER).is_ok()
                || GetWindowLongW(hwnd, GWL_EXSTYLE) as u32
                    & (WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE).0
                    != 0
                || GetWindowTextLengthW(hwnd) == 0
            {
                continue;
            }
            let tucked = !IsWindowVisible(hwnd).as_bool();
            let mut bounds = RECT::default();
            if tucked
                && (GetWindowRect(hwnd, &mut bounds).is_err()
                    || bounds.right - bounds.left < 80
                    || bounds.bottom - bounds.top < 40)
            {
                continue;
            }
            if !tucked && !eligible(hwnd) {
                continue;
            }
            let Ok(image) = process_file(pid) else {
                continue;
            };
            if image.to_lowercase() != path.replace('/', "\\").to_lowercase() {
                continue;
            }
            let app = AppWindow {
                id: hwnd.0 as isize,
                pid,
                path: image,
                aumid: None,
                minimized: IsIconic(hwnd).as_bool(),
                foreground: GetForegroundWindow() == hwnd,
                tucked,
            };
            if !tucked {
                return Ok(Some(app));
            }
            hidden.get_or_insert(app);
        }
    }
    Ok(hidden)
}
fn restore_bounds(normal: RECT, screen: RECT, work: RECT, maximized: bool) -> RECT {
    if maximized {
        return work;
    }
    let (x, y) = (work.left - screen.left, work.top - screen.top);
    RECT {
        left: normal.left + x,
        top: normal.top + y,
        right: normal.right + x,
        bottom: normal.bottom + y,
    }
}
pub(crate) fn source_bounds(h: HWND) -> Result<RECT> {
    use windows::Win32::Graphics::Gdi::*;
    // SAFETY: borrowed window and monitor, sized output structures.
    unsafe {
        if !IsIconic(h).as_bool() {
            let mut r = RECT::default();
            GetWindowRect(h, &mut r)?;
            return Ok(r);
        }
        let mut placement = WINDOWPLACEMENT {
            length: size_of::<WINDOWPLACEMENT>() as u32,
            ..Default::default()
        };
        GetWindowPlacement(h, &mut placement)?;
        let mut info = MONITORINFO {
            cbSize: size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        GetMonitorInfoW(MonitorFromWindow(h, MONITOR_DEFAULTTONEAREST), &mut info).ok()?;
        Ok(restore_bounds(
            placement.rcNormalPosition,
            info.rcMonitor,
            info.rcWork,
            placement.flags.contains(WPF_RESTORETOMAXIMIZED),
        ))
    }
}
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Command {
    Close,
    Minimize,
    Restore,
}
impl AppWindow {
    fn checked(&self) -> Result<HWND> {
        let h = HWND(self.id as _);
        if !matches_pid(h, self.pid) || process_file(self.pid)? != self.path {
            return Err(E_INVALIDARG.into());
        }
        Ok(h)
    }
    /// The window's title for a preview's label: read when asked, never kept or written.
    pub fn title(&self) -> Option<String> {
        let h = self.checked().ok()?;
        let mut buf = [0u16; 256];
        // SAFETY: reads the stored caption without messaging the window, so a hung app
        // never stalls the caller.
        let n = unsafe { InternalGetWindowText(h, &mut buf) };
        clean_title(&String::from_utf16_lossy(&buf[..n.max(0) as usize]))
    }
    pub fn hidden(&self) -> Result<bool> {
        let h = self.checked()?;
        // SAFETY: this is a read of a validated borrowed handle.
        Ok(unsafe { !IsWindowVisible(h).as_bool() })
    }
    pub fn perform(&self, cmd: Command) -> Result<()> {
        let h = self.checked()?;
        // SAFETY: scalar system commands only, with no borrowed message data.
        // Foreground policy is left entirely to Windows.
        unsafe {
            if cmd == Command::Restore && self.tucked {
                if !IsWindowVisible(h).as_bool() {
                    ShowWindowAsync(
                        h,
                        if IsIconic(h).as_bool() {
                            SW_RESTORE
                        } else {
                            SW_SHOW
                        },
                    )
                    .ok()?;
                }
                let _ = SetForegroundWindow(h);
                return Ok(());
            }
            let command = match cmd {
                Command::Close => SC_CLOSE,
                Command::Minimize => SC_MINIMIZE,
                Command::Restore => SC_RESTORE,
            };
            if cmd != Command::Restore || !IsWindowVisible(h).as_bool() || IsIconic(h).as_bool() {
                PostMessageW(Some(h), WM_SYSCOMMAND, WPARAM(command as usize), LPARAM(0))?;
            }
            if cmd == Command::Restore && IsWindowVisible(h).as_bool() {
                let _ = SetForegroundWindow(h);
            }
        }
        Ok(())
    }
}
/// Only explicit pins are eligible for a new launch. No command-line arguments.
static FLASHED: std::sync::Mutex<Vec<isize>> = std::sync::Mutex::new(Vec::new());
type Notify = Box<dyn Fn() + Send + Sync>;
/// The newest caller's wake: a Dock restarted on a new thread takes over from the dead one.
static NOTIFY: std::sync::Mutex<Option<Notify>> = std::sync::Mutex::new(None);
static SHELLHOOK: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
/// Window handles that flashed for attention since the last call (the Dock bounces them).
pub fn take_flashed() -> Vec<isize> {
    std::mem::take(&mut *FLASHED.lock().unwrap_or_else(|e| e.into_inner()))
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum News {
    Flash,
    Gone,
}
/// What a shell-hook code means to the Dock.
fn shell_news(code: usize) -> Option<News> {
    match code {
        // HSHELL_FLASH = HSHELL_REDRAW | HSHELL_HIGHBIT.
        0x8006 => Some(News::Flash),
        HSHELL_WINDOWDESTROYED => Some(News::Gone),
        _ => None,
    }
}
const HSHELL_WINDOWDESTROYED: usize = 2;
/// Listen for taskbar flashes (FlashWindowEx) and windows that go away with their app (one
/// that is ended sends no window event); `wake` of the latest call runs after each. One
/// listening thread per process.
pub fn watch_attention(wake: impl Fn() + Send + Sync + 'static) {
    let old = NOTIFY
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .replace(Box::new(wake));
    if old.is_some() {
        return;
    }
    unsafe extern "system" fn hook(h: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
        use std::sync::atomic::Ordering::Relaxed;
        let news = if msg != 0 && msg == SHELLHOOK.load(Relaxed) {
            shell_news(w.0)
        } else {
            (msg == WM_TIMER).then_some(News::Gone)
        };
        if let Some(news) = news {
            // SAFETY: a one-shot timer on this thread's own hidden window. The shell tells of a
            // window just before it is gone, so the Dock looks once more after it.
            unsafe {
                if news == News::Flash {
                    FLASHED.lock().unwrap_or_else(|e| e.into_inner()).push(l.0);
                } else {
                    super::CHANGES.fetch_add(1, Relaxed);
                    if msg == WM_TIMER {
                        let _ = KillTimer(Some(h), 1);
                    } else {
                        SetTimer(Some(h), 1, 150, None);
                    }
                }
            }
            if let Some(wake) = NOTIFY.lock().unwrap_or_else(|e| e.into_inner()).as_ref() {
                wake()
            }
            return LRESULT(0);
        }
        // SAFETY: default handling for this thread's own hidden window.
        unsafe { DefWindowProcW(h, msg, w, l) }
    }
    crate::named("dock-attention", || {
        // SAFETY: a hidden, never-shown window owned and pumped by this thread only.
        unsafe {
            let class = windows::core::w!("GlassV2DockAttention");
            RegisterClassW(&WNDCLASSW {
                lpfnWndProc: Some(hook),
                lpszClassName: class,
                ..Default::default()
            });
            let Ok(window) = CreateWindowExW(
                WINDOW_EX_STYLE(0),
                class,
                None,
                WINDOW_STYLE(0),
                0,
                0,
                0,
                0,
                None,
                None,
                None,
                None,
            ) else {
                return;
            };
            SHELLHOOK.store(
                RegisterWindowMessageW(windows::core::w!("SHELLHOOK")),
                std::sync::atomic::Ordering::Relaxed,
            );
            if !RegisterShellHookWindow(window).as_bool() {
                return;
            }
            let mut msg = MSG::default();
            while GetMessageW(&mut msg, None, 0, 0).as_bool() {
                DispatchMessageW(&msg);
            }
        }
    });
}
pub fn launch(pin: &Identity) -> Result<()> {
    use std::path::{Component, Path, Prefix};
    let target = match pin {
        Identity::Exe(file) => {
            let path = Path::new(file);
            if !path.is_absolute()
                || file.contains('\0')
                || !matches!(path.components().next(),Some(Component::Prefix(p)) if matches!(p.kind(),Prefix::Disk(_)))
                || !file.to_ascii_lowercase().ends_with(".exe")
                || !path.is_file()
            {
                return Err(E_INVALIDARG.into());
            }
            file.clone()
        }
        Identity::App(id) => {
            if id.is_empty() || id.contains(['\\', '/', ':', '\0', '"']) {
                return Err(E_INVALIDARG.into());
            }
            format!("shell:AppsFolder\\{id}")
        }
    };
    // SAFETY: the shell borrows a terminated local target only for this call.
    unsafe {
        let code = ShellExecuteW(
            None,
            windows::core::w!("open"),
            &windows::core::HSTRING::from(target),
            None,
            None,
            SW_SHOWNORMAL,
        );
        if code.0 as usize <= 32 {
            return Err(E_FAIL.into());
        }
    }
    Ok(())
}
/// Windows lets us minimise or close this process's windows.
pub fn may_control(pid: u32) -> bool {
    crate::lyrics_server::script::elevated() == Some(true) || normal_access(pid)
}
fn normal_access(pid: u32) -> bool {
    use windows::Win32::{Security::*, System::Threading::*};
    // SAFETY: query-only handles are closed once, including when the token query fails.
    unsafe {
        let Ok(process) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) else {
            return false;
        };
        let mut token = HANDLE::default();
        let opened = OpenProcessToken(process, TOKEN_QUERY, &mut token);
        let _ = CloseHandle(process);
        if opened.is_err() {
            return false;
        }
        let mut elevation = TOKEN_ELEVATION::default();
        let mut len = 0;
        let result = GetTokenInformation(
            token,
            TokenElevation,
            Some((&raw mut elevation).cast()),
            size_of::<TOKEN_ELEVATION>() as u32,
            &mut len,
        );
        let _ = CloseHandle(token);
        result.is_ok() && elevation.TokenIsElevated == 0
    }
}
pub enum Choice {
    Action(usize, Command),
    Fixed(usize),
    /// A jump list item, by index.
    Jump(usize),
    /// New Window / Open.
    Open,
    /// Minimise every window (V1 Hide).
    Hide,
    /// Close every window, each asking to save (V1 Quit).
    Quit,
    /// Options > Keep in Dock (pin or unpin).
    Keep,
    /// Options > Show in Explorer.
    Reveal,
    /// End task opens the existing Force Quit window for confirmation.
    ForceQuit,
    Admin,
}
/// The app part of the menu (V1 Dock.Menu): jump list, New Window/Hide/Quit, Options.
#[derive(Default)]
pub struct AppMenu<'a> {
    pub jump: &'a [jump::JumpItem],
    /// "New Window", "Open" or "" (none).
    pub open: &'a str,
    /// Some(pinned) when Keep in Dock applies.
    pub keep: Option<bool>,
    pub reveal: bool,
    pub admin: bool,
}
/// A menu label: at most 46 chars (V1 `Short`), `&` shown as itself, no tabs or breaks.
fn short(s: &str) -> String {
    let s: String = s.replace(['\t', '\r', '\n'], " ");
    let s = if s.chars().count() > 46 {
        s.chars().take(45).chain(['…']).collect()
    } else {
        s
    };
    s.replace('&', "&&")
}
/// One line, at most 80 chars; None when there is nothing to show.
fn clean_title(raw: &str) -> Option<String> {
    let line: String = raw.split_whitespace().collect::<Vec<_>>().join(" ");
    if line.is_empty() {
        None
    } else if line.chars().count() > 80 {
        Some(line.chars().take(79).chain(['…']).collect())
    } else {
        Some(line)
    }
}
/// Shows `menu` at `pt` and waits: the picked id, 0 for none. The front goes back after.
///
/// # Safety
/// `menu` is live and `owner` is this thread's own window.
unsafe fn track(owner: HWND, menu: HMENU, pt: POINT) -> i32 {
    // SAFETY: the caller's contract; `previous` is checked before it is raised again.
    unsafe {
        let previous = GetForegroundWindow();
        let _ = SetForegroundWindow(owner);
        let selected = TrackPopupMenu(
            menu,
            TPM_RETURNCMD | TPM_NONOTIFY | TPM_RIGHTBUTTON,
            pt.x,
            pt.y,
            None,
            owner,
            None,
        );
        let _ = PostMessageW(Some(owner), WM_NULL, WPARAM(0), LPARAM(0));
        if GetForegroundWindow() == owner && previous != owner && IsWindow(Some(previous)).as_bool()
        {
            let _ = SetForegroundWindow(previous);
        }
        selected.0
    }
}
/// What the Trash tile's right-click menu picked.
#[derive(Debug, PartialEq, Eq)]
pub enum TrashChoice {
    /// [`open_trash`].
    Open,
    /// [`empty_trash`].
    Empty,
    /// Show in Dock, by index (as [`Choice::Fixed`]).
    Fixed(usize),
}
fn append_trash(menu: HMENU, shown: [bool; 6]) -> Result<()> {
    use windows::core::w;
    // SAFETY: the caller's live popup, before tracking.
    unsafe {
        AppendMenuW(menu, MF_STRING, 40, w!("Open"))?;
        AppendMenuW(menu, MF_STRING, 41, w!("Empty Trash…"))?;
        AppendMenuW(menu, MF_SEPARATOR, 0, None)?;
    }
    append_actions(menu, None, 0, false, shown)
}
fn trash_choice(id: i32) -> Option<TrashChoice> {
    match id {
        40 => Some(TrashChoice::Open),
        41 => Some(TrashChoice::Empty),
        10..=15 => Some(TrashChoice::Fixed((id - 10) as usize)),
        _ => None,
    }
}
/// The Trash tile's menu: Open, Empty Trash, then the Dock's list.
pub fn trash_context(owner: HWND, shown: [bool; 6]) -> Result<Option<TrashChoice>> {
    // SAFETY: menu lifetime is scoped to the modal call on the owning UI thread.
    unsafe {
        let mut pid = 0;
        if GetWindowThreadProcessId(owner, Some(&mut pid)) == 0 || pid != std::process::id() {
            return Err(E_INVALIDARG.into());
        }
        dark_menus();
        let menu = CreatePopupMenu()?;
        let result = (|| {
            let mut pt = POINT::default();
            GetCursorPos(&mut pt)?;
            append_trash(menu, shown)?;
            Ok(trash_choice(track(owner, menu, pt)))
        })();
        let _ = DestroyMenu(menu);
        result
    }
}
/// Win32 menus drawn dark, as Explorer's (uxtheme's unnamed SetPreferredAppMode, ordinal 135,
/// ForceDark = 2, then FlushMenuThemes, 136). Once per process; without the exports they stay light.
fn dark_menus() {
    use windows::Win32::System::LibraryLoader::*;
    static ONCE: std::sync::Once = std::sync::Once::new();
    // SAFETY: system exports with the documented-by-use signatures; the module stays loaded.
    ONCE.call_once(|| unsafe {
        let Ok(lib) = LoadLibraryExW(
            windows::core::w!("uxtheme.dll"),
            None,
            LOAD_LIBRARY_SEARCH_SYSTEM32,
        ) else {
            return;
        };
        if let Some(f) = GetProcAddress(lib, windows::core::PCSTR(135 as *const u8)) {
            let set: unsafe extern "system" fn(i32) -> i32 = std::mem::transmute(f);
            set(2);
        }
        if let Some(f) = GetProcAddress(lib, windows::core::PCSTR(136 as *const u8)) {
            let flush: unsafe extern "system" fn() = std::mem::transmute(f);
            flush();
        }
    });
}
/// `hidden`: every window is closed to the tray, where Quit and New Window do nothing.
fn append_actions(
    menu: HMENU,
    app: Option<&AppMenu>,
    count: usize,
    hidden: bool,
    shown: [bool; 6],
) -> Result<()> {
    use windows::core::w;
    // SAFETY: called with the local popup before tracking. The parent owns attached submenus.
    unsafe {
        if let Some(app) = app {
            if !app.open.is_empty() && !(hidden && app.open == "New Window") {
                AppendMenuW(menu, MF_STRING, 20, &windows::core::HSTRING::from(app.open))?;
            }
            if app.admin {
                AppendMenuW(menu, MF_STRING, 26, w!("Run as administrator"))?;
            }
            if count > 1 {
                AppendMenuW(menu, MF_STRING, 21, w!("Minimize all"))?;
                if !hidden {
                    AppendMenuW(menu, MF_STRING, 22, w!("Quit"))?;
                }
            }
            let options = CreatePopupMenu()?;
            if let Some(pinned) = app.keep {
                let check = if pinned { MF_CHECKED } else { MF_UNCHECKED };
                AppendMenuW(options, MF_STRING | check, 23, w!("Keep in Dock"))?;
            }
            if app.reveal {
                AppendMenuW(options, MF_STRING, 24, w!("Show in Explorer"))?;
            }
            if GetMenuItemCount(Some(options)) > 0 {
                // The parent owns the submenu from here (destroyed with it).
                AppendMenuW(menu, MF_POPUP, options.0 as usize, w!("Options"))?;
            } else {
                let _ = DestroyMenu(options);
            }
            if count > 0 {
                AppendMenuW(menu, MF_STRING, 25, w!("End task…"))?;
            }
        } else {
            AppendMenuW(menu, MF_DISABLED | MF_STRING, 0, w!("Show in Dock"))?;
            for (i, title) in [
                w!("Apps"),
                w!("Mission Control"),
                w!("Games"),
                w!("Downloads"),
                w!("Control Center"),
                w!("Trash"),
            ]
            .into_iter()
            .enumerate()
            {
                AppendMenuW(
                    menu,
                    if shown[i] {
                        MF_CHECKED | MF_STRING
                    } else {
                        MF_STRING
                    },
                    10 + i,
                    title,
                )?;
            }
        }
    }
    Ok(())
}
pub fn context(
    owner: HWND,
    targets: &[AppWindow],
    shown: [bool; 6],
    app: Option<&AppMenu>,
) -> Result<Option<Choice>> {
    use windows::core::w;
    // SAFETY: menu lifetime is scoped to the modal call on the owning UI thread.
    unsafe {
        let mut pid = 0;
        if GetWindowThreadProcessId(owner, Some(&mut pid)) == 0 || pid != std::process::id() {
            return Err(E_INVALIDARG.into());
        }
        let elevated = crate::lyrics_server::script::elevated() == Some(true);
        dark_menus();
        let menu = CreatePopupMenu()?;
        let result = (|| {
            let mut pt = POINT::default();
            GetCursorPos(&mut pt)?;
            if let Some(app) = app {
                // Like the taskbar's jump list: recent documents, then the app's tasks.
                for task in [false, true] {
                    let mut rows = app.jump.iter().enumerate().filter(|(_, j)| j.task == task);
                    let Some(first) = rows.next() else { continue };
                    if !task {
                        AppendMenuW(menu, MF_DISABLED | MF_STRING, 0, w!("Recent"))?;
                    }
                    for (i, j) in std::iter::once(first).chain(rows).take(30) {
                        AppendMenuW(
                            menu,
                            MF_STRING,
                            30 + i,
                            &windows::core::HSTRING::from(short(&j.name)),
                        )?;
                    }
                    AppendMenuW(menu, MF_SEPARATOR, 0, None)?;
                }
            }
            for (i, target) in targets.iter().enumerate() {
                let Ok(hwnd) = target.checked() else { continue };
                let flags = if elevated || normal_access(target.pid) {
                    MF_STRING
                } else {
                    MF_STRING | MF_GRAYED
                };
                if targets.len() > 1 {
                    let mut buf = [0u16; 96];
                    let len = GetWindowTextW(hwnd, &mut buf) as usize;
                    let title = String::from_utf16_lossy(&buf[..len])
                        .replace('&', "&&")
                        .replace(['\t', '\r', '\n'], " ");
                    let header = windows::core::HSTRING::from(format!("{}. {title}", i + 1));
                    AppendMenuW(menu, MF_DISABLED | MF_STRING, 0, &header)?;
                }
                AppendMenuW(
                    menu,
                    flags,
                    100 + i * 2,
                    if target.minimized || target.tucked {
                        w!("Restore")
                    } else {
                        w!("Minimize")
                    },
                )?;
                if !target.tucked {
                    AppendMenuW(
                        menu,
                        flags,
                        101 + i * 2,
                        if targets.len() == 1 {
                            w!("Quit")
                        } else {
                            w!("Close window")
                        },
                    )?;
                }
                AppendMenuW(menu, MF_SEPARATOR, 0, None)?;
            }
            let hidden = !targets.is_empty() && targets.iter().all(|t| t.tucked);
            append_actions(menu, app, targets.len(), hidden, shown)?;
            let selected = track(owner, menu, pt);
            Ok(match selected {
                id if id >= 100 => {
                    let i = (id as usize - 100) / 2;
                    targets.get(i).map(|target| {
                        Choice::Action(
                            i,
                            if id % 2 == 1 {
                                Command::Close
                            } else if target.minimized || target.tucked {
                                Command::Restore
                            } else {
                                Command::Minimize
                            },
                        )
                    })
                }
                id @ 10..=15 => Some(Choice::Fixed((id - 10) as usize)),
                20 => Some(Choice::Open),
                21 => Some(Choice::Hide),
                22 => Some(Choice::Quit),
                23 => Some(Choice::Keep),
                24 => Some(Choice::Reveal),
                25 => Some(Choice::ForceQuit),
                26 => Some(Choice::Admin),
                id @ 30..=99 => Some(Choice::Jump(id as usize - 30)),
                _ => None,
            })
        })();
        let _ = DestroyMenu(menu);
        result
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn task_actions_exclude_dock_preferences() -> Result<()> {
        // SAFETY: these menus are created and destroyed on this thread and never displayed.
        unsafe {
            for (app, count, expected) in [
                (
                    Some(AppMenu {
                        open: "Open",
                        ..Default::default()
                    }),
                    0,
                    vec![20],
                ),
                (
                    Some(AppMenu {
                        admin: true,
                        ..Default::default()
                    }),
                    1,
                    vec![26, 25],
                ),
                (Some(AppMenu::default()), 1, vec![25]),
                (Some(AppMenu::default()), 2, vec![21, 22, 25]),
                (None, 0, vec![0, 10, 11, 12, 13, 14, 15]),
            ] {
                let menu = CreatePopupMenu()?;
                append_actions(menu, app.as_ref(), count, false, [true; 6])?;
                let items: Vec<_> = (0..GetMenuItemCount(Some(menu)))
                    .map(|i| GetMenuItemID(menu, i))
                    .collect();
                DestroyMenu(menu)?;
                assert_eq!(items, expected);
            }
        }
        Ok(())
    }
    #[test]
    fn a_tray_hidden_app_has_no_quit_or_new_window() -> Result<()> {
        // SAFETY: created and destroyed on this thread, never displayed.
        unsafe {
            for (open, expected) in [("New Window", vec![21, 25]), ("Open", vec![20, 21, 25])] {
                let app = AppMenu {
                    open,
                    ..Default::default()
                };
                let menu = CreatePopupMenu()?;
                append_actions(menu, Some(&app), 2, true, [true; 6])?;
                let items: Vec<_> = (0..GetMenuItemCount(Some(menu)))
                    .map(|i| GetMenuItemID(menu, i))
                    .collect();
                DestroyMenu(menu)?;
                assert_eq!(items, expected);
            }
        }
        Ok(())
    }
    #[test]
    fn the_trash_menu_opens_empties_and_keeps_the_dock_list() -> Result<()> {
        // SAFETY: created and destroyed on this thread, never displayed.
        unsafe {
            let menu = CreatePopupMenu()?;
            append_trash(menu, [true; 6])?;
            let items: Vec<_> = (0..GetMenuItemCount(Some(menu)))
                .map(|i| GetMenuItemID(menu, i))
                .collect();
            DestroyMenu(menu)?;
            // (0: the separator, then the disabled "Show in Dock" header)
            assert_eq!(items, [40, 41, 0, 0, 10, 11, 12, 13, 14, 15]);
        }
        assert_eq!(trash_choice(40), Some(TrashChoice::Open));
        assert_eq!(trash_choice(41), Some(TrashChoice::Empty));
        assert_eq!(trash_choice(15), Some(TrashChoice::Fixed(5)));
        assert_eq!(trash_choice(0), None);
        Ok(())
    }
    #[test]
    fn preview_titles_are_one_clipped_line() {
        assert_eq!(
            clean_title(" Notes\r\n- draft\t"),
            Some("Notes - draft".into())
        );
        assert_eq!(clean_title(" \t"), None);
        let long = clean_title(&"x".repeat(200)).unwrap_or_default();
        assert_eq!(long.chars().count(), 80);
        assert!(long.ends_with('…'));
    }
    #[test]
    fn menu_labels_are_short_and_literal() {
        assert_eq!(short("Tom & Jerry\tnotes"), "Tom && Jerry notes");
        let long = "x".repeat(60);
        assert_eq!(short(&long).chars().count(), 46);
        assert!(short(&long).ends_with('…'));
    }
    #[test]
    fn exact_image_and_menu_access() {
        let exe = std::env::current_exe().expect("process query");
        assert!(
            image_pids(&exe.to_string_lossy().replace('\\', "/"))
                .expect("process query")
                .contains(&std::process::id())
        );
        assert!(
            image_pids(&format!("{}.missing", exe.display()))
                .expect("process query")
                .is_empty()
        );
        assert!(!normal_access(0));
        assert_eq!(
            normal_access(std::process::id()),
            crate::lyrics_server::script::elevated() == Some(false)
        );
    }
    #[test]
    fn restore_work_area_and_packaged_profiles() {
        let normal = RECT {
            left: 10,
            top: 20,
            right: 510,
            bottom: 420,
        };
        let screen = RECT {
            left: -1280,
            top: 0,
            right: 0,
            bottom: 800,
        };
        let work = RECT {
            left: -1240,
            top: 48,
            ..screen
        };
        let moved = restore_bounds(normal, screen, work, false);
        assert_eq!(
            (moved.left, moved.top, moved.right, moved.bottom),
            (50, 68, 550, 468)
        );
        assert_eq!(restore_bounds(normal, screen, work, true), work);
        let packaged = |id, app: &str| AppWindow {
            id,
            pid: 5,
            path: r"C:\Windows\System32\ApplicationFrameHost.exe".into(),
            aumid: Some(app.into()),
            minimized: false,
            foreground: false,
            tucked: false,
        };
        let windows = groups(vec![
            packaged(1, "Package!One"),
            packaged(2, "Package!Two"),
            packaged(3, "package!one"),
        ]);
        assert_eq!(windows.len(), 2);
        assert_eq!(windows[0].windows.len(), 2)
    }
    #[test]
    fn z_order_profiles_minimized_and_tray() {
        let make = |id, path: &str, app: Option<&str>, tucked| AppWindow {
            id,
            pid: 1,
            path: path.into(),
            aumid: app.map(String::from),
            minimized: id == 2 || tucked,
            foreground: id == 1,
            tucked,
        };
        let g = groups(vec![
            make(1, "one", Some("a"), false),
            make(2, "two", Some("A"), false),
            make(3, "one", Some("b"), false),
            make(4, "one", None, false),
            make(5, "ONE", Some(""), false),
            make(6, "two", Some("a"), true),
            make(7, "a", None, true),
            make(8, "A", None, true),
        ]);
        assert_eq!(g.len(), 4);
        assert!(g[0].windows[0].foreground && g[0].windows[1].minimized);
        assert_eq!(
            g.iter().map(|g| g.windows.len()).collect::<Vec<_>>(),
            [2, 1, 2, 1]
        );
        assert!(g[3].windows[0].tucked);
        assert!(!matches_pid(HWND::default(), 0));
    }

    #[test]
    #[ignore = "manual quiet session only, disposable offscreen fixture"]
    fn disposable_tracker() -> Result<()> {
        use windows::{Win32::System::Com::*, core::w};
        struct Fixture(HWND);
        impl Drop for Fixture {
            fn drop(&mut self) {
                // SAFETY: test owns this window on this thread.
                unsafe {
                    let _ = DestroyWindow(self.0);
                }
            }
        }
        fn pump(events: &WindowEvents, before: u64) {
            let start = Instant::now();
            while start.elapsed() < Duration::from_secs(1) {
                let mut msg = MSG::default();
                // SAFETY: pump only this test thread's queue.
                unsafe {
                    while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
                        DispatchMessageW(&msg);
                    }
                }
                if events.generation() != before {
                    return;
                }
                std::thread::sleep(Duration::from_millis(5));
            }
            panic!("missing window event")
        }
        assert!(!Fullscreen::default().active(&[])?);
        // SAFETY: isolated test thread, balanced COM lifetime. Only the created window is changed.
        unsafe {
            CoInitializeEx(None, COINIT_MULTITHREADED).ok()?;
            struct Com;
            impl Drop for Com {
                fn drop(&mut self) {
                    // SAFETY: paired with successful initialization on this thread.
                    unsafe { CoUninitialize() }
                }
            }
            let _com = Com;
            let events = WindowEvents::subscribe(0, true)?;
            let before = events.generation();
            let fixture = Fixture(CreateWindowExW(
                WS_EX_APPWINDOW,
                w!("STATIC"),
                w!("fixture"),
                WS_OVERLAPPEDWINDOW,
                -16000,
                -16000,
                160,
                90,
                None,
                None,
                None,
                None,
            )?);
            let h = fixture.0;
            let _ = ShowWindow(h, SW_SHOWNOACTIVATE);
            pump(&events, before);
            let mut tracker = Tracker::default();
            let find = |t: &mut Tracker| -> Result<Option<AppWindow>> {
                Ok(t.scan(true)?.into_iter().find(|w| w.id == h.0 as isize))
            };
            assert!(find(&mut tracker)?.is_some_and(|w| !w.minimized));
            let before = events.generation();
            SetWindowTextW(h, w!("renamed"))?;
            pump(&events, before);
            let before = events.generation();
            let _ = ShowWindow(h, SW_SHOWMINNOACTIVE);
            pump(&events, before);
            assert!(find(&mut tracker)?.is_some_and(|w| w.minimized && !w.tucked));
            tracker.seen.get_mut(&(h.0 as isize)).expect("seen").0 -= Duration::from_secs(5);
            let before = events.generation();
            let _ = ShowWindow(h, SW_HIDE);
            pump(&events, before);
            assert!(find(&mut tracker)?.is_some_and(|w| w.tucked));
            let exe = process_file(std::process::id())?;
            let found = pin_window(&exe)?.expect("hidden main");
            assert!(found.tucked && found.minimized && found.id == h.0 as isize);
            found.perform(Command::Restore)?;
            let until = Instant::now() + Duration::from_secs(1);
            while (!IsWindowVisible(h).as_bool() || IsIconic(h).as_bool()) && Instant::now() < until
            {
                let mut msg = MSG::default();
                while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
                    DispatchMessageW(&msg);
                }
            }
            assert!(!IsIconic(h).as_bool() && IsWindowVisible(h).as_bool());
            let _ = ShowWindow(h, SW_SHOWNOACTIVATE);
            assert!(find(&mut tracker)?.is_some_and(|w| !w.tucked));
            let before = events.generation();
            let mut app = find(&mut tracker)?.expect("fixture");
            app.pid = 0;
            assert!(app.perform(Command::Close).is_err());
            app.pid = std::process::id();
            app.perform(Command::Minimize)?;
            pump(&events, before);
            assert!(IsIconic(h).as_bool());
            let before = events.generation();
            app.perform(Command::Restore)?;
            pump(&events, before);
            assert!(!IsIconic(h).as_bool());
            // The timer is dispatched by this test thread's modal loop. No input is injected.
            unsafe extern "system" fn cancel_menu(_: HWND, _: u32, _: usize, _: u32) {
                // SAFETY: EndMenu is scoped to the calling thread's active menu.
                unsafe {
                    let _ = EndMenu();
                }
            }
            let owner = Fixture(CreateWindowExW(
                WS_EX_TOOLWINDOW,
                w!("STATIC"),
                w!(""),
                WS_POPUP,
                -16000,
                -16000,
                30,
                30,
                None,
                None,
                None,
                None,
            )?);
            let _ = ShowWindow(owner.0, SW_SHOWNOACTIVATE);
            let prior = GetForegroundWindow();
            let timer = SetTimer(Some(h), 1, 140, Some(cancel_menu));
            assert_ne!(timer, 0);
            let began = Instant::now();
            let choice = context(owner.0, &[app.clone(), app.clone()], [true; 6], None);
            if prior == h {
                assert_eq!(GetForegroundWindow(), h)
            }
            drop(owner);
            KillTimer(Some(h), timer)?;
            assert!(choice?.is_none() && began.elapsed() >= Duration::from_millis(100));
            let before = events.generation();
            app.perform(Command::Close)?;
            pump(&events, before);
            assert!(!IsWindow(Some(h)).as_bool());
            std::mem::forget(fixture);

            assert!(find(&mut tracker)?.is_none());
            // This disposable tray class explicitly ignores SC_RESTORE.
            unsafe extern "system" fn tray(h: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
                // SAFETY: only this test class receives its own window procedure.
                unsafe {
                    if msg == WM_SYSCOMMAND {
                        match w.0 as u32 {
                            SC_CLOSE => {
                                let _ = ShowWindow(h, SW_HIDE);
                                return LRESULT(0);
                            }
                            SC_RESTORE => {
                                return LRESULT(0);
                            }
                            _ => {}
                        }
                    }
                    DefWindowProcW(h, msg, w, l)
                }
            }
            let class = w!("GlassV2DisposableTray");
            assert_ne!(
                RegisterClassW(&WNDCLASSW {
                    lpfnWndProc: Some(tray),
                    lpszClassName: class,
                    ..Default::default()
                }),
                0
            );
            let test = Fixture(CreateWindowExW(
                WS_EX_APPWINDOW,
                class,
                w!("fixture"),
                WS_OVERLAPPEDWINDOW,
                -16000,
                -16000,
                160,
                90,
                None,
                None,
                None,
                None,
            )?);
            let _ = ShowWindow(test.0, SW_SHOWNOACTIVATE);
            let mut app = tracker
                .scan(true)?
                .into_iter()
                .find(|w| w.id == test.0.0 as isize)
                .expect("tray");
            tracker.seen.get_mut(&app.id).expect("seen").0 -= Duration::from_secs(5);
            let before = events.generation();
            app.perform(Command::Close)?;
            pump(&events, before);
            app = tracker
                .scan(true)?
                .into_iter()
                .find(|w| w.id == app.id)
                .expect("tucked");
            assert!(app.tucked && app.hidden()?);
            app.perform(Command::Restore)?;
            let started = Instant::now();
            while app.hidden()? && started.elapsed() < Duration::from_secs(1) {
                let mut msg = MSG::default();
                while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
                    DispatchMessageW(&msg);
                }
                std::thread::sleep(Duration::from_millis(5));
            }
            assert!(!app.hidden()?);
            drop(test);
            assert!(pin_window(&exe)?.is_none());
            UnregisterClassW(class, None)?;
        }
        Ok(())
    }
}
/// An app ended from outside sends the window events nothing; the shell hears it go.
#[test]
fn the_shell_reports_windows_that_flash_or_go() {
    assert_eq!(shell_news(0x8006), Some(News::Flash));
    assert_eq!(shell_news(2), Some(News::Gone));
    for other in [1, 4, 5, 6, 0x8004] {
        assert_eq!(shell_news(other), None);
    }
}
/// A restarted Dock runs on a new thread: its wake must replace the dead one's.
#[test]
fn every_call_stores_its_wake_before_the_first_time_check() {
    let source = include_str!("dock.rs");
    let body = &source[source
        .find(concat!("pub fn watch_", "attention("))
        .expect("fn")..];
    let body = &body[..body
        .find(concat!("unsafe extern ", "\"system\""))
        .expect("hook")];
    let stored = body
        .find(concat!(".replace(Box::", "new(wake))"))
        .expect("stored");
    let first = body.find("old.is_some()").expect("first time");
    assert!(stored < first);
    assert!(!source.contains(concat!("Once", "Lock<Notify>")));
}
