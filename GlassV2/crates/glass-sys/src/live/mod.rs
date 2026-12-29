//! Live island sources (V1 LiveSources.cs, Downloads.cs): a call in progress, Explorer
//! copying files, browser downloads, VPN / mobile hotspot and Bluetooth headphones.
//! One worker thread waits on Windows' own notifications; it reads on a timer only while
//! something is live, never faster than V1 did. Titles, names and paths reach the bar only:
//! nothing here is logged.
mod calls;
mod copies;
mod downloads;
mod earbuds;
mod launchers;
mod marks;
mod net;
mod recording;
mod requests;
mod shelf;
mod sky;
pub use launchers::steam_root;
pub use marks::{
    DownloadMark, DownloadMarks, download_generation, download_marks, watch_downloads,
};
pub use shelf::drag_out;
pub use sky::{describe, rain_line};

pub use downloads::{browsers, eta, size};
pub use requests::{
    Confirm, MAX_TIMER, PasteUndo, Request, chime, confirm, confirm_paste, eye_break, filetime_now,
    parse_timer, restore, restore_without_replacing, start_focus, start_stopwatch, start_timer,
};
use std::{
    os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicU32, Ordering},
    },
    time::{Duration, Instant},
};
use windows::Win32::{
    Foundation::*,
    System::{Com::*, Threading::*},
    UI::WindowsAndMessaging::*,
};

#[derive(Clone, Debug, PartialEq)]
pub struct Call {
    /// "Discord", "Google Meet", a browser tab's name, or "Call".
    pub app: String,
    pub since: Instant,
    /// The default communications mic.
    pub muted: bool,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Copying {
    /// Explorer copy windows on screen.
    pub jobs: u32,
    pub percent: Option<u8>,
}
#[derive(Clone, Debug, PartialEq)]
pub struct Download {
    pub key: String,
    pub name: String,
    pub source: &'static str,
    pub done: u64,
    /// 0: unknown.
    pub total: u64,
    /// Bytes a second, smoothed (0: unknown or stalled).
    pub speed: f64,
    pub finished: bool,
}
impl Download {
    pub fn fraction(&self) -> Option<f32> {
        (self.total > 0).then(|| (self.done as f64 / self.total as f64).min(1.) as f32)
    }
    pub fn left(&self) -> Option<Duration> {
        (self.total > 0 && self.speed > 0. && !self.finished).then(|| {
            Duration::from_secs_f64(self.total.saturating_sub(self.done) as f64 / self.speed)
        })
    }
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Earbuds {
    pub name: String,
    pub level: Option<u8>,
}
/// The first weather city now (sky.rs), for the idle island and the rain alert.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Weather {
    pub temp: i32,
    /// WMO weather code.
    pub code: i32,
    /// Rain coming within the hour: (spell number, minutes until it starts). A new spell has
    /// a new number, so it is told once (V1 `rainTold`).
    pub rain: Option<(u32, u32)>,
}
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Snapshot {
    /// Earliest Windows Clock timer deadline (FILETIME). Clock owns the alert.
    pub clock_due: Option<i64>,
    /// Only while the island wants it (idle "Weather" or the rain alert) and a city is set.
    pub weather: Option<Weather>,
    /// Active capture independent of app recognition and the call grace period.
    pub mic_active: bool,
    pub mic_apps: String,
    pub call_app_muted: bool,
    pub call: Option<Call>,
    pub copy: Option<Copying>,
    /// Finished ones first (kept 8 s), then the biggest.
    pub downloads: Vec<Download>,
    /// The same downloads for "Shut down when done" (when_done.rs): a number that stays through
    /// every rename, and whether it has finished.
    pub work: Vec<(u64, bool)>,
    /// Browser downloads that stopped growing a while ago (paused): not on the island.
    pub quiet: Vec<u64>,
    /// Copy windows that went away unfinished, counted since the start.
    pub copy_lost: u64,
    /// The internet went or came back (bumped per settled change, true: back). Wi-Fi only.
    pub internet: Option<(u32, bool)>,
    /// The connected VPN's name.
    pub vpn: Option<String>,
    /// Mobile hotspot on: its client count.
    pub hotspot: Option<u32>,
    pub earbuds: Option<Earbuds>,
    /// Bumped when a Bluetooth audio device connects (after its first battery read).
    pub connected: u32,
    /// The last copy (bumped per copy) and what it was: "Image", "“text”", "3 files". Shown
    /// only, never logged.
    pub copied: Option<(u32, String)>,
    /// A ShareX recording: when it started.
    pub recording: Option<Instant>,
}

const CALLS: u32 = 1;
const CALL_DEVICES: u32 = 2;
const COPIES: u32 = 4;
const NET: u32 = 8;
const BLUETOOTH: u32 = 16;
const REQUESTS: u32 = 32;
const CLIPBOARD: u32 = 64;
const RECORDING: u32 = 128;
const SKY: u32 = 256;
const CLOCK_STATE: u32 = 512;
const STEAM: u32 = 1024;
const STOP: u32 = 1 << 31;

/// Callbacks only set a bit and the worker's event.
struct Signal {
    event: OwnedHandle,
    dirty: AtomicU32,
    clock_held: AtomicBool,
    steam: AtomicBool,
}
impl Signal {
    fn new() -> windows::core::Result<Arc<Self>> {
        // SAFETY: unnamed auto-reset event transferred exactly once to OwnedHandle.
        let event =
            unsafe { OwnedHandle::from_raw_handle(CreateEventW(None, false, false, None)?.0) };
        Ok(Arc::new(Self {
            event,
            dirty: AtomicU32::new(0),
            clock_held: AtomicBool::new(false),
            steam: AtomicBool::new(false),
        }))
    }
    fn handle(&self) -> HANDLE {
        HANDLE(self.event.as_raw_handle())
    }
    fn mark(&self, bits: u32) {
        self.dirty.fetch_or(bits, Ordering::Release);
        // SAFETY: the event lives at least as long as this borrow.
        unsafe {
            let _ = SetEvent(self.handle());
        }
    }
    fn take(&self) -> u32 {
        self.dirty.swap(0, Ordering::AcqRel)
    }
}

pub struct Feed {
    signal: Arc<Signal>,
    latest: Arc<Mutex<Option<Snapshot>>>,
    started: Arc<AtomicBool>,
}
impl Feed {
    /// Suspend the scheduled-toast probe until the bar has the screen again.
    pub fn hold_clock(&self, held: bool) {
        if self.signal.clock_held.swap(held, Ordering::AcqRel) != held {
            self.signal.mark(CLOCK_STATE);
        }
    }

