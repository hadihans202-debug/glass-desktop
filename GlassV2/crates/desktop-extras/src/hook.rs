//! Production desktop right-click hook (V1's DesktopMenu recipe). A right-click on
//! empty desktop space is kept from Explorer and opens the glass menu; Shift+right-click
//! and any click on an icon still get Windows' menu. Off in preview (V1 owns the
//! desktop there) and never installed while a game or full-screen app is in front.
use crate::corners::{class, send};
use std::sync::{
    Mutex,
    atomic::{AtomicBool, AtomicU32, Ordering},
    mpsc::{Receiver, Sender, channel},
};
use windows::Win32::{
    Foundation::*,
    Graphics::Gdi::ScreenToClient,
    System::{
        Diagnostics::Debug::WriteProcessMemory, LibraryLoader::GetModuleHandleW, Memory::*,
        Threading::*,
    },
    UI::{Input::KeyboardAndMouse::GetAsyncKeyState, WindowsAndMessaging::*},
};

const RDOWN: u32 = 0x204;
const RUP: u32 = 0x205;

/// Whether the hook should be installed at all.
pub fn wanted(setting_on: bool, production: bool, fullscreen: bool, game: bool) -> bool {
    setting_on && production && !fullscreen && !game
}
#[derive(Debug, PartialEq)]
pub enum Verdict {
    /// Let Windows have it.
    Pass,
    /// Keep the right-button-down from Explorer.
    Swallow,
    /// Keep the right-button-up too, and open the glass menu here.
    Open,
}
/// The hook's whole decision. `empty` asks Explorer (slow), so it runs only for a plain
/// right-button-down. `swallowing` is true after we kept the matching down.
pub fn decide(msg: u32, shift: bool, swallowing: bool, empty: impl FnOnce() -> bool) -> Verdict {
    match msg {
        RDOWN if !shift && empty() => Verdict::Swallow,
        RUP if swallowing => Verdict::Open,
        _ => Verdict::Pass,
    }
}

static SWALLOWING: AtomicBool = AtomicBool::new(false);
static OPEN: Mutex<Option<Sender<POINT>>> = Mutex::new(None);
/// Explorer's pid, process handle and LVHITTESTINFO buffer, kept between clicks.
static EXPLORER: Mutex<Option<(u32, isize, usize)>> = Mutex::new(None);

/// Runs on its own thread until `run` turns false (change both with [`set`]); the hook is
/// installed only while
/// `want` is true (the owner re-checks full screen and games once a second, as V1 does).
pub fn start(want: &'static AtomicBool, run: &'static AtomicBool) -> Receiver<POINT> {
    let (tx, rx) = channel();
    if let Ok(mut s) = OPEN.lock() {
        *s = Some(tx);
    }
    SWALLOWING.store(false, Ordering::Relaxed);
    glass_sys::named("mouse-hook", move || {
        // SAFETY: the hook is installed and removed on this thread, which pumps messages.
        unsafe {
            let module = GetModuleHandleW(None).ok().map(|m| HINSTANCE(m.0));
            let mut hook = None;
            let mut m = MSG::default();
            // The queue exists before the id is published, so no poke is lost.
            let _ = PeekMessageW(&mut m, None, 0, 0, PM_NOREMOVE);
            THREAD.store(GetCurrentThreadId(), Ordering::SeqCst);
            loop {
                // Drained before the flags are read: a later poke is still unseen and ends the wait.
                while PeekMessageW(&mut m, None, 0, 0, PM_REMOVE).as_bool() {
                    DispatchMessageW(&m);
                }
                if !run.load(Ordering::SeqCst) {
                    break;
                }
                match (want.load(Ordering::SeqCst), hook) {
                    (true, None) => {
                        hook = SetWindowsHookExW(WH_MOUSE_LL, Some(callback), module, 0).ok();
                        SWALLOWING.store(false, Ordering::Relaxed);
                    }
                    (false, Some(h)) => {
                        let _ = UnhookWindowsHookEx(h);
                        hook = None;
                    }
                    _ => {}
                }
                MsgWaitForMultipleObjects(None, false, INFINITE, QS_ALLINPUT);
            }
            if let Some(h) = hook {
                let _ = UnhookWindowsHookEx(h);
            }
            if let Ok(mut e) = EXPLORER.lock()
                && let Some((_, p, at)) = e.take()
            {
                let _ = VirtualFreeEx(HANDLE(p as _), at as _, 0, MEM_RELEASE);
                let _ = CloseHandle(HANDLE(p as _));
            }
        }
        if let Ok(mut s) = OPEN.lock() {
            *s = None;
        }
    });
    rx
}

unsafe extern "system" fn callback(code: i32, w: WPARAM, l: LPARAM) -> LRESULT {
    if code >= 0 && matches!(w.0 as u32, RDOWN | RUP) {
        // SAFETY: for WH_MOUSE_LL, l points at an MSLLHOOKSTRUCT for this call.
        let pt = unsafe { (*(l.0 as *const MSLLHOOKSTRUCT)).pt };
        // SAFETY: plain key-state read.
        let shift = unsafe { GetAsyncKeyState(0x10) } as u16 & 0x8000 != 0;
        let listening = OPEN.lock().is_ok_and(|s| s.is_some());
        let verdict = decide(
            w.0 as u32,
            shift || !listening,
            SWALLOWING.load(Ordering::Relaxed),
            || on_empty_desktop(pt),
        );
        // Each right-button-down records whether it was kept, so its up follows it.
        if w.0 as u32 == RDOWN {
            SWALLOWING.store(verdict == Verdict::Swallow, Ordering::Relaxed);
        }
        match verdict {
            Verdict::Swallow => return LRESULT(1),
            Verdict::Open => {
                SWALLOWING.store(false, Ordering::Relaxed);
                if let Ok(s) = OPEN.lock()
                    && let Some(tx) = s.as_ref()
                {
                    let _ = tx.send(pt);
                }
                return LRESULT(1);
            }
            Verdict::Pass => {}
        }
    }
    // SAFETY: passing the event on unchanged.
    unsafe { CallNextHookEx(None, code, w, l) }
}

