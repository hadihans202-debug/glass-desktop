//! In-memory toast snapshots. No serialization, debug text or listener writes.
use std::{
    collections::{HashMap, HashSet},
    hash::{BuildHasher, RandomState},
    sync::{Arc, mpsc},
    time::{Duration, SystemTime, UNIX_EPOCH},
};
use windows::{
    UI::Notifications::{Management::UserNotificationListener, *},
    core::Result,
};
pub mod actions;
pub(crate) mod probe;
pub fn settings() -> Result<()> {
    use windows::{
        Win32::UI::{Shell::*, WindowsAndMessaging::*},
        core::w,
    };
    // SAFETY: fixed system URI, no external arguments or content.
    unsafe {
        if ShellExecuteW(
            None,
            w!("open"),
            w!("ms-settings:notifications"),
            None,
            None,
            SW_SHOWNORMAL,
        )
        .0 as usize
            <= 32
        {
            return Err(windows::Win32::Foundation::E_FAIL.into());
        }
    }
    Ok(())
}
pub fn yesterday() -> i64 {
    use windows::Win32::{Foundation::*, System::Time::*};
    let at = today() - 12 * 3600 * SECOND;
    let ft = FILETIME {
        dwLowDateTime: at as u32,
        dwHighDateTime: (at >> 32) as u32,
    };
    let mut utc = SYSTEMTIME::default();
    let mut local = SYSTEMTIME::default();
    // SAFETY: convert noon on the preceding local date, then resolve midnight with its own DST rule.
    unsafe {
        if FileTimeToSystemTime(&ft, &mut utc).is_err()
            || SystemTimeToTzSpecificLocalTime(None, &utc, &mut local).is_err()
        {
            return today() - 86400 * SECOND;
        }
    }
    midnight(local)
}
pub fn today() -> i64 {
    midnight(crate::preview::time())
}
fn midnight(mut local: windows::Win32::Foundation::SYSTEMTIME) -> i64 {
    local.wHour = 0;
    wall_time(local)
}
fn wall_time(mut local: windows::Win32::Foundation::SYSTEMTIME) -> i64 {
    use windows::Win32::{Foundation::*, System::Time::*};
    local.wMinute = 0;
    local.wSecond = 0;
    local.wMilliseconds = 0;
    let mut utc = SYSTEMTIME::default();
    let mut file = FILETIME::default();
    // SAFETY: current local timezone, stack-owned date and time structures.
    unsafe {
        if TzSpecificLocalTimeToSystemTime(None, &local, &mut utc).is_err()
            || SystemTimeToFileTime(&utc, &mut file).is_err()
        {
            return now();
        }
    }
    ((file.dwHighDateTime as i64) << 32) | i64::from(file.dwLowDateTime)
}
/// Preserve the last dim state while a Glass popup owns focus.
pub fn dimmed(previous: bool) -> bool {
    use windows::Win32::UI::WindowsAndMessaging::*;
    // SAFETY: borrowed foreground handle and caller-owned output buffers.
    unsafe {
        let h = GetForegroundWindow();
        if h.is_invalid() {
            return false;
        }
        let mut pid = 0;
        GetWindowThreadProcessId(h, Some(&mut pid));
        if pid == std::process::id() {
            return previous;
        }
        let mut name = [0u16; 64];
        let n = GetClassNameW(h, &mut name);
        !matches!(
            String::from_utf16_lossy(&name[..n as usize]).as_str(),
            "Progman" | "WorkerW"
        )
    }
}
pub fn sharing() -> bool {
    use windows::Win32::UI::{Shell::*, WindowsAndMessaging::*};
    // SAFETY: state and foreground process are read-only. No titles or content requested.
    unsafe {
        if SHQueryUserNotificationState().map_or(true, |s| s == QUNS_PRESENTATION_MODE) {
            return true;
        }
        let mut pid = 0;
        GetWindowThreadProcessId(GetForegroundWindow(), Some(&mut pid));
        crate::desktop::process_file(pid).is_ok_and(|file| {
            matches!(
                file.rsplit('\\')
                    .next()
                    .unwrap_or_default()
                    .to_ascii_lowercase()
                    .as_str(),
                "screenclippinghost.exe"
                    | "snippingtool.exe"
                    | "screensketch.exe"
                    | "lightshot.exe"
                    | "lightshot64.exe"
            )
        })
    }
}
/// Windows lets banners through. The caller holds them for games itself (`Fullscreen`).
pub fn available() -> bool {
    // SAFETY: read-only shell quiet-state query. Fail closed.
    unsafe { windows::Win32::UI::Shell::SHQueryUserNotificationState().is_ok_and(accepts) }
}
/// Do Not Disturb (quiet time) and presentations hold banners. QUNS_BUSY passes: V1 saw this
/// PC report it at a plain desktop, where it held every banner (V1 L117).
fn accepts(s: windows::Win32::UI::Shell::QUERY_USER_NOTIFICATION_STATE) -> bool {
    use windows::Win32::UI::Shell::*;
    s == QUNS_ACCEPTS_NOTIFICATIONS || s == QUNS_BUSY
}
#[test]
fn busy_desktop_still_shows_banners() {
    use windows::Win32::UI::Shell::*;
    assert!(accepts(QUNS_BUSY));
    assert!(accepts(QUNS_ACCEPTS_NOTIFICATIONS));
    assert!(!accepts(QUNS_QUIET_TIME));
    assert!(!accepts(QUNS_PRESENTATION_MODE));
    assert!(!accepts(QUNS_RUNNING_D3D_FULL_SCREEN));
}
pub const SECOND: i64 = 10_000_000;
pub fn now() -> i64 {
    11644473600 * SECOND
        + (SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos()
            / 100) as i64
}
#[derive(Clone, Copy, Eq, PartialEq, Hash, Ord, PartialOrd)]
pub struct Id(pub u32, pub i64);
#[derive(Clone, PartialEq, Eq)]
pub struct Note {
    pub buttons: Vec<actions::Button>,
    pub icon: Option<crate::pilot_data::Image>,
    pub id: Id,
    pub app: String,
    pub name: String,
    pub title: String,
    pub body: String,
}
pub type Card = Arc<Note>;
/// The last urgent toasts' ids (nothing else of them is kept).
static URGENT: std::sync::Mutex<Vec<Id>> = std::sync::Mutex::new(Vec::new());
fn keep_urgent(id: Id) {
    if let Ok(mut list) = URGENT.lock() {
        list.truncate(63);
        list.insert(0, id);
    }
}
/// A toast whose own `scenario` says call, alarm or reminder: its banner stays longer and
/// shows its buttons at once. Known once its card arrived as fresh.
pub fn urgent(id: Id) -> bool {
    URGENT.lock().is_ok_and(|list| list.contains(&id))
}
pub fn fixtures(n: u32, at: i64) -> Vec<Card> {
    (0..n)
        .map(|i| {
            let name = ["Orchard", "Pavilion", "Alpine", "Daybreak", "Studio"][i as usize % 5];
            let (title, body) = match i % 5 {
                0 => (
                    "Mira",
                    "The photos are ready.\nWhich one should we use for the cover?",
                ),
                1 => (
                    "Design review",
                    "Room 4 is reserved for our afternoon session.",
                ),
                2 => ("Tomorrow’s hike", "Meet at the north trailhead at 8:30."),
                3 => ("Weekend forecast", "Clear skies and a gentle breeze."),
                _ => ("Export complete", "Your new mix is ready to play."),
            };
            Arc::new(Note {
                id: Id(
                    i,
                    at - i64::from(i) * 60 * SECOND - if i >= 10 { 86400 * SECOND } else { 0 },
                ),
                app: name.into(),
                name: name.into(),
                buttons: if i == 0 {
                    vec![
                        actions::Button::fixture("Reply", true),
                        actions::Button::fixture("Mark read", false),
                        actions::Button::fixture("Later", false),
                    ]
                } else {
                    vec![]
                },
                icon: None,
                title: title.into(),
                body: body.into(),
            })
        })
        .collect()
}
fn bounded(s: &str, chars: usize, lines: usize) -> String {
    s.lines()
        .take(lines)
        .flat_map(|s| s.chars().chain(['\n']))
        .take(chars)
        .collect::<String>()
        .trim_end()
        .into()
}
#[test]
fn long_message() {
    assert_eq!(bounded(&"row\n".repeat(450), 2000, 12).lines().count(), 12);
    assert_eq!(bounded(&"🌙".repeat(300), 256, 1).chars().count(), 256);
}
fn read(item: &UserNotification, id: Id) -> Result<Card> {
    let app = item.AppInfo()?;
    let key = app.AppUserModelId()?.to_string_lossy();
    let name = app
        .DisplayInfo()
        .and_then(|d| d.DisplayName())
        .map(|s| s.to_string_lossy())
        .unwrap_or_else(|_| "Notification".into());
    let binding = item
        .Notification()?
        .Visual()?
        .GetBinding(&KnownNotificationBindings::ToastGeneric()?)?;
    let values = binding.GetTextElements()?;
    let mut lines = (0..values.Size()?)
        .filter_map(|i| values.GetAt(i).and_then(|x| x.Text()).ok())
        .map(|s| s.to_string_lossy())
        .filter(|s| !s.trim().is_empty());
    Ok(Arc::new(Note {
        buttons: vec![],
        icon: None,
        id,
        app: key,
        name,
        title: bounded(&lines.next().unwrap_or_default(), 256, 1),
        body: bounded(&lines.take(12).collect::<Vec<_>>().join("\n"), 2000, 12),
    }))
}
fn live(known: &HashMap<Id, Card>) -> Result<Option<Vec<Card>>> {
    use windows::UI::Notifications::Management::UserNotificationListenerAccessStatus as Access;
    let listener = UserNotificationListener::Current()?;
    match listener.GetAccessStatus()? {
        Access::Denied => return Ok(None),
        Access::Allowed => {}
        _ => return Err(windows::core::HRESULT(0x8000000Au32 as i32).into()),
    }
    let items = crate::controls::within(
        listener.GetNotificationsAsync(NotificationKinds::Toast)?,
        Duration::from_secs(3),
    )?;
    let mut cards = Vec::new();
    for i in 0..items.Size()?.min(4096) {
        // A failed enumeration is not a deletion. An individual legacy
        // toast without ToastGeneric, however, must not block other apps.
        let item = items.GetAt(i)?;
        let id = Id(item.Id()?, item.CreationTime()?.UniversalTime);
        if let Some(card) = known.get(&id) {
            cards.push(card.clone());
        } else if let Ok(card) = read(&item, id) {
            cards.push(card);
        }
    }
    Ok(Some(cards))
}
/// Windows owns these interactive toasts. Preserve history without duplicating
/// its alarm controls, replaying a sound, or issuing a second wake for a banner.
pub(crate) fn native_banner(app: &str) -> bool {
    ["Windows.SystemToast.", "Microsoft.WindowsAlarms_"]
        .iter()
        .any(|prefix| {
            app.get(..prefix.len())
                .is_some_and(|s| s.eq_ignore_ascii_case(prefix))
        })
}