    /// Steam and Epic downloads on or off (off: no watch, no read). Off until the bar says.
    pub fn set_steam(&self, on: bool) {
        if self.signal.steam.swap(on, Ordering::AcqRel) != on {
            self.signal.mark(STEAM);
        }
    }

    /// The newest snapshot since the last call, if anything changed.
    pub fn take(&self) -> Option<Snapshot> {
        self.latest.lock().ok()?.take()
    }
    /// The worker started (COM and its hooks are up).
    pub fn running(&self) -> bool {
        self.started.load(Ordering::Acquire)
    }
    /// Timers, stopwatches and confirmations other processes sent since the last call.
    pub fn requests(&self) -> Vec<Request> {
        requests::take()
    }
}
/// A game (by install folder, V1 GameSession) owns the foreground: its file name, shown only.
pub fn game_now() -> Option<String> {
    if !crate::desktop::game_foreground() {
        return None;
    }
    let mut pid = 0;
    // SAFETY: borrowed foreground handle, writable pid.
    unsafe { GetWindowThreadProcessId(GetForegroundWindow(), Some(&mut pid)) };
    let path = crate::desktop::process_file(pid).ok()?;
    Some(
        std::path::Path::new(&path)
            .file_stem()?
            .to_string_lossy()
            .into_owned(),
    )
}
impl Drop for Feed {
    fn drop(&mut self) {
        self.signal.mark(STOP)
    }
}

/// Start the worker. `wake` runs (on the worker) after each changed snapshot.
pub fn start(wake: impl Fn() + Send + 'static) -> windows::core::Result<Feed> {
    let signal = Signal::new()?;
    let latest = Arc::new(Mutex::new(None));
    let started = Arc::new(AtomicBool::new(false));
    let feed = Feed {
        signal: signal.clone(),
        latest: latest.clone(),
        started: started.clone(),
    };
    std::thread::Builder::new()
        .name("glass-live".into())
        .spawn(move || {
            // SAFETY: this worker's own apartment, matched by CoUninitialize below.
            if unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) }.is_err() {
                return;
            }
            run(&signal, &latest, &started, &wake);
            // SAFETY: balances the successful CoInitializeEx above.
            unsafe { CoUninitialize() }
        })
        .map_err(|_| windows::core::Error::from(E_FAIL))?;
    Ok(feed)
}

