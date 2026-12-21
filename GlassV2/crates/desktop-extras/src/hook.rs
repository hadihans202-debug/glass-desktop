//! Production desktop right-click hook (V1's DesktopMenu recipe). A right-click on
//! empty desktop space is kept from Explorer and opens the glass menu; Shift+right-click
//! and any click on an icon still get Windows' menu. Off in preview (V1 owns the
//! desktop there) and never installed while a game or full-screen app is in front.
use crate::corners::{class, send};
use std::sync::{
    Mutex,
    atomic::{AtomicBool, Ordering},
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

/// Runs on its own thread until `run` turns false; the hook is installed only while
/// `want` is true (the owner re-checks full screen and games once a second, as V1 does).
pub fn start(want: &'static AtomicBool, run: &'static AtomicBool) -> Receiver<POINT> {
    let (tx, rx) = channel();
    if let Ok(mut s) = OPEN.lock() {
        *s = Some(tx);
    }
    SWALLOWING.store(false, Ordering::Relaxed);
    std::thread::spawn(move || {
        // SAFETY: the hook is installed and removed on this thread, which pumps messages.
        unsafe {
            let module = GetModuleHandleW(None).ok().map(|m| HINSTANCE(m.0));
            let mut hook = None;
            let mut m = MSG::default();
            while run.load(Ordering::Relaxed) {
                match (want.load(Ordering::Relaxed), hook) {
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
                while PeekMessageW(&mut m, None, 0, 0, PM_REMOVE).as_bool() {
                    DispatchMessageW(&m);
                }
                MsgWaitForMultipleObjects(None, false, 250, QS_ALLINPUT);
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
