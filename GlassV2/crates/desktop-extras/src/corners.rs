//! Hot corners (`corner_tl/tr/bl/br`) and click-wallpaper-to-show-desktop.
//! A short dwell, a cancel when the pointer leaves first, never during games or
//! while a button is held (dragging). Preview runs only report; V1 owns the real ones.
use windows::Win32::{
    Foundation::{HWND, LPARAM, POINT, WPARAM},
    UI::{Input::KeyboardAndMouse::*, WindowsAndMessaging::*},
};

/// Long enough that passing through on the way to the clock or a close button doesn't fire.
pub const DWELL_MS: u64 = 250;
pub const ACTS: [&str; 7] = [
    "off",
    "desktop",
    "mission",
    "apps",
    "nc",
    "lock",
    "screenoff",
];

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Corner {
    TopLeft,
    TopRight,
    BottomLeft,
    BottomRight,
}
impl Corner {
    pub fn key(self) -> &'static str {
        match self {
            Self::TopLeft => "corner_tl",
            Self::TopRight => "corner_tr",
            Self::BottomLeft => "corner_bl",
            Self::BottomRight => "corner_br",
        }
    }
}
/// The corner's action. Preview mode defaults every corner off: V1's corners are live.
pub fn action<'a>(c: Corner, get: impl Fn(&str) -> Option<&'a str>, preview: bool) -> &'a str {
    match get(c.key()) {
        Some(v) if ACTS.contains(&v) && !preview => v,
        _ if preview => "off",
        _ if c == Corner::TopRight => "desktop",
        _ => "off",
    }
}
/// Within 3 px of a side and 3 px of the top or bottom of the screen [l, t, r, b].
pub fn corner_at(p: [i32; 2], r: [i32; 4]) -> Option<Corner> {
    let [x, y] = p;
    let left = (r[0]..r[0] + 3).contains(&x);
    let right = (r[2] - 3..r[2]).contains(&x);
    let top = (r[1]..r[1] + 3).contains(&y);
    let low = (r[3] - 3..r[3]).contains(&y);
    match (top, low, left, right) {
        (true, _, true, _) => Some(Corner::TopLeft),
        (true, _, _, true) => Some(Corner::TopRight),
        (_, true, true, _) => Some(Corner::BottomLeft),
        (_, true, _, true) => Some(Corner::BottomRight),
        _ => None,
    }
}
/// Only corners where the pointer stops: no other monitor continues past either side.
pub fn hot_corner(p: [i32; 2], monitors: &[[i32; 4]]) -> Option<Corner> {
    let inside = |x: i32, y: i32| {
        monitors
            .iter()
            .any(|r| x >= r[0] && x < r[2] && y >= r[1] && y < r[3])
    };
    let r = *monitors
        .iter()
        .find(|m| p[0] >= m[0] && p[0] < m[2] && p[1] >= m[1] && p[1] < m[3])?;
    let c = corner_at(p, r)?;
    let (x, y, dx, dy) = match c {
        Corner::TopLeft => (r[0], r[1], -1, -1),
        Corner::TopRight => (r[2] - 1, r[1], 1, -1),
        Corner::BottomLeft => (r[0], r[3] - 1, -1, 1),
        Corner::BottomRight => (r[2] - 1, r[3] - 1, 1, 1),
    };
    (!inside(x + dx, y) && !inside(x, y + dy)).then_some(c)
}
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Step {
    Idle,
    /// Still dwelling: poll again after this many ms.
    Waiting(u64),
    Fire(Corner),
    /// Left the corner, or a drag/game blocked it, before the dwell ended.
    Cancelled,
}
#[derive(Default)]
pub struct Corners {
    held: Option<(Corner, u64)>,
    done: bool,
}
impl Corners {
    /// `enabled`: the corner has an action. `blocked`: a game, or a mouse button down.
    pub fn tick(
        &mut self,
        now: u64,
        at: Option<Corner>,
        enabled: impl Fn(Corner) -> bool,
        blocked: bool,
    ) -> Step {
        let Some(c) = at.filter(|c| enabled(*c)) else {
            let pending = self.held.is_some() && !self.done;
            *self = Self::default();
            return if pending { Step::Cancelled } else { Step::Idle };
        };
        if self.held.is_none_or(|(h, _)| h != c) {
            *self = Self {
                held: Some((c, now)),
                done: false,
            }
        }
        if self.done {
            return Step::Idle;
        }
        if blocked {
            // Consumed: a drag into the corner never fires on release.
            self.done = true;
            return Step::Cancelled;
        }
        let since = self.held.map_or(now, |h| h.1);
        match now.saturating_sub(since) {
            t if t >= DWELL_MS => {
                self.done = true;
                Step::Fire(c)
            }
            t => Step::Waiting(DWELL_MS - t),
        }
    }
}
/// A plain left click on empty wallpaper: no drag-select, not held, no icon hit.
pub fn wallpaper_click(down: [i32; 2], up: [i32; 2], held_ms: u64, icon_selected: bool) -> bool {
    held_ms <= 1500
        && (down[0] - up[0]).abs() <= 5
        && (down[1] - up[1]).abs() <= 5
        && !icon_selected
}

