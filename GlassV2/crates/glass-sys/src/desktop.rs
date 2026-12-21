pub mod dock;
use std::sync::atomic::{AtomicU64, Ordering};
use windows::{
    Win32::{
        Foundation::*,
        Graphics::Dwm::*,
        UI::{Accessibility::*, Shell::*, WindowsAndMessaging::*},
    },
    core::Result,
};

pub fn work_area() -> Result<RECT> {
    let mut r = RECT::default();
    // SAFETY: read-only SPI operation with writable RECT.
    unsafe {
        SystemParametersInfoW(
            SPI_GETWORKAREA,
            0,
            Some((&raw mut r).cast()),
            SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
        )?;
    }
    Ok(r)
}
pub fn taskbar() -> Option<RECT> {
    let mut data = APPBARDATA {
        cbSize: size_of::<APPBARDATA>() as u32,
        ..Default::default()
    };
    // SAFETY: read-only appbar query with a size-tagged record.
    (unsafe { SHAppBarMessage(ABM_GETTASKBARPOS, &mut data) } != 0).then_some(data.rc)
}
pub struct Window {
    pub hwnd: HWND,
    pub pid: u32,
    pub bounds: RECT,
    pub minimized: bool,
}
fn area(r: RECT) -> bool {
    r.right > r.left && r.bottom > r.top
}
unsafe extern "system" fn visit(hwnd: HWND, data: LPARAM) -> windows::core::BOOL {
    // SAFETY: synchronous EnumWindows call holds the Vec exclusively until completion.
    unsafe {
        let mut bounds = RECT::default();
        let mut pid = 0;
        if IsWindowVisible(hwnd).as_bool()
            && GetWindowLongW(hwnd, GWL_EXSTYLE) as u32 & WS_EX_TOOLWINDOW.0 == 0
            && GetWindowRect(hwnd, &mut bounds).is_ok()
            && area(bounds)
            && GetWindowThreadProcessId(hwnd, Some(&mut pid)) != 0
        {
            (&mut *(data.0 as *mut Vec<Window>)).push(Window {
                hwnd,
                pid,
                bounds,
                minimized: IsIconic(hwnd).as_bool(),
            });
        }
    }
    true.into()
}
pub fn windows() -> Result<Vec<Window>> {
    let mut items = Vec::new();
    // SAFETY: no names or text requested. Vec stays alive for all callbacks.
    unsafe {
        EnumWindows(Some(visit), LPARAM((&raw mut items) as isize))?;
    }
    Ok(items)
}

