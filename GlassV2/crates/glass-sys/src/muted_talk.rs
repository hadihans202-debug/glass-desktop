//! "You're muted": notices that the owner talks in a call he muted in the call's own app (the
//! mute button of Meet, Teams or another call in a browser, or the app's own Windows level).
//!
//! Windows' own microphone mute cannot be served: checked live on this laptop on 2026-12-25, a
//! microphone muted in Windows gives every meter and every app silence (largest peak 1e-8), so
//! nobody can hear that he talks. While only the app is muted, the microphone's meter lives on.
//!
//! Privacy: the only thing ever read is loudness, one number of the default call microphone and
//! one of the speakers (what they play is not him). No microphone stream is opened and no sound
//! is taken, kept, logged or sent. The meters exist only while [`Rules::listens`] says so: a
//! call app records, the call is muted, the switch is on, and no game, full-screen app or dark
//! screen is in front. The rest of the time the worker sleeps until Windows reports a change.
use std::{
    collections::VecDeque,
    os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle},
    sync::{
        Arc,
        atomic::{
            AtomicBool, AtomicU8,
            Ordering::{AcqRel, Relaxed},
        },
    },
    time::{Duration, Instant},
};
use windows::{
    Win32::{
        Foundation::*,
        Media::Audio::{Endpoints::*, *},
        System::{Com::*, Registry::*, Threading::*},
    },
    core::{HRESULT, HSTRING, IUnknown, Interface, PCWSTR, Result, implement, w},
};

/// "Tell me when I talk while muted" in Glass Settings; on unless switched off.
pub const KEY: &str = "mute_nudge";
pub fn enabled(settings: &str) -> bool {
    !matches!(
        crate::quick::value(settings, KEY),
        Some("0" | "false" | "off")
    )
}

/// One look at the loudness while listening.
const LOOK: Duration = Duration::from_millis(100);
/// A look sooner than this after the last one says nothing new.
const SOON: Duration = Duration::from_millis(90);
/// After `CALM` with nothing loud: a slow look, until something is.
const SLOW: Duration = Duration::from_millis(500);
const CALM: Duration = Duration::from_secs(60);
/// How old the slower facts (call, app, game) may get while listening.
const FACTS: Duration = Duration::from_millis(500);
const SECOND: Duration = Duration::from_secs(1);
/// A call that drops the microphone for less than this is still the same call.
const GRACE: Duration = Duration::from_secs(5);
/// The shortest time between two nudges.
const APART: Duration = Duration::from_secs(120);
/// The first new try after something of Windows' could not be opened; doubled up to 32 times.
const RETRY: Duration = Duration::from_secs(5);
/// From here a peak counts as a near voice.
// shortcut: one level for every microphone, make it a setting if quiet talk is missed.
const LOUD: f32 = 0.05;
/// From here the speakers' own sound may be what the microphone hears.
const PLAYING: f32 = 0.02;
/// Talking: this many loud looks, the first and last `SPAN` apart inside `WINDOW`, never quiet
/// for longer than `GAP`, `RUN` of them in a row, and the level climbing again `CLIMBS` times,
/// as syllables do. A slam, knocks, keys and a steady hum each miss one of these.
const LOOKS: usize = 8;
const WINDOW: Duration = Duration::from_millis(1600);
const SPAN: Duration = Duration::from_millis(950);
const GAP: Duration = Duration::from_millis(350);
const RUN: usize = 4;
const CLIMBS: usize = 3;

/// What decides whether the loudness may be read now.
#[derive(Clone, Copy, Default, Debug)]
struct Facts {
    on: bool,
    /// The call's own mute is on, and Windows' is not (that one leaves nothing to hear).
    muted: bool,
    in_use: bool,
    /// A game or a full-screen app in front, or a dark or locked screen.
    blocked: bool,
}
impl Facts {
    fn muted_call(self) -> bool {
        self.on && self.muted && self.in_use
    }
}

/// Whether these looks, the first one loud, sound like speech.
fn talk(looks: &VecDeque<(Instant, f32)>) -> bool {
    let (mut loud, mut run, mut longest, mut climbs) = (0, 0, 0, 0);
    let (mut last, mut up, mut edge) = (None, true, 0f32);
    for &(at, p) in looks {
        if p >= LOUD {
            (loud, run, last) = (loud + 1, run + 1, Some(at));
            longest = longest.max(run);
        } else {
            run = 0;
        }
        // `edge`: the highest since it climbed, or the lowest since it fell.
        if up {
            edge = edge.max(p);
            if p * 1.4 <= edge {
                (up, edge) = (false, p);
            }
        } else if p >= LOUD && p >= edge * 1.4 {
            (up, edge, climbs) = (true, p, climbs + 1);
        } else {
            edge = edge.min(p);
        }
    }
    let span =
        (last.zip(looks.front())).map(|(last, first)| last.saturating_duration_since(first.0));
    loud >= LOOKS && longest >= RUN && climbs >= CLIMBS && span.is_some_and(|s| s >= SPAN)
}

