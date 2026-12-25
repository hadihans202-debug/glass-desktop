//! One "nobody can see the screen" signal: the display is off (not merely dimmed) or the session
//! is locked. It gates drawing and visual polls only, never timers, alarms or notifications.
//! Unknown or failed: the screen counts as on.
//!
//! [`off`] asks; [`subscribe`] is called on every change; [`wait_on`] sleeps through it.
use std::{
    sync::{Arc, Condvar, Mutex, Once, PoisonError},
    time::Duration,
};
use windows::{
    Win32::{
        Foundation::*,
        System::{Power::*, RemoteDesktop::*},
        UI::WindowsAndMessaging::*,
    },
    core::{GUID, w},
};

type Wake = Arc<dyn Fn() + Send + Sync>;
/// Which of the two hides the screen.
#[derive(Clone, Copy)]
enum Part {
    Display,
    Lock,
}
struct State {
    parts: [bool; 2],
    next: u64,
    wakes: Vec<(u64, Wake)>,
    locked_since: bool,
    unlocks: u32,
}
struct Hub {
    state: Mutex<State>,
    on: Condvar,
}
static HUB: Hub = Hub::new();

impl Hub {
    const fn new() -> Self {
        Self {
            state: Mutex::new(State {
                parts: [false; 2],
                next: 0,
                wakes: Vec::new(),
                locked_since: false,
                unlocks: 0,
            }),
            on: Condvar::new(),
        }
    }
    fn state(&self) -> std::sync::MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }
    fn off(&self) -> bool {
        self.state().parts.contains(&true)
    }
    /// Listeners hear only a change of the combined answer.
    fn set(&self, part: Part, hidden: bool) {
        let mut s = self.state();
        let before = s.parts.contains(&true);
        s.parts[part as usize] = hidden;
        let [display_off, locked] = s.parts;
        // Counted before the listeners run, so they can read it.
        if unlocked(&mut s.locked_since, display_off, locked) {
            s.unlocks += 1;
        }
        if before == s.parts.contains(&true) {
            return;
        }
        let wakes: Vec<Wake> = s.wakes.iter().map(|w| w.1.clone()).collect();
        drop(s);
        self.on.notify_all();
        for wake in wakes {
            wake()
        }
    }
    fn add(&self, wake: Wake) -> u64 {
        let mut s = self.state();
        s.next += 1;
        let id = s.next;
        s.wakes.push((id, wake));
        id
    }
    fn remove(&self, id: u64) {
        self.state().wakes.retain(|w| w.0 != id);
    }
    fn wait_on(&self, max: Duration) -> bool {
        let (s, _) = self
            .on
            .wait_timeout_while(self.state(), max, |s| s.parts.contains(&true))
            .unwrap_or_else(PoisonError::into_inner);
        !s.parts.contains(&true)
    }
}

/// True the first time the screen is both unlocked and lit after a lock.
fn unlocked(locked_since: &mut bool, display_off: bool, locked: bool) -> bool {
    *locked_since |= locked;
    let seen = *locked_since && !display_off && !locked;
    *locked_since &= !seen;
    seen
}
/// How many times the screen has come back unlocked after a lock. A [`subscribe`] listener reads
/// it: a new number means "unlocked and visible" (nothing has played before that).
pub fn unlocks() -> u32 {
    start();
    HUB.state().unlocks
}
/// The local date as yyyymmdd, for [`first_of_day`].
pub fn today() -> u32 {
    let t = crate::preview::time();
    u32::from(t.wYear) * 10_000 + u32::from(t.wMonth) * 100 + u32::from(t.wDay)
}
/// Whether this unlock is the day's first; `last` is the day greeted before (the caller keeps
/// it, in settings if a restart must not greet twice).
pub fn first_of_day(last: &mut u32, today: u32) -> bool {
    std::mem::replace(last, today) != today
}

/// True while the display is off or the session is locked.
pub fn off() -> bool {
    start();
    HUB.off()
}
/// Sleeps while the screen is off, at most `max`; true once it is on (at once when it already is).
pub fn wait_on(max: Duration) -> bool {
    start();
    HUB.wait_on(max)
}
/// A change listener; dropping it stops the calls.
pub struct Watch(u64);
impl Drop for Watch {
    fn drop(&mut self) {
        HUB.remove(self.0);
    }
}
/// `wake` runs (on the watcher's thread) each time [`off`] changes. Keep it cheap: set an
/// event, post a message.
#[must_use]
pub fn subscribe(wake: impl Fn() + Send + Sync + 'static) -> Watch {
    start();
    Watch(HUB.add(Arc::new(wake)))
}

/// GUID_SESSION_DISPLAY_STATUS: 0 off, 1 on, 2 dimmed. Only off counts.
fn display_hidden(value: u32) -> bool {
    value == 0
}
/// WM_WTSSESSION_CHANGE: what a code says about the lock, None when it says nothing.
fn locks(code: u32) -> Option<bool> {
    match code {
        WTS_SESSION_LOCK => Some(true),
        WTS_SESSION_UNLOCK => Some(false),
        _ => None,
    }
}