static MOVEMENT: AtomicU64 = AtomicU64::new(0);
static CHANGES: AtomicU64 = AtomicU64::new(0);
unsafe extern "system" fn changed(
    _: HWINEVENTHOOK,
    event: u32,
    hwnd: HWND,
    object: i32,
    child: i32,
    _: u32,
    _: u32,
) {
    if object != 0 || child != 0 || hwnd.0.is_null() {
        return;
    }
    // SAFETY: borrowed handles only. A destroyed window may already be gone.
    if event != EVENT_OBJECT_DESTROY && unsafe { GetAncestor(hwnd, GA_ROOT) } != hwnd {
        return;
    }
    if event == EVENT_OBJECT_LOCATIONCHANGE {
        MOVEMENT.fetch_add(1, Ordering::Relaxed);
    } else {
        CHANGES.fetch_add(1, Ordering::Relaxed);
    }
}
/// Pump messages on the subscribing thread. Resnapshot on a generation change.
pub struct WindowEvents(Vec<HWINEVENTHOOK>);
impl WindowEvents {
    pub fn watch() -> Result<Self> {
        Self::subscribe(WINEVENT_SKIPOWNPROCESS)
    }
    fn subscribe(flags: u32) -> Result<Self> {
        let mut hooks = Self(Vec::new());
        for (first, last) in [
            (EVENT_OBJECT_CREATE, EVENT_OBJECT_HIDE),
            (EVENT_SYSTEM_FOREGROUND, EVENT_SYSTEM_FOREGROUND),
            (EVENT_SYSTEM_MINIMIZESTART, EVENT_SYSTEM_MINIMIZEEND),
            (EVENT_OBJECT_LOCATIONCHANGE, EVENT_OBJECT_NAMECHANGE),
            (EVENT_OBJECT_CLOAKED, EVENT_OBJECT_UNCLOAKED),
        ] {
            // SAFETY: the read-only callback updates counters. Drop cleans up partial registration.
            let hook = unsafe {
                SetWinEventHook(
                    first,
                    last,
                    None,
                    Some(changed),
                    0,
                    0,
                    WINEVENT_OUTOFCONTEXT | flags,
                )
            };
            if hook.0.is_null() {
                return Err(E_FAIL.into());
            }
            hooks.0.push(hook);
        }
        Ok(hooks)
    }
    pub fn movement(&self) -> u64 {
        MOVEMENT.load(Ordering::Relaxed)
    }
    pub fn generation(&self) -> u64 {
        CHANGES.load(Ordering::Relaxed)
    }
}
impl Drop for WindowEvents {
    fn drop(&mut self) {
        // SAFETY: sole owner, same thread.
        unsafe {
            for hook in self.0.drain(..) {
                let _ = UnhookWinEvent(hook);
            }
        }
    }
}
pub struct Thumbnail(isize, RECT);
impl Thumbnail {
    pub fn new(destination: HWND, source: HWND, rect: RECT) -> Result<Self> {
        if destination == source || !area(rect) {
            return Err(E_INVALIDARG.into());
        }
        // SAFETY: DWM validates both handles. Destination must be process owned.
        unsafe {
            let t = Self(DwmRegisterThumbnail(destination, source)?, rect);
            DwmUpdateThumbnailProperties(
                t.0,
                &DWM_THUMBNAIL_PROPERTIES {
                    dwFlags: DWM_TNP_VISIBLE | DWM_TNP_RECTDESTINATION,
                    rcDestination: rect,
                    fVisible: true.into(),
                    ..Default::default()
                },
            )?;
            Ok(t)
        }
    }
}
impl Thumbnail {
    /// Fade the live preview with its plate (0 clear, 255 opaque); DWM applies it
    /// at its next frame, so call it once per frame (`flush_frame`) while fading.
    pub fn set_opacity(&self, opacity: u8) -> Result<()> {
        // SAFETY: an owned registration; DWM copies the properties.
        unsafe {
            DwmUpdateThumbnailProperties(
                self.0,
                &DWM_THUMBNAIL_PROPERTIES {
                    dwFlags: DWM_TNP_OPACITY,
                    opacity,
                    ..Default::default()
                },
            )
        }
    }
}
impl Thumbnail {
    /// Shrink a registered preview around its fitted centre, never cropping it.
    pub fn fit_fraction(&self, fraction: f32) -> Result<()> {
        let mut rect = self.1;
        let inset = (1. - fraction.clamp(0.5, 1.)) * 0.5;
        let dx = ((rect.right - rect.left) as f32 * inset) as i32;
        let dy = ((rect.bottom - rect.top) as f32 * inset) as i32;
        rect.left += dx;
        rect.right -= dx;
        rect.top += dy;
        rect.bottom -= dy;
        // SAFETY: the registration is owned, and DWM copies the bounds.
        unsafe {
            DwmUpdateThumbnailProperties(
                self.0,
                &DWM_THUMBNAIL_PROPERTIES {
                    dwFlags: DWM_TNP_RECTDESTINATION,
                    rcDestination: rect,
                    ..Default::default()
                },
            )
        }
    }
}
impl Drop for Thumbnail {
    fn drop(&mut self) {
        // SAFETY: one registration per owned thumbnail.
        unsafe {
            let _ = DwmUnregisterThumbnail(self.0);
        }
    }
}
#[test]
fn bounds() {
    assert!(!area(RECT::default()));
    assert!(area(RECT {
        left: -1,
        top: 0,
        right: 0,
        bottom: 1
    }));
}

fn same_name(name: &[u16], wanted: &str) -> bool {
    let end = name.iter().position(|c| *c == 0).unwrap_or(name.len());
    String::from_utf16_lossy(&name[..end]).eq_ignore_ascii_case(wanted)
}

