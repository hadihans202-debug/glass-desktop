//! Cleaning mode's keyboard block: a low-level keyboard hook that swallows the keys while a black
//! window covers the screen. It gives the keys back by itself: Esc held for [`HOLD`], after
//! [`LIMIT`], when that window is gone or hidden, when [`KeyBlock`] is dropped, and when its
//! thread ends in any way. All of that is decided on the hook's own thread, so a frozen window
//! cannot keep the keyboard. Which keys are pressed is never kept or told.
//!
//! Windows handles Ctrl+Alt+Del, Win+L and the power button before any hook, and the touchpad's
//! gestures are no keys: they always work.
use std::{
    sync::{Arc, Mutex, MutexGuard, PoisonError, mpsc},
    time::{Duration, Instant},
};
use windows::{
    Win32::{
        Foundation::{HWND, LPARAM, LRESULT, WPARAM},
        Graphics::Dwm::{DWMWA_CLOAKED, DwmGetWindowAttribute},
        Media::Audio::*,
        System::Com::*,
        UI::{Input::KeyboardAndMouse::VK_ESCAPE, WindowsAndMessaging::*},
    },
    core::Interface,
};

/// So long Esc is held to unlock.
pub const HOLD: Duration = Duration::from_millis(1500);
/// The keys come back after this, whatever happens.
pub const LIMIT: Duration = Duration::from_secs(120);
/// The window is looked at this often.
const LOOK: Duration = Duration::from_millis(250);
/// The Esc that unlocked is still down: its repeats must not reach the app below. At most so long.
const LET_GO: Duration = Duration::from_secs(5);

/// Why the keys are back.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ended {
    Held,
    TimeUp,
    /// The black window is gone, hidden, or on another desktop.
    NoWindow,
    /// Windows refused the hook, the owner clicked Unlock, or the thread stopped.
    Stopped,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Phase {
    On,
    /// Unlocked by a held Esc: only that Esc is still swallowed, until it comes up.
    Letting(Instant),
    Off,
}
/// Every rule, with no Windows in it.
struct Gate {
    phase: Phase,
    since: Instant,
    /// Esc is down since then.
    esc: Option<Instant>,
    /// The keys whose press was swallowed: only their release is swallowed too. The Enter that
    /// started the mode comes up under the hook, and the app must hear that.
    down: [bool; 256],
    ended: Option<Ended>,
}
impl Gate {
    fn new(now: Instant) -> Self {
        Self {
            phase: Phase::On,
            since: now,
            esc: None,
            down: [false; 256],
            ended: None,
        }
    }
    /// A key goes down or up. True: swallow it.
    fn key(&mut self, vk: u32, down: bool, now: Instant) -> bool {
        let esc = vk == u32::from(VK_ESCAPE.0);
        match self.phase {
            Phase::Off => false,
            Phase::Letting(_) => {
                if esc && !down {
                    self.phase = Phase::Off;
                }
                esc
            }
            Phase::On => {
                let known = &mut self.down[(vk & 0xff) as usize];
                let was = std::mem::replace(known, down);
                if esc && down {
                    self.esc.get_or_insert(now);
                } else if esc {
                    self.esc = None;
                }
                down || was
            }
        }
    }
    /// One look at the clock and the window.
    fn look(&mut self, now: Instant, window: bool) {
        let past = |t: Instant| now.saturating_duration_since(t);
        match self.phase {
            Phase::On => {
                let held = self.esc.is_some_and(|t| past(t) >= HOLD);
                if !window {
                    self.end(Ended::NoWindow, Phase::Off);
                } else if held || past(self.since) >= LIMIT {
                    let why = if held { Ended::Held } else { Ended::TimeUp };
                    let left = self.esc.map_or(Phase::Off, |_| Phase::Letting(now));
                    self.end(why, left);
                }
            }
            Phase::Letting(t) if past(t) >= LET_GO => self.phase = Phase::Off,
            _ => {}
        }
    }
    fn end(&mut self, why: Ended, phase: Phase) {
        self.phase = phase;
        self.ended.get_or_insert(why);
    }
    /// How long the next look can wait.
    fn wait(&self, now: Instant) -> Duration {
        let due = self.esc.map_or(self.since + LIMIT, |t| t + HOLD);
        LOOK.min(due.saturating_duration_since(now))
            .max(Duration::from_millis(1))
    }
}
type Shared = Arc<Mutex<Gate>>;
type Wake = Arc<dyn Fn() + Send + Sync>;
fn lock(gate: &Mutex<Gate>) -> MutexGuard<'_, Gate> {
    gate.lock().unwrap_or_else(PoisonError::into_inner)
}

