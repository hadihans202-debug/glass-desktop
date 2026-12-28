//! Mission Control. Window metadata never leaves memory. No captured window bitmaps.
pub mod desktops;
pub mod force;
pub mod moves;
use crate::{
    desktop::dock::{AppWindow, Identity, Tracker},
    pilot_data::{self, Image},
    status,
};
use std::{collections::HashMap, sync::mpsc};
use windows::{
    Win32::{
        Foundation::*,
        Graphics::{Dwm::*, Gdi::*},
        UI::{Input::KeyboardAndMouse::*, WindowsAndMessaging::*},
    },
    core::{Result, w},
};

/// The app window in front, never Glass's own: the foreground if it is another process's (and
/// not the desktop), else the topmost shown app window. Mission Control gives it the front back
/// when it closes without a pick (V1), even when a Glass menu opened it.
pub fn front_app() -> Option<isize> {
    let me = std::process::id();
    // SAFETY: read-only window queries; the cloak value is a local DWORD.
    let app = |h: HWND| unsafe {
        let mut pid = 0;
        let mut cloaked = 0u32;
        let mut class = [0u16; 16];
        let n = GetClassNameW(h, &mut class).max(0) as usize;
        let shell = matches!(
            String::from_utf16_lossy(&class[..n]).as_str(),
            "Progman" | "WorkerW" | "Shell_TrayWnd"
        );
        GetWindowThreadProcessId(h, Some(&mut pid)) != 0
            && pid != me
            && !shell
            && IsWindowVisible(h).as_bool()
            && !IsIconic(h).as_bool()
            && GetWindowLongW(h, GWL_EXSTYLE) as u32 & WS_EX_TOOLWINDOW.0 == 0
            && (DwmGetWindowAttribute(h, DWMWA_CLOAKED, (&raw mut cloaked).cast(), 4).is_err()
                || cloaked == 0)
    };
    // SAFETY: a read of the foreground window.
    let front = unsafe { GetForegroundWindow() };
    if !front.is_invalid() && app(front) {
        return Some(front.0 as isize);
    }
    let all = crate::desktop::windows().ok()?;
    all.iter().find(|w| app(w.hwnd)).map(|w| w.hwnd.0 as isize)
}
/// One of Glass's own windows (this process, or another Glass exe from the same folder) holds
/// the front: a bar menu or panel opened over an app, which is still the one under the bar.
pub fn glass_in_front() -> bool {
    let mut pid = 0;
    // SAFETY: borrowed foreground handle, writable pid.
    unsafe { GetWindowThreadProcessId(GetForegroundWindow(), Some(&mut pid)) };
    let folder = |p: &str| std::path::Path::new(p).parent().map(|d| d.to_path_buf());
    pid != 0
        && (pid == std::process::id()
            || std::env::current_exe().ok().is_some_and(|me| {
                crate::desktop::process_file(pid).is_ok_and(|f| {
                    folder(&f).is_some_and(|d| Some(d) == me.parent().map(Into::into))
                })
            }))
}
/// The file name of the program that holds the front.
pub fn front_exe() -> Option<String> {
    let mut pid = 0;
    // SAFETY: borrowed foreground handle, writable pid.
    unsafe { GetWindowThreadProcessId(GetForegroundWindow(), Some(&mut pid)) };
    let path = crate::desktop::process_file(pid).ok()?;
    Some(
        std::path::Path::new(&path)
            .file_name()?
            .to_string_lossy()
            .into_owned(),
    )
}
/// Gives `app` the front back while `ours` still holds it (Windows allows it then); a front
/// taken by something else meanwhile (a game, a click elsewhere) is left alone.
pub fn refront(ours: isize, app: isize) {
    // SAFETY: plain window calls on handles that may be stale (they then fail harmlessly).
    unsafe {
        if GetForegroundWindow().0 as isize == ours && IsWindow(Some(HWND(app as _))).as_bool() {
            let _ = SetForegroundWindow(HWND(app as _));
        }
    }
}

