//! A single worker waits on Windows notifications. Callbacks only set dirty bits.
//! No titles, artwork or device identities go to disk or diagnostic messages.
use crate::{
    desktop, pilot, status,
    system_toasts::{self, Facts, Toast},
};
use std::{
    io,
    os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle},
    sync::{
        Arc, Mutex,
        atomic::{AtomicU32, Ordering},
    },
    thread,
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
    core::{HSTRING, Interface, PCWSTR, PWSTR, Result, implement, w},
};

#[derive(Clone, PartialEq, Eq)]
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
    pub app: String,
    pub logo: Option<Image>,
    pub media_id: String,
    pub title: String,
    pub artist: String,
    pub album: String,
    pub artwork: Option<Image>,
    pub accent: Option<u32>,
    pub position_ms: u64,
    pub age_ms: u64,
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
const DEVICES: u32 = 4;
const STOP: u32 = 8;
struct Signal {
    event: OwnedHandle,
    dirty: AtomicU32,
}
impl Signal {
    fn new() -> Result<Arc<Self>> {
        // SAFETY: unnamed auto-reset event transferred exactly once to OwnedHandle.
        let event =
            unsafe { OwnedHandle::from_raw_handle(CreateEventW(None, false, false, None)?.0) };
        Ok(Arc::new(Self {
            event,
            dirty: AtomicU32::new(0),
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
                    if trigger.dirty.load(Ordering::Acquire) & STOP != 0 {
                        break;
                    }
                    let Ok(mut slot) = out.lock() else { break };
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
    use super::{Arc, Ordering, PRIVACY, Result, Signal, implement};
    use std::sync::atomic::AtomicU8;
    use windows::{
        Win32::Media::MediaFoundation::*,
        core::{Interface, Ref},
    };
    const UNKNOWN: u8 = 0;
    const IDLE: u8 = 1;
    const ACTIVE: u8 = 2;

    #[implement(IMFSensorActivitiesReportCallback)]
    struct Reports(Arc<AtomicU8>, Option<Arc<Signal>>);
    impl IMFSensorActivitiesReportCallback_Impl for Reports_Impl {
        fn OnActivitiesReport(&self, reports: Ref<IMFSensorActivitiesReport>) -> Result<()> {
            let state = (|| -> Result<u8> {
                let Some(reports) = reports.as_ref() else {
                    return Ok(UNKNOWN);
                };
                // SAFETY: borrowed activity metadata is valid throughout the callback.
                // Device names, process IDs and frames are never requested.
                unsafe {
                    let count = reports.GetCount()?;
                    if count == 0 {
                        return Ok(UNKNOWN);
                    }
                    for i in 0..count {
                        let device = reports.GetActivityReport(i)?;
                        for j in 0..device.GetProcessCount()? {
                            if device.GetProcessActivity(j)?.GetStreamingState()?.as_bool() {
                                return Ok(ACTIVE);
                            }
                        }
                    }
                }
                Ok(IDLE)
            })()
            .unwrap_or(UNKNOWN);
            if self.0.swap(state, Ordering::AcqRel) != state
                && let Some(signal) = &self.1
            {
                signal.mark(PRIVACY);
            }
            Ok(())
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
    pub struct Watch(IMFSensorActivityMonitor, Arc<AtomicU8>, Foundation);
    impl Watch {
        pub(super) fn start(signal: Option<Arc<Signal>>) -> Result<Self> {
            let active = Arc::new(AtomicU8::new(UNKNOWN));
            let callback: IMFSensorActivitiesReportCallback =
                Reports(active.clone(), signal).into();
            // SAFETY: invoked from a COM worker. Start subscribes to reports only.
            unsafe {
                MFStartup(MF_VERSION, MFSTARTUP_LITE)?;
                let foundation = Foundation;
                let monitor = Self(
                    MFCreateSensorActivityMonitor(&callback)?,
                    active,
                    foundation,
                );
                monitor.0.Start()?;
                Ok(monitor)
            }
        }
        pub fn active(&self) -> bool {
            self.1.load(Ordering::Acquire) == ACTIVE
        }
        pub fn idle(&self) -> bool {
            self.1.load(Ordering::Acquire) == IDLE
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
}
pub use camera::Watch as CameraWatch;

#[test]
#[ignore = "Requires a currently active Windows microphone session and camera off"]
fn live_mic_blocks_sampling_without_camera_or_audio_streams() -> Result<()> {
    let _com = status::Worker::new()?;
    let watch = CameraWatch::subscribe()?;
    std::thread::sleep(std::time::Duration::from_millis(750));
    assert!(watch.idle());
    assert!(active_input()?);
    assert!(capture_in_use());
    Ok(())
}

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
            if a.fetch_add(1, Ordering::AcqRel) == 0 {
                notify.mark(CLIENTS);
            }
            Ok(())
        })) else {
            continue;
        };
        let (b, notify) = (count.clone(), signal.clone());
        let Ok(remove) = w.Removed(&TypedEventHandler::new(move |_, _| {
            if b.try_update(Ordering::AcqRel, Ordering::Acquire, |n| n.checked_sub(1)) == Ok(1) {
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

struct Sources {
    clients: Arc<AtomicU32>,
    camera: Option<CameraWatch>,
    signal: Arc<Signal>,
    manager: Option<Manager>,
    session: Option<Session>,
    media_events: Revokers,
    audio_events: Revokers,
    capture: Option<IAudioEndpointVolume>,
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
                PICK,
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
            camera: CameraWatch::start(Some(signal.clone())).ok(),
            signal,
            manager,
            session: None,
            media_events: Revokers::default(),
            audio_events: Revokers::default(),
            capture: None,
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
            // SAFETY: every handle is owned by self for the whole wait.
            let index = unsafe { WaitForMultipleObjects(&handles, false, INFINITE) }.0 as usize;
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
        let Some(devices) = &self.devices else { return };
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
fn active_input() -> Result<bool> {
    // SAFETY: the caller holds a COM worker. All interfaces are used locally.
    unsafe {
        let devices: IMMDeviceEnumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)?;
        let endpoints = devices.EnumAudioEndpoints(eCapture, DEVICE_STATE_ACTIVE)?;
        for i in 0..endpoints.GetCount()? {
            let manager: IAudioSessionManager2 = endpoints.Item(i)?.Activate(CLSCTX_ALL, None)?;
            let sessions = manager.GetSessionEnumerator()?;
            for j in 0..sessions.GetCount()? {
                let session = sessions.GetSession(j)?;
                if session.GetState()? == AudioSessionStateActive
                    && session
                        .cast::<IAudioSessionControl2>()?
                        .IsSystemSoundsSession()
                        != S_OK
                {
                    return Ok(true);
                }
            }
        }
    }
    Ok(false)
}
/// Avoid local lens reads during calls or Windows-reported recording sessions.
pub fn capture_in_use() -> bool {
    let (mic, camera) = privacy();
    mic || camera || active_input().unwrap_or(true) || [w!(r"Software\Microsoft\Windows\CurrentVersion\CapabilityAccessManager\ConsentStore\graphicsCaptureProgrammatic"),
      w!(r"Software\Microsoft\Windows\CurrentVersion\CapabilityAccessManager\ConsentStore\graphicsCaptureWithoutBorder")]
      .into_iter().any(|name| [HKEY_CURRENT_USER,HKEY_LOCAL_MACHINE].into_iter().any(|root|Key::open(root,name).is_ok_and(|key|key.in_use(4))))
}
#[test]
#[ignore = "read-only privacy metadata, no pixels or device streams"]
fn lens_privacy_reasons() -> Result<()> {
    let _com = status::Worker::new()?;
    let watch = CameraWatch::subscribe();
    for _ in 0..3 {
        std::thread::sleep(std::time::Duration::from_millis(750));
        let (mic, cam) = privacy();
        let idle = watch.as_ref().ok().map(|w| (w.idle(), w.active()));
        let input = active_input().ok();
        eprintln!(
            "privacy: registered_mic={mic} registered_camera={cam} idle_active={idle:?} active_input={input:?} capture={}",
            capture_in_use()
        );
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
#[derive(Default)]
struct Cache {
    last_stamp: i64,
    facts: Option<Facts>,
    status: pilot::Snapshot,
    running: bool,
    pid: u32,
    app: String,
    logo: Option<Image>,
    track: Track,
    pending_cover: Option<Properties>,
    cover_changed: bool,
    privacy: (bool, bool),
}
impl Cache {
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
        let rebind = first || moved || flags & TRACK != 0;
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
        let mut sample = Sample {
            status: self.status.clone(),
            bluetooth_connected: sources.clients.load(Ordering::Acquire) > 0,
            ..Default::default()
        };
        if let Some(session) = &sources.session {
            if let Ok(info) = session.GetPlaybackInfo() {
                if let Ok(state) = info.PlaybackStatus() {
                    sample.status.media = pilot::playback(state);
                }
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
            let mut pid = 0;
            // SAFETY: a foreground snapshot, caller owns the process id output.
            unsafe {
                GetWindowThreadProcessId(GetForegroundWindow(), Some(&mut pid));
            }
            if pid != self.pid {
                self.pid = pid;
                let file = desktop::process_file(pid).unwrap_or_default();
                self.app = crate::app_names::of_process(pid).unwrap_or_else(|| {
                    std::path::Path::new(&file)
                        .file_stem()
                        .unwrap_or_default()
                        .to_string_lossy()
                        .into_owned()
                });
                self.logo = if file.is_empty() {
                    None
                } else {
                    icon(&file).ok()
                };
            }
        }
        sample.app = self.app.clone();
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
fn offline(name: &HSTRING) -> bool {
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
        Ok(Image {
            width,
            height,
            pixels: pixels.into(),
        })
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
/// Only count notification owners if Windows has already granted access.
pub fn badge_counts() -> Result<std::collections::HashMap<String, u32>> {
    let mut counts = std::collections::HashMap::new();
    if let Some(listener) = status::listener()? {
        let items = crate::controls::within(
            listener.GetNotificationsAsync(windows::UI::Notifications::NotificationKinds::Toast)?,
            std::time::Duration::from_secs(1),
        )?;
        for i in 0..items.Size()?.min(4096) {
            if let Ok(id) = items
                .GetAt(i)
                .and_then(|v| v.AppInfo())
                .and_then(|app| app.AppUserModelId())
            {
                *counts
                    .entry(id.to_string_lossy().to_lowercase())
                    .or_default() += 1;
            }
        }
    }
    Ok(counts)
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn icons_without_alpha_stay_visible() {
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