/// What the block's thread needs of Windows; the tests have their own.
trait Os {
    /// The real hook. Dropping it takes it out.
    type Hook;
    fn hook(&mut self) -> Option<Self::Hook>;
    fn window(&mut self) -> bool;
    fn now(&mut self) -> Instant;
    /// Keys come in meanwhile.
    fn wait(&mut self, most: Duration);
}
/// Holds the hook until the gate is off. Whatever ends it, a panic too, the keys are back.
fn guard(os: &mut impl Os, gate: &Mutex<Gate>, wake: &dyn Fn()) {
    struct Back<'a>(&'a Mutex<Gate>, &'a dyn Fn());
    impl Drop for Back<'_> {
        fn drop(&mut self) {
            lock(self.0).end(Ended::Stopped, Phase::Off);
            (self.1)();
        }
    }
    let _back = Back(gate, wake);
    let mut told = false;
    let mut hook = None;
    loop {
        let (now, window) = (os.now(), os.window());
        let (off, ended, wait) = {
            let mut g = lock(gate);
            g.look(now, window);
            (g.phase == Phase::Off, g.ended.is_some(), g.wait(now))
        };
        if off {
            return;
        }
        if ended && !told {
            told = true;
            wake();
        }
        if hook.is_none() {
            hook = os.hook();
            if hook.is_none() {
                return;
            }
        }
        os.wait(wait);
    }
}

/// The keyboard is off while this lives (see the module's words for all that ends it sooner).
pub struct KeyBlock(Shared);
impl KeyBlock {
    /// `window` is the black window, on screen already. `wake` is called, from other threads,
    /// when Esc goes down or up and when the keys are back: keep it cheap.
    pub fn start(window: isize, wake: impl Fn() + Send + Sync + 'static) -> Self {
        let gate: Shared = Arc::new(Mutex::new(Gate::new(Instant::now())));
        let (shared, wake): (_, Wake) = (gate.clone(), Arc::new(wake));
        crate::named("key-block", move || {
            let mut os = Real {
                window,
                gate: shared.clone(),
                wake: wake.clone(),
            };
            guard(&mut os, &shared, &*wake);
        });
        Self(gate)
    }
    pub fn ended(&self) -> Option<Ended> {
        lock(&self.0).ended
    }
    /// Esc is being held, and has not unlocked yet.
    pub fn holding(&self) -> bool {
        let g = lock(&self.0);
        g.phase == Phase::On && g.esc.is_some()
    }
}
impl Drop for KeyBlock {
    fn drop(&mut self) {
        let mut g = lock(&self.0);
        // (an Esc that unlocked and is still down comes up by itself, or after `LET_GO`)
        if g.phase == Phase::On {
            g.end(Ended::Stopped, Phase::Off);
        }
    }
}