/// A read-only safety check across sessions. Return no process details.
pub fn glass_running() -> Result<bool> {
    process_running("Glass.exe")
}
pub(crate) fn process_running(name: &str) -> Result<bool> {
    process_matches(name, |_| true)
}
pub fn running_image(path: &str) -> bool {
    image_pids(path).is_ok_and(|pids| !pids.is_empty())
}
pub(crate) fn image_pids(path: &str) -> Result<Vec<u32>> {
    let path = path.replace('/', "\\").to_lowercase();
    let mut ids = Vec::new();
    process_matches(path.rsplit('\\').next().ok_or(E_INVALIDARG)?, |pid| {
        if process_file(pid).is_ok_and(|p| p.to_lowercase() == path) {
            ids.push(pid)
        }
        false
    })?;
    Ok(ids)
}
fn process_matches(name: &str, mut accept: impl FnMut(u32) -> bool) -> Result<bool> {
    use windows::Win32::System::Diagnostics::ToolHelp::*;
    // SAFETY: read a process snapshot, initialize its entry size, then close
    // the owned snapshot on both success and error. The filter may query matching images.
    unsafe {
        let snapshot = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0)?;
        let result = (|| {
            let mut entry = PROCESSENTRY32W {
                dwSize: size_of::<PROCESSENTRY32W>() as u32,
                ..Default::default()
            };
            Process32FirstW(snapshot, &mut entry)?;
            loop {
                if same_name(&entry.szExeFile, name) && accept(entry.th32ProcessID) {
                    return Ok(true);
                }
                match Process32NextW(snapshot, &mut entry) {
                    Ok(()) => (),
                    Err(e)
                        if e.code()
                            == windows::core::HRESULT::from_win32(ERROR_NO_MORE_FILES.0) =>
                    {
                        return Ok(false);
                    }
                    Err(e) => return Err(e),
                }
            }
        })();
        CloseHandle(snapshot)?;
        result
    }
}

#[test]
fn glass_basename_is_exact() {
    for (name, expected) in [
        ("GLASS.EXE", true),
        ("Glass.exe\0suffix", true),
        ("GlassV2.exe", false),
        ("OtherGlass.exe", false),
        ("Glass.exe.old", false),
    ] {
        assert_eq!(
            same_name(&name.encode_utf16().collect::<Vec<_>>(), "Glass.exe"),
            expected
        );
    }
}

/// System-wide compositor misses and drops. These do not identify a window.
pub fn frame_counts() -> Result<(u64, u64)> {
    let mut t = DWM_TIMING_INFO {
        cbSize: size_of::<DWM_TIMING_INFO>() as u32,
        ..Default::default()
    };
    // SAFETY: DWM requires a null HWND and a writable size-tagged output.
    unsafe {
        DwmGetCompositionTimingInfo(HWND::default(), &mut t)?;
    }
    Ok((t.cFramesMissed, t.cFramesDropped))
}

/// Fullscreen and letterbox geometry on the containing monitor. The foreground
/// shell and ordinary maximized or captioned windows are filtered by the caller.
fn covers(window: RECT, screen: RECT, frameless: bool) -> bool {
    if !area(window) || !area(screen) {
        return false;
    }
    let l = i64::from(window.left) - i64::from(screen.left);
    let r = i64::from(screen.right) - i64::from(window.right);
    let t = i64::from(window.top) - i64::from(screen.top);
    let b = i64::from(screen.bottom) - i64::from(window.bottom);
    if l <= 0 && r <= 0 && t <= 0 && b <= 0 {
        return true;
    }
    let size = |v: RECT| {
        (i128::from(v.right) - i128::from(v.left)) * (i128::from(v.bottom) - i128::from(v.top))
    };
    if !frameless || size(window) * 4 < size(screen) * 3 {
        return false;
    }
    let fills = |a: i64, b: i64| a.abs() <= 2 && b.abs() <= 2;
    let centered = |a: i64, b: i64| a >= -2 && b >= -2 && (a - b).abs() <= 2;
    (fills(l, r) && (centered(t, b) || (t >= -2 && b.abs() <= 2)))
        || (fills(t, b) && centered(l, r))
}

/// Decoder shared with glass-core for percent-escaped rows in V2 settings.
pub fn decode(text: &str, fields: usize) -> Vec<Vec<String>> {
    fn unescape(s: &str) -> String {
        let mut out = Vec::new();
        let mut bytes = s.as_bytes();
        while let Some((&b, rest)) = bytes.split_first() {
            bytes = rest;
            if b == b'%'
                && let [a, c, tail @ ..] = rest
                && let (Some(h), Some(l)) = ((*a as char).to_digit(16), (*c as char).to_digit(16))
            {
                out.push((16 * h + l) as u8);
                bytes = tail;
                continue;
            }
            out.push(b)
        }
        String::from_utf8(out).unwrap_or_else(|_| s.to_owned())
    }
    text.split('|')
        .filter(|r| !r.is_empty() && r.split(',').count() == fields)
        .map(|r| r.split(',').map(unescape).collect())
        .collect()
}