// ---- live side: polled at 80 ms while the pointer moves, never in a game, no hooks.

pub fn cursor() -> [i32; 2] {
    let mut p = POINT::default();
    // SAFETY: stack output.
    let _ = unsafe { GetCursorPos(&mut p) };
    [p.x, p.y]
}
fn down(key: VIRTUAL_KEY) -> bool {
    // SAFETY: read-only key state.
    unsafe { GetAsyncKeyState(key.0 as i32) as u16 & 0x8000 != 0 }
}
/// Every monitor's rectangle (virtual-screen pixels).
pub fn monitors() -> Vec<[i32; 4]> {
    use windows::Win32::{Foundation::RECT, Graphics::Gdi::*};
    unsafe extern "system" fn add(
        _: HMONITOR,
        _: HDC,
        r: *mut RECT,
        out: LPARAM,
    ) -> windows::core::BOOL {
        // SAFETY: EnumDisplayMonitors passes a valid rect and our Vec for this synchronous call.
        unsafe {
            let r = *r;
            (*(out.0 as *mut Vec<[i32; 4]>)).push([r.left, r.top, r.right, r.bottom]);
        }
        true.into()
    }
    let mut out: Vec<[i32; 4]> = vec![];
    // SAFETY: synchronous enumeration into a local Vec.
    let _ = unsafe { EnumDisplayMonitors(None, None, Some(add), LPARAM(&raw mut out as isize)) };
    if out.is_empty() {
        out.push(screen())
    }
    out
}
// GetLastInputInfo can briefly report a tick ahead of the clock. A negative
// delta then means fresh input, not 49 days of inactivity.
fn idle(now: u32, last: u32) -> bool {
    now.wrapping_sub(last) as i32 > 60_000
}
fn resting() -> bool {
    let mut last = LASTINPUTINFO {
        cbSize: size_of::<LASTINPUTINFO>() as u32,
        ..Default::default()
    };
    // SAFETY: stack output.
    unsafe {
        GetLastInputInfo(&mut last).as_bool()
            && idle(
                windows::Win32::System::SystemInformation::GetTickCount(),
                last.dwTime,
            )
    }
}
pub fn screen() -> [i32; 4] {
    // SAFETY: plain metrics.
    unsafe {
        [
            0,
            0,
            GetSystemMetrics(SM_CXSCREEN),
            GetSystemMetrics(SM_CYSCREEN),
        ]
    }
}
pub fn class(h: HWND) -> String {
    let mut buf = [0u16; 64];
    // SAFETY: bounded buffer.
    let n = unsafe { GetClassNameW(h, &mut buf) };
    String::from_utf16_lossy(&buf[..n.max(0) as usize])
}
/// The top window's class at a screen point.
pub(crate) fn class_under([x, y]: [i32; 2]) -> String {
    // SAFETY: read-only window queries; a null handle yields an empty class.
    class(unsafe { GetAncestor(WindowFromPoint(POINT { x, y }), GA_ROOT) })
}
pub fn desktop_in_front() -> bool {
    // SAFETY: borrowed foreground handle.
    let fg = unsafe { GetForegroundWindow() };
    matches!(class(fg).as_str(), "Progman" | "WorkerW")
}
/// Clicking empty space deselects every desktop icon, clicking an icon selects it.
pub fn icon_selected() -> bool {
    desktop_list().is_some_and(|list| send(list, 0x1032, 0, 0, 200).is_some_and(|n| n > 0))
}
/// The desktop's icon list view (Explorer's SysListView32 under SHELLDLL_DefView).
pub fn desktop_list() -> Option<HWND> {
    // SAFETY: read-only window walk over top-level windows.
    unsafe {
        let mut h = GetTopWindow(None).ok();
        for _ in 0..512 {
            let w = h?;
            if let Ok(view) =
                FindWindowExW(Some(w), None, windows::core::w!("SHELLDLL_DefView"), None)
            {
                return FindWindowExW(Some(view), None, windows::core::w!("SysListView32"), None)
                    .ok();
            }
            h = GetWindow(w, GW_HWNDNEXT).ok();
        }
    }
    None
}
/// One bounded message to Explorer's list view: a hung Explorer never blocks us.
/// None when it timed out or failed.
pub fn send(list: HWND, msg: u32, w: usize, l: isize, ms: u32) -> Option<usize> {
    let mut out = 0usize;
    // SAFETY: pointer-free message (or a pointer valid in the target), `ms` cap.
    let r = unsafe {
        SendMessageTimeoutW(
            list,
            msg,
            WPARAM(w),
            LPARAM(l),
            SMTO_ABORTIFHUNG,
            ms,
            Some(&mut out),
        )
    };
    (r.0 != 0).then_some(out)
}
/// Turns the screens off (V1 "screenoff"): they wake with the next key or move.
pub fn screen_off() {
    // SAFETY: a broadcast system command with no pointers.
    unsafe {
        let _ = PostMessageW(
            Some(HWND_BROADCAST),
            WM_SYSCOMMAND,
            WPARAM(SC_MONITORPOWER as usize),
            LPARAM(2),
        );
    }
}
/// Windows' own Win+D, so windows come back exactly as they were.
pub fn toggle_desktop() {
    let keys = [
        (VK_LWIN, false),
        (VK_D, false),
        (VK_D, true),
        (VK_LWIN, true),
    ]
    .map(|(key, up)| INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: key,
                dwFlags: if up {
                    KEYEVENTF_KEYUP
                } else {
                    Default::default()
                },
                ..Default::default()
            },
        },
    });
    // SAFETY: one fixed shortcut, key-ups included.
    unsafe {
        SendInput(&keys, size_of::<INPUT>() as i32);
    }
}