struct Real {
    window: isize,
    gate: Shared,
    wake: Wake,
}
/// The gate the hook asks: Windows gives its callback nothing of ours.
static SLOT: Mutex<Option<(Shared, Wake)>> = Mutex::new(None);
fn slot() -> MutexGuard<'static, Option<(Shared, Wake)>> {
    SLOT.lock().unwrap_or_else(PoisonError::into_inner)
}
struct Hook(HHOOK);
impl Drop for Hook {
    fn drop(&mut self) {
        // SAFETY: set by this thread in `Real::hook`, taken out once.
        let _ = unsafe { UnhookWindowsHookEx(self.0) };
    }
}
impl Os for Real {
    type Hook = Hook;
    fn hook(&mut self) -> Option<Hook> {
        // Tests never touch the real keyboard.
        if cfg!(test) {
            return None;
        }
        *slot() = Some((self.gate.clone(), self.wake.clone()));
        // SAFETY: this thread waits in `wait`, where the callback runs, until `Hook` is dropped.
        unsafe { SetWindowsHookExW(WH_KEYBOARD_LL, Some(callback), None, 0) }
            .ok()
            .map(Hook)
    }
    fn window(&mut self) -> bool {
        let hwnd = HWND(self.window as _);
        let mut cloaked = 0u32;
        // SAFETY: reads of a window's state; a gone window answers no.
        unsafe {
            IsWindowVisible(hwnd).as_bool()
                && !IsIconic(hwnd).as_bool()
                && DwmGetWindowAttribute(hwnd, DWMWA_CLOAKED, (&raw mut cloaked).cast(), 4).is_ok()
                && cloaked == 0
        }
    }
    fn now(&mut self) -> Instant {
        Instant::now()
    }
    fn wait(&mut self, most: Duration) {
        // SAFETY: this thread's own queue; the hook's callback runs in here.
        unsafe {
            MsgWaitForMultipleObjectsEx(
                None,
                most.as_millis() as u32,
                QS_ALLINPUT,
                MWMO_INPUTAVAILABLE,
            );
            let mut m = MSG::default();
            while PeekMessageW(&mut m, None, 0, 0, PM_REMOVE).as_bool() {
                DispatchMessageW(&m);
            }
        }
    }
}
impl Drop for Real {
    fn drop(&mut self) {
        let mut slot = slot();
        // (a new block may stand there already)
        if (slot.as_ref()).is_some_and(|(gate, _)| Arc::ptr_eq(gate, &self.gate)) {
            *slot = None;
        }
    }
}
unsafe extern "system" fn callback(code: i32, w: WPARAM, l: LPARAM) -> LRESULT {
    if code == HC_ACTION as i32 {
        // SAFETY: for WH_KEYBOARD_LL, l points at a KBDLLHOOKSTRUCT for this call.
        let key = unsafe { &*(l.0 as *const KBDLLHOOKSTRUCT) };
        // (what a program types is not his hand on the keys)
        if key.flags.0 & LLKHF_INJECTED.0 == 0
            && let Some((gate, wake)) = slot().clone()
        {
            let down = matches!(w.0 as u32, WM_KEYDOWN | WM_SYSKEYDOWN);
            let (swallow, changed) = {
                let mut g = lock(&gate);
                let was = g.esc.is_some();
                let swallow = g.key(key.vkCode, down, Instant::now());
                (swallow, was != g.esc.is_some())
            };
            if changed {
                wake();
            }
            if swallow {
                return LRESULT(1);
            }
        }
    }
    // SAFETY: the event goes on unchanged.
    unsafe { CallNextHookEx(None, code, w, l) }
}

