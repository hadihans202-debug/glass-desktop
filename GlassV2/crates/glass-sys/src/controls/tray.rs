//! Tray icons for the menu bar's "More icons" menu. The shell's host that receives
//! Shell_NotifyIcon (`tray_host.rs`, V1 TrayService.cs) calls [`publish`] with every icon it
//! holds; the menu reads [`icons`] and clicks go back through [`click`] (controls queue, live gate).
use crate::pilot_data::Image;
use std::sync::{
    Arc, Mutex,
    atomic::{AtomicU64, Ordering::Relaxed},
};
use std::time::{Duration, Instant};
use windows::Win32::{
    Foundation::*,
    UI::Input::KeyboardAndMouse::GetDoubleClickTime,
    UI::WindowsAndMessaging::{
        AllowSetForegroundWindow, EnumWindows, GWL_EXSTYLE, GWL_STYLE, GetClassNameW, GetCursorPos,
        GetForegroundWindow, GetWindowLongW, GetWindowThreadProcessId, IsWindow, IsWindowVisible,
        SendNotifyMessageW, WM_CONTEXTMENU, WM_LBUTTONDBLCLK, WM_LBUTTONDOWN, WM_LBUTTONUP,
        WM_RBUTTONDOWN, WM_RBUTTONUP, WM_USER, WS_CAPTION, WS_EX_TOPMOST, WS_POPUP,
    },
};

/// One tray icon as the menu shows it.
#[derive(Clone)]
pub struct Icon {
    /// Stable while the icon lives: its GUID, else "window:id".
    pub key: String,
    pub tip: String,
    /// Full path of the owning app.
    pub exe: String,
    /// Premultiplied BGRA (trimmed to what is drawn, as V1 `Trim`).
    pub image: Option<Image>,
    /// A one-colour icon's inverted copy and mean luminance ([`ink`]).
    pub inverted: Option<(Image, u8)>,
}
impl Icon {
    /// Black one-colour icons turn white on a dark menu, white ones dark on a light one (V1 `Ink`).
    pub fn shown(&self, light: bool) -> Option<&Image> {
        match &self.inverted {
            Some((inv, lum)) if (light && *lum >= 170) || (!light && *lum <= 90) => Some(inv),
            _ => self.image.as_ref(),
        }
    }
}
/// What the host knows about an icon (NOTIFYICONDATA after NIM_ADD/MODIFY/SETVERSION).
#[derive(Clone)]
pub struct Entry {
    pub hwnd: isize,
    pub callback: u32,
    pub id: u32,
    pub version: u32,
    /// NIF_SHOWTIP: the app wants the standard tooltip even at version 4.
    pub show_tip: bool,
    pub pid: u32,
    pub hidden: bool,
    /// The order apps first came, so a restarted app keeps its place.
    pub first: u64,
    pub icon: Icon,
}
type Wake = Arc<dyn Fn() + Send + Sync>;
static ENTRIES: Mutex<Vec<Entry>> = Mutex::new(Vec::new());
static WAKE: Mutex<Option<Wake>> = Mutex::new(None);
static REVISION: AtomicU64 = AtomicU64::new(0);
/// The icon clicked last and where: apps asking where their icon is (Shell_NotifyIconGetRect)
/// get that spot, so their flyouts open by the menu.
static CLICKED: Mutex<Option<(String, POINT)>> = Mutex::new(None);
/// Menu-like windows already up at the last click: one that shows up after it is the icon's menu
/// whatever process owns it (Steam's is steamwebhelper's, Chromium/Electron apps use a child).
static BEFORE: Mutex<Vec<isize>> = Mutex::new(Vec::new());
pub(crate) fn clicked_at(key: &str) -> Option<POINT> {
    CLICKED
        .lock()
        .ok()?
        .as_ref()
        .filter(|c| c.0 == key)
        .map(|c| c.1)
}

