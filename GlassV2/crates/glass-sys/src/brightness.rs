//! "The panel's brightness changed" (M10: an open panel follows the brightness keys). Windows'
//! own WMI event, waited for on one thread that starts with the first listener; no polling.
use std::sync::{
    Arc, Mutex, Once, PoisonError,
    atomic::{AtomicU32, AtomicU64, Ordering::Relaxed},
};
use windows::{
    Win32::System::{Com::*, Variant::*, Wmi::*},
    core::{BSTR, Result, w},
};

type Wake = Arc<dyn Fn() + Send + Sync>;
static WAKES: Mutex<Vec<(u64, Wake)>> = Mutex::new(Vec::new());
static GENERATION: AtomicU32 = AtomicU32::new(0);

fn wakes() -> std::sync::MutexGuard<'static, Vec<(u64, Wake)>> {
    WAKES.lock().unwrap_or_else(PoisonError::into_inner)
}
/// Bumped on each change.
pub fn generation() -> u32 {
    GENERATION.load(Relaxed)
}
/// A listener; dropping it stops the calls.
pub struct Watch(u64);
impl Drop for Watch {
    fn drop(&mut self) {
        wakes().retain(|w| w.0 != self.0);
    }
}
/// `wake` runs (on the watcher's thread) after each change: keep it cheap.
#[must_use]
pub fn subscribe(wake: impl Fn() + Send + Sync + 'static) -> Watch {
    static START: Once = Once::new();
    static NEXT: AtomicU64 = AtomicU64::new(1);
    let id = NEXT.fetch_add(1, Relaxed);
    wakes().push((id, Arc::new(wake)));
    // Tests never open the real event stream.
    if !cfg!(test) {
        START.call_once(|| {
            let _ = std::thread::Builder::new()
                .name("glass-brightness".into())
                .spawn(watch);
        });
    }
    Watch(id)
}
/// WMI repeats a level; only a different one is news.
fn news(last: &mut Option<u32>, level: u32) -> bool {
    last.replace(level) != Some(level)
}
fn changed(last: &mut Option<u32>, level: u32) {
    if !news(last, level) {
        return;
    }
    GENERATION.fetch_add(1, Relaxed);
    let game = crate::desktop::game_holds_screen();
    if !wakes_now(game, crate::screen::off()) {
        return;
    }
    let all: Vec<Wake> = wakes().iter().map(|w| w.1.clone()).collect();
    for wake in all {
        wake()
    }
}
fn watch() {
    // SAFETY: this thread's own apartment, kept for the process's life.
    if unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) }.is_err() {
        return;
    }
    let mut last = None;
    let mut wait = 1;
    // WMI can be slow at sign-in and drops out on driver changes: try again, ever more slowly.
    // shortcut: a machine with no WMI brightness retries once a minute, stop after N if it shows.
    loop {
        // SAFETY: COM objects made and used on this thread only.
        let _ = unsafe { session(&mut last) };
        std::thread::sleep(std::time::Duration::from_secs(wait));
        wait = (wait * 2).min(60);
    }
}
/// # Safety
/// COM is initialized (multithreaded) on this thread.
unsafe fn session(last: &mut Option<u32>) -> Result<()> {
    // SAFETY: one WMI enumerator; each event object is read once.
    unsafe {
        let locator: IWbemLocator = CoCreateInstance(&WbemLocator, None, CLSCTX_INPROC_SERVER)?;
        let empty = BSTR::new();
        let services = locator.ConnectServer(
            &BSTR::from(r"ROOT\WMI"),
            &empty,
            &empty,
            &empty,
            0,
            &empty,
            None,
        )?;
        CoSetProxyBlanket(
            &services,
            10,
            0,
            None,
            RPC_C_AUTHN_LEVEL_CALL,
            RPC_C_IMP_LEVEL_IMPERSONATE,
            None,
            EOAC_NONE,
        )?;
        let events = services.ExecNotificationQuery(
            &BSTR::from("WQL"),
            &BSTR::from("SELECT * FROM WmiMonitorBrightnessEvent"),
            WBEM_FLAG_FORWARD_ONLY | WBEM_FLAG_RETURN_IMMEDIATELY,
            None,
        )?;
        loop {
            let mut row = [None];
            let mut count = 0;
            events.Next(-1, &mut row, &mut count).ok()?;
            let Some(item) = row[0].take() else { continue };
            let mut value = VARIANT::default();
            item.Get(w!("Brightness"), 0, &mut value, None, None)?;
            let raw = if value.Anonymous.Anonymous.vt == VT_UI1 {
                u32::from(value.Anonymous.Anonymous.Anonymous.bVal)
            } else {
                u32::try_from(&value)?
            };
            changed(last, raw);
        }
    }
}

#[test]
fn a_change_wakes_listeners_once_per_level() {
    let heard = Arc::new(AtomicU32::new(0));
    let seen = heard.clone();
    let watch = subscribe(move || {
        seen.fetch_add(1, Relaxed);
    });
    let (mut last, before) = (None, generation());
    for level in [40, 40, 45] {
        changed(&mut last, level);
    }
    assert_eq!((heard.load(Relaxed), generation() - before), (2, 2));
    drop(watch);
    changed(&mut last, 50);
    assert_eq!(heard.load(Relaxed), 2);
}
/// Nothing is woken for a level that moves in a game or with the screen dark.
fn wakes_now(game: bool, off: bool) -> bool {
    !game && !off
}
#[test]
fn a_level_change_wakes_nobody_in_a_game_or_in_the_dark() {
    assert!(wakes_now(false, false));
    assert!(!wakes_now(true, false) && !wakes_now(false, true));
}