#[derive(Clone)]
pub struct Source {
    pub app: AppWindow,
    pub name: String,
    pub title: String,
    pub icon: Option<Image>,
    pub interactive: bool,
    pub hung: Option<bool>,
    pub home: [i32; 4],
    pub screen: [i32; 2],
}

fn metadata(app: &AppWindow) -> Option<(String, [i32; 4], [i32; 2])> {
    if app.tucked || app.hidden().ok()? {
        return None;
    }
    let h = HWND(app.id as _);
    let mut bounds = RECT::default();
    let mut info = MONITORINFO {
        cbSize: size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    let mut buf = [0u16; 512];
    // SAFETY: read-only queries after verifying PID, image and visibility, bounded text buffer.
    unsafe {
        GetMonitorInfoW(MonitorFromWindow(h, MONITOR_DEFAULTTONEAREST), &mut info)
            .ok()
            .ok()?;
        if DwmGetWindowAttribute(
            h,
            DWMWA_EXTENDED_FRAME_BOUNDS,
            (&raw mut bounds).cast(),
            size_of::<RECT>() as u32,
        )
        .is_err()
        {
            GetWindowRect(h, &mut bounds).ok()?;
        }
        let n = GetWindowTextW(h, &mut buf) as usize;
        let x = info.rcMonitor.left;
        let y = info.rcMonitor.top;
        Some((
            String::from_utf16_lossy(&buf[..n]),
            [
                bounds.left - x,
                bounds.top - y,
                bounds.right - bounds.left,
                bounds.bottom - bounds.top,
            ],
            [x, y],
        ))
    }
}

/// The program's friendly name: its package or file description, else the file's name.
fn app_name(app: &AppWindow) -> String {
    app.aumid
        .as_deref()
        .and_then(crate::app_names::of_app)
        .or_else(|| crate::app_names::of_exe(&app.path))
        .unwrap_or_else(|| file_name(app))
}
fn file_name(app: &AppWindow) -> String {
    std::path::Path::new(&app.path)
        .file_stem()
        .unwrap_or_default()
        .to_string_lossy()
        .into_owned()
}
/// An open app window for Spotlight. No `Debug`: the title is private.
pub struct Open {
    pub app: AppWindow,
    pub name: String,
    pub title: String,
}
/// Every app window now, front-most app first, never this process's own. Call on a COM worker.
pub fn open_windows() -> Result<Vec<Open>> {
    let groups = Tracker::default().snapshot()?;
    Ok(groups
        .into_iter()
        .flat_map(|g| g.windows)
        .filter_map(|app| {
            let title = metadata(&app)?.0;
            let name = app_name(&app);
            Some(Open { app, name, title })
        })
        .collect())
}

pub struct Worker {
    request: mpsc::SyncSender<()>,
    results: mpsc::Receiver<(Vec<Source>, Option<desktops::Strip>)>,
}
impl Worker {
    pub fn new(wake: impl Fn() + Send + 'static) -> Self {
        Self::start(wake, false)
    }
    pub fn force(wake: impl Fn() + Send + 'static) -> Self {
        Self::start(wake, true)
    }
    fn start(wake: impl Fn() + Send + 'static, force_mode: bool) -> Self {
        let (request, commands) = mpsc::sync_channel(1);
        let (tx, results) = mpsc::sync_channel(1);
        crate::named("mission-windows", move || {
            let Ok(_com) = status::Worker::new() else {
                return;
            };
            let mut tracker = Tracker::default();
            let mut icons = HashMap::new();
            // Friendly names: a first look-up took 600 ms for six windows, while Mission Control
            // stood still. The first list goes out without them.
            let mut labels = HashMap::<Identity, String>::new();
            // Localized package names, reused across polls (a failed lookup retries).
            let mut names = HashMap::<String, String>::new();
            while commands.recv().is_ok() {
                let Ok(groups) = tracker.snapshot() else {
                    continue;
                };
                let mut windows = Vec::new();
                for group in groups {
                    for app in group.windows {
                        let Some((title, home, screen)) = metadata(&app) else {
                            continue;
                        };
                        if home[2] <= 0 || home[3] <= 0 {
                            continue;
                        }
                        let name = labels.get(&group.identity).cloned();
                        let name = name.unwrap_or_else(|| file_name(&app));
                        let icon = icons.get(&group.identity).cloned();
                        let hung = if force_mode {
                            force::status(&app)
                        } else {
                            None
                        };
                        windows.push(Source {
                            interactive: !force_mode && force::interactive(&app),
                            hung,
                            app,
                            name,
                            title,
                            icon,
                            home,
                            screen,
                        });
                    }
                }
                if force_mode {
                    let hosted = force::hosted();
                    names.retain(|k, _| hosted.iter().any(|a| a.aumid.as_deref() == Some(k)));
                    for app in hosted {
                        let name = app
                            .aumid
                            .as_deref()
                            .and_then(|id| {
                                if let Some(n) = names.get(id) {
                                    return Some(n.clone());
                                }
                                let n = force::display_name(id)?;
                                names.insert(id.to_owned(), n.clone());
                                Some(n)
                            })
                            .unwrap_or_else(|| {
                                std::path::Path::new(&app.path)
                                    .file_stem()
                                    .unwrap_or_default()
                                    .to_string_lossy()
                                    .into_owned()
                            });
                        let icon = icons.get(&app.identity()).cloned();
                        windows.retain(|s| s.app.pid != app.pid);
                        windows.push(Source {
                            interactive: false,
                            hung: force::status(&app),
                            app,
                            name,
                            title: String::new(),
                            icon,
                            home: [0; 4],
                            screen: [0; 2],
                        });
                    }
                }
                let strip = if force_mode {
                    None
                } else {
                    desktops::Strip::load()
                };
                // (the hosted apps above bring their own name)
                let unnamed = |s: &Source, labels: &HashMap<_, _>| {
                    s.home != [0; 4] && !labels.contains_key(&s.app.identity())
                };
                let missing = windows
                    .iter()
                    .any(|s| !icons.contains_key(&s.app.identity()) || unnamed(s, &labels));
                if missing {
                    if tx.send((windows.clone(), strip.clone())).is_err() {
                        return;
                    }
                    wake();
                    icons.retain(|k, _| windows.iter().any(|s| &s.app.identity() == k));
                    for s in &mut windows {
                        if unnamed(s, &labels) {
                            s.name = app_name(&s.app);
                            labels.insert(s.app.identity(), s.name.clone());
                        }
                        if s.icon.is_none() {
                            s.icon = icons.get(&s.app.identity()).cloned().or_else(|| {
                                let image = s
                                    .app
                                    .aumid
                                    .as_deref()
                                    .and_then(|id| pilot_data::app_icon(id).ok())
                                    .or_else(|| pilot_data::icon(&s.app.path).ok())?;
                                icons.insert(s.app.identity(), image.clone());
                                Some(image)
                            });
                        }
                    }
                    // Every window of an app, not only the first one read.
                    for s in windows.iter_mut().filter(|s| s.home != [0; 4]) {
                        if let Some(name) = labels.get(&s.app.identity()) {
                            s.name.clone_from(name);
                        }
                    }
                }
                if tx.send((windows, strip)).is_err() {
                    return;
                }
                wake()
            }
        });
        Self { request, results }
    }
    pub fn refresh(&self) {
        let _ = self.request.try_send(());
    }
    pub fn take(&self) -> Option<(Vec<Source>, Option<desktops::Strip>)> {
        self.results.try_iter().last()
    }
    /// Waits `max` at most for the next list: a window that must not open empty.
    pub fn next(&self, max: std::time::Duration) -> Option<Vec<Source>> {
        self.results.recv_timeout(max).ok().map(|r| r.0)
    }
}
#[test]
fn the_next_list_is_waited_for_only_so_long() {
    let (request, _commands) = mpsc::sync_channel(1);
    let (tx, results) = mpsc::sync_channel(1);
    let worker = Worker { request, results };
    let short = std::time::Duration::from_millis(5);
    assert!(worker.next(short).is_none());
    tx.send((Vec::new(), None)).expect("room");
    assert!(worker.next(short).is_some());
}

pub struct Live {
    id: isize,
    owner: isize,
    source: isize,
}
impl Live {
    pub fn register(owner: HWND, source: &AppWindow) -> Result<Self> {
        // A minimised window shows the last picture Windows has of it.
        if source.tucked || source.hidden()? {
            return Err(E_INVALIDARG.into());
        }
        Self::thumbnail(owner, HWND(source.id as _))
    }
    fn thumbnail(owner: HWND, source: HWND) -> Result<Self> {
        // SAFETY: DWM requires the destination to belong to the caller. No capture or redirection.
        let id = unsafe { DwmRegisterThumbnail(owner, source)? };
        Ok(Self {
            id,
            owner: owner.0 as isize,
            source: source.0 as isize,
        })
    }
    /// Draws this picture over every other one of its window: DWM stacks thumbnails in the order
    /// they were registered. The old registration goes only when the new one is in place.
    pub fn raise(&mut self, rect: [i32; 4], opacity: u8) -> Result<()> {
        let new = Self::thumbnail(HWND(self.owner as _), HWND(self.source as _))?;
        new.place(rect, opacity)?;
        *self = new;
        Ok(())
    }
    /// The registration, which `raise` renews (for tests).
    #[doc(hidden)]
    pub fn id(&self) -> isize {
        self.id
    }
    pub fn place(&self, [x, y, w, h]: [i32; 4], opacity: u8) -> Result<()> {
        let props = DWM_THUMBNAIL_PROPERTIES {
            dwFlags: DWM_TNP_VISIBLE | DWM_TNP_RECTDESTINATION | DWM_TNP_OPACITY,
            fVisible: true.into(),
            opacity,
            rcDestination: RECT {
                left: x,
                top: y,
                right: x + w.max(1),
                bottom: y + h.max(1),
            },
            ..Default::default()
        };
        // SAFETY: retained registration and valid by-value geometry.
        unsafe { DwmUpdateThumbnailProperties(self.id, &props) }
    }
}
/// The width and height window `hwnd` has, or gets back when it is restored: the true shape of a
/// minimised one, whose window itself is a stub off screen.
pub fn restore_shape(hwnd: isize) -> Option<[i32; 2]> {
    let r = crate::desktop::dock::source_bounds(HWND(hwnd as _)).ok()?;
    let shape = [r.right - r.left, r.bottom - r.top];
    shape.iter().all(|v| *v > 0).then_some(shape)
}
#[test]
fn a_shape_is_read_only_from_a_window() {
    assert_eq!(restore_shape(0), None);
}
impl Drop for Live {
    fn drop(&mut self) {
        // SAFETY: the unique registration is released once.
        unsafe {
            let _ = DwmUnregisterThumbnail(self.id);
        }
    }
}
unsafe extern "system" fn hotkey_proc(h: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    if msg == WM_HOTKEY {
        // SAFETY: our own message-only window; the flag lives in its user data.
        unsafe { SetWindowLongPtrW(h, GWLP_USERDATA, 1) };
        return LRESULT(0);
    }
    // SAFETY: messages not consumed by this window go to the platform.
    unsafe { DefWindowProcW(h, msg, w, l) }
}
/// One global shortcut, held for as long as this value lives. The owning
/// thread's message pump delivers it; `pressed` reads and clears it.
pub struct Toggle(HWND);
impl Toggle {
    pub fn new() -> Result<Self> {
        Self::key((MOD_CONTROL | MOD_ALT).0, u32::from(VK_UP.0))
    }
    /// Any key with these modifiers (never auto-repeat), e.g. FRIDAY's F13.
    pub fn key(mods: u32, vk: u32) -> Result<Self> {
        // SAFETY: message-only window on the owning thread. The shortcut is
        // registered only for the lifetime of this value.
        unsafe {
            let class = w!("GlassV2.Mission.Toggle");
            let _ = RegisterClassW(&WNDCLASSW {
                lpfnWndProc: Some(hotkey_proc),
                lpszClassName: class,
                ..Default::default()
            });
            let h = CreateWindowExW(
                WINDOW_EX_STYLE::default(),
                class,
                w!(""),
                WINDOW_STYLE::default(),
                0,
                0,
                0,
                0,
                Some(HWND_MESSAGE),
                None,
                None,
                None,
            )?;
            if let Err(e) = RegisterHotKey(Some(h), 1, HOT_KEY_MODIFIERS(mods) | MOD_NOREPEAT, vk) {
                let _ = DestroyWindow(h);
                return Err(e);
            }
            Ok(Self(h))
        }
    }
    pub fn pressed(&self) -> bool {
        // SAFETY: read and clear the flag on our own window, on its thread.
        unsafe { SetWindowLongPtrW(self.0, GWLP_USERDATA, 0) != 0 }
    }
}
impl Drop for Toggle {
    fn drop(&mut self) {
        // SAFETY: exact ID and window created above on this UI thread.
        unsafe {
            let _ = UnregisterHotKey(Some(self.0), 1);
            let _ = DestroyWindow(self.0);
        }
    }
}

impl Live {
    /// Hidden diagnostic windows only. Both endpoints must be owned by this process.
    pub fn synthetic(owner: HWND, source: HWND) -> Result<Self> {
        // SAFETY: no capture. Check both HWNDs before making an in-process DWM registration.
        unsafe {
            for h in [owner, source] {
                let mut pid = 0;
                GetWindowThreadProcessId(h, Some(&mut pid));
                if pid != std::process::id() || IsWindowVisible(h).as_bool() {
                    return Err(E_INVALIDARG.into());
                }
            }
            Self::thumbnail(owner, source)
        }
    }
}
#[test]
fn a_raised_picture_is_registered_anew_and_a_refused_one_keeps_the_old() {
    // Two windows of this test's own, never shown.
    let window = || {
        // SAFETY: a plain system class, destroyed below on this thread.
        unsafe {
            CreateWindowExW(
                WINDOW_EX_STYLE::default(),
                w!("STATIC"),
                w!(""),
                WS_POPUP,
                0,
                0,
                100,
                80,
                None,
                None,
                None,
                None,
            )
        }
        .expect("window")
    };
    let (owner, source) = (window(), window());
    let mut live = Live::synthetic(owner, source).expect("thumbnail");
    let first = live.id();
    live.raise([0, 0, 50, 40], 255).expect("raised");
    let second = live.id();
    assert_ne!(first, second);
    // SAFETY: this test's own window.
    unsafe { DestroyWindow(source) }.expect("gone");
    assert!(live.raise([0, 0, 50, 40], 255).is_err());
    assert_eq!(live.id(), second, "the old picture stays");
    drop(live);
    // SAFETY: this test's own window.
    unsafe { DestroyWindow(owner) }.expect("gone");
}
#[test]
fn the_first_list_waits_for_no_name() {
    let source = include_str!("mission.rs");
    let worker = &source[source.find("fn start(wake").expect("the worker")..];
    let sent = worker.find("tx.send((windows.clone()").expect("first list");
    let named = worker.find("app_name(&s.app)").expect("names");
    assert!(sent < named && !worker[..sent].contains(concat!("app_", "name(")));
}