#[derive(Default)]
struct Rules {
    /// The looks since it became loud.
    looks: VecDeque<(Instant, f32)>,
    looked: Option<Instant>,
    /// The last loud look, or when listening began.
    heard: Option<Instant>,
    /// The last nudge.
    last: Option<Instant>,
    /// The owner closed it: quiet until another call.
    dismissed: bool,
    /// The call apps with the microphone, and since when one let go of it.
    callers: Vec<(u32, Option<Instant>)>,
}
impl Rules {
    fn listens(&self, f: Facts, now: Instant) -> bool {
        f.muted_call()
            && !f.blocked
            && !self.dismissed
            && self
                .last
                .is_none_or(|t| now.saturating_duration_since(t) >= APART)
    }
    /// Who has the microphone now. An app that takes it is another call, whatever else keeps
    /// it all day.
    fn call(&mut self, now_in: &[u32], now: Instant) {
        self.callers
            .retain(|c| c.1.is_none_or(|t| now.saturating_duration_since(t) < GRACE));
        for (pid, left) in &mut self.callers {
            if now_in.contains(pid) {
                *left = None;
            } else {
                left.get_or_insert(now);
            }
        }
        for &pid in now_in {
            if !self.callers.iter().any(|c| c.0 == pid) {
                self.callers.push((pid, None));
                self.dismissed = false;
            }
        }
    }
    /// One look. `peak` is asked only while listening. True: tell him now.
    fn step(&mut self, f: Facts, now: Instant, peak: impl FnOnce() -> Option<f32>) -> bool {
        if !self.listens(f, now) {
            (self.heard, self.looked) = (None, None);
            self.looks.clear();
            return false;
        }
        let since = |t: Instant| now.saturating_duration_since(t);
        if self.looked.is_some_and(|t| since(t) < SOON) {
            return false;
        }
        self.looked = Some(now);
        let heard = *self.heard.get_or_insert(now);
        let p = peak().unwrap_or(0.);
        if p >= LOUD {
            if since(heard) > GAP {
                self.looks.clear();
            }
            self.heard = Some(now);
        } else if self.looks.is_empty() {
            return false;
        }
        self.looks.push_back((now, p));
        self.looks.retain(|l| since(l.0) <= WINDOW);
        while self.looks.front().is_some_and(|l| l.1 < LOUD) {
            self.looks.pop_front();
        }
        let talks = p >= LOUD && talk(&self.looks);
        if talks {
            self.looks.clear();
            self.last = Some(now);
        }
        talks
    }
    /// How long to sleep; None: until Windows reports a change. `settle`: a change was reported
    /// just now and its other half may still follow.
    fn wait(&self, f: Facts, now: Instant, settle: Instant) -> Option<Duration> {
        if !f.on {
            return None;
        }
        if self.listens(f, now) {
            let calm = |t| now.saturating_duration_since(t) >= CALM;
            return Some(if self.heard.is_some_and(calm) {
                SLOW
            } else {
                LOOK
            });
        }
        if now < settle {
            return Some(SECOND);
        }
        // (The end of what blocks it is reported: `Listener::front_changed`, the screen.)
        if !f.muted_call() || self.dismissed || f.blocked {
            return None;
        }
        self.last
            .map(|t| (t + APART).saturating_duration_since(now))
    }
}

/// What the worker does outside its rules; made up in the tests.
trait Ears {
    /// The microphone's loudness; 0 while the speakers play. Opens the meters.
    fn level(&mut self) -> Option<f32>;
    /// Closes the meters.
    fn hush(&mut self);
    /// The call's own mute off; false: it could not be done.
    fn unmute(&mut self) -> bool;
}
/// What the pop-up hears from the worker.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Tell {
    /// He talks while muted.
    Talking,
    /// No longer true.
    Gone,
    /// "Mute off" did not work: he is still muted.
    Failed,
}
/// What "Mute off" does, from the call apps recording now (program, muted by its own Windows
/// level). None: more than one app holds the microphone, so nothing says which he means, or
/// there is nothing it can switch. Only a web page's button is ever pressed.
#[derive(PartialEq, Debug)]
enum Plan<'a> {
    Levels,
    Press(&'a str),
}
fn plan<'a>(apps: &[(&'a str, bool)], web: impl Fn(&str) -> bool) -> Option<Plan<'a>> {
    let &(exe, _) = apps.first()?;
    if apps.iter().any(|a| !a.0.eq_ignore_ascii_case(exe)) {
        None
    } else if apps.iter().any(|a| a.1) {
        Some(Plan::Levels)
    } else {
        web(exe).then_some(Plan::Press(exe))
    }
}
#[derive(Default)]
struct Worker {
    rules: Rules,
    /// The pop-up was asked for and not taken away.
    up: bool,
}
impl Worker {
    /// One pass: what the pop-up asked for, then one look.
    fn turn(
        &mut self,
        asked: u8,
        (f, callers): (Facts, &[u32]),
        now: Instant,
        ears: &mut impl Ears,
        say: &impl Fn(Tell),
    ) {
        self.rules.call(callers, now);
        if asked & UNMUTE != 0 && !ears.unmute() {
            // Still muted: no two minutes of silence after a button that did nothing.
            self.rules.last = None;
            say(Tell::Failed);
        }
        self.rules.dismissed |= asked & DISMISS != 0;
        self.up &= asked & (UNMUTE | DISMISS) == 0;
        if self.rules.step(f, now, || ears.level()) {
            self.up = true;
            say(Tell::Talking);
        } else if self.up && !f.muted_call() {
            self.up = false;
            say(Tell::Gone);
        }
        if !self.rules.listens(f, now) {
            ears.hush();
        }
    }
}

const DEVICE: u8 = 1;
const UNMUTE: u8 = 2;
const DISMISS: u8 = 4;
const SETTINGS: u8 = 8;
/// Wakes the worker, with what is asked of it.
struct Bell {
    event: OwnedHandle,
    asked: AtomicU8,
    /// Only what is in front stops it now.
    blocked: AtomicBool,
}
impl Bell {
    fn ring(&self, what: u8) {
        self.asked.fetch_or(what, AcqRel);
        // SAFETY: our own event, alive as long as this Bell.
        unsafe {
            let _ = SetEvent(HANDLE(self.event.as_raw_handle()));
        }
    }
}
fn event() -> Result<OwnedHandle> {
    // SAFETY: a new unnamed auto-reset event with exactly one owner.
    unsafe {
        Ok(OwnedHandle::from_raw_handle(
            CreateEventW(None, false, false, None)?.0,
        ))
    }
}