#[test]
fn clock_banner_stays_native_with_inbox_history() {
    let at = 1000 * SECOND;
    let mut h = History::default();
    h.apply(Vec::new(), at);
    let mut cards = fixtures(3, at);
    Arc::make_mut(&mut cards[0]).app = "Microsoft.WindowsAlarms_8wekyb3d8bbwe!App".into();
    Arc::make_mut(&mut cards[1]).app = "Windows.SystemToast.Hello".into();
    let b = h.apply(cards.clone(), at);
    assert_eq!(b.cards.len(), 3);
    assert_eq!(b.fresh.len(), 1);
    assert!(b.fresh[0].id == cards[2].id);
    assert!(h.apply(cards, at).fresh.is_empty());
    assert!(!native_banner("Microsoft.WindowsAlarmsOther!App"));
}

pub struct Batch {
    pub cards: Vec<Card>,
    pub fresh: Vec<Card>,
    pub denied: bool,
}
#[derive(Default)]
struct History {
    seen: HashSet<Id>,
    // Session-local fingerprints only. Never retain a dismissed message's text.
    salt: RandomState,
    recent: HashMap<u64, i64>,
    origins: HashSet<(u64, i64)>,
    removed: HashSet<Id>,
    initialized: bool,
}
impl History {
    fn apply(&mut self, mut cards: Vec<Card>, at: i64) -> Batch {
        let mut unique = HashSet::new();
        cards.retain(|x| unique.insert(x.id) && !self.removed.contains(&x.id));
        cards.sort_by_key(|n| std::cmp::Reverse(n.id.1));
        let earliest = at - 600 * SECOND;
        self.seen
            .retain(|id| id.1 >= earliest || unique.contains(id));
        self.removed
            .retain(|id| id.1 >= earliest || unique.contains(id));
        self.recent.retain(|_, until| *until > at);
        self.origins.retain(|(_, created)| *created >= earliest);
        let fresh = cards
            .iter()
            .filter(|n| {
                if !self.seen.insert(n.id) || n.id.1 < earliest || native_banner(&n.app) {
                    return false;
                }
                if n.title.is_empty() && n.body.is_empty() {
                    return self.initialized;
                }
                let key = self.salt.hash_one((&n.app, &n.title, &n.body));
                // Returning IDs can differ even though the original creation time is unchanged.
                if !self.origins.insert((key, n.id.1)) || !self.initialized {
                    return false;
                }
                if self.recent.contains_key(&key) {
                    return false;
                }
                // (about as long as its banner stays: with Windows' own off, a message sent
                // again later would show nowhere)
                self.recent.insert(key, at + 8 * SECOND);
                true
            })
            .cloned()
            .collect();
        self.initialized = true;
        Batch {
            cards,
            fresh,
            denied: false,
        }
    }
}
enum Request {
    Refresh,
    Dismiss(Vec<Id>),
    Stop,
}
/// Waits up to `limit` for a command, or until Windows' notification file says a toast came
/// or went (then 300 ms more: the list shows it ~0.3 s after the file). True for a new toast.
fn poll(
    rx: &mpsc::Receiver<Request>,
    p: &mut probe::Probe,
    last: &mut Option<i64>,
    limit: Duration,
) -> (std::result::Result<Request, mpsc::RecvTimeoutError>, bool) {
    let end = std::time::Instant::now() + limit;
    while std::time::Instant::now() < end {
        match rx.recv_timeout(Duration::from_millis(300)) {
            Err(mpsc::RecvTimeoutError::Timeout) => {}
            other => return (other, false),
        }
        let now = p.latest();
        if now != *last {
            let newer = now
                .zip(*last)
                .is_some_and(|(n, l)| n / 100_000 > l / 100_000);
            *last = now;
            return (rx.recv_timeout(Duration::from_millis(300)), newer);
        }
    }
    (Err(mpsc::RecvTimeoutError::Timeout), false)
}
fn snapshot_wait(fixture: bool, failures: u32, retries: &mut u8) -> Duration {
    if failures > 0 {
        Duration::from_secs(1 << (failures - 1))
    } else if fixture {
        Duration::from_secs(3600)
    } else if *retries > 0 {
        *retries -= 1;
        Duration::from_millis(250)
    } else {
        Duration::from_secs(30)
    }
}

