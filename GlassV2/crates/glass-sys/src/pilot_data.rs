//! A single worker waits on Windows notifications. Callbacks only set dirty bits.
//! No titles, artwork or device identities go to disk or diagnostic messages.
use crate::{
    desktop, pilot, status,
    system_toasts::{self, Facts, Toast},
};
use std::{
    collections::HashMap,
    io,
    os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle},
    sync::{
        Arc, Mutex,
        atomic::{AtomicIsize, AtomicU32, Ordering},
    },
    thread,
    time::{Duration, Instant},
};
use windows::{
    Devices::Radios::Radio,
    Foundation::{EventHandler, TypedEventHandler},
    Graphics::Imaging::*,
    Media::Control::{
        GlobalSystemMediaTransportControlsSession as Session,
        GlobalSystemMediaTransportControlsSessionManager as Manager,
    },
    Networking::Connectivity::{NetworkInformation, NetworkStatusChangedEventHandler},
    System::Power::PowerManager,
    Win32::{
        Foundation::*,
        Graphics::Imaging::*,
        Media::Audio::{Endpoints::*, *},
        Storage::FileSystem::*,
        System::{Com::*, Registry::*, Threading::*},
        UI::{Shell::*, WindowsAndMessaging::*},
    },
    core::{HSTRING, PCWSTR, PWSTR, Result, implement, w},
};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Image {
    pub width: u32,
    pub height: u32,
    pub pixels: Arc<[u8]>,
}
#[derive(Default)]
pub struct Sample {
    pub timeline_only: bool,
    pub status: pilot::Snapshot,
    pub bluetooth_connected: bool,
    /// How many Bluetooth devices are connected: a second one changes the names on show.
    pub bluetooth_clients: u32,
    /// The default output is headphones or a headset (alive 18).
    pub headphones: bool,
    pub app: String,
    /// Which app is in front, for what is kept per app: its exe's file name in lower case, or a
    /// Store app's id. Empty for our own exe and the desktop. Never logged.
    pub app_key: String,
    pub logo: Option<Image>,
    pub media_id: String,
    pub title: String,
    pub artist: String,
    pub album: String,
    pub artwork: Option<Image>,
    pub accent: Option<u32>,
    pub position_ms: u64,
    pub age_ms: u64,
    /// The player's `LastUpdatedTime` for this position: the same stamp is the same report.
    pub stamp: i64,
    /// The player offers shuffle / repeat at all; hide the button when it does not.
    pub can_shuffle: bool,
    pub can_repeat: bool,
    pub shuffle: bool,
    pub repeat: crate::controls::RepeatMode,
    pub duration: u64,
    pub mic: bool,
    pub camera: bool,
    /// The default communications mic is muted.
    pub mic_muted: bool,
    pub toast: Option<Toast>,
    pub ghelper_running: bool,
    pub mode: Option<u8>,
    pub gpu: Option<u8>,
}
const CLIENTS: u32 = 2048;
const NETWORK: u32 = 4096;
const UPDATE: u32 = 1;
const TIMELINE: u32 = 256;
const COVER: u32 = 1024;
const ART_TIMEOUT: std::time::Duration = std::time::Duration::from_millis(300);
type Properties = windows::Media::Control::GlobalSystemMediaTransportControlsSessionMediaProperties;
const MEDIA: u32 = 32;
const CONFIG: u32 = 64;
const FOREGROUND: u32 = 128;
const TRACK: u32 = 2;
/// Another session started or paused, or one came or went: see whether the followed one changes.
const PICK: u32 = 512;
/// The session list changed: the new one needs its own play/pause watch.
const SESSIONS: u32 = PICK | TRACK;
const DEVICES: u32 = 4;
const STOP: u32 = 8;
struct Signal {
    event: OwnedHandle,
    dirty: AtomicU32,
    /// The window the published name was read from (0: the desktop).
    named: AtomicIsize,
}
impl Signal {
    fn new() -> Result<Arc<Self>> {
        // SAFETY: unnamed auto-reset event transferred exactly once to OwnedHandle.
        let event =
            unsafe { OwnedHandle::from_raw_handle(CreateEventW(None, false, false, None)?.0) };
        Ok(Arc::new(Self {
            event,
            dirty: AtomicU32::new(0),
            named: AtomicIsize::new(-1),
        }))
    }
    fn handle(&self) -> HANDLE {
        HANDLE(self.event.as_raw_handle())
    }
    fn mark(&self, bits: u32) -> bool {
        if self.dirty.fetch_or(bits, Ordering::Release) & bits == bits {
            return false;
        }
        // SAFETY: the event lives at least as long as this borrow.
        unsafe { SetEvent(self.handle()).is_ok() }
    }
}
pub struct Feed {
    signal: Arc<Signal>,
    result: Arc<Mutex<Option<Sample>>>,
    worker: Option<thread::JoinHandle<()>>,
}
impl Feed {
    pub fn new(wake: impl Fn() + Send + Sync + 'static) -> io::Result<Self> {
        let signal = Signal::new().map_err(io::Error::other)?;
        let result = Arc::new(Mutex::new(None));
        let out = result.clone();
        let trigger = signal.clone();
        let worker = thread::Builder::new()
            .name("glass-bar-feed".into())
            .spawn(move || {
                let Ok(_com) = status::Worker::new() else {
                    return;
                };
                let mut sources = Sources::new(trigger.clone());
                let mut data = Cache::default();
                // A single worker, one replaceable request and one completed image.
                // A slow previous cover cannot block publishing a new track.
                let covers = Arc::new(Mutex::new(Covers::default()));
                let tasks = covers.clone();
                let ready = trigger.clone();
                let (send, recv) = std::sync::mpsc::sync_channel(1);
                let decoder = thread::Builder::new()
                    .name("glass-cover".into())
                    .spawn(move || {
                        let Ok(_com) = status::Worker::new() else {
                            return;
                        };
                        while recv.recv().is_ok() {
                            if ready.dirty.load(Ordering::Acquire) & STOP != 0 {
                                break;
                            }
                            let Some((id, properties)) =
                                tasks.lock().ok().and_then(|mut q| q.next.take())
                            else {
                                continue;
                            };
                            if let Some(image) = Track::cover(&properties)
                                && let Ok(mut queue) = tasks.lock()
                                && queue.accept(id, image)
                            {
                                ready.mark(COVER);
                            }
                        }
                    });
                while let Some(flags) = sources.wait() {
                    if flags & COVER != 0
                        && let Ok(mut q) = covers.lock()
                        && let Some(image) = q.done.take()
                    {
                        data.track.accent = accent(&image.pixels);
                        data.track.artwork = Some(image);
                    }
                    let mut sample = data.read(&mut sources, flags);
                    trigger.named.store(data.named, Ordering::Release);
                    if trigger.dirty.load(Ordering::Acquire) & STOP != 0 {
                        break;
                    }
                    let Ok(mut slot) = out.lock() else { break };
                    if let Some(unread) = slot.as_ref() {
                        sample.age_ms = unread_age(unread, &sample);
                    }
                    if sample.toast.is_none() {
                        sample.toast = slot.as_ref().and_then(|s: &Sample| s.toast);
                    }
                    sample.timeline_only =
                        flags == TIMELINE && slot.as_ref().is_none_or(|s| s.timeline_only);
                    let notify = slot.replace(sample).is_none();
                    drop(slot);
                    if notify {
                        wake()
                    }
                    if data.cover_changed
                        && let Ok(mut queue) = covers.lock()
                    {
                        data.cover_changed = false;
                        queue.replace(data.pending_cover.take());
                        if queue.next.is_some() {
                            let _ = send.try_send(());
                        }
                    }
                }
                drop(send);
                if let Ok(worker) = decoder {
                    let _ = worker.join();
                }
            })?;
        Ok(Self {
            signal,
            result,
            worker: Some(worker),
        })
    }
    /// A bounded post-skip check, coalesced with timeline notifications.
    pub fn check_track(&self) {
        self.signal.mark(TIMELINE);
    }
    pub fn request(&mut self) -> io::Result<bool> {
        if self
            .worker
            .as_ref()
            .is_none_or(thread::JoinHandle::is_finished)
        {
            return Err(io::ErrorKind::BrokenPipe.into());
        }
        Ok(self.signal.mark(FOREGROUND))
    }
    /// Reads the name in the bar again while it is another window's than the one in front; true
    /// when it is asked for. Call it whenever a window changed.
    pub fn follow_front(&mut self) -> io::Result<bool> {
        if !misnamed(self.signal.named.load(Ordering::Acquire), front_window()) {
            return Ok(false);
        }
        self.request()
    }
    pub fn try_take(&mut self) -> io::Result<Option<Sample>> {
        let data = self
            .result
            .lock()
            .map_err(|_| io::ErrorKind::BrokenPipe)?
            .take();
        if data.is_none()
            && self
                .worker
                .as_ref()
                .is_none_or(thread::JoinHandle::is_finished)
        {
            return Err(io::ErrorKind::BrokenPipe.into());
        }
        Ok(data)
    }
}
impl Drop for Feed {
    fn drop(&mut self) {
        self.signal.mark(STOP);
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

#[derive(Default)]
struct Revokers(Vec<Box<dyn FnOnce()>>);
impl Drop for Revokers {
    fn drop(&mut self) {
        while let Some(revoke) = self.0.pop() {
            revoke()
        }
    }
}
macro_rules! watch {
    ($list:expr,$signal:expr,$bits:expr,$object:expr,$add:ident,$remove:ident) => {{
        let signal = $signal.clone();
        let source = $object.clone();
        if let Ok(token) = source.$add(&TypedEventHandler::new(move |_, _| {
            signal.mark($bits);
            Ok(())
        })) {
            $list.0.push(Box::new(move || {
                let _ = source.$remove(token);
            }));
        }
    }};
}
#[implement(IAudioEndpointVolumeCallback, IMMNotificationClient)]
struct AudioEvents(Arc<Signal>);
impl IAudioEndpointVolumeCallback_Impl for AudioEvents_Impl {
    fn OnNotify(&self, _: *mut AUDIO_VOLUME_NOTIFICATION_DATA) -> Result<()> {
        self.0.mark(UPDATE);
        Ok(())
    }
}
impl IMMNotificationClient_Impl for AudioEvents_Impl {
    fn OnDeviceStateChanged(&self, _: &PCWSTR, _: DEVICE_STATE) -> Result<()> {
        crate::meter::devices_changed();
        self.0.mark(DEVICES);
        Ok(())
    }
    fn OnDeviceAdded(&self, _: &PCWSTR) -> Result<()> {
        Ok(())
    }
    fn OnDeviceRemoved(&self, _: &PCWSTR) -> Result<()> {
        Ok(())
    }
    fn OnDefaultDeviceChanged(&self, flow: EDataFlow, role: ERole, _: &PCWSTR) -> Result<()> {
        if flow == eRender && role == eMultimedia {
            crate::meter::output_changed();
        } else if flow == eCapture && role == eCommunications {
            crate::meter::communications_changed();
        }
        crate::meter::devices_changed();
        self.0.mark(DEVICES);
        Ok(())
    }
    fn OnPropertyValueChanged(&self, _: &PCWSTR, _: &PROPERTYKEY) -> Result<()> {
        Ok(())
    }
}

// Camera activity metadata only. Never enumerate camera formats, request
// Studio defaults or create a frame source just to show a privacy dot.
mod camera {
    use super::{Arc, Mutex, Ordering, PRIVACY, Result, Revokers, Signal, implement};
    use std::{collections::BTreeMap, sync::atomic::AtomicU8};
    use windows::{
        Devices::Enumeration::{DeviceClass, DeviceInformation, DeviceInformationUpdate},
        Foundation::TypedEventHandler,
        Win32::Media::MediaFoundation::*,
        core::{Interface, Ref},
    };
    const UNKNOWN: u8 = 0;
    const IDLE: u8 = 1;
    const ACTIVE: u8 = 2;

    /// Held in memory only, to tell cameras apart. Never logged or sent.
    #[derive(Default)]
    struct Seen {
        /// The empty key: the streaming state of a camera whose link could not be read.
        // shortcut: unnamed cameras share that one entry and no unplug clears it, split them
        // if a link is ever seen to fail.
        cameras: BTreeMap<String, bool>,
        failed: bool,
        /// A report arrived. Windows sends an empty one when no camera is in use, and
        /// that must read as idle, or the lens is refused until a camera is first used.
        reported: bool,
    }
    #[derive(Default)]
    struct State {
        active: AtomicU8,
        signal: Option<Arc<Signal>>,
        seen: Mutex<Seen>,
    }
    impl State {
        fn publish(&self, state: u8) {
            if self.active.swap(state, Ordering::AcqRel) != state
                && let Some(signal) = &self.signal
            {
                signal.mark(PRIVACY);
            }
        }
        // A report may name only the camera that changed, so each one updates
        // only the cameras it names. The lock is held across `publish` so an
        // older callback cannot publish last.
        fn report(&self, entries: Vec<(Option<String>, bool)>, failed: bool) {
            let Ok(mut seen) = self.seen.lock() else {
                return self.publish(UNKNOWN);
            };
            if failed || !entries.is_empty() {
                seen.failed = failed;
            }
            seen.reported = true;
            let mut unnamed = None;
            for (link, on) in entries {
                match link {
                    Some(link) => {
                        seen.cameras.insert(device(&link), on);
                    }
                    None => *unnamed.get_or_insert(false) |= on,
                }
            }
            if let Some(on) = unnamed {
                seen.cameras.insert(String::new(), on);
            }
            self.publish(seen.state());
        }
        // A camera unplugged mid-stream may never send a final report.
        fn removed(&self, link: &str) {
            let Ok(mut seen) = self.seen.lock() else {
                return self.publish(UNKNOWN);
            };
            if seen.cameras.remove(&device(link)).is_some() {
                self.publish(seen.state());
            }
        }
    }
    impl Seen {
        fn state(&self) -> u8 {
            if self.cameras.values().any(|&on| on) {
                ACTIVE
            } else if self.failed || !self.reported {
                UNKNOWN
            } else {
                IDLE
            }
        }
    }
    /// The device part of an interface link: the report and the device watcher
    /// may name different interface classes of one camera.
    fn device(link: &str) -> String {
        let mut link = link.to_ascii_lowercase();
        if let Some(end) = link.rfind("#{") {
            link.truncate(end);
        }
        link
    }

    /// Device notifications only; no camera is opened.
    // shortcut: if this watcher cannot start, a camera unplugged mid-stream
    // stays "on" until Glass restarts; retry it if that is ever seen.
    fn watch_removals(state: &Arc<State>) -> Result<Revokers> {
        let watcher = DeviceInformation::CreateWatcherDeviceClass(DeviceClass::VideoCapture)?;
        let mut events = Revokers::default();
        // Windows reports removals only to a watcher that handles all three.
        let added = watcher.Added(&TypedEventHandler::new(|_, _| Ok(())))?;
        let updated = watcher.Updated(&TypedEventHandler::new(|_, _| Ok(())))?;
        let state = state.clone();
        let removed = watcher.Removed(&TypedEventHandler::new(
            move |_, gone: windows::core::Ref<DeviceInformationUpdate>| {
                if let Some(gone) = gone.as_ref() {
                    state.removed(&gone.Id()?.to_string_lossy());
                }
                Ok(())
            },
        ))?;
        watcher.Start()?;
        events.0.push(Box::new(move || {
            let _ = watcher.Stop();
            let _ = watcher.RemoveAdded(added);
            let _ = watcher.RemoveUpdated(updated);
            let _ = watcher.RemoveRemoved(removed);
        }));
        Ok(events)
    }

    #[implement(IMFSensorActivitiesReportCallback)]
    struct Reports(Arc<State>);
    impl IMFSensorActivitiesReportCallback_Impl for Reports_Impl {
        fn OnActivitiesReport(&self, reports: Ref<IMFSensorActivitiesReport>) -> Result<()> {
            let (entries, failed) = read(reports.as_ref());
            self.0.report(entries, failed);
            Ok(())
        }
    }

    /// One `(symbolic link, streaming)` entry per camera. A camera that cannot be
    /// read sets `failed` and never hides the others.
    fn read(reports: Option<&IMFSensorActivitiesReport>) -> (Vec<(Option<String>, bool)>, bool) {
        let mut entries = Vec::new();
        let Some(reports) = reports else {
            return (entries, true);
        };
        // SAFETY: borrowed activity metadata is valid throughout the callback.
        // Process IDs, friendly names and frames are never requested.
        unsafe {
            let Ok(count) = reports.GetCount() else {
                return (entries, true);
            };
            let mut failed = false;
            for i in 0..count {
                let Ok(device) = reports.GetActivityReport(i) else {
                    failed = true;
                    continue;
                };
                let streaming = (|| -> Result<bool> {
                    for j in 0..device.GetProcessCount()? {
                        if device.GetProcessActivity(j)?.GetStreamingState()?.as_bool() {
                            return Ok(true);
                        }
                    }
                    Ok(false)
                })();
                #[cfg(test)]
                eprintln!(
                    "camera report: {i} of {count}, processes={:?} streaming={:?}",
                    device.GetProcessCount().ok(),
                    streaming.as_ref().ok()
                );
                let Ok(streaming) = streaming else {
                    failed = true;
                    continue;
                };
                let mut link = [0u16; 1024];
                let mut length = 0;
                let link = device
                    .GetSymbolicLink(&mut link, &mut length)
                    .is_ok()
                    .then(|| {
                        let end = link.iter().position(|&c| c == 0).unwrap_or(link.len());
                        String::from_utf16_lossy(&link[..end])
                    });
                failed |= link.is_none();
                entries.push((link, streaming));
            }
            (entries, failed)
        }
    }

    struct Foundation;
    impl Drop for Foundation {
        fn drop(&mut self) {
            // SAFETY: balances startup after releasing this worker's monitor.
            unsafe {
                let _ = MFShutdown();
            }
        }
    }
    pub struct Watch(
        IMFSensorActivityMonitor,
        Arc<State>,
        Foundation,
        #[expect(dead_code, reason = "held so its drop stops the device watcher")] Revokers,
    );
    impl Watch {
        pub(super) fn start(signal: Option<Arc<Signal>>) -> Result<Self> {
            let state = Arc::new(State {
                signal,
                ..Default::default()
            });
            let callback: IMFSensorActivitiesReportCallback = Reports(state.clone()).into();
            // SAFETY: invoked from a COM worker. Start subscribes to reports only.
            unsafe {
                MFStartup(MF_VERSION, MFSTARTUP_LITE)?;
                let foundation = Foundation;
                let removals = watch_removals(&state).unwrap_or_default();
                let monitor = Self(
                    MFCreateSensorActivityMonitor(&callback)?,
                    state,
                    foundation,
                    removals,
                );
                monitor.0.Start()?;
                Ok(monitor)
            }
        }
        pub fn active(&self) -> bool {
            self.1.active.load(Ordering::Acquire) == ACTIVE
        }
        /// Windows has sent its first report (it follows the subscription in moments).
        pub fn reported(&self) -> bool {
            self.1.seen.lock().map_or(true, |seen| seen.reported)
        }
        pub fn idle(&self) -> bool {
            self.1.active.load(Ordering::Acquire) == IDLE
        }
    }
    impl Drop for Watch {
        fn drop(&mut self) {
            // SAFETY: stop only the subscription owned by this worker.
            unsafe {
                let _ = self.0.Stop();
                if let Ok(shutdown) = self.0.cast::<IMFShutdown>() {
                    let _ = shutdown.Shutdown();
                }
            }
        }
    }

    #[cfg(test)]
    mod tests {
        use super::*;
        fn entry(link: &str, on: bool) -> (Option<String>, bool) {
            (Some(link.into()), on)
        }
        fn state(s: &State) -> u8 {
            s.active.load(Ordering::Acquire)
        }
        #[test]
        fn second_camera_idle_keeps_first_active() {
            let s = State::default();
            s.report(vec![entry("a", true)], false);
            s.report(vec![entry("b", false)], false);
            assert_eq!(state(&s), ACTIVE);
        }
        #[test]
        fn camera_stop_clears_only_itself() {
            let s = State::default();
            s.report(vec![entry("a", true)], false);
            s.report(vec![entry("b", true)], false);
            s.report(vec![entry("a", false)], false);
            assert_eq!(state(&s), ACTIVE);
            s.report(vec![entry("b", false)], false);
            assert_eq!(state(&s), IDLE);
        }
        #[test]
        fn an_empty_report_is_idle_and_keeps_an_active_camera() {
            let s = State::default();
            assert_eq!(state(&s), UNKNOWN);
            s.report(vec![], false);
            assert_eq!(state(&s), IDLE);
            s.report(vec![entry("a", true)], false);
            s.report(vec![], false);
            assert_eq!(state(&s), ACTIVE);
        }
        #[test]
        fn a_failing_camera_never_hides_an_active_one() {
            let s = State::default();
            s.report(vec![entry("a", true)], true);
            assert_eq!(state(&s), ACTIVE);
            // Nothing streaming but something unread: the lens stays blocked.
            s.report(vec![entry("a", false)], true);
            assert_eq!(state(&s), UNKNOWN);
            s.report(vec![], false);
            assert_eq!(state(&s), UNKNOWN);
            // A streaming camera without a readable link still lights the dot.
            s.report(vec![(None, true)], true);
            assert_eq!(state(&s), ACTIVE);
        }
        #[test]
        fn an_unnamed_stream_survives_another_cameras_report() {
            let s = State::default();
            s.report(vec![(None, true)], true);
            s.report(vec![entry("b", false)], false);
            assert_eq!(state(&s), ACTIVE);
            s.report(vec![(None, false)], false);
            assert_eq!(state(&s), IDLE);
        }
        #[test]
        fn a_removed_camera_clears_only_itself() {
            let s = State {
                signal: Some(Signal::new().expect("signal")),
                ..Default::default()
            };
            let link = |dev: &str, class: &str| format!(r"\\?\{dev}#{{{class}}}\global");
            s.report(vec![entry(&link("USB#Cam#1", "aaaa"), true)], false);
            s.report(vec![entry(&link("usb#builtin#1", "aaaa"), false)], false);
            let signal = s.signal.as_ref().expect("signal");
            signal.dirty.store(0, Ordering::Release);
            s.removed(&link("usb#other#1", "bbbb"));
            assert_eq!(state(&s), ACTIVE);
            // Another interface class and letter case of the same device.
            s.removed(&link("usb#cam#1", "bbbb"));
            assert_eq!(state(&s), IDLE);
            assert_eq!(signal.dirty.load(Ordering::Acquire), PRIVACY);
            // No camera left to stream: idle, as with an empty report.
            s.removed(&link("usb#builtin#1", "bbbb"));
            assert_eq!(state(&s), IDLE);
        }
    }
}
pub use camera::Watch as CameraWatch;

impl CameraWatch {
    pub fn subscribe() -> Result<Self> {
        Self::start(None)
    }
}
// Connected selectors exclude merely paired devices. Only keep a count, never names or IDs.
fn watch_clients(events: &mut Revokers, signal: &Arc<Signal>) -> Arc<AtomicU32> {
    use windows::Devices::{
        Bluetooth::{BluetoothConnectionStatus, BluetoothDevice, BluetoothLEDevice},
        Enumeration::DeviceInformation,
    };
    let count = Arc::new(AtomicU32::new(0));
    let on = BluetoothConnectionStatus::Connected;
    for filter in [
        BluetoothDevice::GetDeviceSelectorFromConnectionStatus(on),
        BluetoothLEDevice::GetDeviceSelectorFromConnectionStatus(on),
    ] {
        let Ok(w) = filter.and_then(|f| DeviceInformation::CreateWatcherAqsFilter(&f)) else {
            continue;
        };
        let (a, notify) = (count.clone(), signal.clone());
        let Ok(add) = w.Added(&TypedEventHandler::new(move |_, _| {
            a.fetch_add(1, Ordering::AcqRel);
            notify.mark(CLIENTS);
            Ok(())
        })) else {
            continue;
        };
        let (b, notify) = (count.clone(), signal.clone());
        let Ok(remove) = w.Removed(&TypedEventHandler::new(move |_, _| {
            if b.try_update(Ordering::AcqRel, Ordering::Acquire, |n| n.checked_sub(1))
                .is_ok()
            {
                notify.mark(CLIENTS);
            }
            Ok(())
        })) else {
            let _ = w.RemoveAdded(add);
            continue;
        };
        let started = w.Start().is_ok();
        events.0.push(Box::new(move || {
            if started {
                let _ = w.Stop();
            }
            let _ = w.RemoveAdded(add);
            let _ = w.RemoveRemoved(remove);
        }));
    }
    count
}

#[test]
#[ignore = "Read-only local radios, network level and connected client count"]
fn live_bar_radios() -> Result<()> {
    use windows::Devices::{
        Bluetooth::{BluetoothConnectionStatus, BluetoothDevice, BluetoothLEDevice},
        Enumeration::DeviceInformation,
        Radios::{RadioKind, RadioState},
    };
    let _worker = status::Worker::new()?;
    let mut events = Revokers::default();
    let clients = watch_clients(&mut events, &Signal::new()?);
    let radios = status::radios()?;
    let on = |kind| {
        radios
            .iter()
            .any(|&(k, s)| k == kind && s == RadioState::On)
    };
    let wifi = status::connected_wifi()?;
    let connected = BluetoothConnectionStatus::Connected;
    let mut count = 0;
    for selector in [
        BluetoothDevice::GetDeviceSelectorFromConnectionStatus(connected)?,
        BluetoothLEDevice::GetDeviceSelectorFromConnectionStatus(connected)?,
    ] {
        count += crate::controls::within(
            DeviceInformation::FindAllAsyncAqsFilter(&selector)?,
            std::time::Duration::from_secs(4),
        )?
        .Size()?;
    }
    for _ in 0..30 {
        if clients.load(Ordering::Acquire) == count {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
    println!(
        "wifi_on={} associated={} internet={} bt_on={} clients={count}",
        on(RadioKind::WiFi),
        wifi.is_some(),
        wifi.is_some_and(|w| w.internet),
        on(RadioKind::Bluetooth)
    );
    assert_eq!(clients.load(Ordering::Acquire), count);
    Ok(())
}

/// Retries a monitor that failed to start, at most once per `CAMERA_RETRY`.
/// Returns whether it started now, and how long the wait may sleep (ms).
fn retry_camera<T>(
    camera: &mut Option<T>,
    due: &mut Instant,
    now: Instant,
    start: impl FnOnce() -> Option<T>,
) -> (bool, u32) {
    if camera.is_some() {
        return (false, INFINITE);
    }
    if now >= *due {
        *camera = start();
        *due = now + CAMERA_RETRY;
        if camera.is_some() {
            return (true, INFINITE);
        }
    }
    let left = due.saturating_duration_since(now);
    (false, left.as_micros().div_ceil(1000) as u32)
}
const CAMERA_RETRY: Duration = Duration::from_secs(30);
#[test]
fn failed_camera_monitor_is_retried_with_a_bounded_wait() {
    let now = Instant::now();
    let (mut camera, mut due) = (None, now + CAMERA_RETRY);
    // Too early: no attempt, and the wait ends when the attempt is due.
    let early = now + Duration::from_secs(10);
    let got = retry_camera(&mut camera, &mut due, early, || panic!("too early"));
    assert_eq!(got, (false, 20_000));
    // Due and failing again: the next attempt is a full interval away.
    let late = now + CAMERA_RETRY;
    assert_eq!(
        retry_camera(&mut camera, &mut due, late, || None),
        (false, 30_000)
    );
    let later = late + CAMERA_RETRY;
    assert_eq!(
        retry_camera(&mut camera, &mut due, later, || Some(1)),
        (true, INFINITE)
    );
    assert_eq!(camera, Some(1));
    let got = retry_camera(&mut camera, &mut due, later, || panic!("already running"));
    assert_eq!(got, (false, INFINITE));
}

struct Sources {
    clients: Arc<AtomicU32>,
    camera: Option<CameraWatch>,
    camera_due: Instant,
    signal: Arc<Signal>,
    manager: Option<Manager>,
    session: Option<Session>,
    media_events: Revokers,
    audio_events: Revokers,
    capture: Option<IAudioEndpointVolume>,
    headphones: bool,
    devices: Option<IMMDeviceEnumerator>,
    keys: Vec<Key>,
    folder: Option<HANDLE>,
    _events: Revokers,
}
impl Sources {
    fn new(signal: Arc<Signal>) -> Self {
        let mut events = Revokers::default();
        let manager = status::media().ok();
        if let Some(m) = &manager {
            watch!(
                events,
                signal,
                TRACK,
                m,
                CurrentSessionChanged,
                RemoveCurrentSessionChanged
            );
            watch!(
                events,
                signal,
                SESSIONS,
                m,
                SessionsChanged,
                RemoveSessionsChanged
            );
        }
        if let Ok(radios) = Radio::GetRadiosAsync()
            .and_then(|op| crate::controls::within(op, std::time::Duration::from_secs(1)))
        {
            for i in 0..radios.Size().unwrap_or(0) {
                if let Ok(r) = radios.GetAt(i) {
                    watch!(events, signal, NETWORK, r, StateChanged, RemoveStateChanged);
                }
            }
        }
        let network = signal.clone();
        if let Ok(token) = NetworkInformation::NetworkStatusChanged(
            &NetworkStatusChangedEventHandler::new(move |_| {
                network.mark(NETWORK);
                Ok(())
            }),
        ) {
            events.0.push(Box::new(move || {
                let _ = NetworkInformation::RemoveNetworkStatusChanged(token);
            }));
        }
        let power = signal.clone();
        let handler = EventHandler::new(move |_, _| {
            power.mark(UPDATE);
            Ok(())
        });
        macro_rules! power_event {
            ($add:ident,$remove:ident) => {
                if let Ok(token) = PowerManager::$add(&handler) {
                    events.0.push(Box::new(move || {
                        let _ = PowerManager::$remove(token);
                    }));
                }
            };
        }
        power_event!(
            RemainingChargePercentChanged,
            RemoveRemainingChargePercentChanged
        );
        power_event!(PowerSupplyStatusChanged, RemovePowerSupplyStatusChanged);
        power_event!(BatteryStatusChanged, RemoveBatteryStatusChanged);
        power_event!(EnergySaverStatusChanged, RemoveEnergySaverStatusChanged);
        // SAFETY: typed activation on our COM worker. Keep the client alive until unregister.
        let devices: Option<IMMDeviceEnumerator> =
            unsafe { CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL).ok() };
        if let Some(device) = devices.clone() {
            let client: IMMNotificationClient = AudioEvents(signal.clone()).into();
            // SAFETY: both references are moved to the revoker.
            unsafe {
                if device.RegisterEndpointNotificationCallback(&client).is_ok() {
                    events.0.push(Box::new(move || {
                        let _ = device.UnregisterEndpointNotificationCallback(&client);
                    }));
                }
            }
        }
        let folder = system_toasts::directory().and_then(|dir| {
            // SAFETY: the OS copies the directory name, notification handle closed in Drop.
            unsafe {
                FindFirstChangeNotificationW(
                    &HSTRING::from(dir.as_os_str()),
                    false,
                    FILE_NOTIFY_CHANGE_FILE_NAME | FILE_NOTIFY_CHANGE_LAST_WRITE,
                )
                .ok()
            }
        });
        let keys = [
            (HKEY_CURRENT_USER, MIC),
            (HKEY_CURRENT_USER, CAMERA),
            (HKEY_LOCAL_MACHINE, MIC),
            (HKEY_LOCAL_MACHINE, CAMERA),
            (HKEY_CURRENT_USER, TOUCH),
        ]
        .into_iter()
        .filter_map(|(hive, name)| Key::open(hive, name).ok())
        .filter_map(|mut key| key.arm().then_some(key))
        .collect();
        Self {
            clients: watch_clients(&mut events, &signal),
            // Can fail at sign-in; `wait` retries it.
            camera: CameraWatch::start(Some(signal.clone())).ok(),
            camera_due: Instant::now() + CAMERA_RETRY,
            signal,
            manager,
            session: None,
            media_events: Revokers::default(),
            audio_events: Revokers::default(),
            capture: None,
            headphones: false,
            devices,
            keys,
            folder,
            _events: events,
        }
    }
    fn wait(&mut self) -> Option<u32> {
        loop {
            let mut handles = vec![self.signal.handle()];
            handles.extend(
                self.keys
                    .iter()
                    .filter_map(|k| k.event.as_ref().map(|e| e.handle())),
            );
            handles.extend(self.folder);
            let signal = &self.signal;
            let (started, timeout) = retry_camera(
                &mut self.camera,
                &mut self.camera_due,
                Instant::now(),
                || CameraWatch::start(Some(signal.clone())).ok(),
            );
            if started {
                return Some(PRIVACY);
            }
            // SAFETY: every handle is owned by self for the whole wait.
            let index = unsafe { WaitForMultipleObjects(&handles, false, timeout) }.0 as usize;
            if index == WAIT_TIMEOUT.0 as usize {
                continue;
            }
            if index >= handles.len() {
                return None;
            }
            if index == 0 {
                let bits = self.signal.dirty.swap(0, Ordering::Acquire);
                if bits & STOP != 0 {
                    return None;
                }
                if bits != 0 {
                    return Some(bits);
                }
            } else if let Some(key) = self.keys.get_mut(index - 1) {
                if !key.arm() {
                    self.keys.remove(index - 1);
                }
                return Some(PRIVACY);
            } else {
                // SAFETY: only a successful wait on the owned directory handle gets here.
                unsafe {
                    if FindNextChangeNotification(handles[index]).is_err() {
                        let _ = FindCloseChangeNotification(handles[index]);
                        self.folder = None;
                    }
                }
                return Some(CONFIG);
            }
        }
    }
    fn bind_audio(&mut self) {
        self.audio_events = Revokers::default();
        self.capture = None;
        self.headphones = false;
        let Some(devices) = &self.devices else { return };
        // SAFETY: COM worker; properties of the default output only, nothing is stored.
        self.headphones = unsafe { devices.GetDefaultAudioEndpoint(eRender, eMultimedia) }
            .is_ok_and(|d| {
                // SAFETY: as above.
                let (form, name) = unsafe { form_and_name(&d) };
                headphones(form, &name)
            });
        for (flow, role) in [(eRender, eMultimedia), (eCapture, eCommunications)] {
            // SAFETY: COM worker, endpoint and callback retained until explicit unregister.
            unsafe {
                let Ok(endpoint) = devices
                    .GetDefaultAudioEndpoint(flow, role)
                    .and_then(|d| d.Activate::<IAudioEndpointVolume>(CLSCTX_ALL, None))
                else {
                    continue;
                };
                if flow == eCapture {
                    self.capture = Some(endpoint.clone())
                }
                let client: IAudioEndpointVolumeCallback = AudioEvents(self.signal.clone()).into();
                if endpoint.RegisterControlChangeNotify(&client).is_ok() {
                    self.audio_events.0.push(Box::new(move || {
                        let _ = endpoint.UnregisterControlChangeNotify(&client);
                    }));
                }
            }
        }
    }
    fn chosen(&self) -> Option<Session> {
        self.manager.as_ref().and_then(|m| status::session(m).ok())
    }
    fn bind_session(&mut self) {
        self.media_events = Revokers::default();
        self.session = self.chosen();
        // Every session's play/pause can change which one plays (status::session).
        if let Some(all) = self.manager.as_ref().and_then(|m| m.GetSessions().ok()) {
            for i in 0..all.Size().unwrap_or(0) {
                if let Ok(each) = all.GetAt(i) {
                    watch!(
                        self.media_events,
                        self.signal,
                        PICK,
                        each,
                        PlaybackInfoChanged,
                        RemovePlaybackInfoChanged
                    );
                }
            }
        }
        if let Some(s) = &self.session {
            watch!(
                self.media_events,
                self.signal,
                TRACK,
                s,
                MediaPropertiesChanged,
                RemoveMediaPropertiesChanged
            );
            watch!(
                self.media_events,
                self.signal,
                MEDIA,
                s,
                PlaybackInfoChanged,
                RemovePlaybackInfoChanged
            );
            watch!(
                self.media_events,
                self.signal,
                TIMELINE,
                s,
                TimelinePropertiesChanged,
                RemoveTimelinePropertiesChanged
            );
        }
    }
}
impl Drop for Sources {
    fn drop(&mut self) {
        if let Some(handle) = self.folder.take() {
            // SAFETY: unique notification handle from FindFirstChangeNotificationW.
            unsafe {
                let _ = FindCloseChangeNotification(handle);
            }
        }
    }
}

const MIC: PCWSTR = w!(
    r"Software\Microsoft\Windows\CurrentVersion\CapabilityAccessManager\ConsentStore\microphone"
);
const CAMERA: PCWSTR =
    w!(r"Software\Microsoft\Windows\CurrentVersion\CapabilityAccessManager\ConsentStore\webcam");
const TOUCH: PCWSTR = w!(r"Software\Microsoft\Windows\CurrentVersion\PrecisionTouchPad\Status");
struct Key {
    key: HKEY,
    event: Option<Arc<Signal>>,
}
impl Key {
    fn open(root: HKEY, name: PCWSTR) -> Result<Self> {
        let mut key = HKEY::default();
        // SAFETY: valid parent, nul-terminated name, read-only access.
        unsafe { RegOpenKeyExW(root, name, None, KEY_READ, &mut key).ok()? }
        Ok(Self { key, event: None })
    }
    fn arm(&mut self) -> bool {
        if self.event.is_none() {
            self.event = Signal::new().ok()
        }
        let Some(event) = &self.event else {
            return false;
        };
        // SAFETY: registry key is closed before its notification event is released.
        unsafe {
            RegNotifyChangeKeyValue(
                self.key,
                true,
                REG_NOTIFY_CHANGE_NAME | REG_NOTIFY_CHANGE_LAST_SET,
                Some(event.handle()),
                true,
            )
            .is_ok()
        }
    }
    fn in_use(&self, depth: u8) -> bool {
        if depth == 0 {
            return false;
        }
        let mut name = [0u16; 256];
        for i in 0..4096 {
            let mut length = name.len() as u32;
            // SAFETY: writable key-name buffer, used only on successful enumeration.
            unsafe {
                if RegEnumKeyExW(
                    self.key,
                    i,
                    Some(PWSTR(name.as_mut_ptr())),
                    &mut length,
                    None,
                    None,
                    None,
                    None,
                )
                .is_err()
                {
                    break;
                }
                let sub = PCWSTR(name.as_ptr());
                let query = |field: PCWSTR| {
                    let mut time = 0u64;
                    RegGetValueW(
                        self.key,
                        sub,
                        field,
                        RRF_RT_REG_QWORD | RRF_RT_REG_DWORD,
                        None,
                        Some((&raw mut time).cast()),
                        Some(&mut 8),
                    )
                    .ok()
                    .ok()
                    .map(|_| time)
                };
                if active_usage(
                    query(w!("LastUsedTimeStart")),
                    query(w!("LastUsedTimeStop")),
                ) {
                    return true;
                }
                if depth > 1 && Key::open(self.key, sub).is_ok_and(|k| k.in_use(depth - 1)) {
                    return true;
                }
            }
        }
        false
    }
}
impl Drop for Key {
    fn drop(&mut self) {
        // SAFETY: this key was opened here and is closed once.
        unsafe {
            let _ = RegCloseKey(self.key);
        }
    }
}
fn active_usage(start: Option<u64>, stop: Option<u64>) -> bool {
    start.is_some_and(|t| t > 0 && t <= i64::MAX as u64) && stop == Some(0)
}
fn privacy() -> (bool, bool) {
    // ConsentStore complements active stream reports for clients that bypass Frame Server.
    let active = |name| {
        [HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE]
            .into_iter()
            .any(|root| Key::open(root, name).is_ok_and(|key| key.in_use(4)))
    };
    (active(MIC), active(CAMERA))
}
// The lens also runs in processes without the bar's event feed. Query
// session metadata only, never activate a microphone stream or level meter.
/// A camera or a screen capture stops local lens reads; a microphone alone does not.
/// Owner 2026-12-24: every call turned the glass off; the rim only redraws what is already on screen.
fn blocks_reads(camera: bool, screen_capture: bool) -> bool {
    camera || screen_capture
}
pub fn capture_in_use() -> bool {
    let (_, camera) = privacy();
    blocks_reads(camera, [w!(r"Software\Microsoft\Windows\CurrentVersion\CapabilityAccessManager\ConsentStore\graphicsCaptureProgrammatic"),
      w!(r"Software\Microsoft\Windows\CurrentVersion\CapabilityAccessManager\ConsentStore\graphicsCaptureWithoutBorder")]
      .into_iter().any(|name| [HKEY_CURRENT_USER,HKEY_LOCAL_MACHINE].into_iter().any(|root|Key::open(root,name).is_ok_and(|key|key.in_use(4)))))
}
#[test]
fn a_microphone_alone_never_blocks_the_glass() {
    assert!(!blocks_reads(false, false));
    assert!(blocks_reads(true, false));
    assert!(blocks_reads(false, true));
}
#[test]
#[ignore = "read-only privacy metadata, no pixels or device streams"]
fn lens_privacy_reasons() -> Result<()> {
    let _com = status::Worker::new()?;
    let watch = CameraWatch::subscribe();
    eprintln!("camera monitor subscribed={}", watch.is_ok());
    for _ in 0..3 {
        std::thread::sleep(std::time::Duration::from_millis(750));
        let (mic, cam) = privacy();
        let idle = watch.as_ref().ok().map(|w| (w.idle(), w.active()));
        eprintln!(
            "privacy: registered_mic={mic} registered_camera={cam} idle_active={idle:?} capture={}",
            capture_in_use()
        );
    }
    Ok(())
}
#[test]
#[ignore = "Live probe: the owner turns cameras on, off and unplugs them for a minute"]
fn camera_report_shapes() -> Result<()> {
    let _com = status::Worker::new()?;
    // Each callback prints entry, process count and streaming; no names or links.
    let watch = CameraWatch::subscribe()?;
    for second in 0..60 {
        std::thread::sleep(Duration::from_secs(1));
        eprintln!("{second}s active={} idle={}", watch.active(), watch.idle());
    }
    Ok(())
}
fn touchpad() -> Option<bool> {
    let mut enabled = 0u32;
    // SAFETY: read one typed DWORD from a fixed HKCU key.
    unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            TOUCH,
            w!("Enabled"),
            RRF_RT_REG_DWORD,
            None,
            Some((&raw mut enabled).cast()),
            Some(&mut 4),
        )
        .ok()
        .ok()?
    }
    Some(enabled != 0)
}
/// Whether this wake re-reads the session and its watches.
fn rebinds(first: bool, moved: bool, flags: u32) -> bool {
    first || moved || flags & TRACK != 0
}
#[test]
fn a_session_added_later_gets_watched() {
    // Not the followed one (not `moved`): a new paused tab must still be subscribed.
    assert!(rebinds(false, false, SESSIONS));
    // It may also change which one is followed.
    const { assert!(SESSIONS & PICK != 0) };
    assert!(!rebinds(false, false, PICK));
}
#[derive(Default)]
struct Cache {
    last_stamp: i64,
    facts: Option<Facts>,
    status: pilot::Snapshot,
    running: bool,
    /// The program in front, and the app it shows when it only holds other apps' windows.
    front: (u32, Option<String>),
    /// The window `app` was read from (0: the desktop).
    named: isize,
    app: String,
    app_key: String,
    logo: Option<Image>,
    track: Track,
    pending_cover: Option<Properties>,
    cover_changed: bool,
    privacy: (bool, bool),
}
impl Cache {
    /// The name and icon of the app in front.
    fn follow_front(&mut self) {
        let Some(front) = front_window() else {
            return;
        };
        let before = std::mem::replace(&mut self.named, front);
        if front == 0 {
            (self.front, self.logo) = (Default::default(), None);
            self.app = "Desktop".into();
            self.app_key.clear();
            return;
        }
        let (fg, mut pid) = (HWND(front as _), 0);
        // SAFETY: a borrowed handle, caller owns the process id output.
        unsafe { GetWindowThreadProcessId(fg, Some(&mut pid)) };
        let file = desktop::process_file(pid).unwrap_or_default();
        let front = (pid, hosted_app(&file, || desktop::dock::app_id(fg)));
        // A Store app's window may not say yet which app it is: keep the old name and ask
        // again at the next window event.
        if front.1.is_none() && is_frame_host(&file) {
            self.named = before;
            return;
        }
        if front == self.front {
            return;
        }
        self.front = front;
        let hosted = self.front.1.as_deref();
        self.app_key = app_key(&file, hosted);
        let stem = || {
            std::path::Path::new(&file)
                .file_stem()
                .unwrap_or_default()
                .to_string_lossy()
                .into_owned()
        };
        self.app = if crate::app_names::own_exe(&file) {
            // Only our own window's title is read ("Glass Settings").
            let mut title = [0u16; 64];
            // SAFETY: writes at most the buffer's length.
            let n = unsafe { GetWindowTextW(fg, &mut title) }.max(0) as usize;
            Some(String::from_utf16_lossy(&title[..n]))
                .filter(|t| !t.is_empty())
                .unwrap_or_else(|| "Glass".into())
        } else {
            hosted
                .and_then(crate::app_names::of_app)
                .or_else(|| crate::app_names::of_process(pid))
                .unwrap_or_else(stem)
        };
        self.logo = if file.is_empty() {
            None
        } else {
            hosted
                .and_then(|id| app_icon(id).ok())
                .or_else(|| icon(&file).ok())
        };
    }
    fn read(&mut self, sources: &mut Sources, flags: u32) -> Sample {
        let first = self.facts.is_none();
        if first || flags & DEVICES != 0 {
            sources.bind_audio()
        }
        // A new session list or a play/pause elsewhere: rebind only when the followed one changes.
        let moved = flags & PICK != 0 && sources.chosen() != sources.session;
        // MediaPropertiesChanged can fire before the app has published the new song (Spotify
        // skip), so the TRACK read returns the old one and no later event comes: any other
        // wake (play state, timeline) compares the cheap text fields and re-reads when stale.
        let rebind = rebinds(first, moved, flags);
        if rebind {
            sources.bind_session();
        }
        // Fetch metadata once. A late skip used to issue a second WinRT request
        // before it could decode the new cover and publish the new title.
        if flags != COVER
            && let Some(p) = sources
                .session
                .as_ref()
                .and_then(|s| status::now_playing(s).ok())
        {
            let stale = first || moved || {
                let text = |v: Result<HSTRING>| v.unwrap_or_default().to_string_lossy();
                track_stale(
                    &self.track,
                    &text(p.Title()),
                    &text(p.Artist()),
                    &text(p.AlbumTitle()),
                )
            };
            if stale {
                self.track = Track::metadata(&p);
                self.pending_cover = Some(p);
                self.cover_changed = true;
            } else if rebind {
                // Same track, possibly a higher-quality cover. Avoid a blank flash.
                self.pending_cover = Some(p);
                self.cover_changed = true;
            }
        } else if sources.session.is_none() || moved {
            self.cover_changed = true;
            self.track = Track::default();
            self.pending_cover = None;
        }
        if first || flags & (UPDATE | DEVICES | NETWORK) != 0 {
            pilot::refresh_bar(&mut self.status, first || flags & NETWORK != 0);
        }
        let clients = sources.clients.load(Ordering::Acquire);
        let mut sample = Sample {
            status: self.status.clone(),
            bluetooth_connected: clients > 0,
            bluetooth_clients: clients,
            headphones: sources.headphones,
            ..Default::default()
        };
        if let Some(session) = &sources.session {
            if let Ok(info) = session.GetPlaybackInfo() {
                if let Ok(state) = info.PlaybackStatus() {
                    sample.status.media = pilot::playback(state);
                }
                let controls = info.Controls();
                sample.can_shuffle = offers(controls.as_ref().ok().map(|c| c.IsShuffleEnabled()));
                sample.can_repeat = offers(controls.as_ref().ok().map(|c| c.IsRepeatEnabled()));
                sample.shuffle = info
                    .IsShuffleActive()
                    .and_then(|v| v.Value())
                    .unwrap_or_default();
                sample.repeat = info
                    .AutoRepeatMode()
                    .and_then(|v| v.Value())
                    .map(crate::controls::RepeatMode::read)
                    .unwrap_or_default();
            }
            if let Ok(time) = session.GetTimelineProperties() {
                let ticks = |v: Result<windows::Foundation::TimeSpan>| {
                    v.map(|t| t.Duration).unwrap_or_default()
                };
                let start = ticks(time.StartTime());
                (sample.position_ms, sample.duration) =
                    timeline(start, ticks(time.Position()), ticks(time.EndTime()));
                sample.stamp = time.LastUpdatedTime().map_or(0, |t| t.UniversalTime);
                if let Ok(stamp) = time.LastUpdatedTime()
                    && let Ok(now) =
                        std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH)
                {
                    let now_ms = now.as_millis() as u64 + 11_644_473_600_000;
                    sample.age_ms = fresh_age(
                        &mut self.last_stamp,
                        stamp.UniversalTime,
                        now_ms,
                        matches!(
                            sample.status.media,
                            pilot::State::Available(pilot::Playback::Playing)
                        ),
                        sample
                            .duration
                            .saturating_mul(1000)
                            .saturating_sub(sample.position_ms),
                    );
                }
            }
            sample.media_id = session
                .SourceAppUserModelId()
                .map(|v| v.to_string_lossy())
                .unwrap_or_default();
            sample.title = self.track.title.clone();
            sample.album = self.track.album.clone();
            sample.artist = self.track.artist.clone();
            sample.artwork = self.track.artwork.clone();
            sample.accent = self.track.accent;
        } else if sources.manager.is_some() {
            sample.status.media = pilot::State::Offline;
        }
        if first || flags & FOREGROUND != 0 {
            self.follow_front();
        }
        sample.app = self.app.clone();
        sample.app_key = self.app_key.clone();
        sample.logo = self.logo.clone();
        if first || flags & PRIVACY != 0 {
            self.privacy = privacy();
            self.privacy.1 |= sources.camera.as_ref().is_some_and(CameraWatch::active);
        }
        (sample.mic, sample.camera) = self.privacy;
        if let Some(previous) = self
            .facts
            .filter(|_| flags & (UPDATE | DEVICES | CONFIG | PRIVACY | NETWORK) == 0)
        {
            sample.mode = previous.mode;
            sample.gpu = previous.gpu;
            sample.mic_muted = previous.muted == Some(true);
            sample.ghelper_running = self.running;
            return sample;
        }
        let muted = sources
            .capture
            .as_ref()
            .and_then(|e| {
                // SAFETY: endpoint stays on its creating worker and is read only.
                unsafe { e.GetMute().ok() }
            })
            .map(|b| b.as_bool());
        let facts = Facts::read(
            &sample.status,
            muted,
            touchpad(),
            self.facts
                .filter(|_| flags & CONFIG == 0 && sources.folder.is_some()),
        );
        sample.mode = facts.mode;
        sample.gpu = facts.gpu;
        sample.mic_muted = muted == Some(true);
        let old = self.facts.replace(facts);
        let candidate = old.and_then(|mut old| {
            if flags & DEVICES != 0 {
                old.muted = None
            }
            facts.changed(old)
        });
        if first || candidate.is_some() || flags & CONFIG != 0 {
            self.running = desktop::process_running("GHelper.exe").unwrap_or(true);
        }
        sample.ghelper_running = self.running;
        // Deck applies the V2-only OSD ownership preference, defaulting to G-Helper.
        sample.toast = candidate;
        sample
    }
}
const PRIVACY: u32 = 16;

