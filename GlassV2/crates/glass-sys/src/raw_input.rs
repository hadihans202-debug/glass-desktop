//! "The pointer moved or was used": one wake from raw mouse input, instead of polling the pointer
//! while it rests (battery fixes 9 and 10). Raw input is registered only while someone waits, one
//! registration for the process, on its own thread. No hook; keys are never read.
use std::sync::{
    Arc, Mutex, OnceLock, PoisonError,
    atomic::{AtomicU64, Ordering::Relaxed},
};
use windows::{
    Win32::{
        Foundation::*,
        System::Threading::GetCurrentThreadId,
        UI::{Input::*, WindowsAndMessaging::*},
    },
    core::w,
};

type Wake = Arc<dyn Fn() + Send + Sync>;
struct Slot {
    id: u64,
    armed: bool,
    wake: Wake,
}
static SLOTS: Mutex<Vec<Slot>> = Mutex::new(Vec::new());
static THREAD: OnceLock<u32> = OnceLock::new();

fn slots() -> std::sync::MutexGuard<'static, Vec<Slot>> {
    SLOTS.lock().unwrap_or_else(PoisonError::into_inner)
}
/// One waiter. [`arm`](Self::arm) before sleeping; the wake comes once, then arm again.
// shortcut: mouse and touchpad only, so a caller that must also notice typing keeps a slow timer.
pub struct PointerWake(u64);
impl PointerWake {
    /// `wake` runs on the input thread: keep it cheap. Not armed yet.
    pub fn new(wake: impl Fn() + Send + Sync + 'static) -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(1);
        let id = NEXT.fetch_add(1, Relaxed);
        slots().push(Slot {
            id,
            armed: false,
            wake: Arc::new(wake),
        });
        Self(id)
    }
    /// Cheap when unchanged. Never arm while a game holds the screen.
    pub fn arm(&self) {
        if set(&mut slots(), self.0, true) {
            poke();
        }
    }
    pub fn disarm(&self) {
        if set(&mut slots(), self.0, false) {
            poke();
        }
    }
}
impl Drop for PointerWake {
    fn drop(&mut self) {
        self.disarm();
        slots().retain(|s| s.id != self.0);
    }
}
/// True when the slot changed.
fn set(slots: &mut [Slot], id: u64, armed: bool) -> bool {
    slots
        .iter_mut()
        .find(|s| s.id == id)
        .is_some_and(|s| std::mem::replace(&mut s.armed, armed) != armed)
}
/// Input came: every armed slot's wake, each disarmed.
fn fire(slots: &mut [Slot]) -> Vec<Wake> {
    slots
        .iter_mut()
        .filter_map(|s| std::mem::take(&mut s.armed).then(|| s.wake.clone()))
        .collect()
}
/// Wakes the input thread so it registers or removes the registration.
fn poke() {
    // Tests never register for real input.
    if cfg!(test) {
        return;
    }
    let tid = *THREAD.get_or_init(|| {
        let (tx, rx) = std::sync::mpsc::channel();
        crate::named("raw-input", move || pump(&tx));
        rx.recv().unwrap_or(0)
    });
    // SAFETY: a bare wake message to our own thread.
    let _ = unsafe { PostThreadMessageW(tid, WM_APP, WPARAM(0), LPARAM(0)) };
}
unsafe extern "system" fn window(h: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    if msg == WM_INPUT {
        // The pump looks again after this message and removes the registration if nobody waits.
        // Bound first: the lock is free while the wakes run.
        let wakes = fire(&mut slots());
        for wake in wakes {
            wake()
        }
    }
    // SAFETY: default handling (which frees the raw input) for this thread's own window.
    unsafe { DefWindowProcW(h, msg, w, l) }
}
/// Registers (to `target`) or removes the process's raw mouse input.
fn register(target: HWND, on: bool) -> bool {
    let device = RAWINPUTDEVICE {
        usUsagePage: 1,
        usUsage: 2,
        dwFlags: if on { RIDEV_INPUTSINK } else { RIDEV_REMOVE },
        hwndTarget: if on { target } else { HWND::default() },
    };
    // SAFETY: one fully initialised record and its size.
    unsafe { RegisterRawInputDevices(&[device], size_of::<RAWINPUTDEVICE>() as u32) }.is_ok()
}
fn pump(tx: &std::sync::mpsc::Sender<u32>) {
    // SAFETY: the queue exists before the id is handed out; the message-only window is never
    // shown and is pumped here.
    unsafe {
        let mut m = MSG::default();
        let _ = PeekMessageW(&mut m, None, 0, 0, PM_NOREMOVE);
        let class = w!("GlassV2.RawInput");
        RegisterClassW(&WNDCLASSW {
            lpfnWndProc: Some(window),
            lpszClassName: class,
            ..Default::default()
        });
        let target = CreateWindowExW(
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
        );
        let _ = tx.send(GetCurrentThreadId());
        let Ok(target) = target else { return };
        let mut on = false;
        loop {
            let wanted = slots().iter().any(|s| s.armed);
            if wanted != on && register(target, wanted) {
                on = wanted;
            }
            if !GetMessageW(&mut m, None, 0, 0).as_bool() {
                break;
            }
            DispatchMessageW(&m);
        }
    }
}

#[test]
fn input_wakes_each_armed_waiter_once() {
    let heard = Arc::new(AtomicU64::new(0));
    let waiter = || {
        let seen = heard.clone();
        PointerWake::new(move || {
            seen.fetch_add(1, Relaxed);
        })
    };
    let (a, b) = (waiter(), waiter());
    let armed = || slots().iter().filter(|s| s.armed).count();
    a.arm();
    a.arm();
    assert_eq!(armed(), 1, "the other one does not wait");
    for wake in fire(&mut slots()) {
        wake()
    }
    assert_eq!((heard.load(Relaxed), armed()), (1, 0));
    assert!(fire(&mut slots()).is_empty(), "once");
    b.arm();
    drop(b);
    assert_eq!(armed(), 0);
}
#[test]
fn a_wake_runs_with_the_slots_unlocked() {
    let free = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let seen = free.clone();
    let wake = PointerWake::new(move || {
        seen.store(
            SLOTS.try_lock().is_ok(),
            std::sync::atomic::Ordering::SeqCst,
        )
    });
    wake.arm();
    // SAFETY: a null window: the default handling does nothing with it.
    unsafe { window(HWND::default(), WM_INPUT, WPARAM(0), LPARAM(0)) };
    assert!(free.load(std::sync::atomic::Ordering::SeqCst));
}