/// The desktop's own top windows: the only place a wallpaper click can land.
pub(crate) fn on_wallpaper(root_class: &str) -> bool {
    matches!(root_class, "Progman" | "WorkerW")
}
#[test]
fn only_a_press_on_the_wallpaper_itself_shows_the_desktop() {
    assert!(on_wallpaper("Progman") && on_wallpaper("WorkerW"));
    assert!(!on_wallpaper("Shell_TrayWnd") && !on_wallpaper(""));
    let src = include_str!("corners.rs");
    assert!(src.contains(concat!("on_wallpaper(&", "class_under(p))")));
}

/// One poll of corners and wallpaper clicks. Returns what should run; the caller runs
/// it (or, in preview, only names it).
#[derive(Default)]
pub struct Watch {
    pub corners: Corners,
    front: bool,
    press: Option<([i32; 2], u64)>,
    monitors: (u64, Vec<[i32; 4]>),
    /// Where the pointer was at the last look.
    seen: Option<[i32; 2]>,
    /// No look since a game: a pointer it left in a corner does not count.
    played: bool,
}
pub enum Fired {
    Corner(Corner),
    Wallpaper,
}
/// The wait (ms) at rest: the caller arms a raw-mouse wake, which ends it at once. Touch and pen
/// send no raw mouse input and wait it out.
pub const REST: u64 = 1000;
/// The wait (ms) in a game, where nothing fires and the pointer is not read.
pub const GAME: u64 = 2000;
/// The wait (ms) after a look. `still`: the pointer has not moved since the last one; `held`: a
/// button is down; `dwell`: what is left of a corner's; `woken`: the mouse itself asked for this
/// look, so what it did (a press that brings the desktop forward) may show only in the next one.
fn next_look(still: bool, held: bool, dwell: Option<u64>, woken: bool) -> u64 {
    match dwell {
        Some(left) => left.min(80),
        None if woken => 30,
        None if still && !held => REST,
        None => 80,
    }
}
impl Watch {
    /// `woken`: the mouse ended the last wait. The wait it returns is [`REST`] only when the
    /// caller may sleep until the mouse is used.
    pub fn poll(
        &mut self,
        now: u64,
        game: bool,
        enabled: impl Fn(Corner) -> bool,
        wallpaper: bool,
        woken: bool,
    ) -> (Option<Fired>, u64) {
        if game {
            (self.press, self.played) = (None, true);
            return (None, GAME);
        }
        if resting() {
            // Only read the input tick while idle.
            self.press = None;
            return (None, next_look(true, false, None, woken));
        }
        let mut point = POINT::default();
        // SAFETY: stack output. Never interpret a locked desktop as (0, 0).
        if unsafe { GetCursorPos(&mut point) }.is_err() {
            self.press = None;
            self.corners = Corners::default();
            return (None, next_look(true, false, None, woken));
        }
        if self.monitors.1.is_empty() || now.saturating_sub(self.monitors.0) > 2000 {
            self.monitors = (now, monitors());
        }
        let p = [point.x, point.y];
        let (left, right) = (down(VK_LBUTTON), down(VK_RBUTTON));
        let at = hot_corner(p, &self.monitors.1).filter(|&c| enabled(c));
        // The once-a-second wallpaper cache can still say "game" after Alt+Tab
        // (or miss a game starting). Recheck only during an enabled dwell.
        let blocked = std::mem::take(&mut self.played)
            || left
            || right
            || (at.is_some() && !self.corners.done && glass_sys::desktop::game_holds_screen());
        let step = self.corners.tick(now, at, |_| true, blocked);
        if let Step::Fire(c) = step {
            return (Some(Fired::Corner(c)), 80);
        }
        let dwell = match step {
            Step::Waiting(ms) => Some(ms),
            _ => None,
        };
        let still = self.seen.replace(p) == Some(p);
        let wait = next_look(still, left || right || self.press.is_some(), dwell, woken);
        if !wallpaper || right {
            // A right-click on the wallpaper is the desktop menu, never "show desktop".
            self.press = None;
            return (None, wait);
        }
        let front = desktop_in_front();
        let came = front && !self.front;
        self.front = front;
        // Only a left press that brought the desktop forward counts (not Alt+Tab or closing a window).
        if came && left && on_wallpaper(&class_under(p)) {
            self.press = Some((p, now));
            return (None, 30);
        }
        if let Some((at, t)) = self.press {
            if left && now - t <= 1500 {
                return (None, 30);
            }
            self.press = None;
            if !left && wallpaper_click(at, p, now - t, icon_selected()) && any_window() {
                return (Some(Fired::Wallpaper), wait);
            }
        }
        (None, wait)
    }
}
fn any_window() -> bool {
    glass_sys::desktop::windows().is_ok_and(|w| w.iter().any(|w| !w.minimized))
}