/// An output's kind and name, as Windows has them.
///
/// # Safety
/// COM is initialized on this thread.
pub(crate) unsafe fn form_and_name(device: &IMMDevice) -> (Option<u32>, String) {
    use windows::Win32::{
        Devices::FunctionDiscovery::PKEY_Device_FriendlyName,
        System::Com::{STGM_READ, StructuredStorage::*},
    };
    // SAFETY: the caller's apartment; each value is cleared after its conversion.
    unsafe {
        let Ok(store) = device.OpenPropertyStore(STGM_READ) else {
            return (None, String::new());
        };
        let form = store
            .GetValue(&PKEY_AudioEndpoint_FormFactor)
            .ok()
            .and_then(|mut v| {
                let form = PropVariantToUInt32(&v).ok();
                let _ = PropVariantClear(&mut v);
                form
            });
        let name = store
            .GetValue(&PKEY_Device_FriendlyName)
            .ok()
            .map(|mut v| {
                let mut text = [0u16; 256];
                let read = PropVariantToString(&v, &mut text);
                let _ = PropVariantClear(&mut v);
                let len = text.iter().position(|&c| c == 0).unwrap_or(0);
                String::from_utf16_lossy(&text[..if read.is_ok() { len } else { 0 }])
            })
            .unwrap_or_default();
        (form, name)
    }
}
/// Windows' form factor says headphones or headset; a Bluetooth or USB pair that calls itself a
/// speaker is told by its name.
pub(crate) fn headphones(form: Option<u32>, name: &str) -> bool {
    let kind = |k: EndpointFormFactor| form == Some(k.0 as u32);
    let name = name.to_lowercase();
    kind(Headphones)
        || kind(Headset)
        || ["headphone", "headset", "buds", "airpods", "earphone"]
            .iter()
            .any(|w| name.contains(w))
}
#[test]
fn headphones_by_kind_or_name() {
    let (speakers, phones, headset) = (Some(1), Some(3), Some(5));
    assert!(headphones(phones, "") && headphones(headset, "Speakers"));
    assert!(headphones(speakers, "Speakers (Buds2 Pro)") && headphones(None, "AirPods"));
    assert!(!headphones(speakers, "Speakers (Realtek)") && !headphones(None, ""));
}