// Clock can be closed while its timer runs. Inspect only action metadata.
fn timer_arguments(args: &str) -> bool {
    args.split(['?', '&']).any(|part| {
        part.split_once('=').is_some_and(|(key, value)| {
            key.to_ascii_lowercase().ends_with("type") && value.eq_ignore_ascii_case("timer")
        })
    })
}

fn clock_is_timer(doc: &windows::Data::Xml::Dom::XmlDocument) -> windows::core::Result<bool> {
    // Timers may identify themselves in launch metadata without custom actions.
    let args = doc.SelectNodes(windows::core::h!("/toast/@launch | //action/@arguments"))?;
    for i in 0..args.Length()? {
        if timer_arguments(&args.Item(i)?.InnerText()?.to_string_lossy()) {
            return Ok(true);
        }
    }
    Ok(false)
}

fn clock_deadline() -> windows::core::Result<Option<i64>> {
    use windows::{UI::Notifications::ToastNotificationManager, core::h};
    let clock = ToastNotificationManager::CreateToastNotifierWithId(h!(
        "Microsoft.WindowsAlarms_8wekyb3d8bbwe!App"
    ))?;
    let scheduled = clock.GetScheduledToastNotifications()?;
    let now = filetime_now();
    let mut earliest = None;
    let mut failure = None;
    for i in 0..scheduled.Size()? {
        // An entry may disappear mid-read. Still inspect the other timers.
        let read = || -> windows::core::Result<Option<i64>> {
            let toast = scheduled.GetAt(i)?;
            let end = toast.DeliveryTime()?.UniversalTime;
            if end <= now || earliest.is_some_and(|old| old <= end) {
                return Ok(None);
            }
            Ok(clock_is_timer(&toast.Content()?)?.then_some(end))
        };
        match read() {
            Ok(Some(end)) => earliest = Some(end),
            Ok(None) => {}
            Err(err) => failure = Some(err),
        }
    }
    if earliest.is_none()
        && let Some(err) = failure
    {
        return Err(err);
    }
    Ok(earliest)
}