/// Manual game entries use the same three columns as the bar and games library.
pub fn manual_games(settings: &str) -> Vec<String> {
    let text = crate::quick::value(settings.trim_start_matches('\u{feff}'), "games_manual")
        .unwrap_or_default();
    decode(text, 3)
        .into_iter()
        .filter_map(|row| row.into_iter().next())
        .filter(|name| !name.is_empty())
        .collect()
}

#[test]
fn manual_games_protect_windowed_custom_locations() {
    let games =
        manual_games("\u{feff}games_manual=Demo%2COne.exe,Game,A|Other%7CB.exe,,|invalid|,,\n");
    assert_eq!(games, ["Demo,One.exe", "Other|B.exe"]);
    assert!(game_path("demo,one.EXE", &games));
    assert!(!game_path("Demo.exe", &games));
    assert!(!game_path("Other|B.exe", &manual_games("")));
}

fn game_path(path: &str, manual: &[String]) -> bool {
    let path = path.to_lowercase();
    if path.contains(r"\steamapps\common\wallpaper_engine\")
        || path.contains(r"\epic games\launcher\")
    {
        return false;
    }
    [
        r"\steamapps\common\",
        r"\epic games\",
        r"\xboxgames\",
        r"\games\",
    ]
    .iter()
    .any(|d| path.contains(d))
        || manual
            .iter()
            .any(|p| !p.is_empty() && p.eq_ignore_ascii_case(&path))
}
/// A game, by install folder, owns the foreground (windowed or fullscreen).
pub fn game_foreground() -> bool {
    game_foreground_with(&[])
}
/// Include windowed games explicitly selected by the owner.
pub fn game_foreground_with(manual: &[String]) -> bool {
    let mut pid = 0;
    // SAFETY: borrowed foreground handle, writable pid.
    unsafe { GetWindowThreadProcessId(GetForegroundWindow(), Some(&mut pid)) };
    pid != 0 && process_file(pid).is_ok_and(|name| game_path(&name, manual))
}
/// A screen-capture overlay (Win+Shift+S, Snipping Tool, Lightshot) owns the foreground: the
/// Dock steps aside so it is not drawn over the frozen screen (V1 Widgets.CaptureApp list).
/// Only the full-screen overlay counts, not Snipping Tool's editor window.
pub fn capture_overlay() -> bool {
    use windows::Win32::Graphics::Gdi::*;
    let mut pid = 0;
    let (mut rect, mut monitor) = (
        RECT::default(),
        MONITORINFO {
            cbSize: size_of::<MONITORINFO>() as u32,
            ..Default::default()
        },
    );
    // SAFETY: borrowed foreground handle; writable pid, rect and monitor info.
    let covers = unsafe {
        let fg = GetForegroundWindow();
        GetWindowThreadProcessId(fg, Some(&mut pid));
        GetWindowRect(fg, &mut rect).is_ok()
            && GetMonitorInfoW(
                MonitorFromWindow(fg, MONITOR_DEFAULTTONEAREST),
                &mut monitor,
            )
            .as_bool()
    };
    let m = monitor.rcMonitor;
    (covers
        && pid != 0
        && rect.left <= m.left
        && rect.top <= m.top
        && rect.right >= m.right
        && rect.bottom >= m.bottom
        && process_file(pid).is_ok_and(|path| capture_tool(&path)))
        || sharex_picker()
}
/// ShareX 22.5's region picker (`ShareX.NativeOverlay`) never takes the front: any visible one
/// over the whole primary screen counts as a capture overlay.
fn sharex_picker() -> bool {
    use windows::Win32::Graphics::Gdi::*;
    let mut seen = [(false, RECT::default()); 16];
    let mut count = 0;
    let mut primary = MONITORINFO {
        cbSize: size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    // SAFETY: class lookups and reads of borrowed handles; the monitor info is writable.
    unsafe {
        let mut after = None;
        while let Ok(h) =
            FindWindowExW(None, after, windows::core::w!("ShareX.NativeOverlay"), None)
        {
            let mut r = RECT::default();
            let _ = GetWindowRect(h, &mut r);
            seen[count] = (IsWindowVisible(h).as_bool(), r);
            count += 1;
            after = Some(h);
            if count == seen.len() {
                break;
            }
        }
        if count == 0
            || !GetMonitorInfoW(
                MonitorFromPoint(POINT::default(), MONITOR_DEFAULTTOPRIMARY),
                &mut primary,
            )
            .as_bool()
        {
            return false;
        }
    }
    overlay_covers(&seen[..count], primary.rcMonitor)
}
fn overlay_covers(windows: &[(bool, RECT)], m: RECT) -> bool {
    windows.iter().any(|(visible, r)| {
        *visible && r.left <= m.left && r.top <= m.top && r.right >= m.right && r.bottom >= m.bottom
    })
}
#[test]
fn sharex_picker_over_the_screen() {
    let rect = |left, top, right, bottom| RECT {
        left,
        top,
        right,
        bottom,
    };
    let screen = rect(0, 0, 2880, 1800);
    // Over every screen (the virtual desktop), and only while visible.
    assert!(overlay_covers(
        &[(true, rect(-1920, 0, 2880, 1800))],
        screen
    ));
    assert!(!overlay_covers(&[(false, rect(0, 0, 2880, 1800))], screen));
    // A small or other-screen one is not the picker over the Dock's screen.
    assert!(!overlay_covers(&[(true, rect(0, 0, 800, 600))], screen));
    assert!(!overlay_covers(
        &[(true, rect(2880, 0, 4800, 1080))],
        screen
    ));
    assert!(overlay_covers(
        &[(false, screen), (true, rect(0, 0, 2880, 1800))],
        screen
    ));
    assert!(!overlay_covers(&[], screen));
}
fn capture_tool(path: &str) -> bool {
    let name = path
        .rsplit('\\')
        .next()
        .unwrap_or(path)
        .to_ascii_lowercase();
    [
        "screenclippinghost.exe",
        "snippingtool.exe",
        "screensketch.exe",
        "lightshot.exe",
        "lightshot64.exe",
        // The 22.5 region picker can also be a foreground form instead of NativeOverlay.
        "sharex.exe",
    ]
    .contains(&name.as_str())
}
#[test]
fn capture_tools() {
    assert!(capture_tool(r"C:\Apps\ShareX.EXE"));
    assert!(!capture_tool("NotShareX.exe"));
    assert!(capture_tool(
        r"C:\Windows\SystemApps\ScreenClippingHost.exe"
    ));
    assert!(capture_tool(
        r"C:\Program Files\WindowsApps\Microsoft.ScreenSketch_11\SnippingTool\SnippingTool.exe"
    ));
    assert!(!capture_tool(r"C:\x\chrome.exe") && !capture_tool(""));
}
pub(crate) fn process_file(pid: u32) -> Result<String> {
    use windows::{Win32::System::Threading::*, core::PWSTR};
    let mut name = [0u16; 4096];
    let mut len = name.len() as u32;
    // SAFETY: query-only access to the foreground image, closed before returning.
    unsafe {
        let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid)?;
        let query = QueryFullProcessImageNameW(
            process,
            PROCESS_NAME_WIN32,
            PWSTR(name.as_mut_ptr()),
            &mut len,
        );
        CloseHandle(process)?;
        query?;
    }
    Ok(String::from_utf16_lossy(&name[..len as usize]))
}

/// Windows' own word that something holds the screen: an exclusive-fullscreen D3D game
/// (it can slip past the window test). V1 rule: QUNS_BUSY was seen at a plain desktop and
/// presentation mode can stay on after a slideshow (which the window test catches anyway).
fn shell_holds(state: QUERY_USER_NOTIFICATION_STATE) -> bool {
    state == QUNS_RUNNING_D3D_FULL_SCREEN
}
/// Windows' own screen-sized borderless overlays (Win+V / emoji / touch keyboard host,
/// Start, Search, Alt+Tab, Task View): never a game themselves, so they keep the last answer.
fn shell_overlay(class: &str) -> bool {
    matches!(
        class,
        "Windows.UI.Core.CoreWindow"
            | "XamlExplorerHostIslandWindow"
            | "MultitaskingViewFrame"
            | "TaskSwitcherWnd"
            | "ForegroundStaging"
    )
}
/// The one-shot game gate for a popup nobody asked for (the shared backstop in
/// `Host::show_inactive`). Someone working in one of our own windows is not in a game.
pub fn game_holds_screen() -> bool {
    let mut pid = 0;
    // SAFETY: borrowed foreground handle, writable pid.
    unsafe { GetWindowThreadProcessId(GetForegroundWindow(), Some(&mut pid)) };
    pid != std::process::id() && Fullscreen::default().active(&[]).unwrap_or(false)
}

/// What holds the screen, for the bar (V1 `bar_fullscreen`): over fullscreen video the bar may
/// keep a clock pill; a game, or any other fullscreen app, hides it.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum FullscreenKind {
    #[default]
    None,
    Video,
    Game,
}
/// A browser or video player (V1 MenuBar.VideoFront): its fullscreen is video, not a game.
/// Store apps run under ApplicationFrameHost and are told by their app id.
fn video_app(path: &str, app_id: &str) -> bool {
    let file = path.rsplit('\\').next().unwrap_or("").to_lowercase();
    let name = file.strip_suffix(".exe").unwrap_or(&file);
    if name == "applicationframehost" {
        let id = app_id.to_lowercase();
        return [
            "netflix",
            "zunevideo",
            "media.player",
            "disney",
            "primevideo",
            "amazonvideo",
            "youtube",
            "hulu",
            "plex",
        ]
        .iter()
        .any(|v| id.contains(v));
    }
    [
        "chrome",
        "msedge",
        "firefox",
        "brave",
        "opera",
        "vivaldi",
        "arc",
        "chromium",
        "thorium",
        "vlc",
        "mpc-hc",
        "mpc-hc64",
        "mpc-be",
        "mpc-be64",
        "potplayer",
        "potplayermini",
        "potplayermini64",
        "mpv",
        "kodi",
        "plex",
        "wmplayer",
        "stremio",
        "video.ui",
    ]
    .contains(&name)
}
/// Show one of our own no-activate windows over fullscreen video (the bar's clock pill, V1
/// MenuBar). `Host::show_inactive` stays hidden while anything holds the screen; only a
/// caller that got `FullscreenKind::Video` may use this, never over a game.
pub fn show_over_video(hwnd: HWND) {
    // SAFETY: the caller's own window, shown topmost without activation; a refusal changes nothing.
    let _ = unsafe {
        SetWindowPos(
            hwnd,
            Some(HWND_TOPMOST),
            0,
            0,
            0,
            0,
            SWP_SHOWWINDOW | SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
        )
    };
}

/// The game gate: while it says true nothing of Glass pops up, takes focus, sits on top
/// or animates. One per surface loop; it remembers the last game for overlays.
#[derive(Default)]
pub struct Fullscreen {
    last: Option<HWND>,
    shell: Option<(HWND, std::time::Instant, bool)>,
}
fn primary_top(skip_topmost: bool) -> Option<HWND> {
    use windows::Win32::Graphics::Gdi::*;
    // SAFETY: read-only top-level Z-order walk bounded against changing windows.
    unsafe {
        let primary = MonitorFromPoint(POINT::default(), MONITOR_DEFAULTTOPRIMARY);
        let mut h = GetTopWindow(None).ok()?;
        for _ in 0..512 {
            let ex = GetWindowLongW(h, GWL_EXSTYLE) as u32;
            if IsWindowVisible(h).as_bool()
                && !IsIconic(h).as_bool()
                && ex & (WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_TRANSPARENT).0 == 0
                && (!skip_topmost || ex & WS_EX_TOPMOST.0 == 0)
                && MonitorFromWindow(h, MONITOR_DEFAULTTONULL) == primary
            {
                let mut class = [0u16; 128];
                let n = GetClassNameW(h, &mut class);
                let mut cloak = 0u32;
                if !matches!(
                    String::from_utf16_lossy(&class[..n as usize]).as_str(),
                    "WorkerW" | "Progman" | "Shell_TrayWnd" | "Shell_SecondaryTrayWnd"
                ) && DwmGetWindowAttribute(h, DWMWA_CLOAKED, (&raw mut cloak).cast(), 4).is_ok()
                    && cloak == 0
                {
                    return Some(h);
                }
            }
            h = GetWindow(h, GW_HWNDNEXT).ok()?;
        }
        None
    }
}
impl Fullscreen {
    /// Keep a visible fullscreen window hidden behind transient tool overlays.
    /// Observation only, including when focus is temporarily empty.
    /// Never `Err`: a window that closes mid-check keeps the last answer. (`Result` stays
    /// for callers in crates being edited elsewhere.)
    pub fn active(&mut self, manual: &[String]) -> Result<bool> {
        use windows::Win32::Graphics::Gdi::*;
        // SAFETY: borrowed foreground handle and read-only primary monitor query.
        let (fg, other) = unsafe {
            let fg = GetForegroundWindow();
            (
                fg,
                MonitorFromWindow(fg, MONITOR_DEFAULTTONULL)
                    != MonitorFromPoint(POINT::default(), MONITOR_DEFAULTTOPRIMARY),
            )
        };
        // The foreground may briefly be NULL during an overlay handoff. Detection
        // must never activate a cached HWND (it may now belong to another app).
        if fg.0.is_null() && self.held() {
            return Ok(true);
        }
        // Inspect both bands when focus is elsewhere or in a floating window.
        // SAFETY: borrowed window handles, read-only style queries.
        let floating = |h| unsafe {
            GetWindowLongW(h, GWL_EXSTYLE) as u32
                & (WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE).0
                != 0
        };
        if (other || floating(fg))
            && let Some(top) = primary_top(false)
        {
            if self.check(top, manual) {
                return Ok(true);
            }
            if floating(top)
                && let Some(normal) = primary_top(true)
                && self.check(normal, manual)
            {
                return Ok(true);
            }
        }
        Ok(self.check(fg, manual) || self.shell(fg))
    }
    /// `active`, and whether the holder is fullscreen video or a game. Windows' own
    /// exclusive-fullscreen state with no window seen, or a game folder, is always a game.
    pub fn kind(&mut self, manual: &[String]) -> FullscreenKind {
        if !self.active(manual).unwrap_or(true) {
            return FullscreenKind::None;
        }
        let Some(w) = self.last else {
            return FullscreenKind::Game;
        };
        let mut pid = 0;
        // SAFETY: borrowed handle, writable pid.
        unsafe { GetWindowThreadProcessId(w, Some(&mut pid)) };
        let path = process_file(pid).unwrap_or_default();
        if !game_path(&path, manual) && video_app(&path, &dock::app_id(w).unwrap_or_default()) {
            FullscreenKind::Video
        } else {
            FullscreenKind::Game
        }
    }
    /// The last game window still shows.
    fn held(&self) -> bool {
        // SAFETY: borrowed handle, read-only state queries.
        self.last
            .is_some_and(|w| unsafe { IsWindowVisible(w).as_bool() && !IsIconic(w).as_bool() })
    }
    /// Windows' state costs ~0.2 ms and loops ask on every event: asked again for a new
    /// front window or after 250 ms (V1).
    fn shell(&mut self, fg: HWND) -> bool {
        if let Some((h, at, held)) = self.shell
            && h == fg
            && at.elapsed() < std::time::Duration::from_millis(250)
        {
            return held;
        }
        // SAFETY: read-only shell quiet-state query.
        let held = unsafe { SHQueryUserNotificationState() }.is_ok_and(shell_holds);
        self.shell = Some((fg, std::time::Instant::now(), held));
        held
    }
    fn check(&mut self, fg: HWND, manual: &[String]) -> bool {
        use windows::Win32::Graphics::Gdi::*;
        // SAFETY: candidate handles are borrowed, all outputs are writable.
        unsafe {
            let ex = GetWindowLongW(fg, GWL_EXSTYLE) as u32;
            if fg.0.is_null()
                || ex & (WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_TRANSPARENT).0 != 0
            {
                return self.held();
            }
            let mut class = [0u16; 128];
            let len = GetClassNameW(fg, &mut class);
            let class = String::from_utf16_lossy(&class[..len as usize]);
            if matches!(class.as_str(), "WorkerW" | "Progman" | "Shell_TrayWnd") {
                self.last = None;
                return false;
            }
            if shell_overlay(&class) {
                return self.held();
            }
            let mut pid = 0;
            GetWindowThreadProcessId(fg, Some(&mut pid));
            let style = GetWindowLongW(fg, GWL_STYLE) as u32;
            let borderless = style & WS_CAPTION.0 != WS_CAPTION.0;
            let fixed = style & WS_THICKFRAME.0 == 0;
            let mut rect = RECT::default();
            let mut monitor = MONITORINFO {
                cbSize: size_of::<MONITORINFO>() as u32,
                ..Default::default()
            };
            if !GetMonitorInfoW(
                MonitorFromWindow(fg, MONITOR_DEFAULTTONEAREST),
                &mut monitor,
            )
            .as_bool()
                || GetWindowRect(fg, &mut rect).is_err()
            {
                // The window closed mid-check: keep the last answer.
                return self.held();
            }
            let game = process_file(pid).is_ok_and(|name| game_path(&name, manual));
            let full = borderless
                && (fixed || !IsZoomed(fg).as_bool())
                && covers(rect, monitor.rcMonitor, fixed);
            self.last = (game || full).then_some(fg);
            self.last.is_some()
        }
    }
}
#[test]
fn closed_window_keeps_the_last_answer() {
    // SAFETY: the desktop window always exists; read-only.
    let shown = unsafe { GetDesktopWindow() };
    let mut f = Fullscreen {
        last: Some(shown),
        ..Default::default()
    };
    // A handle that no longer names a window (closed between two queries).
    let gone = HWND(0x7fff_fff0 as *mut _);
    assert!(f.check(gone, &[]));
    assert_eq!(f.last, Some(shown));
    assert!(!Fullscreen::default().check(gone, &[]));
}
#[test]
fn fullscreen_rules() {
    let screen = RECT {
        left: -1920,
        top: 0,
        right: 0,
        bottom: 1200,
    };
    assert!(covers(screen, screen, true));
    let letter = RECT {
        top: 60,
        bottom: 1140,
        ..screen
    };
    assert!(covers(letter, screen, true));
    assert!(!covers(letter, screen, false));
    assert!(covers(RECT { top: 120, ..screen }, screen, true));
    assert!(!covers(RECT { top: 120, ..screen }, screen, false));
    assert!(!covers(RECT { top: 301, ..screen }, screen, true));
    assert!(!covers(
        RECT {
            top: 60,
            bottom: 1197,
            ..screen
        },
        screen,
        true
    ));
    assert!(game_path(r"C:\Games\Demo\app.exe", &[]));
    assert!(!game_path(r"C:\Epic Games\Launcher\app.exe", &[]));
    assert!(game_path("Demo", &["demo".into()]));
}
#[test]
fn shell_states() {
    assert!(
        shell_holds(QUNS_RUNNING_D3D_FULL_SCREEN),
        "exclusive fullscreen game"
    );
    assert!(
        !shell_holds(QUNS_PRESENTATION_MODE),
        "V1: can stay on with no slideshow"
    );
    assert!(!shell_holds(QUNS_BUSY), "reported at a plain desktop");
    assert!(!shell_holds(QUNS_ACCEPTS_NOTIFICATIONS));
    assert!(!shell_holds(QUNS_QUIET_TIME));
}
#[test]
fn shell_answer_is_kept_for_the_same_window() {
    let fg = HWND(7 as _);
    let mut gate = Fullscreen {
        shell: Some((fg, std::time::Instant::now(), true)),
        ..Default::default()
    };
    // A fake held state stands for a running game: no query, no window.
    assert!(gate.shell(fg));
}
#[test]
fn shell_overlays_are_not_games() {
    // TextInputHost's CoreWindow (Win+V, emoji) is borderless and screen-sized: seen live.
    assert!(shell_overlay("Windows.UI.Core.CoreWindow"));
    assert!(shell_overlay("XamlExplorerHostIslandWindow"));
    assert!(!shell_overlay("Chrome_WidgetWin_1") && !shell_overlay("UnrealWindow"));
}
#[test]
fn video_is_not_a_game() {
    assert!(video_app(
        r"C:\Program Files\Google\Chrome\Application\chrome.exe",
        ""
    ));
    assert!(video_app(r"C:\Program Files\VideoLAN\VLC\VLC.EXE", ""));
    assert!(video_app(
        r"C:\Windows\System32\ApplicationFrameHost.exe",
        "4DF9E0F8.Netflix_mcm4njqhnhss8!Netflix.App"
    ));
    assert!(!video_app(
        r"C:\Windows\System32\ApplicationFrameHost.exe",
        "Microsoft.WindowsCalculator"
    ));
    assert!(!video_app(r"C:\Games\Demo\demo.exe", "") && !video_app("", ""));
    assert_eq!(FullscreenKind::default(), FullscreenKind::None);
}