/// A control the player says it offers. No answer keeps the button, as before.
fn offers(flag: Option<Result<bool>>) -> bool {
    !matches!(flag, Some(Ok(false)))
}
/// A replaced sample nobody read still holds its report's age: the next one, read with the
/// same stamp, must not call that report brand new.
fn unread_age(unread: &Sample, next: &Sample) -> u64 {
    let playing = matches!(
        next.status.media,
        pilot::State::Available(pilot::Playback::Playing)
    );
    if playing && unread.stamp == next.stamp {
        next.age_ms.max(unread.age_ms)
    } else {
        next.age_ms
    }
}
#[test]
fn a_control_is_hidden_only_when_the_player_says_no() {
    assert!(!offers(Some(Ok(false))));
    assert!(offers(Some(Ok(true))));
    assert!(offers(None));
    assert!(offers(Some(Err(windows::core::Error::empty()))));
}
#[test]
fn an_unread_report_keeps_its_age() {
    let sample = |stamp, age_ms, playing| Sample {
        stamp,
        age_ms,
        status: pilot::Snapshot {
            media: pilot::State::Available(if playing {
                pilot::Playback::Playing
            } else {
                pilot::Playback::Paused
            }),
            ..Default::default()
        },
        ..Default::default()
    };
    let unread = sample(7, 900, true);
    assert_eq!(unread_age(&unread, &sample(7, 0, true)), 900);
    assert_eq!(
        unread_age(&unread, &sample(8, 40, true)),
        40,
        "a new report"
    );
    assert_eq!(unread_age(&unread, &sample(7, 0, false)), 0, "paused");
}
fn fresh_age(last: &mut i64, stamp: i64, now: u64, playing: bool, remaining: u64) -> u64 {
    let previous = std::mem::replace(last, stamp);
    if !playing || stamp == previous {
        0
    } else {
        age_ms(now, stamp).min(remaining)
    }
}
#[test]
fn no_age_on_stale_resume() {
    let mut last = 0;
    assert_eq!(fresh_age(&mut last, 10_000, 1200, false, 5000), 0);
    assert_eq!(fresh_age(&mut last, 10_000, 5000, true, 5000), 0);
    assert_eq!(fresh_age(&mut last, 20_000, 6000, true, 500), 500);
}
fn age_ms(now_ms: u64, updated: i64) -> u64 {
    if updated <= 0 {
        return 0;
    }
    now_ms.saturating_sub(updated as u64 / 10_000)
}
fn timeline(start: i64, position: i64, end: i64) -> (u64, u64) {
    let ms = |v: i64| v.saturating_sub(start).max(0) as u64 / 10_000;
    let duration = ms(end);
    (ms(position).min(duration), duration / 1000)
}
/// The cached song differs from what the session reports now (fields are cut like `Track::read`).
fn track_stale(cached: &Track, title: &str, artist: &str, album: &str) -> bool {
    let cut = |s: &str| s.chars().take(512).collect::<String>();
    cached.title != cut(title) || cached.artist != cut(artist) || cached.album != cut(album)
}
#[test]
fn skipped_song_is_noticed_on_a_later_wake() {
    let old = Track {
        title: "Old".into(),
        artist: "A".into(),
        ..Default::default()
    };
    assert!(!track_stale(&old, "Old", "A", ""));
    // The skip's event raced the app: the cache holds the old song, the session the new one.
    assert!(track_stale(&old, "New", "A", ""));
    assert!(track_stale(&old, "Old", "B", ""));
    assert!(track_stale(&Track::default(), "New", "", ""));
    assert!(!track_stale(&Track::default(), "", "", ""));
}
#[derive(Default)]
pub(crate) struct Track {
    pub title: String,
    pub artist: String,
    pub album: String,
    pub artwork: Option<Image>,
    pub accent: Option<u32>,
}
#[derive(Default)]
struct Covers {
    generation: u64,
    next: Option<(u64, Properties)>,
    done: Option<Image>,
}
impl Covers {
    fn replace(&mut self, properties: Option<Properties>) {
        self.generation = self.generation.wrapping_add(1);
        self.done = None;
        self.next = properties.map(|p| (self.generation, p));
    }
    fn accept(&mut self, id: u64, image: Image) -> bool {
        if id != self.generation {
            return false;
        }
        self.done = Some(image);
        true
    }
}
#[test]
fn obsolete_cover_does_not_replace_a_skip() {
    let mut queue = Covers::default();
    let image = Image {
        width: 1,
        height: 1,
        pixels: vec![0, 0, 0, 255].into(),
    };
    let old = queue.generation;
    queue.replace(None);
    assert!(!queue.accept(old, image.clone()));
    assert!(queue.done.is_none());
    assert!(queue.accept(queue.generation, image));
    queue.replace(None);
    assert!(queue.done.is_none());
}
impl Track {
    pub(crate) fn read(session: &Session) -> Result<Self> {
        let data = status::now_playing(session)?;
        let mut track = Self::metadata(&data);
        track.artwork = Self::cover(&data);
        track.accent = track.artwork.as_ref().and_then(|art| accent(&art.pixels));
        Ok(track)
    }
    fn cover(data: &Properties) -> Option<Image> {
        let start = std::time::Instant::now();
        let remaining = || ART_TIMEOUT.saturating_sub(start.elapsed());
        data.Thumbnail()
            .and_then(|thumb| {
                let stream = crate::controls::within(thumb.OpenReadAsync()?, remaining())?;
                if stream.Size()? > 8 * 1024 * 1024 {
                    return Err(E_INVALIDARG.into());
                }
                let decoder =
                    crate::controls::within(BitmapDecoder::CreateAsync(&stream)?, remaining())?;
                let (w, h) = (decoder.PixelWidth()?, decoder.PixelHeight()?);
                if w == 0 || h == 0 || u64::from(w) * u64::from(h) > 16_777_216 {
                    return Err(E_INVALIDARG.into());
                }
                let transform = BitmapTransform::new()?;
                // Preserve 128 physical pixels on the short edge for the 64 DIP card.
                // Cap extreme aspect ratios independently to bound decoded memory.
                let scale = w.min(h).max(128).max(w.max(h).div_ceil(4));
                transform.SetInterpolationMode(BitmapInterpolationMode::Fant)?;
                let width = (w * 128 / scale).max(1);
                let height = (h * 128 / scale).max(1);
                transform.SetScaledWidth(width)?;
                transform.SetScaledHeight(height)?;
                let provider = crate::controls::within(
                    decoder.GetPixelDataTransformedAsync(
                        BitmapPixelFormat::Bgra8,
                        BitmapAlphaMode::Premultiplied,
                        &transform,
                        ExifOrientationMode::IgnoreExifOrientation,
                        ColorManagementMode::DoNotColorManage,
                    )?,
                    remaining(),
                )?;
                let pixels = provider.DetachPixelData()?.to_vec();
                if pixels.len() != (width * height * 4) as usize {
                    return Err(E_INVALIDARG.into());
                }
                Ok(Image {
                    width,
                    height,
                    pixels: pixels.into(),
                })
            })
            .ok()
    }
    fn metadata(data: &Properties) -> Self {
        let field = |s: Result<HSTRING>| {
            s.unwrap_or_default()
                .to_string_lossy()
                .chars()
                .take(512)
                .collect()
        };
        Self {
            title: field(data.Title()),
            artist: field(data.Artist()),
            album: field(data.AlbumTitle()),
            ..Default::default()
        }
    }
}
/// Weight hue by chroma so neutral margins do not wash out a cover.
/// The track owns this colour alongside its one decoded thumbnail.
fn accent(pixels: &[u8]) -> Option<u32> {
    let mut buckets = [[0u64; 5]; 12];
    let mut neutral = [0u64; 5];
    for &[b, g, r, a] in pixels.as_chunks::<4>().0.iter().filter(|p| p[3] >= 128) {
        let (r, g, b) = (i32::from(r), i32::from(g), i32::from(b));
        let hi = r.max(g).max(b);
        let chroma = hi - r.min(g).min(b);
        let bucket = if chroma < 12 {
            &mut neutral
        } else {
            let numerator = if hi == r {
                g - b
            } else if hi == g {
                2 * chroma + b - r
            } else {
                4 * chroma + r - g
            };
            let sector = ((2 * numerator + chroma / 2).div_euclid(chroma)).rem_euclid(12);
            &mut buckets[sector as usize]
        };
        for (sum, value) in bucket.iter_mut().zip([r, g, b, i32::from(a), chroma]) {
            *sum += value as u64;
        }
    }
    let &[r, g, b, a, _] = buckets
        .iter()
        .filter(|v| v[3] > 0)
        .max_by_key(|v| v[4])
        .unwrap_or(&neutral);
    let channel = |v: u64| (v * 255 / a.max(1)).min(255) as u32;
    (a != 0).then(|| 0xff000000 | channel(r) << 16 | channel(g) << 8 | channel(b))
}
/// Read a shell application icon without starting the target.
pub fn app_icon(id: &str) -> Result<Image> {
    sized_icon(id, 96)
}
pub(crate) fn sized_icon(id: &str, size: i32) -> Result<Image> {
    // Unregistered desktop apps are "{KNOWNFOLDER}\dir\app.exe" in AppsFolder: keep the
    // backslash, refuse anything that could climb out of the folder.
    if id.is_empty() || id.contains(['/', '\0', ':']) || id.contains("..") {
        return Err(E_INVALIDARG.into());
    }
    shell_image(
        &HSTRING::from(format!("shell:AppsFolder\\{id}")),
        size,
        SIIGBF_ICONONLY,
    )
    .or_else(|e| toast_logo(id, size).ok_or(e))
}
/// Windows' own toasts (Windows.SystemToast.*) and some Win32 senders are not in AppsFolder:
/// their logo is the IconUri file registered for the id.
fn toast_logo(id: &str, size: i32) -> Option<Image> {
    let mut buf = [0u16; 520];
    let mut bytes = (buf.len() * 2) as u32;
    // SAFETY: one typed string into a sized buffer; the key name is nul-terminated.
    unsafe {
        RegGetValueW(
            HKEY_CLASSES_ROOT,
            &HSTRING::from(format!(r"AppUserModelId\{id}")),
            w!("IconUri"),
            RRF_RT_REG_SZ,
            None,
            Some(buf.as_mut_ptr().cast()),
            Some(&mut bytes),
        )
        .ok()
        .ok()?
    }
    let len = buf.iter().position(|&c| c == 0)?;
    let uri = String::from_utf16_lossy(&buf[..len]);
    logo_path(&uri).and_then(|p| shell_image(&HSTRING::from(p), size, SIIGBF_RESIZETOFIT).ok())
}
/// Only a local, absolute picture file (never a URL, share or resource string).
fn logo_path(uri: &str) -> Option<&std::path::Path> {
    let p = std::path::Path::new(uri.trim());
    let ext = p.extension()?.to_str()?.to_ascii_lowercase();
    (uri.as_bytes().get(1) == Some(&b':')
        && p.is_absolute()
        && matches!(ext.as_str(), "png" | "ico" | "jpg" | "bmp")
        && p.is_file())
    .then_some(p)
}
pub fn file_preview(path: &std::path::Path, size: u32) -> Result<Image> {
    if !path.is_absolute() || !(16..=256).contains(&size) {
        return Err(E_INVALIDARG.into());
    }
    let name = HSTRING::from(path);
    // An online-only OneDrive file would be downloaded to draw it (V1 L250).
    if offline(&name) {
        return Err(E_INVALIDARG.into());
    }
    shell_image(&name, size as i32, SIIGBF_RESIZETOFIT)
}
/// Online-only (cloud) file: reading its contents would download it. Metadata only.
pub(crate) fn offline(name: &HSTRING) -> bool {
    use windows::Win32::Storage::FileSystem::*;
    // SAFETY: metadata only. Never request an offline file's contents.
    let attrs = unsafe { GetFileAttributesW(name) };
    attrs
        & (FILE_ATTRIBUTE_OFFLINE.0
            | FILE_ATTRIBUTE_RECALL_ON_OPEN.0
            | FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS.0)
        != 0
}
#[test]
fn online_only_files_are_not_previewed() {
    use windows::Win32::Storage::FileSystem::*;
    let path = std::env::temp_dir().join(format!("glass-offline-{}.png", std::process::id()));
    std::fs::write(&path, b"not a picture").expect("temp file");
    let name = HSTRING::from(path.as_path());
    // SAFETY: attribute change on our own temp file.
    unsafe { SetFileAttributesW(&name, FILE_ATTRIBUTE_OFFLINE) }.expect("attribute");
    let got = file_preview(&path, 64).err().map(|e| e.code());
    // SAFETY: as above, back to normal so it can be deleted.
    let _ = unsafe { SetFileAttributesW(&name, FILE_ATTRIBUTE_NORMAL) };
    let _ = std::fs::remove_file(&path);
    assert_eq!(got, Some(E_INVALIDARG));
}
pub fn cached_preview(path: &std::path::Path) -> Result<Image> {
    if !path.is_absolute() {
        return Err(E_INVALIDARG.into());
    }
    let name = HSTRING::from(path);
    if let Ok(image) = shell_image(&name, 512, SIIGBF_INCACHEONLY | SIIGBF_RESIZETOFIT) {
        return Ok(image);
    }
    if offline(&name) {
        return Err(E_INVALIDARG.into());
    }
    shell_image(&name, 512, SIIGBF_RESIZETOFIT)
}
pub(crate) fn catalog_icon(item: IShellItemImageFactory, size: i32) -> Result<Image> {
    let icon = shell_bitmap(
        item,
        size,
        SIIGBF_ICONONLY | windows::Win32::UI::Shell::SIIGBF_SCALEUP,
    )?;
    if icon.pixels.as_chunks::<4>().0.iter().any(|p| p[3] != 0) {
        Ok(icon)
    } else {
        // A successful but empty Shell bitmap is a miss. Let the caller
        // retry via the app registration or the shortcut icon.
        Err(E_FAIL.into())
    }
}
fn shell_image(path: &HSTRING, size: i32, flags: SIIGBF) -> Result<Image> {
    // SAFETY: the path remains valid throughout this synchronous call.
    shell_bitmap(
        unsafe { SHCreateItemFromParsingName(path, None)? },
        size,
        flags,
    )
}
fn shell_bitmap(item: IShellItemImageFactory, size: i32, flags: SIIGBF) -> Result<Image> {
    use windows::Win32::Graphics::Gdi::*;
    // SAFETY: the shell owns the item, WIC copies its bitmap before deletion.
    unsafe {
        let factory: IWICImagingFactory =
            CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER)?;
        let handle = item.GetImage(SIZE { cx: size, cy: size }, flags)?;
        let bmp = factory.CreateBitmapFromHBITMAP(
            handle,
            HPALETTE::default(),
            WICBitmapUsePremultipliedAlpha,
        );
        let _ = DeleteObject(handle.into());
        let bitmap = bmp?;
        if flags.contains(SIIGBF_ICONONLY) {
            let (mut w, mut h) = (0, 0);
            bitmap.GetSize(&mut w, &mut h)?;
            let longest = w.max(h);
            if size > 0 && longest > size as u32 {
                // Some providers return a standard larger icon size. Scale in
                // WIC before copying instead of discarding the entire slot.
                let fit =
                    |v: u32| ((u64::from(v) * size as u64 / u64::from(longest)) as u32).max(1);
                let scaler = factory.CreateBitmapScaler()?;
                scaler.Initialize(&bitmap, fit(w), fit(h), WICBitmapInterpolationModeFant)?;
                return copy_icon(factory.CreateBitmapFromSource(&scaler, WICBitmapCacheOnLoad)?);
            }
        }
        copy_icon(bitmap)
    }
}
/// A file's or shortcut's own icon at 96 px (SHGetFileInfo's 32 px only as a last resort).
pub fn icon(file: &str) -> Result<Image> {
    if std::path::Path::new(file).is_absolute()
        && let Ok(image) = shell_image(&HSTRING::from(file), 96, SIIGBF_ICONONLY)
    {
        return Ok(image);
    }
    let mut info = SHFILEINFOW::default();
    // SAFETY: read the executable's shell icon on this COM worker. WIC copies
    // the icon before release. CopyPixels sees an exactly sized BGRA buffer.
    unsafe {
        let factory: IWICImagingFactory =
            CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER)?;
        if SHGetFileInfoW(
            &HSTRING::from(file),
            FILE_FLAGS_AND_ATTRIBUTES::default(),
            Some(&mut info),
            size_of::<SHFILEINFOW>() as u32,
            SHGFI_ICON,
        ) == 0
        {
            return Err(E_FAIL.into());
        }
        let bitmap = factory.CreateBitmapFromHICON(info.hIcon);
        let _ = DestroyIcon(info.hIcon);
        copy_icon(bitmap?)
    }
}
/// V1 Dock fallback for a profile without an available relaunch icon.
pub(crate) fn window_icon(hwnd: HWND) -> Option<Image> {
    // SAFETY: bounded scalar query only. Copy the borrowed icon before reading
    // its pixels, and destroy only our copy even if WIC fails.
    unsafe {
        let mut handle = 0;
        let _ = SendMessageTimeoutW(
            hwnd,
            WM_GETICON,
            WPARAM(1),
            LPARAM(0),
            SMTO_ABORTIFHUNG,
            50,
            Some(&mut handle),
        );
        if handle == 0 {
            handle = GetClassLongPtrW(hwnd, GCLP_HICON);
        }
        if handle == 0 {
            return None;
        }
        let factory: IWICImagingFactory =
            CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER).ok()?;
        let icon = CopyIcon(HICON(handle as _)).ok()?;
        let bitmap = factory.CreateBitmapFromHICON(icon);
        let _ = DestroyIcon(icon);
        copy_icon(bitmap.ok()?).ok()
    }
}
fn copy_icon(bitmap: IWICBitmap) -> Result<Image> {
    // SAFETY: dimensions are bounded before allocating the exact BGRA buffer.
    unsafe {
        let source = WICConvertBitmapSource(&GUID_WICPixelFormat32bppPBGRA, &bitmap)?;
        let (mut width, mut height) = (0, 0);
        source.GetSize(&mut width, &mut height)?;
        if !(1..=256).contains(&width) || !(1..=256).contains(&height) {
            return Err(E_INVALIDARG.into());
        }
        let mut pixels = vec![0; (width * height * 4) as usize];
        source.CopyPixels(std::ptr::null(), 4 * width, &mut pixels)?;
        opaque_if_no_alpha(&mut pixels);
        premultiply_straight(&mut pixels);
        Ok(Image {
            width,
            height,
            pixels: pixels.into(),
        })
    }
}
/// Some icons come over with straight alpha; drawn as premultiplied their soft edges shine as a
/// ragged light line. A colour above its alpha says which they are.
fn premultiply_straight(bgra: &mut [u8]) {
    let px = bgra.as_chunks_mut::<4>().0;
    if px.iter().any(|p| p[..3].iter().any(|c| *c > p[3])) {
        for p in px {
            let a = u32::from(p[3]);
            for c in &mut p[..3] {
                *c = ((u32::from(*c) * a + 127) / 255) as u8;
            }
        }
    }
}
/// Old 24-bit icons come back from the shell with every alpha byte 0: drawn as is they
/// vanish (a blank Dock or Apps tile). Colour with no alpha at all means "opaque".
fn opaque_if_no_alpha(bgra: &mut [u8]) {
    let px = bgra.as_chunks::<4>().0;
    if px.iter().all(|p| p[3] == 0) && px.iter().any(|p| p[..3] != [0; 3]) {
        bgra.as_chunks_mut::<4>()
            .0
            .iter_mut()
            .for_each(|p| p[3] = 255);
    }
}
pub struct BadgeWatch(
    windows::UI::Notifications::Management::UserNotificationListener,
    i64,
);
impl Drop for BadgeWatch {
    fn drop(&mut self) {
        let _ = self.0.RemoveNotificationChanged(self.1);
    }
}
pub fn watch_badges(refresh: impl Fn() + Send + Sync + 'static) -> Result<Option<BadgeWatch>> {
    let Some(listener) = status::listener()? else {
        return Ok(None);
    };
    let token = listener.NotificationChanged(&TypedEventHandler::<
        windows::UI::Notifications::Management::UserNotificationListener,
        windows::UI::Notifications::UserNotificationChangedEventArgs,
    >::new(move |_, _| {
        refresh();
        Ok(())
    }))?;
    Ok(Some(BadgeWatch(listener, token)))
}
/// The Dock's badge numbers. Naming a toast's app takes Windows milliseconds each (88 toasts:
/// over a second), so toasts are listed only when Windows' notification file moved, and only a
/// new toast is asked for its app.
#[derive(Default)]
pub struct Badges {
    probe: Option<Option<crate::notifications::probe::Probe>>,
    /// The file's state at the last listing, and when to list again though it has not moved.
    read: Option<(Option<i64>, Instant)>,
    apps: HashMap<u32, String>,
    counts: HashMap<String, u32>,
}
impl Badges {
    /// Only counts if Windows has already granted access. `changed`: Windows said so itself.
    pub fn counts(&mut self, changed: bool) -> HashMap<String, u32> {
        let probe = self
            .probe
            .get_or_insert_with(crate::notifications::probe::Probe::open);
        let key = probe.as_mut().and_then(|p| p.latest());
        let now = Instant::now();
        if changed || list_due(self.read, key, now) {
            let listed = self.list();
            let wait = list_wait(self.read, key, listed.is_ok());
            self.read = Some((key, now + Duration::from_secs(wait)));
            if let Ok(counts) = listed {
                self.counts = counts;
            }
        }
        self.counts.clone()
    }
    fn list(&mut self) -> Result<HashMap<String, u32>> {
        let Some(listener) = status::listener()? else {
            return Ok(HashMap::new());
        };
        let items = crate::controls::within(
            listener.GetNotificationsAsync(windows::UI::Notifications::NotificationKinds::Toast)?,
            Duration::from_secs(1),
        )?;
        let mut toasts = Vec::new();
        for i in 0..items.Size()?.min(4096) {
            let item = items.GetAt(i)?;
            toasts.push((item.Id()?, item));
        }
        Ok(tally(&toasts, &mut self.apps, |item| {
            let id = item.AppInfo().and_then(|app| app.AppUserModelId()).ok()?;
            Some(id.to_string_lossy().to_lowercase())
        }))
    }
}
fn list_due(read: Option<(Option<i64>, Instant)>, key: Option<i64>, now: Instant) -> bool {
    read.is_none_or(|(seen, again)| seen != key || now >= again)
}
/// Seconds until the next listing with the file unmoved. The file can move before Windows lists
/// the toast, so the first listing after a move is repeated; without the file, or after a
/// failure, look again soon.
fn list_wait(read: Option<(Option<i64>, Instant)>, key: Option<i64>, listed: bool) -> u64 {
    match (listed, key) {
        (true, Some(_)) if read.is_some_and(|(seen, _)| seen == key) => 60,
        (true, Some(_)) => 1,
        _ => 5,
    }
}
/// Toasts per app; a toast that told its app is not asked again, and a gone toast is forgotten.
fn tally<T>(
    toasts: &[(u32, T)],
    apps: &mut HashMap<u32, String>,
    mut app: impl FnMut(&T) -> Option<String>,
) -> HashMap<String, u32> {
    let mut kept = HashMap::new();
    let mut counts = HashMap::new();
    for (id, toast) in toasts {
        if let Some(name) = apps.remove(id).or_else(|| app(toast)) {
            *counts.entry(name.clone()).or_default() += 1;
            kept.insert(*id, name);
        }
    }
    *apps = kept;
    counts
}
#[test]
fn badges_are_listed_only_when_toasts_moved() {
    let now = Instant::now();
    let read = Some((Some(7), now + Duration::from_secs(60)));
    assert!(list_due(None, Some(7), now));
    assert!(!list_due(read, Some(7), now), "a window event alone");
    assert!(list_due(read, Some(8), now));
    assert!(list_due(read, Some(7), now + Duration::from_secs(60)));
    assert_eq!(list_wait(None, Some(7), true), 1);
    assert_eq!(list_wait(read, Some(8), true), 1, "just moved");
    assert_eq!(list_wait(read, Some(7), true), 60, "settled");
    assert_eq!(list_wait(read, Some(7), false), 5);
    assert_eq!(list_wait(read, None, true), 5);
}
#[test]
fn a_toast_that_told_its_app_is_not_asked_again() {
    let (mut apps, mut asked) = (HashMap::new(), 0);
    let mut app = |name: &&str| {
        asked += 1;
        (!name.is_empty()).then(|| (*name).to_owned())
    };
    let first = tally(&[(1, "a"), (2, "a"), (3, "")], &mut apps, &mut app);
    assert_eq!(first.get("a"), Some(&2));
    let next = tally(&[(2, "a"), (3, ""), (4, "b")], &mut apps, &mut app);
    assert_eq!((next.get("a"), next.get("b")), (Some(&1), Some(&1)));
    assert_eq!((asked, apps.len()), (5, 2), "a failed ask is repeated");
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn icons_without_alpha_stay_visible() {
        let mut straight = [255, 100, 0, 128, 9, 9, 9, 255];
        premultiply_straight(&mut straight);
        assert_eq!(straight, [128, 50, 0, 128, 9, 9, 9, 255]);
        let mut ready = [9, 9, 9, 20];
        premultiply_straight(&mut ready);
        assert_eq!(ready, [9, 9, 9, 20], "premultiplied already");
        let mut old = vec![10, 20, 30, 0, 0, 0, 0, 0];
        opaque_if_no_alpha(&mut old);
        assert_eq!(old, [10, 20, 30, 255, 0, 0, 0, 255]);
        let mut clear = vec![0; 8];
        opaque_if_no_alpha(&mut clear);
        assert_eq!(clear, [0; 8], "a truly empty icon stays empty");
        let mut real = vec![5, 5, 5, 128, 9, 9, 9, 0];
        opaque_if_no_alpha(&mut real);
        assert_eq!(real[7], 0, "real alpha is kept");
    }
    #[test]
    fn app_ids_and_logo_files() {
        for bad in ["", "..\\..\\Windows", "a/b", "C:\\x.exe", "a\0b"] {
            assert!(sized_icon(bad, 32).is_err(), "{bad:?}");
        }
        for bad in [
            "https://example.com/a.png",
            r"\\server\share\a.png",
            "ms-appx:///a.png",
            r"C:\Windows\notepad.exe",
            "logo.png",
        ] {
            assert!(logo_path(bad).is_none(), "{bad}");
        }
    }
    #[test]
    fn only_open_usage_counts() {
        assert!(active_usage(Some(1), Some(0)));
        assert!(!active_usage(Some(0), Some(0)));
        assert!(!active_usage(Some(2), Some(3)));
        assert!(!active_usage(None, Some(0)));
        assert!(!active_usage(Some(2), None));
    }
    #[test]
    fn media_bounds() {
        assert_eq!(timeline(10_000_000, 30_000_000, 50_000_000), (2000, 4));
        assert_eq!(timeline(0, 100_000_000, 50_000_000), (5000, 5));
        assert_eq!(timeline(0, 12_340_000, 50_000_000), (1234, 5));
        assert_eq!(age_ms(1500, 12_340_000), 266);
        assert_eq!(age_ms(1500, 0), 0);
        assert_eq!(age_ms(1500, 16_000_000), 0);
        assert_eq!(timeline(0, -100_000_000, -1), (0, 0));
        assert_eq!(accent(&[0, 0, 0, 0]), None);
        assert_eq!(accent(&[90, 90, 90, 255]), Some(0xff5a5a5a));
        assert_eq!(
            accent(&[100, 100, 100, 255, 60, 60, 60, 255, 0, 0, 255, 255]),
            Some(0xffff0000)
        );
        assert_eq!(accent(&[0, 0, 128, 128]), Some(0xffff0000));
        assert_eq!(accent(&[0, 10, 250, 255]), Some(0xfffa0a00));
    }
}