#[test]
fn live_snapshot_retries_are_bounded_then_return_to_safety_poll() {
    let mut retries = 3;
    for _ in 0..3 {
        assert_eq!(
            snapshot_wait(false, 0, &mut retries),
            Duration::from_millis(250)
        );
    }
    assert_eq!(
        snapshot_wait(false, 0, &mut retries),
        Duration::from_secs(30)
    );
}

#[test]
fn failed_snapshot_backs_off_before_retrying_an_early_event() {
    let mut retries = 3;
    assert_eq!(
        snapshot_wait(false, 3, &mut retries),
        Duration::from_secs(4)
    );
    assert_eq!(retries, 3);
}

pub struct Source {
    tx: mpsc::Sender<Request>,
    pub rx: mpsc::Receiver<Batch>,
}
impl Drop for Source {
    fn drop(&mut self) {
        let _ = self.tx.send(Request::Stop);
    }
}
impl Source {
    pub fn dismiss(&self, ids: Vec<Id>) {
        let _ = self.tx.send(Request::Dismiss(ids));
    }
    /// Called only by the explicit permission button on the UI thread.
    pub fn request_access(&self) -> Result<()> {
        let op = UserNotificationListener::Current()?.RequestAccessAsync()?;
        let tx = self.tx.clone();
        std::thread::spawn(move || {
            let _ = op.join();
            let _ = tx.send(Request::Refresh);
        });
        Ok(())
    }
    pub fn start(fixture: bool, wake: impl Fn() + Send + 'static) -> Self {
        let (tx, commands) = mpsc::channel();
        let (publish, rx) = mpsc::sync_channel(2);
        let signal = tx.clone();
        crate::named("notices", move || {
            let _worker = crate::status::Worker::new().ok();
            let mut history = History::default();
            let mut known = HashMap::new();
            let samples = fixture.then(|| fixtures(65, now()));
            let mut watch = None;
            let mut icons = std::collections::HashMap::new();
            let mut warned = false;
            let mut probe = if fixture { None } else { probe::Probe::open() };
            let mut last = probe.as_mut().and_then(probe::Probe::latest);
            let mut failures = 0u32;
            let mut retries = 0u8;
            loop {
                if !fixture && watch.is_none() {
                    let signal = signal.clone();
                    watch = crate::pilot_data::watch_badges(move || {
                        let _ = signal.send(Request::Refresh);
                    })
                    .ok()
                    .flatten();
                }
                let snapshot = if let Some(items) = &samples {
                    Ok(Some(items.clone()))
                } else {
                    live(&known)
                };
                failures = if snapshot.is_err() {
                    (failures + 1).min(6)
                } else {
                    0
                };
                let batch = match snapshot {
                    Ok(Some(cards)) => {
                        warned = false;
                        let mut b = history.apply(cards, now());
                        if !fixture {
                            if icons.len() > 512 {
                                icons.clear()
                            }
                            for card in b.cards.iter_mut().take(240).chain(&mut b.fresh) {
                                if card.icon.is_some()
                                    || icons.get(&card.app).is_some_and(Option::is_none)
                                {
                                    continue;
                                }
                                let n = Arc::make_mut(card);
                                n.icon = icons
                                    .entry(n.app.clone())
                                    .or_insert_with(|| {
                                        crate::pilot_data::sized_icon(&n.app, 40).ok()
                                    })
                                    .clone();
                            }
                            // Retain only the current visible history, never drafts or action payloads.
                            known.clear();
                            known.extend(b.cards.iter().map(|n| (n.id, n.clone())));
                            for fresh in b.fresh.iter_mut().take(32) {
                                let n = Arc::make_mut(fresh);
                                let (buttons, urgent) = actions::read(n.id, &n.app);
                                n.buttons = buttons;
                                if urgent {
                                    keep_urgent(n.id);
                                }
                            }
                        }
                        Some(b)
                    }
                    Ok(None) if !warned => {
                        known.clear();
                        warned = true;
                        Some(Batch {
                            cards: vec![],
                            fresh: vec![],
                            denied: true,
                        })
                    }
                    _ => None,
                };
                if let Some(batch) = batch {
                    if !batch.fresh.is_empty() {
                        retries = 0
                    }
                    if publish.send(batch).is_err() {
                        break;
                    }
                    wake();
                }
                // A failed read leaves the last valid cards and permission state intact.
                // A subscription can go silent. Keep the cheap database probe and the
                // 30-second safety check even when Windows accepts the callback.
                let timeout = snapshot_wait(fixture, failures, &mut retries);
                let (got, newer) = match probe.as_mut() {
                    Some(p) if timeout >= Duration::from_secs(1) => {
                        poll(&commands, p, &mut last, timeout)
                    }
                    _ => (commands.recv_timeout(timeout), false),
                };
                if newer || matches!(got, Ok(Request::Refresh)) {
                    // The listener can fire before Windows lists the toast. Consume its
                    // stamp before the next read to avoid a second burst for the same ID.
                    if !newer && let Some(stamp) = probe.as_mut().and_then(probe::Probe::latest) {
                        last = Some(stamp);
                    }
                    retries = 3;
                }
                match got {
                    Ok(Request::Stop) | Err(mpsc::RecvTimeoutError::Disconnected) => break,
                    Ok(Request::Dismiss(ids)) => history.removed.extend(ids),
                    _ => {}
                }
            }
        });
        Self { tx, rx }
    }
}
#[test]
fn identity_late_replay_and_dismissal() {
    let at = now();
    let mut h = History::default();
    let notes = fixtures(6, at);
    assert!(h.apply(vec![notes[0].clone()], at).fresh.is_empty());
    let mut next = notes.clone();
    next.push(notes[0].clone());
    let b = h.apply(next, at);
    assert_eq!((b.cards.len(), b.fresh.len()), (6, 5));
    assert!(notes[0].body == notes[5].body);
    h.removed.insert(notes[0].id);
    let b = h.apply(notes, at);
    assert!(b.fresh.is_empty() && b.cards.len() == 5);
}
#[test]
fn v1_reissue_is_silent_but_later_messages_and_other_apps_pass() {
    let at = now();
    let mut history = History::default();
    history.apply(vec![], at);
    let sample = fixtures(1, at).remove(0);
    let note = |id, seconds, other| {
        let mut n = (*sample).clone();
        n.id = Id(id, at + seconds * SECOND);
        if other {
            n.app.push('2');
        }
        Arc::new(n)
    };
    assert_eq!(history.apply(vec![note(1, 0, false)], at).fresh.len(), 1);
    history.apply(vec![], at + SECOND);
    let second = history.apply(vec![note(2, 1, false), note(3, 1, true)], at + SECOND);
    assert_eq!(second.cards.len(), 2);
    assert_eq!(second.fresh.len(), 1);
    assert_eq!(second.fresh[0].id.0, 3);
    let later = history.apply(vec![note(4, 0, false), note(5, 9, false)], at + 9 * SECOND);
    assert_eq!(later.fresh.len(), 1);
    assert_eq!(later.fresh[0].id.0, 5);
}

