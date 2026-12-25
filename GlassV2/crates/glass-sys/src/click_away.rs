//! A press anywhere outside one window (the Notification Center): it is not a menu with the
//! front, so no focus loss tells it of a click elsewhere, and the bar's empty gaps pass their
//! clicks to the desktop. A low-level mouse hook on its own thread, installed only while watched.
use std::sync::{
    Arc, Mutex, OnceLock, PoisonError,
    atomic::{AtomicU64, Ordering::Relaxed},
};
use windows::Win32::{
    Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM},
    Graphics::Gdi::GetWindowRgnBox,
    System::Threading::GetCurrentThreadId,
    UI::WindowsAndMessaging::*,
};

type Wake = Arc<dyn Fn() + Send + Sync>;
struct Slot {
    id: u64,
    hwnd: isize,
    pressed: bool,
    wake: Wake,
}
static SLOTS: Mutex<Vec<Slot>> = Mutex::new(Vec::new());
static THREAD: OnceLock<u32> = OnceLock::new();

fn slots() -> std::sync::MutexGuard<'static, Vec<Slot>> {
    SLOTS.lock().unwrap_or_else(PoisonError::into_inner)
}
/// One owner's watch (a menu, a panel): each has its own window, flag and wake, so one
/// clearing its watch never clears another's. Dropping it stops it.
pub struct Watcher(u64);
impl Watcher {
    /// `wake` runs on the hook thread for each press outside: keep it cheap.
    pub fn new(wake: impl Fn() + Send + Sync + 'static) -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(1);
        let id = NEXT.fetch_add(1, Relaxed);
        slots().push(Slot {
            id,
            hwnd: 0,
            pressed: false,
            wake: Arc::new(wake),
        });
        Self(id)
    }
    /// Watch for a press outside `hwnd` (None: stop). Cheap when unchanged.
    pub fn watch(&self, hwnd: Option<isize>) {
        if point(&mut slots(), self.0, hwnd.unwrap_or(0)) {
            poke();
        }
    }
    /// A press outside the watched window came since the last call.
    pub fn pressed(&self) -> bool {
        take(&mut slots(), self.0)
    }
}
impl Drop for Watcher {
    fn drop(&mut self) {
        self.watch(None);
        slots().retain(|s| s.id != self.0);
    }
}
/// The slot's new window; true when it changed.
fn point(slots: &mut [Slot], id: u64, hwnd: isize) -> bool {
    let Some(s) = slots.iter_mut().find(|s| s.id == id) else {
        return false;
    };
    if s.hwnd == hwnd {
        return false;
    }
    (s.hwnd, s.pressed) = (hwnd, false);
    true
}
fn take(slots: &mut [Slot], id: u64) -> bool {
    slots
        .iter_mut()
        .find(|s| s.id == id)
        .is_some_and(|s| std::mem::take(&mut s.pressed))
}
/// Marks every watching slot the press at `pt` fell outside of; returns their wakes.
fn press(slots: &mut [Slot], pt: POINT, rect: impl Fn(isize) -> Option<RECT>) -> Vec<Wake> {
    slots
        .iter_mut()
        .filter(|s| s.hwnd != 0 && rect(s.hwnd).is_none_or(|r| !inside(r, pt)))
        .map(|s| {
            s.pressed = true;
            s.wake.clone()
        })
        .collect()
}
static CENTER: Mutex<Option<Watcher>> = Mutex::new(None);