#[test]
fn clock_reads_launch_and_actions_but_not_alarm_text() -> windows::core::Result<()> {
    use windows::{
        Data::Xml::Dom::XmlDocument,
        core::{HSTRING, Interface, RuntimeName, h},
    };
    let _worker = crate::status::Worker::new()?;
    // SAFETY: Worker initialized COM and the runtime name is a fixed Windows class.
    let doc: XmlDocument = unsafe {
        windows::Win32::System::WinRT::RoActivateInstance(&HSTRING::from(XmlDocument::NAME))?
    }
    .cast()?;
    doc.LoadXml(h!(r#"<toast launch="type=Timer"/>"#))?;
    assert!(clock_is_timer(&doc)?);
    doc.LoadXml(h!(
        r#"<toast><actions><action arguments="type=Timer"/></actions></toast>"#
    ))?;
    assert!(clock_is_timer(&doc)?);
    doc.LoadXml(h!(
        r#"<toast launch="type=Alarm"><text>type=Timer</text></toast>"#
    ))?;
    assert!(!clock_is_timer(&doc)?);
    Ok(())
}

#[test]
fn clock_filters_alarms_and_non_timer_values() {
    assert!(timer_arguments("action=dismiss&Type=Timer&id=1"));
    assert!(!timer_arguments("type=alarm&label=timer"));
    assert!(!timer_arguments("type=timerExpired"));
}

#[test]
#[ignore = "needs a real running Windows Clock timer"]
fn installed_clock_deadline() -> windows::core::Result<()> {
    assert!(!crate::desktop::game_holds_screen());
    // SAFETY: initialize this thread and balance a successful call.
    unsafe { CoInitializeEx(None, COINIT_MULTITHREADED).ok()? };
    let result = clock_deadline();
    // SAFETY: same test thread.
    unsafe { CoUninitialize() };
    assert!(result?.is_some_and(|due| due > filetime_now()));
    Ok(())
}

/// A program people call with (a browser too).
pub(crate) fn is_call_app(exe: &str) -> bool {
    calls::friendly(exe).is_some()
}
pub(crate) use calls::{has_web_mute, unmute_page};

fn run(
    signal: &Arc<Signal>,
    latest: &Mutex<Option<Snapshot>>,
    started: &AtomicBool,
    wake: &dyn Fn(),
) {
    let mut calls = calls::Calls::new(signal.clone());
    let copies = copies::Hook::new(signal.clone());
    let mut copying = copies::Copies::default();
    let mut downloads = downloads::Downloads::new();
    // For the "You're muted" nudge in the HUD's process (muted_talk.rs).
    let app_mute = crate::muted_talk::AppMute::open().ok();
    let tell_mute = |muted| {
        if let Some(m) = &app_mute {
            m.set(muted);
        }
    };
    tell_mute(false);
    // The browsers', Steam's and Epic's lists, shown as one.
    let (mut browsed, mut games): (Vec<Download>, Vec<Download>) = Default::default();
    let mut browsed_work = Vec::new();
    let mut browsed_quiet = Vec::new();
    let mut steam = launchers::Steam::default();
    let mut steam_on = false;
    let (mut epic, mut epic_games) = (crate::epic::Epic::default(), Vec::<Download>::new());
    let mut net = net::Net::new(signal.clone());
    let mut buds = earbuds::Buds::new(signal.clone());
    let window = requests::Window::new(signal.clone());
    let mut recording = recording::Recording::new(Instant::now());
    let mut sky = sky::Sky::new(signal.clone());
    let mut copies_seen = 0u32;
    started.store(true, Ordering::Release);
    let marks = marks::Publisher::new();
    let mut shown = Snapshot::default();
    let mut told_mute = false;
    let mut bits = CALLS | CALL_DEVICES | COPIES | NET | BLUETOOTH;
    let mut dir_ready = false;
    let mut clock_poll = Some(Instant::now());
    // The screen going or coming back is a clock change: hold, or read once.
    let woken = signal.clone();
    let _screen = crate::screen::subscribe(move || woken.mark(CLOCK_STATE));
    loop {
        if bits & STOP != 0 {
            break;
        }
        let now = Instant::now();
        let mut next = shown.clone();
        if bits & CLOCK_STATE != 0 || clock_poll.is_some_and(|at| now >= at) {
            clock_poll = if clock_rests(
                signal.clock_held.load(Ordering::Acquire),
                crate::screen::off(),
            ) {
                None
            } else {
                let game = crate::desktop::game_foreground();
                if !game && let Ok(deadline) = clock_deadline() {
                    next.clock_due = deadline;
                }
                Some(now + clock_wait(next.clock_due.is_some(), game))
            };
        }
        if bits & (CALLS | CALL_DEVICES) != 0 || calls.due().is_some_and(|t| t <= now) {
            (
                next.call,
                next.mic_active,
                next.call_app_muted,
                next.mic_apps,
            ) = calls.read(bits & CALL_DEVICES != 0, now);
            let muted = next.call_app_muted && calls.alone;
            if muted != told_mute {
                told_mute = muted;
                tell_mute(muted);
            }
        }
        if bits & COPIES != 0 || copying.due().is_some_and(|t| t <= now) {
            next.copy = copying.read(now);
            next.copy_lost = copying.lost();
        }
        if dir_ready || downloads.due().is_some_and(|t| t <= now) {
            (browsed, browsed_work, browsed_quiet) = downloads.read(now);
        }
        if signal.steam.load(Ordering::Acquire) != steam_on {
            steam_on = !steam_on;
            steam = if steam_on {
                launchers::Steam::open(launchers::folders(), now)
            } else {
                launchers::Steam::default()
            };
            epic = if steam_on {
                crate::epic::Epic::open(crate::epic::folders(), now)
            } else {
                crate::epic::Epic::default()
            };
            games.clear();
            epic_games.clear();
        }
        if steam_on {
            let held =
                signal.clock_held.load(Ordering::Acquire) || crate::desktop::game_foreground();
            steam.hold(held, now);
            epic.hold(held, now);
        }
        let running = || crate::desktop::process_running("steam.exe").unwrap_or(true);
        if let Some(list) = steam.read(now, running) {
            games = list;
        }
        let running = || crate::desktop::process_running(crate::epic::LAUNCHER).unwrap_or(true);
        if let Some(list) = epic.read(now, running) {
            epic_games = list;
        }
        next.downloads = merged(&browsed, &[games.as_slice(), &epic_games].concat());
        next.quiet.clone_from(&browsed_quiet);
        next.work = browsed_work.clone();
        next.work
            .extend(games.iter().chain(&epic_games).map(launcher_work));
        if bits & NET != 0 || net.due().is_some_and(|t| t <= now) {
            (next.vpn, next.hotspot) = net.read(now);
            if let Some(online) = net.internet(now) {
                let n = next.internet.map_or(1, |i| i.0.wrapping_add(1));
                next.internet = Some((n, online));
            }
        }
        // An audio device coming or going needs no Bluetooth watcher to be heard.
        let bell = bits & (BLUETOOTH | CALL_DEVICES) != 0;
        if (bell || buds.due().is_some_and(|t| t <= now))
            && let Some((earbuds, connected)) = buds.read(bell, now)
        {
            next.earbuds = earbuds;
            next.connected = next.connected.wrapping_add(connected);
        }
        if bits & CLIPBOARD != 0
            && let Some(what) = window.as_ref().and_then(requests::Window::copied)
        {
            copies_seen = copies_seen.wrapping_add(1);
            next.copied = Some((copies_seen, what));
        }
        if bits & RECORDING != 0 {
            recording.arm(now);
        }
        sky.poll(now);
        if bits & SKY != 0
            && let Some(w) = sky.take()
        {
            next.weather = w;
        }
        if recording.due().is_some_and(|t| t <= now) {
            next.recording = recording.read(now);
        }
        // A request is taken by the bar itself (Feed::requests): only wake it.
        if next.downloads != shown.downloads {
            marks.publish(&shown.downloads, &next.downloads, &|key| {
                downloads.program(key)
            });
        }
        if next != shown || bits & REQUESTS != 0 {
            shown = next;
            if let Ok(mut slot) = latest.lock() {
                *slot = Some(shown.clone());
            }
            wake();
        }
        let due = [
            clock_poll,
            calls.due(),
            copying.due(),
            downloads.due(),
            steam.due(),
            epic.due(),
            net.due(),
            buds.due(),
            recording.due(),
            sky.due(),
        ]
        .into_iter()
        .flatten()
        .min();
        let mut handles = vec![signal.handle()];
        handles.extend(downloads.handle());
        let first = handles.len();
        handles.extend(steam.handles());
        let first_epic = handles.len();
        handles.extend(epic.handles());
        let (woke, changed) = loop {
            let (woke, bits) = sleep(signal, &handles, due);
            dir_ready = first > 1 && woke == 1 && downloads.noticed(Instant::now());
            // Another file in the Downloads folder: no pass.
            if first > 1 && woke == 1 && !dir_ready && bits == 0 && !past(due) {
                continue;
            }
            break (woke, bits);
        };
        if (first..first_epic).contains(&woke) {
            steam.woke(woke - first, Instant::now());
        } else if (first_epic..handles.len()).contains(&woke) {
            epic.woke(woke - first_epic, Instant::now());
        }
        bits = changed;
    }
    tell_mute(false);
    drop(copies);
    drop(window);
}

/// A wake that brought nothing by itself. 0: the change event (its bits may be read already);
/// `handles`: a message; the timeout, which can come up to a millisecond before the time. Anything
/// else is a watched folder, or a failed wait.
fn quiet(woke: usize, bits: u32, handles: usize) -> bool {
    use windows::Win32::Foundation::WAIT_TIMEOUT;
    bits == 0 && (woke == 0 || woke == handles || woke == WAIT_TIMEOUT.0 as usize)
}
fn past(due: Option<Instant>) -> bool {
    due.is_some_and(|t| t <= Instant::now())
}
/// Sleeps until there is something to do; returns which handle woke and the change bits.
/// Window messages alone (the hooks get one for every tooltip and cursor window) go back to
/// sleep: no pass, no process query.
fn sleep(signal: &Signal, handles: &[HANDLE], due: Option<Instant>) -> (usize, u32) {
    loop {
        let ms = due.map_or(INFINITE, |t| {
            t.saturating_duration_since(Instant::now())
                .as_millis()
                .clamp(1, u128::from(INFINITE - 1)) as u32
        });
        // SAFETY: handles stay open for the wait; messages carry the WinEvent callbacks.
        let r = unsafe {
            MsgWaitForMultipleObjectsEx(Some(handles), ms, QS_ALLINPUT, MWMO_INPUTAVAILABLE)
        };
        let woke = r.0.wrapping_sub(WAIT_OBJECT_0.0) as usize;
        pump();
        let bits = signal.take();
        let quiet = quiet(woke, bits, handles.len());
        if !quiet || past(due) {
            return (woke, bits);
        }
    }
}

/// The Clock lookup only feeds a countdown on screen (Windows rings the timer itself).
fn clock_rests(bar_holds: bool, screen_off: bool) -> bool {
    bar_holds || screen_off
}
#[test]
fn the_clock_lookup_rests_while_nobody_can_see_it() {
    assert!(clock_rests(true, false) && clock_rests(false, true));
    assert!(!clock_rests(false, false));
}
/// How often the Clock's scheduled timer is looked up: closely while one runs, and hardly ever
/// behind a game, where nothing is looked up.
fn clock_wait(timer: bool, game: bool) -> Duration {
    Duration::from_secs(if game {
        60
    } else if timer {
        2
    } else {
        15
    })
}

/// A launcher's game keeps its key for the whole download.
fn launcher_work(d: &Download) -> (u64, bool) {
    use std::hash::{DefaultHasher, Hash, Hasher};
    let mut h = DefaultHasher::new();
    d.key.hash(&mut h);
    (h.finish(), d.finished)
}
/// Finished ones first, then the biggest.
fn merged(browsed: &[Download], games: &[Download]) -> Vec<Download> {
    let mut all = [browsed, games].concat();
    // Stable: finished ones keep their source's newest-first order.
    all.sort_by_key(|d| {
        let size = if d.finished { 0 } else { d.total.max(d.done) };
        (!d.finished, std::cmp::Reverse(size))
    });
    all
}

fn pump() {
    let mut msg = MSG::default();
    // SAFETY: this thread's own queue; only WinEvent callbacks are expected.
    unsafe {
        while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
}

/// V1 `Short`: at most `n` characters, the last one an ellipsis.
pub fn short(s: &str, n: usize) -> String {
    if s.chars().count() > n {
        let mut t: String = s.chars().take(n.saturating_sub(1)).collect();
        t.push('…');
        t
    } else {
        s.into()
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_wake_with_no_change_and_nothing_due_makes_no_pass() {
        use super::*;
        let signal = Signal::new().expect("event");
        let mut msg = MSG::default();
        // SAFETY: this test thread's own queue: made, then given one empty message, as a
        // tooltip or cursor window gives the hooks.
        let post = |msg: &mut MSG| unsafe {
            let _ = PeekMessageW(msg, None, 0, 0, PM_NOREMOVE);
            PostThreadMessageW(GetCurrentThreadId(), WM_NULL, WPARAM(0), LPARAM(0)).expect("post");
        };
        post(&mut msg);
        let due = Instant::now() + Duration::from_millis(150);
        let (_, bits) = sleep(&signal, &[signal.handle()], Some(due));
        assert_eq!(bits, 0);
        assert!(Instant::now() >= due, "woke for a message alone");
        // The wait counts whole milliseconds: a timeout just short of the time is no pass.
        assert!(quiet(258, 0, 1), "an early timeout");
        assert!(quiet(1, 0, 1) && !quiet(1, 0, 2) && !quiet(258, COPIES, 1));
        // A change still wakes at once.
        post(&mut msg);
        signal.mark(COPIES);
        let far = Instant::now() + Duration::from_secs(60);
        assert_eq!(sleep(&signal, &[signal.handle()], Some(far)).1, COPIES);
        assert!(Instant::now() < far);
    }
    #[test]
    fn an_idle_clock_is_looked_up_rarely() {
        use super::clock_wait;
        assert_eq!(clock_wait(true, false).as_secs(), 2);
        assert_eq!(clock_wait(false, false).as_secs(), 15);
        assert_eq!(clock_wait(true, true).as_secs(), 60);
    }
    #[test]
    fn short_keeps_or_ellipsizes() {
        assert_eq!(super::short("Discord", 14), "Discord");
        assert_eq!(super::short("Microsoft Teams Call", 14), "Microsoft Tea…");
    }
}

/// Real machine, read-only: the worker starts, reads once and stops. Prints only what kinds
/// are live, never names.
#[test]
#[ignore = "reads this machine's devices"]
fn feed_smoke() {
    let feed = start(|| {}).expect("start");
    std::thread::sleep(Duration::from_secs(5));
    assert!(feed.running());
    let s = feed.take().unwrap_or_default();
    println!(
        "call={} copy={} downloads={} vpn={} hotspot={:?} earbuds={} battery_known={}",
        s.call.is_some(),
        s.copy.is_some(),
        s.downloads.len(),
        s.vpn.is_some(),
        s.hotspot,
        s.earbuds.is_some(),
        s.earbuds.as_ref().is_some_and(|e| e.level.is_some())
    );
}