#[test]
fn a_resting_pointer_is_waited_for() {
    assert_eq!(next_look(true, false, None, false), REST, "at rest");
    assert_eq!(next_look(false, false, None, false), 80, "it moves");
    assert_eq!(next_look(true, true, None, false), 80, "a button is held");
    assert_eq!(next_look(true, false, Some(250), false), 80, "a corner");
    assert_eq!(next_look(true, false, Some(20), true), 20, "its last bit");
    assert_eq!(next_look(true, true, None, true), 30, "a press woke it");
    assert_eq!(next_look(true, false, None, true), 30, "read again first");
}
#[test]
fn a_game_reads_no_pointer_and_leaves_no_corner_behind() {
    let mut w = Watch {
        press: Some(([5, 5], 0)),
        ..Default::default()
    };
    // `enabled` is asked only once the pointer was read.
    let unread = |_: Corner| -> bool { unreachable!("the pointer was read") };
    let (fired, wait) = w.poll(0, true, unread, true, true);
    assert!(fired.is_none() && wait == GAME);
    assert!(w.press.is_none() && w.seen.is_none() && w.played);
    // The first look after it counts as blocked, which uses that visit up.
    let tl = Some(Corner::TopLeft);
    w.corners.tick(0, tl, |_| true, w.played);
    assert_eq!(w.corners.tick(900, tl, |_| true, false), Step::Idle);
    assert!(include_str!("corners.rs").contains(concat!("take(&mut ", "self.played)")));
}
#[test]
fn corners_and_clicks() {
    let r = [0, 0, 1920, 1080];
    assert_eq!(corner_at([0, 0], r), Some(Corner::TopLeft));
    assert_eq!(corner_at([1919, 1], r), Some(Corner::TopRight));
    assert_eq!(corner_at([1, 1079], r), Some(Corner::BottomLeft));
    assert_eq!(corner_at([1918, 1078], r), Some(Corner::BottomRight));
    assert_eq!(corner_at([960, 0], r), None);
    assert_eq!(corner_at([1919, 540], r), None);
    assert!(wallpaper_click([10, 10], [14, 13], 120, false));
    assert!(
        !wallpaper_click([10, 10], [40, 10], 120, false),
        "drag-select"
    );
    assert!(!wallpaper_click([10, 10], [10, 10], 2000, false), "held");
    assert!(!wallpaper_click([10, 10], [10, 10], 100, true), "icon");
    // Two monitors side by side: the shared edge has no hot corners, the outer ones do.
    let two = [[0, 0, 1920, 1080], [1920, 0, 3840, 1080]];
    assert_eq!(hot_corner([1919, 0], &two), None);
    assert_eq!(hot_corner([1920, 1079], &two), None);
    assert_eq!(hot_corner([3839, 0], &two), Some(Corner::TopRight));
    assert_eq!(hot_corner([0, 1079], &two), Some(Corner::BottomLeft));
    // A shorter second monitor: its top-left stops the pointer (nothing above or left of it).
    let step = [[0, 0, 1920, 1080], [1920, 200, 3200, 920]];
    assert_eq!(hot_corner([1919, 0], &step), Some(Corner::TopRight));
    assert_eq!(
        hot_corner([1920, 200], &step),
        None,
        "left of it is the first monitor"
    );
}
#[test]
fn top_right_after_idle_at_double_scale() {
    assert!(idle(90_000, 10));
    assert!(!idle(90_000, 90_001));
    assert!(!idle(10, u32::MAX - 20));
    let monitor = [[0, 0, 2880, 1800]];
    let at = hot_corner([2879, 0], &monitor);
    let tr = Corner::TopRight;
    assert_eq!(at, Some(tr));
    assert_eq!(action(tr, |_| None, false), "desktop");
    assert_eq!(action(tr, |_| Some("off"), false), "off");
    assert_eq!(action(tr, |_| None, true), "off");
    let mut visit = Corners::default();
    for t in [100, 180, 260, 340] {
        assert_eq!(visit.tick(t, at, |_| true, false), Step::Waiting(350 - t));
    }
    assert_eq!(visit.tick(350, at, |_| true, false), Step::Fire(tr));
    assert_eq!(visit.tick(430, at, |_| true, false), Step::Idle);
}
#[test]
fn dwell_cancel_and_block() {
    let on = |_| true;
    let tr = Some(Corner::TopRight);
    let mut c = Corners::default();
    assert_eq!(c.tick(0, tr, on, false), Step::Waiting(250));
    assert_eq!(c.tick(200, tr, on, false), Step::Waiting(50));
    assert_eq!(c.tick(250, tr, on, false), Step::Fire(Corner::TopRight));
    assert_eq!(
        c.tick(900, tr, on, false),
        Step::Idle,
        "fires once per visit"
    );
    assert_eq!(c.tick(950, None, on, false), Step::Idle);
    // Leaving before the dwell cancels; coming back starts over.
    assert_eq!(c.tick(1000, tr, on, false), Step::Waiting(250));
    assert_eq!(c.tick(1100, None, on, false), Step::Cancelled);
    assert_eq!(c.tick(1200, tr, on, false), Step::Waiting(250));
    // Another corner restarts the dwell.
    assert_eq!(
        c.tick(1300, Some(Corner::BottomLeft), on, false),
        Step::Waiting(250)
    );
    // A drag or a game consumes the visit: no fire on release.
    assert_eq!(c.tick(1400, tr, on, true), Step::Cancelled);
    assert_eq!(c.tick(2000, tr, on, false), Step::Idle);
    // Corners set to off never dwell.
    assert_eq!(Corners::default().tick(0, tr, |_| false, false), Step::Idle);
}
#[test]
fn keys_and_preview_defaults() {
    let get = |k: &str| (k == "corner_bl").then_some("lock");
    assert_eq!(action(Corner::BottomLeft, get, false), "lock");
    assert_eq!(action(Corner::TopRight, get, false), "desktop");
    assert_eq!(action(Corner::TopLeft, get, false), "off");
    for c in [
        Corner::TopLeft,
        Corner::TopRight,
        Corner::BottomLeft,
        Corner::BottomRight,
    ] {
        assert_eq!(
            action(c, get, true),
            "off",
            "preview leaves V1's corners alone"
        );
    }
    assert_eq!(action(Corner::TopLeft, |_| Some("bogus"), false), "off");
}