/// The desktop's icon list at a spot with no icon.
fn on_empty_desktop(pt: POINT) -> bool {
    // SAFETY: read-only window queries.
    let (list, view, top) = unsafe {
        let list = WindowFromPoint(pt);
        let view = GetParent(list).unwrap_or_default();
        (list, view, GetParent(view).unwrap_or_default())
    };
    class(list) == "SysListView32"
        && class(view) == "SHELLDLL_DefView"
        && matches!(class(top).as_str(), "Progman" | "WorkerW")
        && hit_item(list, pt) == Some(-1)
}
/// LVM_HITTEST: the icon under `screen`, -1 for none, None if Explorer couldn't say
/// within 80 ms (then Windows' menu shows). Its LVHITTESTINFO lives in Explorer's
/// memory, allocated once per Explorer process.
fn hit_item(list: HWND, screen: POINT) -> Option<i32> {
    let mut pid = 0;
    let mut c = screen;
    let mut cache = EXPLORER.lock().ok()?;
    // SAFETY: the cached handle and 64-byte buffer belong to the live Explorer `pid`;
    // a new pid frees the old pair first. One bounded message reads the buffer.
    unsafe {
        GetWindowThreadProcessId(list, Some(&mut pid));
        let _ = ScreenToClient(list, &mut c);
        if cache.is_none_or(|e| e.0 != pid) {
            if let Some((_, p, at)) = cache.take() {
                let _ = VirtualFreeEx(HANDLE(p as _), at as _, 0, MEM_RELEASE);
                let _ = CloseHandle(HANDLE(p as _));
            }
            let p = OpenProcess(PROCESS_VM_OPERATION | PROCESS_VM_WRITE, false, pid).ok()?;
            let at = VirtualAllocEx(p, None, 64, MEM_COMMIT | MEM_RESERVE, PAGE_READWRITE);
            if at.is_null() {
                let _ = CloseHandle(p);
                return None;
            }
            *cache = Some((pid, p.0 as isize, at as usize));
        }
        let (_, p, at) = (*cache)?;
        let info = [c.x, c.y, 0, -1, 0, 0];
        WriteProcessMemory(HANDLE(p as _), at as _, info.as_ptr().cast(), 24, None).ok()?;
        send(list, 0x1012, 0, at as isize, 80).map(|r| r as i32)
    }
}

#[test]
fn right_click_decisions() {
    let never = || -> bool { panic!("asked Explorer when it did not need to") };
    assert_eq!(decide(RDOWN, false, false, || true), Verdict::Swallow);
    assert_eq!(
        decide(RDOWN, false, false, || false),
        Verdict::Pass,
        "icon or not the desktop"
    );
    assert_eq!(
        decide(RDOWN, true, false, never),
        Verdict::Pass,
        "Shift keeps Windows' menu"
    );
    assert_eq!(decide(RUP, false, true, never), Verdict::Open);
    assert_eq!(
        decide(RUP, false, false, never),
        Verdict::Pass,
        "up without our down"
    );
    assert_eq!(
        decide(0x201, false, true, never),
        Verdict::Pass,
        "left clicks untouched"
    );
    assert!(wanted(true, true, false, false));
    assert!(!wanted(true, false, false, false), "off in preview");
    assert!(!wanted(true, true, true, false), "no hook in full screen");
    assert!(!wanted(true, true, false, true), "no hook during a game");
    assert!(!wanted(false, true, false, false));
}

/// The hook thread, which sleeps until a message: input for its hook, or this poke.
static THREAD: AtomicU32 = AtomicU32::new(0);
/// Changes `want` or `run` and wakes the hook thread to act on it.
pub fn set(flag: &AtomicBool, on: bool) {
    if flag.swap(on, Ordering::SeqCst) == on {
        return;
    }
    let thread = THREAD.load(Ordering::SeqCst);
    if thread != 0 {
        // SAFETY: a bare wake message; a gone thread fails harmlessly.
        let _ = unsafe { PostThreadMessageW(thread, WM_NULL, WPARAM(0), LPARAM(0)) };
    }
}
#[test]
fn the_hook_thread_sleeps_until_told() {
    use std::{sync::mpsc::RecvTimeoutError, time::Duration};
    // Never wanted, so no hook is ever installed.
    static WANT: AtomicBool = AtomicBool::new(false);
    static RUN: AtomicBool = AtomicBool::new(true);
    let points = start(&WANT, &RUN);
    std::thread::sleep(Duration::from_millis(100));
    RUN.store(false, Ordering::SeqCst);
    assert_eq!(
        points.recv_timeout(Duration::from_millis(600)),
        Err(RecvTimeoutError::Timeout),
        "it woke by itself"
    );
    RUN.store(true, Ordering::SeqCst);
    set(&RUN, false);
    assert_eq!(
        points.recv_timeout(Duration::from_secs(2)),
        Err(RecvTimeoutError::Disconnected)
    );
}