/// "The call is muted in its own app", from the shell's live worker (live/calls.rs, the only one
/// that looks for it) to this listener in the HUD's process. Two events, one of them set: the
/// reader sleeps on the one that would be news.
pub(crate) struct AppMute([OwnedHandle; 2]);
impl AppMute {
    pub(crate) fn open() -> Result<Self> {
        let named = |name: &str| {
            // A test must not talk to the running Glass.
            let own = if cfg!(test) {
                format!(".{}", std::process::id())
            } else {
                String::new()
            };
            let name = HSTRING::from(format!(r"Local\GlassV2.Call.{name}{own}"));
            // SAFETY: a manual-reset event under a fixed name, with one owner here.
            unsafe {
                Ok::<_, windows::core::Error>(OwnedHandle::from_raw_handle(
                    CreateEventW(None, true, false, &name)?.0,
                ))
            }
        };
        Ok(Self([named("Heard")?, named("Muted")?]))
    }
    fn handle(&self, muted: bool) -> HANDLE {
        HANDLE(self.0[usize::from(muted)].as_raw_handle())
    }
    pub(crate) fn set(&self, muted: bool) {
        // SAFETY: our own open events.
        unsafe {
            let _ = ResetEvent(self.handle(!muted));
            let _ = SetEvent(self.handle(muted));
        }
    }
    fn get(&self) -> bool {
        // SAFETY: a look at our own open event, without waiting.
        unsafe { WaitForSingleObject(self.handle(true), 0) == WAIT_OBJECT_0 }
    }
}

/// How often the nudge was shown, from the HUD's process to the island's.
static TOLD: std::sync::OnceLock<Option<crate::rest::Board>> = std::sync::OnceLock::new();
fn told() -> Option<&'static crate::rest::Board> {
    crate::rest::Board::shared(&TOLD, "MutedTalk")
}
/// The HUD, as it shows "You're muted": the island's call pill says it too.
pub fn tell_island() {
    if let Some(board) = told() {
        let mut values = board.read();
        values[0] = values[0].wrapping_add(1);
        board.write(values);
    }
}
/// Changes with each [`tell_island`].
pub fn island_generation() -> u32 {
    told().map_or(0, crate::rest::Board::generation)
}
/// `wake` runs (on a thread of its own) at each [`tell_island`].
pub fn watch_island(wake: impl Fn() + Send + 'static) -> Option<crate::rest::Watch> {
    told().map(|board| board.watch(wake))
}
#[test]
fn the_island_hears_each_nudge() {
    let (tx, rx) = std::sync::mpsc::channel();
    let watch = watch_island(move || {
        let _ = tx.send(());
    });
    let before = island_generation();
    for i in 1..=2 {
        tell_island();
        assert!(rx.recv_timeout(Duration::from_secs(2)).is_ok());
        assert_eq!(island_generation(), before + i);
    }
    drop(watch);
}

/// The running worker; it lives as long as the process.
pub struct Listener(Arc<Bell>);
impl Listener {
    /// `say` is called on the worker.
    pub fn start(say: impl Fn(Tell) + Send + 'static) -> Option<Self> {
        let bell = Arc::new(Bell {
            event: event().ok()?,
            asked: AtomicU8::new(0),
            blocked: AtomicBool::new(false),
        });
        let own = bell.clone();
        std::thread::Builder::new()
            .name("glass-mute-nudge".into())
            .spawn(move || {
                // SAFETY: this worker owns its apartment and every object made in it.
                if unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) }.is_err() {
                    return;
                }
                // Something of Windows' that fails now may work later: never ended for good.
                let mut tries = 0;
                while let Err(e) = work(&own, &say) {
                    eprintln!("mute nudge: {e}");
                    std::thread::sleep(retry_in(tries));
                    tries += 1;
                }
                // SAFETY: matches the initialization above; `work` dropped its objects.
                unsafe { CoUninitialize() };
            })
            .ok()?;
        Some(Self(bell))
    }
    /// Another window came to the front, or the one there is no longer full screen.
    pub fn front_changed(&self) {
        if self.0.blocked.load(Relaxed) {
            self.0.ring(0);
        }
    }
    /// The pop-up's button.
    pub fn unmute(&self) {
        self.0.ring(UNMUTE);
    }
    /// The owner closed the pop-up.
    pub fn dismissed(&self) {
        self.0.ring(DISMISS);
    }
    /// For another thread: the settings may have changed.
    pub fn looker(&self) -> impl Fn() + Send + 'static {
        let bell = self.0.clone();
        move || bell.ring(SETTINGS)
    }
}

/// `1`: the mute it saw last (2: none yet), so a level change wakes nobody.
#[implement(IAudioEndpointVolumeCallback, IMMNotificationClient)]
struct Changes(Arc<Bell>, AtomicU8);
impl IAudioEndpointVolumeCallback_Impl for Changes_Impl {
    fn OnNotify(&self, data: *mut AUDIO_VOLUME_NOTIFICATION_DATA) -> Result<()> {
        // SAFETY: Windows hands over one valid record for this call; null is looked for.
        if let Some(data) = unsafe { data.as_ref() } {
            let muted = u8::from(data.bMuted.as_bool());
            if self.1.swap(muted, AcqRel) != muted {
                self.0.ring(0);
            }
        }
        Ok(())
    }
}
impl IMMNotificationClient_Impl for Changes_Impl {
    fn OnDeviceStateChanged(&self, _: &PCWSTR, _: DEVICE_STATE) -> Result<()> {
        self.0.ring(DEVICE);
        Ok(())
    }
    fn OnDeviceAdded(&self, _: &PCWSTR) -> Result<()> {
        Ok(())
    }
    fn OnDeviceRemoved(&self, _: &PCWSTR) -> Result<()> {
        Ok(())
    }
    fn OnDefaultDeviceChanged(&self, _: EDataFlow, role: ERole, _: &PCWSTR) -> Result<()> {
        // Speakers too: their meter is one of ours.
        if role != eConsole {
            self.0.ring(DEVICE);
        }
        Ok(())
    }
    fn OnPropertyValueChanged(&self, _: &PCWSTR, _: &PROPERTYKEY) -> Result<()> {
        Ok(())
    }
}

