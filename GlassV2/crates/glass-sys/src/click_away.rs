//! A press anywhere outside one window (the Notification Center): it is not a menu with the
//! front, so no focus loss tells it of a click elsewhere, and the bar's empty gaps pass their
//! clicks to the desktop. A low-level mouse hook on its own thread, installed only while watched.
use std::sync::{
    Arc, Mutex, OnceLock,
    atomic::{AtomicBool, AtomicIsize, Ordering::Relaxed},
};
use windows::Win32::{
    Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM},
    System::Threading::GetCurrentThreadId,
    UI::WindowsAndMessaging::*,
};

type Wake = Arc<dyn Fn() + Send + Sync>;
static WATCHED: AtomicIsize = AtomicIsize::new(0);
static PRESSED: AtomicBool = AtomicBool::new(false);
static WAKE: Mutex<Option<Wake>> = Mutex::new(None);
static THREAD: OnceLock<u32> = OnceLock::new();

/// Watch for a press outside `hwnd` (None: stop); `wake` runs on one. Cheap when unchanged.
pub fn watch(hwnd: Option<isize>, wake: impl Fn() + Send + Sync + 'static) {
    let hwnd = hwnd.unwrap_or(0);
    if WATCHED.swap(hwnd, Relaxed) == hwnd {
        return;
    }
    PRESSED.store(false, Relaxed);
    if let Ok(mut w) = WAKE.lock() {
        *w = Some(Arc::new(wake));
    }
    let tid = *THREAD.get_or_init(|| {
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || pump(&tx));
        rx.recv().unwrap_or(0)
    });
    // SAFETY: wakes the hook thread so it installs or removes the hook.
    let _ = unsafe { PostThreadMessageW(tid, WM_NULL, WPARAM(0), LPARAM(0)) };
}
/// A press outside the watched window came since the last call.
pub fn pressed() -> bool {
    PRESSED.swap(false, Relaxed)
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
            match (WATCHED.load(Relaxed) != 0, hook) {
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
    let hwnd = WATCHED.load(Relaxed);
    if code >= 0
        && hwnd != 0
        && matches!(w.0 as u32, WM_LBUTTONDOWN | WM_RBUTTONDOWN | WM_MBUTTONDOWN)
    {
        // SAFETY: for WH_MOUSE_LL, l points at an MSLLHOOKSTRUCT for this call.
        let pt = unsafe { (*(l.0 as *const MSLLHOOKSTRUCT)).pt };
        let mut r = RECT::default();
        // SAFETY: a read of a window rectangle; a gone window fails and counts as outside.
        let ok = unsafe { GetWindowRect(HWND(hwnd as _), &mut r) }.is_ok();
        if !ok || !inside(r, pt) {
            PRESSED.store(true, Relaxed);
            if let Ok(w) = WAKE.lock()
                && let Some(w) = w.as_ref()
            {
                w()
            }
        }
    }
    // SAFETY: the event goes on unchanged.
    unsafe { CallNextHookEx(None, code, w, l) }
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