#[test]
#[ignore = "read-only aggregate timing against the current notification listener"]
fn installed_snapshot_reuse() -> Result<()> {
    let _worker = crate::status::Worker::new()?;
    let mut known = HashMap::new();
    for _ in 0..4 {
        let start = std::time::Instant::now();
        let cards = live(&known)?.ok_or(windows::Win32::Foundation::E_FAIL)?;
        let elapsed = start.elapsed().as_micros();
        let reused = cards
            .iter()
            .filter(|n| known.get(&n.id).is_some_and(|old| Arc::ptr_eq(old, n)))
            .count();
        println!(
            "items={} reused={reused} microseconds={elapsed}",
            cards.len()
        );
        if !known.is_empty() {
            assert!(reused > 0);
        }
        known = cards.into_iter().map(|n| (n.id, n)).collect();
    }
    Ok(())
}
#[test]
fn synthetic_worker_only() {
    let worker = Source::start(true, || {});
    let next = || {
        worker
            .rx
            .recv_timeout(Duration::from_secs(3))
            .expect("worker")
    };
    let initial = next();
    assert_eq!(initial.cards.len(), 65);
    worker.dismiss(vec![initial.cards[0].id]);
    assert_eq!(next().cards.len(), 64);
}

/// Same opaque group key as V1. No notification content goes into settings.
pub fn pause_key(app: &str) -> Option<String> {
    use windows::Win32::Security::Cryptography::*;
    if app.is_empty() {
        return None;
    }
    let mut digest = [0u8; 32];
    // SAFETY: system SHA-256 pseudo-handle, borrowed input, 32-byte output.
    unsafe { BCryptHash(BCRYPT_SHA256_ALG_HANDLE, None, app.as_bytes(), &mut digest) }
        .ok()
        .ok()?;
    use std::fmt::Write;
    let mut key = String::with_capacity(77);
    key.push_str("notify_pause_");
    for byte in digest {
        write!(key, "{byte:02X}").ok()?;
    }
    Some(key)
}
fn local_date(at: i64) -> Option<windows::Win32::Foundation::SYSTEMTIME> {
    use windows::Win32::{Foundation::*, System::Time::*};
    let ft = FILETIME {
        dwLowDateTime: at as u32,
        dwHighDateTime: (at >> 32) as u32,
    };
    let mut utc = SYSTEMTIME::default();
    let mut local = SYSTEMTIME::default();
    // SAFETY: stack values, using Windows current time zone.
    unsafe {
        FileTimeToSystemTime(&ft, &mut utc).ok()?;
        SystemTimeToTzSpecificLocalTime(None, &utc, &mut local).ok()?;
    }
    Some(local)
}
pub fn pause_end(at: i64, minutes: u32) -> Option<i64> {
    match minutes {
        30 | 60 => at.checked_add(i64::from(minutes) * 60 * SECOND),
        0 => {
            // Resolve tomorrow's calendar date at noon, then 08:00 under its DST rule.
            let mut next = local_date(midnight(local_date(at)?) + 36 * 3600 * SECOND)?;
            next.wHour = 8;
            let end = wall_time(next);
            (end > at).then_some(end)
        }
        _ => None,
    }
}
pub fn pause_clock(end: i64) -> Option<String> {
    let t = local_date(end)?;
    Some(format!("{:02}:{:02}", t.wHour, t.wMinute))
}
#[test]
fn banner_pause_v1_key_and_deadlines() {
    assert_eq!(
        pause_key("abc").as_deref(),
        Some("notify_pause_BA7816BF8F01CFEA414140DE5DAE2223B00361A396177A9CB410FF61F20015AD")
    );
    let at = now();
    assert_eq!(pause_end(at, 30), Some(at + 1800 * SECOND));
    assert_eq!(pause_end(at, 60), Some(at + 3600 * SECOND));
    assert_eq!(
        pause_end(at, 0).and_then(pause_clock).as_deref(),
        Some("08:00")
    );
}

#[test]
fn urgent_toasts_are_remembered_and_bounded() {
    for i in 0..100 {
        keep_urgent(Id(i, 5));
    }
    assert!(urgent(Id(99, 5)) && urgent(Id(36, 5)));
    assert!(!urgent(Id(35, 5)), "only the newest 64");
    assert!(!urgent(Id(99, 6)), "a reused number with another time");
}