/// Windows notes here when an app starts or stops using the microphone. Only the notice is
/// used; which app it was is never read.
// shortcut: this user's apps only, watch HKEY_LOCAL_MACHINE too if a call service is missed.
struct Uses {
    key: HKEY,
    event: OwnedHandle,
}
impl Uses {
    fn open() -> Result<Self> {
        let event = event()?;
        let mut key = HKEY::default();
        // SAFETY: a fixed name, read-only access, a stack output.
        unsafe {
            RegOpenKeyExW(
                HKEY_CURRENT_USER,
                w!(
                    r"Software\Microsoft\Windows\CurrentVersion\CapabilityAccessManager\ConsentStore\microphone"
                ),
                None,
                KEY_NOTIFY,
                &mut key,
            )
            .ok()?
        };
        let uses = Self { key, event };
        uses.arm()?;
        Ok(uses)
    }
    /// One notice; asked for again after each.
    fn arm(&self) -> Result<()> {
        // SAFETY: the key is closed before its event (`Drop`, then the fields).
        unsafe {
            RegNotifyChangeKeyValue(
                self.key,
                true,
                REG_NOTIFY_CHANGE_NAME | REG_NOTIFY_CHANGE_LAST_SET,
                Some(HANDLE(self.event.as_raw_handle())),
                true,
            )
            .ok()
        }
    }
}
impl Drop for Uses {
    fn drop(&mut self) {
        // SAFETY: opened here, closed once.
        unsafe {
            let _ = RegCloseKey(self.key);
        }
    }
}

/// The default microphone for calls.
// shortcut: a call on another microphone is not heard, list every capture device if one is.
struct Mic {
    device: IMMDevice,
    volume: IAudioEndpointVolume,
    sessions: IAudioSessionManager2,
    changes: Option<IAudioEndpointVolumeCallback>,
}
impl Mic {
    fn open(devices: &IMMDeviceEnumerator, changes: Option<&IUnknown>) -> Result<Self> {
        // SAFETY: typed activation on this worker; the callback is taken back in `Drop`.
        unsafe {
            let device = devices.GetDefaultAudioEndpoint(eCapture, eCommunications)?;
            let volume: IAudioEndpointVolume = device.Activate(CLSCTX_ALL, None)?;
            let sessions = device.Activate(CLSCTX_ALL, None)?;
            let mut mic = Self {
                device,
                volume,
                sessions,
                changes: None,
            };
            if let Some(changes) = changes {
                let changes = changes.cast()?;
                mic.volume.RegisterControlChangeNotify(&changes)?;
                mic.changes = Some(changes);
            }
            Ok(mic)
        }
    }
    fn muted(&self) -> bool {
        // SAFETY: a plain read on the worker that owns the endpoint.
        unsafe { self.volume.GetMute() }.is_ok_and(|m| m.as_bool())
    }
    /// The apps that record from this microphone now: process, program, level control.
    fn recording(&self) -> Vec<(u32, String, IAudioSessionControl)> {
        // SAFETY: reads of session states on the owning worker; no stream is touched.
        unsafe {
            let Ok(list) = self.sessions.GetSessionEnumerator() else {
                return Vec::new();
            };
            (0..list.GetCount().unwrap_or(0))
                .filter_map(|i| {
                    let s = list.GetSession(i).ok()?;
                    if s.GetState() != Ok(AudioSessionStateActive) {
                        return None;
                    }
                    let pid = s
                        .cast::<IAudioSessionControl2>()
                        .ok()?
                        .GetProcessId()
                        .ok()?;
                    Some((pid, crate::desktop::process_file(pid).ok()?, s))
                })
                .collect()
        }
    }
    /// Those that are call apps. A voice helper or a recorder that holds it all day is none.
    fn calls(&self) -> impl Iterator<Item = (u32, String, IAudioSessionControl)> {
        self.recording()
            .into_iter()
            .filter(|a| crate::live::is_call_app(&a.1))
    }
}
impl Drop for Mic {
    fn drop(&mut self) {
        if let Some(changes) = &self.changes {
            // SAFETY: registered in `open` with this same callback.
            unsafe {
                let _ = self.volume.UnregisterControlChangeNotify(changes);
            }
        }
    }
}