#[derive(Debug, PartialEq)]
enum Front {
    App,
    Desktop,
    /// Nothing the owner can see: the name in the bar stays.
    Helper,
}
/// V1 MenuBar.OnForeground: only a window the owner can see is "the app in front".
fn front_kind(
    class: &str,
    visible: bool,
    minimized: bool,
    cloaked: bool,
    tool: bool,
    (w, h): (i32, i32),
) -> Front {
    if matches!(class, "Progman" | "WorkerW") {
        Front::Desktop
    } else if visible && !minimized && !cloaked && !tool && w > 100 && h > 60 {
        Front::App
    } else {
        Front::Helper
    }
}
/// [`front_kind`] of a live window.
fn front_of(hwnd: HWND) -> Front {
    use windows::Win32::Graphics::Dwm::{DWMWA_CLOAKED, DwmGetWindowAttribute};
    let (mut class, mut r, mut cloaked) = ([0u16; 32], RECT::default(), 0u32);
    // SAFETY: borrowed foreground handle, read-only queries into sized locals.
    unsafe {
        let n = GetClassNameW(hwnd, &mut class).max(0) as usize;
        let _ = GetWindowRect(hwnd, &mut r);
        let _ = DwmGetWindowAttribute(
            hwnd,
            DWMWA_CLOAKED,
            (&raw mut cloaked).cast(),
            size_of::<u32>() as u32,
        );
        front_kind(
            &String::from_utf16_lossy(&class[..n]),
            IsWindowVisible(hwnd).as_bool(),
            IsIconic(hwnd).as_bool(),
            cloaked != 0,
            GetWindowLongW(hwnd, GWL_EXSTYLE) as u32 & WS_EX_TOOLWINDOW.0 != 0,
            (r.right - r.left, r.bottom - r.top),
        )
    }
}
/// The window the bar is named after: the app in front, 0 for the desktop. None: a helper has the
/// front and an app window is still open, so the name stays.
fn front_window() -> Option<isize> {
    // SAFETY: reads a borrowed handle.
    let fg = unsafe { GetForegroundWindow() };
    named_after(front_of(fg), fg.0 as isize, desktop::dock::any_open_window)
}
/// The front window as far as its name and a full screen depend on it: the window, its
/// rectangle, style and extended style.
pub type FrontLook = (isize, [i32; 4], u32, u32);
/// None unless a plain app window on the main screen has the front: behind a helper, a floating
/// window, the desktop or one on another screen any other window's change may count too.
pub fn front_look() -> Option<FrontLook> {
    use windows::Win32::Graphics::Gdi::*;
    let mut r = RECT::default();
    // SAFETY: borrowed foreground handle, read-only queries into sized locals.
    unsafe {
        let fg = GetForegroundWindow();
        let ex = GetWindowLongW(fg, GWL_EXSTYLE) as u32;
        if front_of(fg) != Front::App
            || ex & (WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE).0 != 0
            || MonitorFromWindow(fg, MONITOR_DEFAULTTONULL)
                != MonitorFromPoint(POINT::default(), MONITOR_DEFAULTTOPRIMARY)
        {
            return None;
        }
        GetWindowRect(fg, &mut r).ok()?;
        let style = GetWindowLongW(fg, GWL_STYLE) as u32;
        Some((fg.0 as isize, [r.left, r.top, r.right, r.bottom], style, ex))
    }
}
fn named_after(kind: Front, window: isize, open: impl FnOnce() -> bool) -> Option<isize> {
    match kind {
        Front::App => Some(window),
        Front::Desktop => Some(0),
        Front::Helper => (!open()).then_some(0),
    }
}
/// The app behind a window of `file`: every Store app's window belongs to one host program, and
/// only the window (`id`, its app id) says which app it is.
fn hosted_app(file: &str, id: impl FnOnce() -> Option<String>) -> Option<String> {
    is_frame_host(file).then(id).flatten()
}
/// See [`Sample::app_key`].
fn app_key(file: &str, hosted: Option<&str>) -> String {
    if crate::app_names::own_exe(file) {
        return String::new();
    }
    hosted.map(str::to_owned).unwrap_or_else(|| {
        file.rsplit('\\')
            .next()
            .unwrap_or_default()
            .to_ascii_lowercase()
    })
}
#[test]
fn an_app_is_kept_by_its_file_name_or_store_id() {
    assert_eq!(app_key(r"C:\Apps\Chrome.EXE", None), "chrome.exe");
    let host = r"C:\Windows\System32\ApplicationFrameHost.exe";
    assert_eq!(app_key(host, Some("Calc!App")), "Calc!App");
    assert_eq!(app_key("", None), "");
    let own = std::env::current_exe().expect("exe");
    assert_eq!(app_key(&own.to_string_lossy(), None), "");
}
/// The one program that holds every Store app's window.
fn is_frame_host(file: &str) -> bool {
    let name = file.rsplit('\\').next().unwrap_or(file);
    name.eq_ignore_ascii_case("ApplicationFrameHost.exe")
}
#[test]
fn a_store_app_is_named_by_its_window_not_its_host() {
    let host = r"C:\Windows\System32\ApplicationFrameHost.exe";
    let of = |id: &str| (7, hosted_app(host, || Some(id.to_owned())));
    assert_eq!(of("Calc!App").1.as_deref(), Some("Calc!App"));
    // One host program holds them all: from one Store app to the next is another app.
    assert_ne!(of("Calc!App"), of("Clock!App"));
    assert_eq!(hosted_app(host, || None), None);
    // Any other program is itself, whatever id its window carries.
    let other = hosted_app(r"C:\Apps\chrome.exe", || panic!("not asked"));
    assert_eq!(other, None);
}
/// The bar carries another window's name than the one that has the front now.
fn misnamed(named: isize, front: Option<isize>) -> bool {
    front.is_some_and(|w| w != named)
}
#[test]
fn a_restored_window_gets_its_name_back() {
    // An open window (1) is named after the front one (2) was minimised.
    let front = |visible: (bool, (i32, i32))| {
        let kind = front_kind("Window", true, visible.0, false, false, visible.1);
        named_after(kind, 2, || true)
    };
    let mut named = 1;
    // Its restore: in front but still minimised, then shown at the size of a minimised window,
    // then whole. A read may fall into any of these and there may be no later switch.
    for early in [(true, (320, 62)), (false, (320, 58))] {
        assert!(!misnamed(named, front(early)), "nothing to name yet");
        // (what a read at this moment leaves)
        named = front(early).unwrap_or(named);
    }
    let whole = front((false, (1600, 1200)));
    assert!(misnamed(named, whole), "the early read did not settle it");
    named = whole.unwrap_or(named);
    assert!(!misnamed(named, whole), "once");
    // The last app window went away: the desktop, once.
    let none = named_after(Front::Helper, 9, || false);
    assert!(misnamed(named, none) && !misnamed(0, none));
}
#[test]
fn a_helper_window_is_never_the_app_in_front() {
    let kind = |visible, minimized, cloaked, tool, size| {
        front_kind("Window", visible, minimized, cloaked, tool, size)
    };
    assert_eq!(kind(true, false, false, false, (800, 600)), Front::App);
    for helper in [
        kind(false, false, false, false, (800, 600)),
        kind(true, true, false, false, (800, 600)),
        kind(true, false, true, false, (800, 600)),
        kind(true, false, false, true, (800, 600)),
        kind(true, false, false, false, (1, 1)),
        kind(true, false, false, false, (800, 0)),
    ] {
        assert_eq!(helper, Front::Helper);
    }
    for desk in ["Progman", "WorkerW"] {
        assert_eq!(
            front_kind(desk, true, false, false, true, (800, 600)),
            Front::Desktop
        );
    }
}