fn start() {
    static START: Once = Once::new();
    // Tests drive their own hub: the real machine's screen never changes their answers.
    if cfg!(test) {
        return;
    }
    START.call_once(|| {
        let _ = std::thread::Builder::new()
            .name("glass-screen".into())
            .spawn(watch);
    });
}
const SESSION_DISPLAY: GUID = GUID::from_u128(0x2b84c20e_ad23_4ddf_93db_05ffbd7efca5);
unsafe extern "system" fn power(
    _: *const core::ffi::c_void,
    _: u32,
    data: *const core::ffi::c_void,
) -> u32 {
    let setting = data.cast::<POWERBROADCAST_SETTING>();
    // SAFETY: Windows provides the setting plus DataLength payload bytes for this callback.
    unsafe {
        if !setting.is_null()
            && (*setting).PowerSetting == SESSION_DISPLAY
            && (*setting).DataLength == 4
        {
            let value = std::ptr::addr_of!((*setting).Data)
                .cast::<u32>()
                .read_unaligned();
            HUB.set(Part::Display, display_hidden(value));
        }
    }
    0
}
unsafe extern "system" fn session(h: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    if msg == WM_WTSSESSION_CHANGE {
        if let Some(locked) = locks(w.0 as u32) {
            HUB.set(Part::Lock, locked);
        }
        return LRESULT(0);
    }
    // SAFETY: default handling for this thread's own window.
    unsafe { DefWindowProcW(h, msg, w, l) }
}
/// The whole process life: both registrations are never undone.
fn watch() {
    // Both outlive every callback: this function never returns once registered.
    let mut params = DEVICE_NOTIFY_SUBSCRIBE_PARAMETERS {
        Callback: Some(power),
        Context: std::ptr::null_mut(),
    };
    let mut token = std::ptr::null_mut();
    // SAFETY: `params` lives on this never-ending thread; the window is message-only, never
    // shown, and pumped here.
    unsafe {
        let _ = PowerSettingRegisterNotification(
            &SESSION_DISPLAY,
            DEVICE_NOTIFY_CALLBACK,
            HANDLE((&raw mut params).cast()),
            &mut token,
        );
        let class = w!("GlassV2.Screen");
        RegisterClassW(&WNDCLASSW {
            lpfnWndProc: Some(session),
            lpszClassName: class,
            ..Default::default()
        });
        let window = CreateWindowExW(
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
        if let Ok(window) = window {
            let _ = WTSRegisterSessionNotification(window, NOTIFY_FOR_THIS_SESSION);
        }
        let mut m = MSG::default();
        while GetMessageW(&mut m, None, 0, 0).as_bool() {
            DispatchMessageW(&m);
        }
        // Not reached (nothing posts WM_QUIT); park so `params` stays alive if it ever is.
        loop {
            std::thread::park();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};
    #[test]
    fn only_off_and_lock_hide_the_screen() {
        assert!(display_hidden(0));
        assert!(!display_hidden(1), "on");
        assert!(!display_hidden(2), "dimmed is still seen");
        assert_eq!(locks(7), Some(true), "WTS_SESSION_LOCK");
        assert_eq!(locks(8), Some(false), "WTS_SESSION_UNLOCK");
        assert_eq!(locks(5), None, "a sign-in says nothing about the lock");
    }
    #[test]
    fn an_unlock_counts_once_and_only_when_it_can_be_seen() {
        let hub = Hub::new();
        let count = || hub.state().unlocks;
        hub.set(Part::Display, true);
        hub.set(Part::Display, false);
        assert_eq!(count(), 0, "the display alone is no unlock");
        hub.set(Part::Lock, true);
        hub.set(Part::Display, true);
        hub.set(Part::Lock, false);
        assert_eq!(count(), 0, "unlocked in the dark");
        hub.set(Part::Display, false);
        assert_eq!(count(), 1);
        hub.set(Part::Lock, false);
        hub.set(Part::Display, false);
        assert_eq!(count(), 1, "told once");
        hub.set(Part::Lock, true);
        hub.set(Part::Lock, false);
        assert_eq!(count(), 2);
    }
    #[test]
    fn the_first_unlock_of_a_day_is_told_once() {
        let mut last = 0;
        assert!(first_of_day(&mut last, 20261223));
        assert!(!first_of_day(&mut last, 20261223));
        assert!(first_of_day(&mut last, 20261224));
        assert_eq!(last, 20261224);
    }
    #[test]
    fn listeners_hear_changes_and_waiters_wake() {
        let hub = Arc::new(Hub::new());
        let calls = Arc::new(AtomicUsize::new(0));
        let seen = calls.clone();
        let id = hub.add(Arc::new(move || {
            seen.fetch_add(1, Relaxed);
        }));
        assert!(!hub.off() && hub.wait_on(Duration::ZERO), "on by default");
        hub.set(Part::Display, true);
        hub.set(Part::Lock, true);
        hub.set(Part::Display, false);
        assert!(hub.off(), "still locked");
        assert_eq!(calls.load(Relaxed), 1, "one change so far");
        assert!(!hub.wait_on(Duration::from_millis(1)));
        let other = hub.clone();
        let waiter = std::thread::spawn(move || other.wait_on(Duration::from_secs(5)));
        hub.set(Part::Lock, false);
        assert!(waiter.join().expect("waiter"));
        assert_eq!(calls.load(Relaxed), 2);
        hub.remove(id);
        hub.set(Part::Lock, true);
        assert_eq!(calls.load(Relaxed), 2, "dropped listeners stay quiet");
    }
}