/// Whether a call app or a browser records from a microphone now. When Windows does not answer in
/// half a second it counts as one: the keyboard must not go off in a call.
pub fn in_call() -> bool {
    let (tx, rx) = mpsc::channel();
    crate::named("call-check", move || {
        let _ = tx.send(calling());
    });
    rx.recv_timeout(Duration::from_millis(500)).unwrap_or(true)
}
fn calling() -> bool {
    let Ok(_com) = crate::status::Worker::new() else {
        return true;
    };
    // SAFETY: session states read on this COM worker; no stream is opened.
    unsafe {
        let mics =
            CoCreateInstance::<_, IMMDeviceEnumerator>(&MMDeviceEnumerator, None, CLSCTX_ALL)
                .and_then(|d| d.EnumAudioEndpoints(eCapture, DEVICE_STATE_ACTIVE));
        let Ok(mics) = mics else { return false };
        let sessions = (0..mics.GetCount().unwrap_or(0)).filter_map(|i| {
            let m: IAudioSessionManager2 = mics.Item(i).ok()?.Activate(CLSCTX_ALL, None).ok()?;
            m.GetSessionEnumerator().ok()
        });
        sessions.into_iter().any(|list| {
            (0..list.GetCount().unwrap_or(0)).any(|i| {
                list.GetSession(i).is_ok_and(|s| {
                    s.GetState() == Ok(AudioSessionStateActive)
                        && s.cast::<IAudioSessionControl2>()
                            .and_then(|s| s.GetProcessId())
                            .ok()
                            .and_then(|pid| crate::desktop::process_file(pid).ok())
                            .is_some_and(|exe| crate::live::is_call_app(&exe))
                })
            })
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{cell::Cell, rc::Rc};
    const ESC: u32 = 27;
    const ENTER: u32 = 13;
    const A: u32 = 65;
    const MS: fn(u64) -> Duration = Duration::from_millis;

    /// A pretended Windows: its clock runs only in `wait`, and `acts` press keys or change the
    /// window at their time (ms from the start).
    struct Fake<'a> {
        gate: &'a Mutex<Gate>,
        start: Instant,
        at: u64,
        /// The hook is in.
        hooked: Rc<Cell<bool>>,
        refuse: bool,
        window: bool,
        acts: Vec<(u64, Act)>,
        /// The keys that reached the apps (key, down).
        heard: Vec<(u32, bool)>,
    }
    #[derive(Clone, Copy)]
    enum Act {
        Down(u32),
        Up(u32),
        NoWindow,
        /// The owner clicked Unlock.
        Drop,
        Panic,
    }
    struct FakeHook(Rc<Cell<bool>>);
    impl Drop for FakeHook {
        fn drop(&mut self) {
            self.0.set(false);
        }
    }
    impl Os for Fake<'_> {
        type Hook = FakeHook;
        fn hook(&mut self) -> Option<FakeHook> {
            assert!(!self.hooked.replace(!self.refuse), "one hook");
            (!self.refuse).then(|| FakeHook(self.hooked.clone()))
        }
        fn window(&mut self) -> bool {
            self.window
        }
        fn now(&mut self) -> Instant {
            self.start + MS(self.at)
        }
        fn wait(&mut self, most: Duration) {
            // As Windows does it, a key ends the wait early.
            let end = self.at + most.as_millis() as u64;
            let next = self.acts.first().map_or(end, |a| a.0.min(end));
            self.at = next.max(self.at);
            while self.acts.first().is_some_and(|a| a.0 <= self.at) {
                let now = self.start + MS(self.at);
                let mut key = |vk, down| {
                    if !lock(self.gate).key(vk, down, now) {
                        self.heard.push((vk, down));
                    }
                };
                match self.acts.remove(0).1 {
                    Act::Down(vk) => key(vk, true),
                    Act::Up(vk) => key(vk, false),
                    Act::NoWindow => self.window = false,
                    Act::Drop => lock(self.gate).end(Ended::Stopped, Phase::Off),
                    Act::Panic => panic!("a test's own panic"),
                }
            }
        }
    }
    struct Run {
        ended: Option<Ended>,
        /// ms from the start to the end of the thread.
        at: u64,
        heard: Vec<(u32, bool)>,
        wakes: usize,
    }
    fn run(acts: &[(u64, Act)], refuse: bool, window: bool) -> Run {
        let start = Instant::now();
        let gate = Mutex::new(Gate::new(start));
        let hooked = Rc::new(Cell::new(false));
        let wakes = Cell::new(0);
        let mut os = Fake {
            gate: &gate,
            start,
            at: 0,
            hooked: hooked.clone(),
            refuse,
            window,
            acts: acts.to_vec(),
            heard: vec![],
        };
        let wake = || wakes.set(wakes.get() + 1);
        let work = std::panic::AssertUnwindSafe(|| guard(&mut os, &gate, &wake));
        let _ = std::panic::catch_unwind(work);
        assert!(!hooked.get(), "the hook is always taken out");
        let (at, heard) = (os.at, os.heard);
        let mut g = lock(&gate);
        assert!(g.phase == Phase::Off && !g.key(A, true, start), "keys back");
        Run {
            ended: g.ended,
            at,
            heard,
            wakes: wakes.get(),
        }
    }

    #[test]
    fn esc_held_for_a_second_and_a_half_unlocks() {
        // Windows repeats a held key; it comes up 400 ms after the unlock.
        let mut acts: Vec<_> = (0..20).map(|i| (1000 + i * 100, Act::Down(ESC))).collect();
        acts.push((2900, Act::Up(ESC)));
        let r = run(&acts, false, true);
        assert_eq!((r.ended, r.at), (Some(Ended::Held), 2900));
        assert!(r.heard.is_empty(), "the app below never hears that Esc");
        assert!(r.wakes >= 1);
    }
    #[test]
    fn a_short_esc_does_not_unlock_and_starts_again() {
        let acts = [
            (1000, Act::Down(ESC)),
            (2400, Act::Up(ESC)),
            (2500, Act::Down(ESC)),
            (3900, Act::Up(ESC)),
        ];
        let r = run(&acts, false, true);
        assert_eq!((r.ended, r.at), (Some(Ended::TimeUp), 120_000));
    }
    #[test]
    fn the_unlocking_esc_is_not_waited_for_for_ever() {
        let r = run(&[(0, Act::Down(ESC))], false, true);
        assert_eq!(r.ended, Some(Ended::Held));
        assert_eq!(r.at, 1500 + 5000);
    }
    #[test]
    fn it_ends_by_itself_after_two_minutes() {
        let r = run(&[], false, true);
        assert_eq!((r.ended, r.at), (Some(Ended::TimeUp), 120_000));
    }
    #[test]
    fn a_gone_or_hidden_window_gives_the_keys_back() {
        let r = run(&[(5000, Act::NoWindow)], false, true);
        assert_eq!(r.ended, Some(Ended::NoWindow));
        assert!(r.at <= 5250, "{}", r.at);
        // Even while Esc is down.
        let r = run(&[(10, Act::Down(ESC)), (20, Act::NoWindow)], false, true);
        assert_eq!(r.ended, Some(Ended::NoWindow));
        // Never on screen: never hooked.
        let r = run(&[], false, false);
        assert_eq!((r.ended, r.at), (Some(Ended::NoWindow), 0));
    }
    #[test]
    fn a_click_a_panic_and_a_refused_hook_give_the_keys_back() {
        let r = run(&[(700, Act::Drop)], false, true);
        assert_eq!((r.ended, r.at), (Some(Ended::Stopped), 700));
        let r = run(&[(700, Act::Panic)], false, true);
        assert_eq!((r.ended, r.at), (Some(Ended::Stopped), 700));
        assert!(r.wakes > 0, "the black window hears of it");
        let r = run(&[], true, true);
        assert_eq!((r.ended, r.at), (Some(Ended::Stopped), 0));
    }
    #[test]
    fn keys_are_swallowed_but_not_the_release_of_one_pressed_before() {
        let acts = [
            // The Enter that started the mode comes up.
            (50, Act::Up(ENTER)),
            (100, Act::Down(A)),
            (150, Act::Up(A)),
            (200, Act::Down(ENTER)),
            (250, Act::Up(ENTER)),
            (300, Act::Drop),
        ];
        let r = run(&acts, false, true);
        assert_eq!(r.heard, [(ENTER, false)]);
    }
    #[test]
    fn dropping_the_block_stops_it_but_lets_a_held_esc_come_up() {
        let now = Instant::now();
        let block = |phase| {
            let mut g = Gate::new(now);
            g.phase = phase;
            KeyBlock(Arc::new(Mutex::new(g)))
        };
        let b = block(Phase::On);
        let gate = b.0.clone();
        lock(&gate).key(ESC, true, now);
        assert!(b.holding() && b.ended().is_none());
        drop(b);
        assert_eq!(lock(&gate).phase, Phase::Off);
        let b = block(Phase::Letting(now));
        let gate = b.0.clone();
        assert!(!b.holding());
        drop(b);
        let mut g = lock(&gate);
        assert!(!g.key(A, true, now), "all other keys work at once");
        assert!(g.key(ESC, true, now) && g.key(ESC, false, now));
        assert!(g.phase == Phase::Off && !g.key(ESC, true, now));
    }
    #[test]
    fn a_real_block_never_hooks_in_a_test_and_sees_no_window() {
        let (tx, rx) = mpsc::channel();
        let block = KeyBlock::start(0, move || {
            let _ = tx.send(());
        });
        assert!(rx.recv_timeout(Duration::from_secs(5)).is_ok());
        assert_eq!(block.ended(), Some(Ended::NoWindow));
        assert!(slot().is_none());
    }
}