/// The Notification Center's own [`Watcher`], by its old name (None: stop).
pub fn watch(hwnd: Option<isize>, wake: impl Fn() + Send + Sync + 'static) {
    let mut center = CENTER.lock().unwrap_or_else(PoisonError::into_inner);
    let center = center.get_or_insert_with(|| Watcher::new(|| {}));
    if point(&mut slots(), center.0, hwnd.unwrap_or(0)) {
        if let Some(s) = slots().iter_mut().find(|s| s.id == center.0) {
            s.wake = Arc::new(wake);
        }
        poke();
    }
}
/// A press outside the Notification Center came since the last call.
pub fn pressed() -> bool {
    CENTER
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .as_ref()
        .is_some_and(Watcher::pressed)
}
/// Wakes the hook thread so it installs or removes the hook.
fn poke() {
    // Tests never install a real mouse hook.
    if cfg!(test) {
        return;
    }
    let tid = *THREAD.get_or_init(|| {
        let (tx, rx) = std::sync::mpsc::channel();
        crate::named("click-away", move || pump(&tx));
        rx.recv().unwrap_or(0)
    });
    // SAFETY: a bare wake message to our own thread.
    let _ = unsafe { PostThreadMessageW(tid, WM_NULL, WPARAM(0), LPARAM(0)) };
}
fn pump(tx: &std::sync::mpsc::Sender<u32>) {
    // SAFETY: the queue exists before the id is handed out; the hook is set and removed on
    // this thread, which pumps messages so the hook's callbacks run.
    unsafe {
        let mut m = MSG::default();
        let _ = PeekMessageW(&mut m, None, 0, 0, PM_NOREMOVE);
        let _ = tx.send(GetCurrentThreadId());
        let mut hook = None;
        loop {
            match (slots().iter().any(|s| s.hwnd != 0), hook) {
                (true, None) => hook = SetWindowsHookExW(WH_MOUSE_LL, Some(callback), None, 0).ok(),
                (false, Some(h)) => {
                    let _ = UnhookWindowsHookEx(h);
                    hook = None
                }
                _ => {}
            }
            if !GetMessageW(&mut m, None, 0, 0).as_bool() {
                break;
            }
            DispatchMessageW(&m);
        }
    }
}
unsafe extern "system" fn callback(code: i32, w: WPARAM, l: LPARAM) -> LRESULT {
    if code >= 0 && matches!(w.0 as u32, WM_LBUTTONDOWN | WM_RBUTTONDOWN | WM_MBUTTONDOWN) {
        // SAFETY: for WH_MOUSE_LL, l points at an MSLLHOOKSTRUCT for this call.
        let pt = unsafe { (*(l.0 as *const MSLLHOOKSTRUCT)).pt };
        let wakes = press(&mut slots(), pt, area);
        for wake in wakes {
            wake()
        }
    }
    // SAFETY: the event goes on unchanged.
    unsafe { CallNextHookEx(None, code, w, l) }
}
/// Where the window takes a press: all of it, or only its region (a panel in a taller window
/// passes the rest on to what is under it).
fn area(hwnd: isize) -> Option<RECT> {
    let hwnd = HWND(hwnd as _);
    let (mut r, mut part) = (RECT::default(), RECT::default());
    // SAFETY: reads of a window's rectangle and region; a gone window fails and counts as outside.
    unsafe {
        GetWindowRect(hwnd, &mut r).ok()?;
        // (0: it has no region)
        if GetWindowRgnBox(hwnd, &mut part).0 != 0 {
            r = RECT {
                left: r.left + part.left,
                top: r.top + part.top,
                right: r.left + part.right,
                bottom: r.top + part.bottom,
            };
        }
    }
    Some(r)
}
#[test]
fn a_press_beside_the_card_in_a_taller_window_is_outside() -> windows::core::Result<()> {
    use windows::{Win32::Graphics::Gdi::*, core::w};
    // SAFETY: this test's own window, never shown; Windows takes the region.
    unsafe {
        let hwnd = CreateWindowExW(
            WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW,
            w!("STATIC"),
            None,
            WS_POPUP,
            100,
            50,
            300,
            900,
            None,
            None,
            None,
            None,
        )?;
        let whole = area(hwnd.0 as isize);
        SetWindowRgn(hwnd, Some(CreateRectRgn(0, 600, 300, 900)), false);
        let card = area(hwnd.0 as isize);
        DestroyWindow(hwnd)?;
        let (above, on) = (POINT { x: 200, y: 300 }, POINT { x: 200, y: 700 });
        assert!(whole.is_some_and(|r| inside(r, above) && inside(r, on)));
        assert!(card.is_some_and(|r| !inside(r, above) && inside(r, on)));
        assert!(area(hwnd.0 as isize).is_none());
    }
    Ok(())
}
fn inside(r: RECT, p: POINT) -> bool {
    p.x >= r.left && p.x < r.right && p.y >= r.top && p.y < r.bottom
}
#[test]
fn presses_inside_the_window_do_not_count() {
    let r = RECT {
        left: 10,
        top: 10,
        right: 20,
        bottom: 20,
    };
    assert!(inside(r, POINT { x: 10, y: 19 }));
    assert!(!inside(r, POINT { x: 20, y: 15 }));
    assert!(!pressed());
}
#[test]
fn each_owner_has_its_own_slot() {
    let rect = |_| {
        Some(RECT {
            left: 0,
            top: 0,
            right: 10,
            bottom: 10,
        })
    };
    let (menu, panel) = (Watcher::new(|| {}), Watcher::new(|| {}));
    menu.watch(Some(5));
    panel.watch(Some(6));
    // The Notification Center clearing its watch on every pass leaves the others alone.
    watch(None, || {});
    assert_eq!(press(&mut slots(), POINT { x: 50, y: 5 }, rect).len(), 2);
    assert!(menu.pressed() && panel.pressed());
    assert!(!menu.pressed(), "read once");
    assert!(press(&mut slots(), POINT { x: 5, y: 5 }, rect).is_empty());
    menu.watch(None);
    assert_eq!(press(&mut slots(), POINT { x: 50, y: 5 }, rect).len(), 1);
    assert!(!menu.pressed() && panel.pressed());
}