struct Real<'a> {
    devices: &'a IMMDeviceEnumerator,
    mic: Option<Mic>,
    /// The microphone's meter, then the speakers'.
    meters: Vec<IAudioMeterInformation>,
    /// No try to open them before this.
    again: Option<Instant>,
}
impl Real<'_> {
    /// Loudness only. No stream is opened: the calling app's own keeps the microphone's moving.
    fn open(&self) -> Result<Vec<IAudioMeterInformation>> {
        let mic = self.mic.as_ref().ok_or(E_FAIL)?;
        // SAFETY: typed activation on the owning worker.
        unsafe {
            let mut meters = vec![mic.device.Activate(CLSCTX_ALL, None)?];
            for role in [eMultimedia, eCommunications] {
                if let Ok(d) = self.devices.GetDefaultAudioEndpoint(eRender, role) {
                    // The microphone cannot hear earbuds: their sound hides no voice.
                    let (form, name) = crate::pilot_data::form_and_name(&d);
                    if crate::pilot_data::headphones(form, &name) {
                        continue;
                    }
                    meters.extend(d.Activate::<IAudioMeterInformation>(CLSCTX_ALL, None));
                }
            }
            Ok(meters)
        }
    }
}
impl Ears for Real<'_> {
    fn level(&mut self) -> Option<f32> {
        if self.meters.is_empty() {
            if self.again.is_some_and(|t| Instant::now() < t) {
                return None;
            }
            self.meters = self.open().unwrap_or_default();
        }
        // SAFETY: one number each, read on the worker that owns the meters.
        let read = |m: &IAudioMeterInformation| unsafe { m.GetPeakValue() }.ok();
        let Some(level) = self.meters.first().and_then(read) else {
            self.meters.clear();
            self.again = Some(Instant::now() + RETRY);
            return None;
        };
        let plays = self.meters[1..]
            .iter()
            .any(|m| read(m).is_some_and(|p| p >= PLAYING));
        Some(if plays { 0. } else { level })
    }
    fn hush(&mut self) {
        self.meters.clear();
    }
    fn unmute(&mut self) -> bool {
        let apps: Vec<_> = self.mic.iter().flat_map(Mic::calls).collect();
        let level = |s: &IAudioSessionControl| s.cast::<ISimpleAudioVolume>().ok();
        let seen: Vec<(&str, bool)> = (apps.iter())
            .map(|(_, exe, s)| {
                // SAFETY: a read on the worker that owns the sessions.
                let muted = level(s).and_then(|v| unsafe { v.GetMute() }.ok());
                (exe.as_str(), muted.is_some_and(|m| m.as_bool()))
            })
            .collect();
        match plan(&seen, crate::live::has_web_mute) {
            Some(Plan::Press(exe)) => crate::live::unmute_page(exe),
            // SAFETY: the owner pressed "Mute off"; one app's own sessions.
            Some(Plan::Levels) => apps.iter().all(|a| unsafe {
                level(&a.2).is_some_and(|v| v.SetMute(false, std::ptr::null()).is_ok())
            }),
            None => false,
        }
    }
}

fn facts(on: bool, app: bool, mic: Option<&Mic>) -> (Facts, Vec<u32>) {
    let mic = mic.filter(|_| on);
    let callers: Vec<u32> = mic.iter().flat_map(|m| m.calls()).map(|c| c.0).collect();
    let muted = app && mic.is_some_and(|m| !m.muted());
    let f = Facts {
        on,
        muted,
        in_use: !callers.is_empty(),
        blocked: muted
            && !callers.is_empty()
            && (crate::screen::off()
                || crate::desktop::game_holds_screen()
                || crate::desktop::game_foreground()),
    };
    (f, callers)
}