/// The bar's wake, called after each [`publish`].
pub fn set_wake(wake: impl Fn() + Send + Sync + 'static) {
    if let Ok(mut w) = WAKE.lock() {
        *w = Some(Arc::new(wake));
    }
}
/// The host's whole current list (any order); the menu updates on the next frame.
pub fn publish(entries: Vec<Entry>) {
    if let Ok(mut list) = ENTRIES.lock() {
        *list = entries;
    }
    REVISION.fetch_add(1, Relaxed);
    if let Ok(w) = WAKE.lock()
        && let Some(w) = w.as_ref()
    {
        w()
    }
}
/// Bumped on every publish; cheap to poll each frame.
pub fn revision() -> u64 {
    REVISION.load(Relaxed)
}
/// What the menu shows: one icon per app (its newest live one) in the place the app first took.
/// Windows' own icons are left out (the bar and Control Center have volume, network and
/// security), except "Safely Remove Hardware" (V1 TrayService.Shown).
pub fn icons() -> Vec<Icon> {
    let live: Vec<Entry> = ENTRIES
        .lock()
        .map(|l| l.iter().filter(|e| alive(e.hwnd)).cloned().collect())
        .unwrap_or_default();
    let mut icons = shown(live, std::process::id());
    // An icon without a tip (Epic) is named after its app.
    for i in icons.iter_mut().filter(|i| i.tip.is_empty()) {
        i.tip = crate::app_names::of_exe(&i.exe).unwrap_or_default();
    }
    icons
}
fn shown(entries: Vec<Entry>, me: u32) -> Vec<Icon> {
    let mut picked: Vec<(String, Entry)> = Vec::new();
    for e in entries {
        if e.hidden || e.icon.image.is_none() || e.pid == me {
            continue;
        }
        let file = std::path::Path::new(&e.icon.exe)
            .file_name()
            .map(|f| f.to_string_lossy().to_lowercase())
            .unwrap_or_default();
        let windows = matches!(
            file.as_str(),
            "" | "explorer.exe" | "securityhealthsystray.exe"
        );
        if windows && !e.icon.tip.to_lowercase().starts_with("safely remove") {
            continue;
        }
        let key = if windows {
            format!("\\{}", e.icon.key)
        } else {
            e.icon.exe.to_lowercase()
        };
        match picked.iter_mut().find(|p| p.0 == key) {
            Some(p) => {
                let first = p.1.first.min(e.first);
                p.1 = Entry { first, ..e };
            }
            None => picked.push((key, e)),
        }
    }
    picked.sort_by_key(|p| p.1.first);
    picked.into_iter().map(|p| p.1.icon).collect()
}
fn alive(hwnd: isize) -> bool {
    // SAFETY: IsWindow accepts any value.
    unsafe { IsWindow(Some(HWND(hwnd as _))).as_bool() }
}
/// The same messages Explorer sends when an icon is clicked, at the pointer. Only an app's own
/// tray message (WM_USER and up, which every real tray icon uses) is ever sent.
pub(super) fn click(key: &str, right: bool) -> windows::core::Result<()> {
    if cfg!(test) {
        return Err(E_ACCESSDENIED.into());
    }
    let e = ENTRIES
        .lock()
        .ok()
        .and_then(|l| l.iter().rev().find(|e| e.icon.key == key).cloned())
        .ok_or(E_INVALIDARG)?;
    if e.callback < WM_USER || !alive(e.hwnd) {
        return Err(E_INVALIDARG.into());
    }
    let mut at = POINT::default();
    // SAFETY: plain calls on a live window of another app; SendNotifyMessage doesn't wait on it.
    unsafe {
        let _ = GetCursorPos(&mut at);
        if let Ok(mut c) = CLICKED.lock() {
            *c = Some((key.to_owned(), at));
        }
        if let Ok(mut b) = BEFORE.lock() {
            *b = menus();
        }
        let _ = AllowSetForegroundWindow(e.pid); // lets the app bring up its window or menu
        let double = LAST.lock().is_ok_and(|mut last| {
            let limit = Duration::from_millis(GetDoubleClickTime().into());
            second(&mut last, key, right, Instant::now(), limit)
        });
        for m in messages(e.version, right, double) {
            let (w, l) = packed(e.version, e.id, m, at);
            SendNotifyMessageW(HWND(e.hwnd as _), e.callback, w, l)?;
        }
    }
    Ok(())
}
/// The pointer came to rest on icon `key` (`enter`) or left it, told as Explorer does: a version
/// 4 app drawing its own card gets NIN_POPUPOPEN / NIN_POPUPCLOSE, the rest a mouse move.
/// Returns true when the app draws its own tip (show none). No enter in a game. Call it after the
/// bar's own tooltip delay.
pub fn hover(key: &str, enter: bool) -> bool {
    if cfg!(test) || refused(enter, crate::desktop::game_holds_screen()) {
        return false;
    }
    let Some(e) = ENTRIES
        .lock()
        .ok()
        .and_then(|l| l.iter().rev().find(|e| e.icon.key == key).cloned())
    else {
        return false;
    };
    if e.callback < WM_USER || !alive(e.hwnd) {
        return false;
    }
    let own = own_tip(e.version, e.show_tip);
    let Some(message) = hover_message(own, enter) else {
        return own;
    };
    let mut at = POINT::default();
    // SAFETY: a live window of another app; SendNotifyMessage does not wait on it.
    unsafe {
        let _ = GetCursorPos(&mut at);
        if enter && let Ok(mut c) = CLICKED.lock() {
            *c = Some((key.to_owned(), at));
        }
        let (w, l) = packed(e.version, e.id, message, at);
        let _ = SendNotifyMessageW(HWND(e.hwnd as _), e.callback, w, l);
    }
    own
}
fn own_tip(version: u32, show_tip: bool) -> bool {
    version >= 4 && !show_tip
}
fn hover_message(own: bool, enter: bool) -> Option<u32> {
    // NIN_POPUPOPEN, NIN_POPUPCLOSE, WM_MOUSEMOVE.
    match (own, enter) {
        (true, true) => Some(WM_USER + 6),
        (true, false) => Some(WM_USER + 7),
        (false, true) => Some(0x200),
        (false, false) => None,
    }
}
#[test]
fn hovering_sends_what_explorer_sends() {
    assert!(own_tip(4, false) && !own_tip(4, true) && !own_tip(3, false));
    assert_eq!(hover_message(true, true), Some(0x406), "NIN_POPUPOPEN");
    assert_eq!(hover_message(true, false), Some(0x407), "NIN_POPUPCLOSE");
    assert_eq!(hover_message(false, true), Some(0x200), "WM_MOUSEMOVE");
    assert_eq!(hover_message(false, false), None);
}
/// The last single left click, to tell a double-click from two clicks.
static LAST: Mutex<Option<(String, Instant)>> = Mutex::new(None);
/// Whether this click is the second of a double-click; a pair is used up by it.
fn second(
    last: &mut Option<(String, Instant)>,
    key: &str,
    right: bool,
    now: Instant,
    limit: Duration,
) -> bool {
    if right {
        *last = None;
        return false;
    }
    let pair = last
        .take()
        .is_some_and(|(k, at)| k == key && now.duration_since(at) <= limit);
    if !pair {
        *last = Some((key.to_owned(), now));
    }
    pair
}
/// The app behind icon `key` answers a click in front: a popup menu (#32768), its flyout, or
/// the hidden window apps bring forward for TrackPopupMenu, or any process's menu-like popup that
/// appeared after the click and is still visible. False once a window with a caption (a pick
/// opened the app) or another app without such a popup has the front: the tray may close then.
pub fn menu_up(key: &str) -> bool {
    let Some(pid) = ENTRIES
        .lock()
        .ok()
        .and_then(|l| l.iter().rev().find(|e| e.icon.key == key).map(|e| e.pid))
    else {
        return false;
    };
    // SAFETY: read-only queries on the foreground window; the class buffer outlives the call.
    unsafe {
        let h = GetForegroundWindow();
        if h.is_invalid() {
            return true; // (between two fronts: the menu is still coming or going)
        }
        let mut class = [0u16; 16];
        let n = GetClassNameW(h, &mut class).max(0) as usize;
        let mut owner = 0;
        GetWindowThreadProcessId(h, Some(&mut owner));
        let captioned = GetWindowLongW(h, GWL_STYLE) as u32 & WS_CAPTION.0 == WS_CAPTION.0;
        let (same_app, visible) = (owner == pid, IsWindowVisible(h).as_bool());
        let appeared = !same_app && !(visible && captioned) && {
            let before = BEFORE.lock().map(|b| b.clone()).unwrap_or_default();
            menus().iter().any(|m| !before.contains(m))
        };
        String::from_utf16_lossy(&class[..n]) == "#32768"
            || holds(same_app, visible, captioned, appeared)
    }
}
fn holds(same_app: bool, visible: bool, captioned: bool, new_menu: bool) -> bool {
    (same_app || new_menu) && !(visible && captioned)
}
#[test]
fn an_icons_menu_or_flyout_holds_the_tray_but_its_window_does_not() {
    assert!(
        holds(true, false, false, false),
        "TrackPopupMenu's hidden owner"
    );
    assert!(holds(true, true, false, false), "a flyout");
    assert!(
        !holds(true, true, true, false),
        "a pick opened the app's window"
    );
    assert!(!holds(false, true, false, false), "another app");
    assert!(holds(false, true, false, true), "a helper process's menu");
    assert!(
        holds(false, false, false, true),
        "a menu up, the front elsewhere"
    );
    assert!(
        !holds(false, true, true, true),
        "another app's window took the front"
    );
}
/// Visible top-level menus (#32768) and caption-less topmost popups of other processes, not
/// tooltips: what an app's tray menu looks like whoever draws it.
fn menus() -> Vec<isize> {
    unsafe extern "system" fn each(h: HWND, out: LPARAM) -> windows::core::BOOL {
        // SAFETY: `out` is the caller's Vec for the length of the enumeration; read-only queries.
        unsafe {
            let (list, me) = &mut *(out.0 as *mut (Vec<isize>, u32));
            let mut pid = 0;
            GetWindowThreadProcessId(h, Some(&mut pid));
            if pid != *me && IsWindowVisible(h).as_bool() {
                let mut class = [0u16; 20];
                let n = GetClassNameW(h, &mut class).max(0) as usize;
                let class = String::from_utf16_lossy(&class[..n]);
                let style = GetWindowLongW(h, GWL_STYLE) as u32;
                let topmost = GetWindowLongW(h, GWL_EXSTYLE) as u32 & WS_EX_TOPMOST.0 != 0;
                if menu_like(&class, style, topmost) {
                    list.push(h.0 as isize);
                }
            }
        }
        true.into()
    }
    let mut out = (Vec::new(), std::process::id());
    // SAFETY: the callback only touches the local pair, which outlives the call.
    let _ = unsafe { EnumWindows(Some(each), LPARAM(&raw mut out as isize)) };
    out.0
}
fn menu_like(class: &str, style: u32, topmost: bool) -> bool {
    class == "#32768"
        || (topmost
            && style & WS_POPUP.0 != 0
            && style & WS_CAPTION.0 != WS_CAPTION.0
            && !class.eq_ignore_ascii_case("tooltips_class32"))
}
#[test]
fn menu_like_windows() {
    let popup = WS_POPUP.0;
    assert!(menu_like("#32768", popup, true));
    assert!(menu_like("SDL_app", popup, true), "Steam's menu");
    assert!(!menu_like("SDL_app", popup, false), "not topmost");
    assert!(
        !menu_like("SDL_app", popup | WS_CAPTION.0, true),
        "a window"
    );
    assert!(!menu_like("tooltips_class32", popup, true), "a tooltip");
}
/// Down, up, then NIN_SELECT / WM_CONTEXTMENU for version 3 and up (as Explorer). The second
/// press of a double-click is WM_LBUTTONDBLCLK and no NIN_SELECT (V1 TrayService.Click: an app
/// opening on NIN_SELECT shut again).
fn messages(version: u32, right: bool, double: bool) -> Vec<u32> {
    if double && !right {
        return vec![WM_LBUTTONDBLCLK, WM_LBUTTONUP];
    }
    let mut m = if right {
        vec![WM_RBUTTONDOWN, WM_RBUTTONUP]
    } else {
        vec![WM_LBUTTONDOWN, WM_LBUTTONUP]
    };
    if version >= 3 {
        m.push(if right { WM_CONTEXTMENU } else { WM_USER });
    }
    m
}
/// Version 4: the point in wParam, message and icon id in lParam; older: id, then message.
fn packed(version: u32, id: u32, msg: u32, at: POINT) -> (WPARAM, LPARAM) {
    if version >= 4 {
        let xy = (at.x as u16 as u32) | ((at.y as u16 as u32) << 16);
        (
            WPARAM(xy as usize),
            LPARAM(((msg & 0xffff) | ((id & 0xffff) << 16)) as isize),
        )
    } else {
        (WPARAM(id as usize), LPARAM(msg as isize))
    }
}
/// For the host: a one-colour icon (≥ 90 % grey pixels) gets an inverted copy and its mean
/// luminance; coloured icons get None.
pub fn ink(img: &Image) -> Option<(Image, u8)> {
    let (mut seen, mut grey, mut sum) = (0u32, 0u32, 0u64);
    for p in img.pixels.as_chunks::<4>().0 {
        let a = u32::from(p[3]);
        if a <= 24 {
            continue;
        }
        let c = |v: u8| (u32::from(v) * 255 / a).min(255);
        let (b, g, r) = (c(p[0]), c(p[1]), c(p[2]));
        seen += 1;
        sum += u64::from((r * 54 + g * 183 + b * 19) >> 8);
        if r.max(g).max(b) - r.min(g).min(b) < 40 {
            grey += 1;
        }
    }
    if seen == 0 || grey * 10 < seen * 9 {
        return None;
    }
    let inverted: Vec<u8> = img
        .pixels
        .as_chunks::<4>()
        .0
        .iter()
        .flat_map(|p| {
            [
                p[3] - p[0].min(p[3]),
                p[3] - p[1].min(p[3]),
                p[3] - p[2].min(p[3]),
                p[3],
            ]
        })
        .collect();
    Some((
        Image {
            width: img.width,
            height: img.height,
            pixels: inverted.into(),
        },
        (sum / u64::from(seen)) as u8,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    fn img(v: u8) -> Image {
        Image {
            width: 1,
            height: 1,
            pixels: vec![v, v, v, 255].into(),
        }
    }
    #[test]
    fn menu_list_rules_and_clicks() {
        let entry = |key: &str, exe: &str, tip: &str, first, hidden| Entry {
            hwnd: 1,
            id: 1,
            callback: WM_USER,
            version: 4,
            show_tip: false,
            pid: 4,
            hidden,
            first,
            icon: Icon {
                key: key.into(),
                tip: tip.into(),
                exe: exe.into(),
                image: Some(img(0)),
                inverted: None,
            },
        };
        let got: Vec<String> = shown(
            vec![
                entry("a1", "C:\\one.exe", "one old", 0, false),
                entry("b", "C:\\two.exe", "two", 1, false),
                entry("a2", "C:\\ONE.exe", "one new", 2, false),
                entry("v", "C:\\Windows\\explorer.exe", "Volume", 3, false),
                entry(
                    "u",
                    "C:\\Windows\\explorer.exe",
                    "Safely Remove Hardware",
                    4,
                    false,
                ),
                entry("h", "C:\\three.exe", "hidden", 5, true),
            ],
            99,
        )
        .into_iter()
        .map(|i| i.tip)
        .collect();
        assert_eq!(got, ["one new", "two", "Safely Remove Hardware"]);
        let (w, l) = packed(4, 7, WM_LBUTTONUP, POINT { x: 2500, y: 12 });
        assert_eq!(
            (w.0, l.0),
            (2500 | (12 << 16), (WM_LBUTTONUP | (7 << 16)) as isize)
        );
        assert_eq!(
            packed(3, 7, WM_RBUTTONUP, POINT::default()),
            (WPARAM(7), LPARAM(WM_RBUTTONUP as isize))
        );
        assert_eq!(
            messages(4, true, false),
            [WM_RBUTTONDOWN, WM_RBUTTONUP, WM_CONTEXTMENU]
        );
        assert_eq!(messages(0, false, false), [WM_LBUTTONDOWN, WM_LBUTTONUP]);
        assert!(click("missing", false).is_err());
    }
    #[test]
    fn a_second_left_click_in_time_is_a_double_click() {
        let (mut last, at, limit) = (None, Instant::now(), Duration::from_millis(500));
        let ms = |n| at + Duration::from_millis(n);
        assert!(!second(&mut last, "a", false, at, limit));
        assert!(second(&mut last, "a", false, ms(200), limit));
        assert!(
            !second(&mut last, "a", false, ms(300), limit),
            "a third click starts over"
        );
        assert!(
            !second(&mut last, "b", false, ms(400), limit),
            "another icon"
        );
        assert!(!second(&mut last, "b", false, ms(1000), limit), "too late");
        assert!(!second(&mut last, "b", true, ms(1100), limit), "right");
        assert!(
            !second(&mut last, "b", false, ms(1200), limit),
            "after a right click"
        );
        assert_eq!(messages(4, false, true), [WM_LBUTTONDBLCLK, WM_LBUTTONUP]);
    }
    #[test]
    fn icon_ink() {
        let black = ink(&img(10)).expect("grey");
        assert!(black.0.pixels[0] > 200 && black.1 < 20);
        let colour = Image {
            width: 1,
            height: 1,
            pixels: vec![230, 90, 20, 255].into(),
        };
        assert!(ink(&colour).is_none());
        let icon = Icon {
            key: String::new(),
            tip: String::new(),
            exe: String::new(),
            image: Some(img(10)),
            inverted: Some(black),
        };
        assert!(icon.shown(false).is_some_and(|i| i.pixels[0] > 200));
        assert!(icon.shown(true).is_some_and(|i| i.pixels[0] == 10));
    }
}
/// A game refuses the enter only: an app's card already up must still be told to close.
fn refused(enter: bool, game: bool) -> bool {
    enter && game
}
#[test]
fn a_hover_leave_is_still_told_in_a_game() {
    assert!(refused(true, true) && !refused(false, true));
    assert!(!refused(true, false) && !refused(false, false));
}