fn work(bell: &Arc<Bell>, say: &impl Fn(Tell)) -> Result<()> {
    // SAFETY: typed activation on this worker's apartment.
    let devices: IMMDeviceEnumerator =
        unsafe { CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)? };
    let changes: IUnknown = Changes(bell.clone(), AtomicU8::new(2)).into();
    let client: IMMNotificationClient = changes.cast()?;
    let app = AppMute::open()?;
    let lit = bell.clone();
    let _screen = crate::screen::subscribe(move || lit.ring(0));
    // SAFETY: taken back below, on the way out.
    unsafe { devices.RegisterEndpointNotificationCallback(&client)? };
    let done = listen(bell, &devices, &changes, &app, say);
    // SAFETY: registered above with the same client.
    unsafe {
        let _ = devices.UnregisterEndpointNotificationCallback(&client);
    }
    done
}
/// When to try again what could not be opened: soon, then ever more rarely.
fn retry_in(tries: u32) -> Duration {
    RETRY * 2u32.pow(tries.min(5))
}
fn listen(
    bell: &Arc<Bell>,
    devices: &IMMDeviceEnumerator,
    changes: &IUnknown,
    app: &AppMute,
    say: &impl Fn(Tell),
) -> Result<()> {
    let mut worker = Worker::default();
    let mut ears = Real {
        devices,
        mic: None,
        meters: Vec::new(),
        again: None,
    };
    let mut uses = None;
    let (mut asked, mut on) = (DEVICE | SETTINGS, false);
    let mut now = Instant::now();
    let mut settle = now + GRACE + SECOND;
    let mut read = now;
    let mut seen = (Facts::default(), Vec::new());
    let (mut retry, mut tries) = (None::<Instant>, 0);
    let mut fresh = true;
    loop {
        if asked & SETTINGS != 0 {
            on = enabled(&crate::settings_text());
        }
        if asked & DEVICE != 0 || retry.is_some_and(|t| now >= t) {
            let mut failed = false;
            if uses.is_none() {
                uses = Uses::open().ok();
                failed |= uses.is_none();
            }
            if asked & DEVICE != 0 || ears.mic.is_none() {
                ears.hush();
                (ears.mic, ears.again) = (None, None);
                match Mic::open(devices, Some(changes)) {
                    Ok(mic) => ears.mic = Some(mic),
                    // No microphone at all: Windows reports the next one.
                    Err(e) => failed |= e.code() != HRESULT::from_win32(ERROR_NOT_FOUND.0),
                }
            }
            retry = failed.then(|| now + retry_in(tries));
            tries = if failed { tries + 1 } else { 0 };
            fresh = true;
        }
        let muted = app.get();
        if fresh || now.saturating_duration_since(read) >= FACTS {
            (seen, read) = (facts(on, muted, ears.mic.as_ref()), now);
        }
        // Both mutes are asked again before every single look.
        seen.0.muted = on && muted && ears.mic.as_ref().is_some_and(|m| !m.muted());
        bell.blocked.store(seen.0.blocked, Relaxed);
        worker.turn(asked, (seen.0, &seen.1), now, &mut ears, say);

        let left = retry
            .filter(|_| on)
            .map(|t| t.saturating_duration_since(now));
        let ms = (worker.rules.wait(seen.0, now, settle).into_iter())
            .chain(left)
            .min()
            .map_or(INFINITE, |d| d.as_millis() as u32 + 1);
        let mut handles = vec![HANDLE(bell.event.as_raw_handle()), app.handle(!muted)];
        handles.extend(
            uses.as_ref()
                .map(|u: &Uses| HANDLE(u.event.as_raw_handle())),
        );
        // SAFETY: every event outlives this wait.
        let woke = unsafe { WaitForMultipleObjects(&handles, false, ms) };
        if woke == WAIT_FAILED {
            return Err(windows::core::Error::from_thread());
        }
        now = Instant::now();
        fresh = woke != WAIT_TIMEOUT;
        asked = bell.asked.swap(0, AcqRel);
        // An app took the microphone or let it go.
        let app_moved = woke.0 == WAIT_OBJECT_0.0 + 2;
        if app_moved && uses.as_ref().is_some_and(|u| u.arm().is_err()) {
            (uses, retry) = (None, Some(now));
        }
        if app_moved || asked & DEVICE != 0 {
            settle = now + GRACE + SECOND;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;
    const CALL: Facts = Facts {
        on: true,
        muted: true,
        in_use: true,
        blocked: false,
    };
    /// Made-up speech, one look each 100 ms: words with their syllables, and short gaps.
    const WORDS: [f32; 5] = [0.2, 0.3, 0.1, 0.25, 0.01];
    fn words(n: usize) -> Vec<f32> {
        (0..n).map(|i| WORDS[i % 5]).collect()
    }
    fn ms(m: u64) -> Duration {
        Duration::from_millis(m)
    }
    /// Plays made-up levels, one look each 100 ms from `at`; the looks that told him.
    fn play(rules: &mut Rules, at: Instant, levels: &[f32]) -> Vec<usize> {
        (0..levels.len())
            .filter(|&i| rules.step(CALL, at + LOOK * i as u32, || Some(levels[i])))
            .collect()
    }
    fn fresh(levels: &[f32]) -> Vec<usize> {
        play(&mut Rules::default(), Instant::now(), levels)
    }
    /// `loud` looks of 0.9, `quiet` of silence, over and over.
    fn bangs(loud: usize, quiet: usize, times: usize) -> Vec<f32> {
        let one = [vec![0.9; loud], vec![0.; quiet]].concat();
        one.repeat(times)
    }
    #[test]
    fn talking_counts_and_short_noises_do_not() {
        let told = fresh(&words(40));
        assert!(told.len() == 1 && told[0] <= 15, "a second or so: {told:?}");
        for (name, levels) in [
            ("silence", vec![0.; 60]),
            ("a fan or a far voice", vec![0.03; 60]),
            ("a steady hum", vec![0.3; 60]),
            ("a door that opens and shuts", bangs(4, 6, 2)),
            ("two slams close together", bangs(4, 2, 2)),
            ("three knocks", bangs(3, 3, 3)),
            ("fast knocks", bangs(3, 2, 6)),
            ("three hard bangs", bangs(4, 2, 3)),
            ("fast keys", bangs(1, 1, 40)),
            ("steady keys", bangs(1, 2, 30)),
            (
                "one long echo",
                (0..20).map(|i| 0.9 * 0.85f32.powi(i)).collect(),
            ),
        ] {
            assert!(fresh(&levels).is_empty(), "{name}");
        }
        // Many looks squeezed into one bang count as the few they are.
        let (mut rules, at) = (Rules::default(), Instant::now());
        for (i, p) in words(20).into_iter().enumerate() {
            assert!(!rules.step(CALL, at + ms(45) * i as u32, || Some(p)));
        }
    }
    #[test]
    fn at_most_once_in_two_minutes() {
        let (mut rules, at) = (Rules::default(), Instant::now());
        assert_eq!(play(&mut rules, at, &words(20)).len(), 1);
        let told = rules.last.expect("told");
        assert!(play(&mut rules, at + ms(60_000), &words(40)).is_empty());
        // Not even in a new call, and he has to talk again after the wait.
        rules.call(&[7], at + ms(80_000));
        assert!(play(&mut rules, at + ms(90_000), &words(20)).is_empty());
        assert_eq!(play(&mut rules, told + APART, &words(20)).len(), 1);
    }
    #[test]
    fn a_closed_nudge_stays_away_for_the_call_and_no_longer() {
        let (mut rules, at) = (Rules::default(), Instant::now());
        let s = |n: u64| at + SECOND * n as u32;
        // An app that never lets go of the microphone (1), and a call (2).
        rules.call(&[1, 2], at);
        rules.dismissed = true;
        assert!(play(&mut rules, s(1), &words(40)).is_empty());
        // The call drops the microphone for a moment: the same call.
        rules.call(&[1], s(10));
        rules.call(&[1, 2], s(14));
        assert!(rules.dismissed);
        // It hangs up; the next call is told again, though the other app never stopped.
        rules.call(&[1], s(30));
        rules.call(&[1], s(35));
        assert!(rules.dismissed, "the end of a call is no call");
        rules.call(&[1, 2], s(4 * 3600));
        assert!(!rules.dismissed);
        assert_eq!(play(&mut rules, s(4 * 3600), &words(20)).len(), 1);
    }
    /// The privacy rule: with any one condition gone, the loudness is not even asked for.
    #[test]
    fn the_level_is_read_only_while_all_four_hold() {
        let (now, never) = (Instant::now(), || -> Option<f32> { panic!("read") });
        for f in gone() {
            let mut rules = Rules::default();
            assert!(!rules.step(f, now, never), "{f:?}");
            // Talk before it does not count afterwards.
            assert!(play(&mut rules, now, &words(8)).is_empty());
            assert!(!rules.step(f, now + ms(800), never), "{f:?}");
            assert!(play(&mut rules, now + ms(900), &words(8)).is_empty());
        }
        let mut told = Rules {
            last: Some(now),
            ..Rules::default()
        };
        assert!(!told.step(CALL, now + SECOND, never), "just told");
        let mut closed = Rules {
            dismissed: true,
            ..Rules::default()
        };
        assert!(!closed.step(CALL, now, never), "closed");
    }
    fn gone() -> [Facts; 4] {
        let but = |change: fn(&mut Facts)| {
            let mut f = CALL;
            change(&mut f);
            f
        };
        [
            but(|f| f.on = false),
            but(|f| f.muted = false),
            but(|f| f.in_use = false),
            but(|f| f.blocked = true),
        ]
    }
    #[test]
    fn it_stops_within_a_second_and_sleeps_the_rest() {
        let now = Instant::now();
        let mut rules = Rules::default();
        assert!(FACTS + LOOK < SECOND);
        assert_eq!(rules.wait(CALL, now, now), Some(LOOK));
        for idle in gone() {
            assert_eq!(rules.wait(idle, now, now), None, "{idle:?}: no polling");
        }
        assert_eq!(rules.wait(gone()[1], now, now + SECOND), Some(SECOND));
        // A long muted call where he says nothing: slow looks, fast ones at the first sound.
        rules.step(CALL, now, || Some(0.));
        rules.step(CALL, now + CALM, || Some(0.01));
        assert_eq!(rules.wait(CALL, now + CALM, now), Some(SLOW));
        rules.step(CALL, now + CALM + SLOW, || Some(0.3));
        assert_eq!(rules.wait(CALL, now + CALM + SLOW, now), Some(LOOK));
        let told = Rules {
            last: Some(now),
            ..Rules::default()
        };
        assert_eq!(told.wait(CALL, now + SECOND, now), Some(APART - SECOND));
        let closed = Rules {
            dismissed: true,
            ..Rules::default()
        };
        assert_eq!(closed.wait(CALL, now, now), None);
    }
    /// A pretend microphone: its next level, whether its meter is open, how often unmuted.
    #[derive(Default)]
    struct Pretend {
        level: f32,
        open: bool,
        unmuted: u32,
        stuck: bool,
    }
    impl Ears for Pretend {
        fn level(&mut self) -> Option<f32> {
            self.open = true;
            Some(self.level)
        }
        fn hush(&mut self) {
            self.open = false;
        }
        fn unmute(&mut self) -> bool {
            self.unmuted += 1;
            !self.stuck
        }
    }
    #[test]
    fn the_worker_tells_takes_back_unmutes_and_closes_the_meter() {
        let at = Instant::now();
        let said = RefCell::new(Vec::new());
        let say = |tell| said.borrow_mut().push(tell);
        let talk = |w: &mut Worker, ears: &mut Pretend, from: Instant| {
            for (i, p) in words(20).into_iter().enumerate() {
                ears.level = p;
                w.turn(0, (CALL, &[2]), from + LOOK * i as u32, ears, &say);
            }
        };
        // With any one condition gone, an open meter is closed in the same turn.
        for f in gone() {
            let (mut w, mut ears) = (Worker::default(), Pretend::default());
            w.turn(0, (CALL, &[2]), at, &mut ears, &say);
            assert!(ears.open);
            w.turn(0, (f, &[2]), at + LOOK, &mut ears, &say);
            assert!(!ears.open, "{f:?}");
        }
        assert!(said.borrow().is_empty());
        // He talks: told once, and the meter closes at once. He unmutes in the app: taken back.
        let (mut w, mut ears) = (Worker::default(), Pretend::default());
        talk(&mut w, &mut ears, at);
        assert_eq!(*said.borrow(), [Tell::Talking]);
        assert!(!ears.open && ears.unmuted == 0);
        let heard = gone()[1];
        w.turn(0, (heard, &[2]), at + SECOND * 5, &mut ears, &say);
        w.turn(0, (heard, &[2]), at + SECOND * 6, &mut ears, &say);
        assert_eq!(*said.borrow(), [Tell::Talking, Tell::Gone], "once");
        // "Mute off" switches the call's mute, once; the pop-up closes itself.
        said.borrow_mut().clear();
        let next = at + APART * 2;
        talk(&mut w, &mut ears, next);
        w.turn(UNMUTE, (CALL, &[2]), next + SECOND * 4, &mut ears, &say);
        w.turn(0, (heard, &[2]), next + SECOND * 5, &mut ears, &say);
        assert_eq!(
            (ears.unmuted, said.borrow().as_slice()),
            (1, &[Tell::Talking][..])
        );
        // The x: not again in this call.
        talk(&mut w, &mut ears, next + APART * 2);
        let shut = next + APART * 2 + SECOND * 4;
        w.turn(DISMISS, (CALL, &[2]), shut, &mut ears, &say);
        talk(&mut w, &mut ears, shut + APART * 2);
        assert_eq!(*said.borrow(), [Tell::Talking, Tell::Talking]);
        assert!(!ears.open);
        // A "Mute off" that did nothing says so, and the next talk is told again at once.
        said.borrow_mut().clear();
        let (mut w, mut ears) = (Worker::default(), Pretend::default());
        ears.stuck = true;
        talk(&mut w, &mut ears, at);
        w.turn(UNMUTE, (CALL, &[2]), at + SECOND * 4, &mut ears, &say);
        talk(&mut w, &mut ears, at + SECOND * 8);
        assert_eq!(*said.borrow(), [Tell::Talking, Tell::Failed, Tell::Talking]);
    }
    #[test]
    fn mute_off_touches_one_call_only() {
        let web = |exe: &str| exe == "chrome.exe";
        assert_eq!(
            plan(&[("chrome.exe", false)], web),
            Some(Plan::Press("chrome.exe"))
        );
        assert_eq!(plan(&[("zoom.exe", true)], web), Some(Plan::Levels));
        // A desktop app's page is never searched, and two calls are never both opened.
        assert_eq!(plan(&[("discord.exe", false)], web), None);
        assert_eq!(
            plan(&[("chrome.exe", false), ("zoom.exe", true)], web),
            None
        );
        assert_eq!(plan(&[], web), None);
    }
    #[test]
    fn a_level_change_of_the_microphone_wakes_nobody() -> Result<()> {
        let bell = Arc::new(Bell {
            event: event()?,
            asked: AtomicU8::new(0),
            blocked: AtomicBool::new(false),
        });
        let changes: IAudioEndpointVolumeCallback = Changes(bell.clone(), AtomicU8::new(2)).into();
        let rang = |muted: bool, level: f32| {
            let mut data = AUDIO_VOLUME_NOTIFICATION_DATA {
                bMuted: muted.into(),
                fMasterVolume: level,
                ..Default::default()
            };
            // SAFETY: a made-up record, alive for the call; then a look at our own event.
            unsafe {
                changes.OnNotify(&mut data).is_ok()
                    && WaitForSingleObject(HANDLE(bell.event.as_raw_handle()), 0) == WAIT_OBJECT_0
            }
        };
        assert!(rang(false, 0.5));
        assert!(!rang(false, 0.6) && !rang(false, 0.7));
        assert!(rang(true, 0.7) && !rang(true, 0.2) && rang(false, 0.2));
        Ok(())
    }
    #[test]
    fn the_calls_mute_reaches_the_other_process_without_polling() -> Result<()> {
        let (shell, hud) = (AppMute::open()?, AppMute::open()?);
        // SAFETY: bounded looks at events this test holds.
        let news =
            |muted: bool| unsafe { WaitForSingleObject(hud.handle(!muted), 0) == WAIT_OBJECT_0 };
        assert!(!hud.get() && !news(false), "nothing said yet");
        for muted in [true, false, true] {
            shell.set(muted);
            assert!(hud.get() == muted && news(!muted));
            assert!(!news(muted), "the same again is no news");
        }
        shell.set(false);
        Ok(())
    }
    #[test]
    fn what_cannot_be_opened_is_tried_again_ever_more_rarely() {
        assert_eq!((retry_in(0), retry_in(1)), (RETRY, RETRY * 2));
        assert_eq!(retry_in(5), retry_in(500));
    }
    #[test]
    fn on_unless_switched_off() {
        assert!(enabled("") && enabled("mute_nudge=1") && enabled("other=0"));
        assert!(!enabled("mute_nudge=0"));
    }
    /// No microphone stream and nothing written down: the source has no way to either.
    #[test]
    fn no_sound_is_taken() {
        let source = include_str!("muted_talk.rs");
        let source = &source[..source.find("#[cfg(test)]").expect("tests")];
        for word in ["IAudioClient", "IAudioCaptureClient", "std::fs"] {
            assert!(!source.contains(word), "{word}");
        }
    }
    /// What the meters say while Windows has the microphone muted: the largest numbers only. The
    /// test holds a stream and never takes a packet from it, or there would be nothing to
    /// measure. Mute and level are put back, also after a panic.
    #[test]
    #[ignore = "Live: mutes the default microphone for 3 seconds (GLASS_MIC_CONFIRM=yes)"]
    fn what_a_muted_mic_still_says() -> Result<()> {
        struct Back<'a>(&'a IAudioEndpointVolume, bool, f32);
        impl Drop for Back<'_> {
            fn drop(&mut self) {
                // SAFETY: this test's own endpoint, put back as it was found.
                unsafe {
                    let _ = self.0.SetMute(self.1, std::ptr::null());
                    if self.0.GetMasterVolumeLevelScalar() != Ok(self.2) {
                        let _ = self.0.SetMasterVolumeLevelScalar(self.2, std::ptr::null());
                    }
                }
            }
        }
        assert_eq!(std::env::var("GLASS_MIC_CONFIRM").as_deref(), Ok("yes"));
        assert!(!crate::desktop::game_holds_screen() && !crate::desktop::game_foreground());
        let _com = crate::status::Worker::new()?;
        // SAFETY: typed activation and reads on this test's apartment; the stream is started and
        // dropped, its packets are never asked for.
        unsafe {
            let devices: IMMDeviceEnumerator =
                CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)?;
            let mic = Mic::open(&devices, None)?;
            assert!(
                mic.recording().is_empty(),
                "an app records now: never mute a call"
            );
            let (was, level) = (mic.muted(), mic.volume.GetMasterVolumeLevelScalar()?);
            let stream: IAudioClient = mic.device.Activate(CLSCTX_ALL, None)?;
            let format = stream.GetMixFormat()?;
            let made = stream.Initialize(AUDCLNT_SHAREMODE_SHARED, 0, 10_000_000, 0, format, None);
            CoTaskMemFree(Some(format.cast()));
            made?;
            stream.Start()?;
            let whole: IAudioMeterInformation = mic.device.Activate(CLSCTX_ALL, None)?;
            let largest = || {
                let (mut device, mut app) = (0f32, 0f32);
                for _ in 0..60 {
                    std::thread::sleep(ms(50));
                    device = device.max(whole.GetPeakValue().unwrap_or(-1.));
                    let Ok(list) = mic.sessions.GetSessionEnumerator() else {
                        continue;
                    };
                    for i in 0..list.GetCount().unwrap_or(0) {
                        if let Ok(s) = list.GetSession(i)
                            && s.GetState() == Ok(AudioSessionStateActive)
                            && let Ok(m) = s.cast::<IAudioMeterInformation>()
                        {
                            app = app.max(m.GetPeakValue().unwrap_or(-1.));
                        }
                    }
                }
                (device, app)
            };
            let hardware = mic.volume.QueryHardwareSupport()?;
            let before = (!was).then(&largest);
            let muted = {
                let _back = Back(&mic.volume, was, level);
                mic.volume.SetMute(true, std::ptr::null())?;
                std::thread::sleep(ms(300));
                largest()
            };
            let _ = stream.Stop();
            eprintln!(
                "hardware support bits {hardware}; largest (device, session) before {before:?}, muted {muted:?}"
            );
            let back = (mic.muted(), mic.volume.GetMasterVolumeLevelScalar()?);
            assert_eq!(back, (was, level), "mute and level as they were");
            eprintln!("mute and level are back");
        }
        Ok(())
    }
}
