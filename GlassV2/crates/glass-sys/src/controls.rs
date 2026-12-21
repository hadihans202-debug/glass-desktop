//! Preview actions require explicit opt-in and run off the UI thread.
pub use crate::wifi::renew_alias;
use crate::{app_menus, panel_data};
use std::io;
pub mod system;
pub mod tray;
pub use system::{Open, Power, Toggle};
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum RepeatMode {
    #[default]
    Off,
    All,
    One,
}
impl RepeatMode {
    pub fn next(self) -> Self {
        match self {
            Self::Off => Self::All,
            Self::All => Self::One,
            Self::One => Self::Off,
        }
    }
    pub fn label(self) -> &'static str {
        match self {
            Self::Off => "Repeat off",
            Self::All => "Repeat all",
            Self::One => "Repeat one",
        }
    }
    fn native(self) -> windows::Media::MediaPlaybackAutoRepeatMode {
        use windows::Media::MediaPlaybackAutoRepeatMode as Mode;
        match self {
            Self::Off => Mode::None,
            Self::All => Mode::List,
            Self::One => Mode::Track,
        }
    }
    pub(crate) fn read(mode: windows::Media::MediaPlaybackAutoRepeatMode) -> Self {
        use windows::Media::MediaPlaybackAutoRepeatMode as Mode;
        match mode {
            Mode::Track => Self::One,
            Mode::List => Self::All,
            _ => Self::Off,
        }
    }
}
#[test]
fn repeat_round_trip() {
    let mut mode = RepeatMode::Off;
    for target in [RepeatMode::All, RepeatMode::One, RepeatMode::Off] {
        mode = mode.next();
        assert_eq!(RepeatMode::read(mode.native()), target);
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Media {
    Previous,
    Next,
    Toggle,
    Pause,
    Show,
    Shuffle(bool),
    Repeat(RepeatMode),
    Seek(u64),
    SeekMs(u64),
}
impl Media {
    /// A seek lands at a position in one song, so it must still be that song.
    fn positional(self) -> bool {
        matches!(self, Media::Seek(_) | Media::SeekMs(_))
    }
}
#[derive(Clone, PartialEq, Eq)]
pub enum Command {
    Volume(u8),
    Mute(bool),
    MicMute(bool),
    AppVolume(u32, u8),
    AppMute(u32, bool),
    OutputVolume(String, u8),
    Brightness(u8),
    Wifi(bool),
    Bluetooth(bool),
    PowerPlan(u8),
    Studio(u8, bool),
    ConnectWifi(String),
    /// Join a network by name (SSID) with its key ("" for an open one); the key goes only into
    /// Windows' WLAN profile.
    JoinWifi(String, Secret),
    DisconnectWifi,
    /// One of the Wi-Fi page's network tools.
    NetTool(Tool),
    /// Bluetooth device ids from `Snapshot::devices`.
    ConnectDevice(String),
    DisconnectDevice(String),
    PairDevice(String),
    Media(Media),
    /// A Control Center switch to this state.
    Toggle(Toggle, bool),
    Power(Power),
    Open(Open),
    /// A tray icon's key (`tray::Icon::key`); true: right click.
    Tray(String, bool),
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Failure {
    Disabled,
    Unavailable,
    Busy,
    Failed,
    TimedOut,
    /// The network turned the password down.
    Refused,
}
/// A typed Wi-Fi password. Never logged or printed; its bytes are zeroed when dropped.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct Secret(pub(crate) String);
impl Secret {
    /// Room for any Wi-Fi key up front, so typing never leaves copies behind in a reallocation.
    pub fn new() -> Self {
        Self(String::with_capacity(128))
    }
    pub fn push(&mut self, c: char) {
        if self.0.len() + c.len_utf8() <= 128 {
            self.0.push(c)
        }
    }
    pub fn pop(&mut self) {
        self.0.pop();
    }
    pub fn len(&self) -> usize {
        self.0.chars().count()
    }
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
    /// For the field's "show password" eye only.
    pub fn reveal(&self) -> &str {
        &self.0
    }
}
impl Drop for Secret {
    fn drop(&mut self) {
        let mut bytes = std::mem::take(&mut self.0).into_bytes();
        bytes.fill(0);
        std::hint::black_box(&bytes);
    }
}
/// Whether `key` can be a password for a network with this security (V1 SecurityName): WPA keys
/// are 8-63 printable characters or 64 hex digits, WEP keys 5/13 characters or 10/26 hex digits.
pub fn key_fits(security: &str, key: &str) -> bool {
    let hex = |n| key.len() == n && key.bytes().all(|b| b.is_ascii_hexdigit());
    match security {
        "Open" | "Enhanced Open" => key.is_empty(),
        "WEP" => (key.is_ascii() && matches!(key.len(), 5 | 13)) || hex(10) || hex(26),
        _ => {
            ((8..=63).contains(&key.len()) && key.bytes().all(|b| (0x20..=0x7e).contains(&b)))
                || hex(64)
        }
    }
}
/// The Wi-Fi page's network tools (V1 NetTools).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tool {
    FlushDns,
    /// Release and renew the Wi-Fi adapter's address (asks for admin).
    RenewIp,
    /// Winsock reset (asks for admin; takes effect after a restart).
    ResetWinsock,
    CopyIp,
    SpeedTest,
    Settings,
}
/// The list a menu page shows. Its watcher runs only while that page is open.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Watch {
    Wifi,
    Bluetooth,
}
#[derive(Default)]
pub struct Update {
    targets: Option<Arc<panel_data::Targets>>,
    pub data: Option<panel_data::Snapshot>,
    pub menus: Option<Vec<app_menus::Menu>>,
    pub result: Option<Result<(), Failure>>,
    /// Every finished command with its result, oldest first.
    pub done: Vec<(Command, Result<(), Failure>)>,
    /// Live lists from the open page's watcher; newer than `data`'s.
    pub networks: Option<Vec<panel_data::Item>>,
    pub devices: Option<Vec<panel_data::Item>>,
    pub accepted_seek_ms: Option<u64>,
    pub seek_target: Option<(String, String)>,
    /// The switches' real states (and, when asked, the logo menu's card, meters and recents).
    pub system: Option<system::Status>,
}
use crate::status;
use std::{
    collections::VecDeque,
    sync::{
        Arc, Mutex, OnceLock,
        mpsc::{self, Receiver, RecvTimeoutError, SyncSender, TrySendError},
    },
    thread,
    time::{Duration, Instant},
};
use windows::{
    Devices::Radios::*,
    Win32::{
        Foundation::*,
        Media::Audio::{Endpoints::*, *},
        System::{Com::*, Variant::VARIANT, Wmi::*},
    },
    core::{BSTR, HSTRING, Interface, w},
};

trait Controls {
    fn apply(&mut self, command: &Command) -> Result<(), Failure>;
}

impl Command {
    fn valid(&self) -> bool {
        use Command::*;
        match self {
            Volume(v) | Brightness(v) | AppVolume(_, v) | OutputVolume(_, v) => *v <= 100,
            Studio(i, _) => *i < 4,
            PowerPlan(id) => *id <= 4,
            JoinWifi(name, key) => {
                !name.is_empty() && name.len() <= 96 && !name.contains('\0') && key.0.len() <= 128
            }
            ConnectWifi(id)
            | ConnectDevice(id)
            | DisconnectDevice(id)
            | PairDevice(id)
            | Open(system::Open::File(id))
            | Tray(id, _) => !id.is_empty() && id.len() <= 1024 && !id.contains('\0'),
            _ => true,
        }
    }
    /// Radio work waits seconds for Windows; it runs on its own worker so sliders stay instant.
    pub fn slow(&self) -> bool {
        use Command::*;
        matches!(
            self,
            Wifi(_)
                | Bluetooth(_)
                | ConnectWifi(_)
                | JoinWifi(..)
                | NetTool(self::Tool::FlushDns | self::Tool::RenewIp | self::Tool::ResetWinsock)
                | DisconnectWifi
                | ConnectDevice(_)
                | DisconnectDevice(_)
                | PairDevice(_)
                | PowerPlan(_)
        ) || matches!(self, Toggle(t, _) if t.slow())
    }
    fn replaces(&self, other: &Self) -> bool {
        use Command::*;
        match (self, other) {
            (Volume(_), Volume(_))
            | (Brightness(_), Brightness(_))
            | (
                Media(self::Media::Seek(_) | self::Media::SeekMs(_)),
                Media(self::Media::Seek(_) | self::Media::SeekMs(_)),
            ) => true,
            (AppVolume(a, _), AppVolume(b, _)) | (AppMute(a, _), AppMute(b, _)) => a == b,
            (OutputVolume(a, _), OutputVolume(b, _)) => a == b,
            _ => false,
        }
    }
}
#[derive(Default)]
struct Queue {
    live: bool,
    epoch: u64,
    commands: VecDeque<Command>,
    targets: Arc<panel_data::Targets>,
}
impl Queue {
    fn gate(&mut self, enabled: bool) {
        if enabled != self.live {
            self.epoch = self.epoch.wrapping_add(1);
            self.live = enabled;
            self.commands.clear();
        }
    }
    fn bind(&mut self, new: Arc<panel_data::Targets>) {
        if self.targets != new {
            self.epoch = self.epoch.wrapping_add(1);
            self.commands.clear();
            self.targets = new;
        }
    }
    fn push(&mut self, cmd: Command) -> bool {
        if !self.live || !cmd.valid() {
            return false;
        }
        self.commands.retain(|old| !cmd.replaces(old));
        if self.commands.len() >= 32 {
            return false;
        }
        self.commands.push_back(cmd);
        true
    }
    fn take(&mut self, slow: bool) -> Option<(u64, Command)> {
        let i = self.commands.iter().position(|c| c.slow() == slow)?;
        Some((self.epoch, self.commands.remove(i)?))
    }
}
fn dispatch(
    queue: &Mutex<Queue>,
    epoch: u64,
    cmd: &Command,
    backend: &mut impl Controls,
) -> Result<(), Failure> {
    {
        let state = queue.lock().map_err(|_| Failure::Failed)?;
        if !state.live || state.epoch != epoch {
            return Err(Failure::Disabled);
        }
    }
    backend.apply(cmd)
}
type Wake = Arc<dyn Fn() + Send + Sync>;
struct Transport {
    epoch: u64,
    action: Media,
    source: String,
    queued: Instant,
}
impl Transport {
    fn fresh(&self) -> bool {
        self.queued.elapsed() < Duration::from_millis(750)
    }
}
#[derive(Default)]
struct Shared {
    studio_requested: std::sync::atomic::AtomicBool,
    menu_target: Mutex<Option<app_menus::Target>>,
    closed: std::sync::atomic::AtomicBool,
    queue: Mutex<Queue>,
    update: Mutex<Option<Update>>,
    /// The open page's live [networks, devices], kept over slower full reads.
    lists: Mutex<[Option<Vec<panel_data::Item>>; 2]>,
    radios: OnceLock<SyncSender<()>>,
    // Page and shutdown are state, not messages that a burst of scans can drop.
    watching: Mutex<Option<Watch>>,
    restart: std::sync::atomic::AtomicBool,
    transport: Mutex<VecDeque<Transport>>,
    /// The next system read includes the logo menu's parts.
    full: std::sync::atomic::AtomicBool,
}
#[test]
fn studio_requires_an_explicit_one_shot_request() {
    let shared = Shared::default();
    assert!(!shared.take_studio());
    shared
        .studio_requested
        .store(true, std::sync::atomic::Ordering::Release);
    assert!(shared.take_studio());
    assert!(!shared.take_studio());
}
impl Shared {
    fn take_studio(&self) -> bool {
        self.studio_requested
            .swap(false, std::sync::atomic::Ordering::AcqRel)
    }
    // Release the lock before a slow Windows media call.
    fn next_transport(&self) -> Option<Transport> {
        self.transport.lock().ok()?.pop_front()
    }

    fn publish(&self, wake: &dyn Fn(), change: impl FnOnce(&mut Update)) {
        let Ok(mut slot) = self.update.lock() else {
            return;
        };
        let empty = slot.is_none();
        change(slot.get_or_insert_with(Update::default));
        drop(slot);
        if empty && !self.closed.load(std::sync::atomic::Ordering::Acquire) {
            wake()
        }
    }
}
fn signal(tx: &SyncSender<()>) -> bool {
    matches!(tx.try_send(()), Ok(()) | Err(TrySendError::Full(())))
}
fn spawn(name: &str, run: impl Fn() + Send + 'static) -> io::Result<SyncSender<()>> {
    let (tx, rx) = mpsc::sync_channel(1);
    thread::Builder::new().name(name.into()).spawn(move || {
        let Ok(_com) = status::Worker::new() else {
            return;
        };
        while rx.recv().is_ok() {
            run()
        }
    })?;
    Ok(tx)
}
/// Separate one-slot requests keep discovery and unresponsive UIA providers
/// off the slider path. Commands are bounded, and each slider keeps its last value.
pub struct Worker {
    player: OnceLock<Option<SyncSender<()>>>,
    shared: Arc<Shared>,
    wake: Wake,
    panel: SyncSender<()>,
    menus: SyncSender<()>,
    actions: SyncSender<()>,
    radio_actions: SyncSender<()>,
    system: SyncSender<()>,
}
impl Worker {
    pub fn new(live: bool, wake: impl Fn() + Send + Sync + 'static) -> io::Result<Self> {
        let shared = Arc::new(Shared::default());
        let wake: Wake = Arc::new(wake);
        let panel = {
            let (s, w) = (shared.clone(), wake.clone());
            spawn("glass-panel", move || {
                if s.take_studio() {
                    let _ = panel_data::studio(None);
                }
                let (mut data, mut targets) = panel_data::read();
                if let Ok(lists) = s.lists.lock() {
                    if let Some(n) = &lists[0] {
                        data.networks.clone_from(n);
                        targets.connected = connected(n);
                    }
                    if let Some(d) = &lists[1] {
                        data.devices.clone_from(d);
                    }
                }
                s.publish(&*w, |u| {
                    u.data = Some(data);
                    u.targets = Some(Arc::new(targets));
                });
            })?
        };
        let menus = {
            let (s, w) = (shared.clone(), wake.clone());
            spawn("glass-app-menu", move || {
                let Some(target) = s.menu_target.lock().ok().and_then(|v| *v) else {
                    return;
                };
                let menus = app_menus::read(target);
                if !s.menu_target.lock().is_ok_and(|v| *v == Some(target)) {
                    return;
                }
                s.publish(&*w, |u| u.menus = Some(menus));
            })?
        };
        let system = {
            let (s, w) = (shared.clone(), wake.clone());
            spawn("glass-system", move || {
                system::resume_saver();
                let full = s.full.swap(false, std::sync::atomic::Ordering::AcqRel);
                let status = system::read(full);
                s.publish(&*w, |u| u.system = Some(status));
            })?
        };
        let actions = |slow| {
            let (s, w, refresh) = (
                shared.clone(),
                wake.clone(),
                [panel.clone(), system.clone()],
            );
            let name = if slow {
                "glass-radio-controls"
            } else {
                "glass-controls"
            };
            spawn(name, move || actions(&s, &*w, &refresh, slow))
        };
        let (actions, radio_actions) = (actions(false)?, actions(true)?);
        let worker = Self {
            player: OnceLock::new(),
            shared,
            wake,
            panel,
            menus,
            actions,
            radio_actions,
            system,
        };
        worker.set_live(live);
        Ok(worker)
    }
    pub fn request(&self) -> bool {
        signal(&self.panel)
    }
    pub fn request_studio(&self) -> bool {
        self.shared
            .studio_requested
            .store(true, std::sync::atomic::Ordering::Release);
        self.request()
    }
    pub fn request_menus(&self) -> bool {
        let Ok(mut target) = self.shared.menu_target.lock() else {
            return false;
        };
        let Some(current) = app_menus::Target::capture() else {
            return false;
        };
        *target = Some(current);
        signal(&self.menus)
    }
    /// Read the switches' states; `full` adds the logo menu's card, meters and recent items.
    pub fn request_system(&self, full: bool) -> bool {
        if full {
            self.shared
                .full
                .store(true, std::sync::atomic::Ordering::Release);
        }
        signal(&self.system)
    }
    /// The card already knows the session it displays. Do not wait for a full
    /// Control Center hardware scan to discover it again. Windows::apply still
    /// checks fullscreen, session identity and the live permit before playback.
    fn player_thread(&self) -> io::Result<SyncSender<()>> {
        let (s, wake) = (self.shared.clone(), self.wake.clone());
        spawn("glass-player", move || {
            while let Some(request) = s.next_transport() {
                if !request.fresh() {
                    continue;
                }
                let Transport {
                    epoch,
                    action,
                    source,
                    ..
                } = request;
                let target = panel_data::Targets {
                    media: Some((source.into(), Default::default())),
                    ..Default::default()
                };
                let command = Command::Media(action);
                let result = dispatch(
                    &s.queue,
                    epoch,
                    &command,
                    &mut Windows(
                        Arc::new(target),
                        Permit(&s.queue, epoch, Some(request.queued)),
                    ),
                );
                if result != Err(Failure::Disabled) {
                    s.publish(&*wake, |u| {
                        u.result = Some(result);
                        u.done.push((command, result));
                    });
                }
            }
        })
    }
    pub fn submit_player(&self, action: Media, source: &str, title: &str) -> bool {
        if matches!(
            action,
            Media::Next
                | Media::Previous
                | Media::Toggle
                | Media::Pause
                | Media::Shuffle(_)
                | Media::Repeat(_)
        ) {
            let Ok(q) = self.shared.queue.lock() else {
                return false;
            };
            if !q.live || source.is_empty() {
                return false;
            }
            let epoch = q.epoch;
            drop(q);
            let Some(tx) = self
                .player
                .get_or_init(|| self.player_thread().ok())
                .as_ref()
            else {
                return false;
            };
            let Ok(mut pending) = self.shared.transport.lock() else {
                return false;
            };
            // Only absolute settings supersede earlier commands. Two Next taps
            // still mean two skips, even when their titles are the same.
            pending.retain(|old| {
                old.epoch == epoch
                    && old.source == source
                    && old.fresh()
                    && !matches!(
                        (action, old.action),
                        (Media::Shuffle(_), Media::Shuffle(_))
                            | (Media::Repeat(_), Media::Repeat(_))
                    )
            });
            if pending.len() >= 8 {
                return false;
            }
            pending.push_back(Transport {
                epoch,
                action,
                source: source.into(),
                queued: Instant::now(),
            });
            if !signal(tx) {
                pending.clear();
                return false;
            }
            return true;
        }
        self.shared.queue.lock().is_ok_and(|mut q| {
            !source.is_empty()
                && aimed(&q.targets, action, source, title)
                && q.push(Command::Media(action))
        }) && signal(&self.actions)
    }
    pub fn submit(&self, command: Command) -> bool {
        let worker = if command.slow() {
            &self.radio_actions
        } else {
            &self.actions
        };
        self.shared.queue.lock().is_ok_and(|mut q| q.push(command)) && signal(worker)
    }
    pub fn try_take(&self) -> Option<Update> {
        let mut update = self.shared.update.lock().ok()?.take()?;
        let mut queue = self.shared.queue.lock().ok()?;
        if let Some(targets) = update.targets.take() {
            queue.bind(targets);
        }
        if let Some(n) = &update.networks {
            let mut targets = (*queue.targets).clone();
            targets.connected = connected(n);
            queue.bind(Arc::new(targets));
        }
        Some(update)
    }
    /// Run the live list watcher for this page; None stops it. Cheap to call every frame.
    pub fn watch(&self, page: Option<Watch>) {
        let radios = self.shared.radios.get_or_init(|| {
            let (tx, rx) = mpsc::sync_channel(1);
            let (s, w, own) = (self.shared.clone(), self.wake.clone(), tx.clone());
            // A failed spawn drops rx: sends fail and the menus keep their plain reads.
            let _ = thread::Builder::new()
                .name("glass-radios".into())
                .spawn(move || radios(&s, &w, &own, &rx));
            tx
        });
        let changed = self.shared.watching.lock().is_ok_and(|mut last| {
            let changed = *last != page;
            *last = page;
            changed
        });
        if changed {
            signal(radios);
        }
    }
    /// Scan again now (the page's Refresh).
    pub fn rescan(&self) {
        if let Some(radios) = self.shared.radios.get() {
            self.shared
                .restart
                .store(true, std::sync::atomic::Ordering::Release);
            signal(radios);
        }
    }
    pub fn set_live(&self, value: bool) {
        if let Ok(mut q) = self.shared.queue.lock() {
            q.gate(value)
        }
    }
}
impl Drop for Worker {
    fn drop(&mut self) {
        self.shared
            .closed
            .store(true, std::sync::atomic::Ordering::Release);
        self.set_live(false);
        if let Some(radios) = self.shared.radios.get() {
            signal(radios);
        }
    }
}
/// Recheck after blocking discovery. Only this module can mint a permit.
pub(crate) struct Permit<'a>(&'a Mutex<Queue>, u64, Option<Instant>);
impl Permit<'_> {
    pub(crate) fn check(&self) -> windows::core::Result<()> {
        if self.0.lock().is_ok_and(|q| q.live && q.epoch == self.1) {
            Ok(())
        } else {
            Err(E_ACCESSDENIED.into())
        }
    }
}
struct Windows<'a>(Arc<panel_data::Targets>, Permit<'a>);
impl Controls for Windows<'_> {
    fn apply(&mut self, command: &Command) -> Result<(), Failure> {
        if crate::desktop::Fullscreen::default()
            .active(&[])
            .unwrap_or(true)
        {
            return Err(Failure::Busy);
        }
        apply(command, &self.0, &self.1).map_err(|e| match e.code() {
            E_ACCESSDENIED | E_NOTIMPL | E_INVALIDARG => Failure::Unavailable,
            c if c == ERROR_TIMEOUT.to_hresult() => Failure::TimedOut,
            c if c == ERROR_INVALID_PASSWORD.to_hresult() => Failure::Refused,
            _ => Failure::Failed,
        })
    }
}
fn apply(
    command: &Command,
    targets: &panel_data::Targets,
    permit: &Permit,
) -> windows::core::Result<()> {
    use Command::*;
    match command {
        Wifi(enabled) => radio(RadioKind::WiFi, *enabled, permit),
        Bluetooth(enabled) => radio(RadioKind::Bluetooth, *enabled, permit),
        Media(action) => media(*action, targets, permit),
        Brightness(v) => brightness(*v, permit),
        ConnectWifi(profile) => {
            panel_data::connection(Some(profile), targets.connected.as_ref(), permit)
        }
        DisconnectWifi => panel_data::connection(None, targets.connected.as_ref(), permit),
        JoinWifi(name, key) => crate::wifi::join(name, key, permit),
        NetTool(tool) => crate::wifi::tool(*tool, permit),
        ConnectDevice(id) => crate::bluetooth::connect(id, true, permit),
        DisconnectDevice(id) => crate::bluetooth::connect(id, false, permit),
        PairDevice(id) => crate::bluetooth::pair(id, permit),
        Studio(index, on) => panel_data::studio(Some((*index, *on, permit))).map(|_| ()),
        Toggle(t, on) => system::apply(*t, *on, permit),
        Power(p) => system::power(*p, permit),
        Open(o) => system::open(o, permit),
        Tray(key, right) => {
            permit.check()?;
            tray::click(key, *right)
        }
        PowerPlan(id) => {
            let modes = panel_data::plans()?;
            let target = modes.iter().find(|p| p.id == *id).ok_or(E_INVALIDARG)?;
            if !targets.matches_mode(target) {
                return Err(E_INVALIDARG.into());
            }
            if target.active {
                return Ok(());
            }
            if !modes.iter().any(|p| p.active) || !crate::desktop::process_running("GHelper.exe")? {
                return Err(E_NOTIMPL.into());
            }
            if crate::desktop::Fullscreen::default().active(&[])? {
                return Err(E_ACCESSDENIED.into());
            }
            permit.check()?;
            if !set_power_mode(*id) {
                return Err(E_FAIL.into());
            }
            // A GPU switch with the mode takes G-Helper several seconds; 2 s reported false failures.
            for _ in 0..80 {
                if panel_data::plans().is_ok_and(|p| {
                    p.iter()
                        .any(|m| m.id == *id && m.active && targets.matches_mode(m))
                }) {
                    return Ok(());
                }
                std::thread::sleep(std::time::Duration::from_millis(100));
            }
            Err(E_FAIL.into())
        }
        _ => audio(command, targets, permit),
    }
}
/// Switch the G-Helper mode slot without V1: ModePicker V2's `--mode` (beside this exe or in
/// its install folder; it pairs the GPU as V1 did), else G-Helper's own hotkey directly (the keys
/// ModePicker V2 sends), else V1's ModePicker.exe. Blocks until the chosen path answers.
pub fn set_power_mode(slot: u8) -> bool {
    use std::os::windows::process::CommandExt;
    let run = |exe: &std::path::Path| {
        std::process::Command::new(exe)
            .args(["--mode", &slot.to_string()])
            .creation_flags(windows::Win32::System::Threading::CREATE_NO_WINDOW.0)
            .status()
            .is_ok_and(|s| s.success())
    };
    let beside = std::env::current_exe()
        .ok()
        .and_then(|e| Some(e.parent()?.join("ModePickerV2.exe")));
    let v2 = beside
        .into_iter()
        .chain([std::path::PathBuf::from(
            r"C:\Program Files\G14 Tools\GlassV2\ModePickerV2.exe",
        )])
        .find(|p| p.is_file());
    if let Some(v2) = v2 {
        return run(&v2);
    }
    if system::ghelper_mode(slot) {
        return true;
    }
    let v1 = std::path::Path::new(r"C:\Program Files\G14 Tools\ModePicker\ModePicker.exe");
    v1.is_file() && run(v1)
}
/// The card's session is still Windows' one: the same app (the song may have moved on since the
/// last read, which is what Next does), and for a seek the same song.
fn aimed(targets: &panel_data::Targets, action: Media, source: &str, title: &str) -> bool {
    targets.media.as_ref().is_some_and(|(id, t)| {
        id.to_string_lossy() == source && (!action.positional() || t.to_string_lossy() == title)
    })
}
thread_local! {
    /// One session manager per command thread: asking Windows for a new one on every press
    /// cost a round trip before the command could even start.
    static MANAGER: std::cell::RefCell<Option<windows::Media::Control::GlobalSystemMediaTransportControlsSessionManager>> =
        const { std::cell::RefCell::new(None) };
}
fn media(
    action: Media,
    targets: &panel_data::Targets,
    permit: &Permit,
) -> windows::core::Result<()> {
    let manager = MANAGER.with_borrow_mut(|m| match m {
        Some(m) => Ok(m.clone()),
        None => status::media().inspect(|n| *m = Some(n.clone())),
    })?;
    let s = status::session(&manager)?;
    let id = s.SourceAppUserModelId()?;
    // The same app's session is enough for play, pause and skips (the song may have changed
    // since the card read it: that is what Next does). A seek also needs the same song, and
    // only it pays for reading the song's properties.
    let (known_id, known_title) = targets.media.as_ref().ok_or(E_INVALIDARG)?;
    if *known_id != id
        || (action.positional() && *known_title != status::now_playing(&s)?.Title()?)
    {
        return Err(E_INVALIDARG.into());
    }
    permit.check()?;
    // A player that stops answering must not hold every later button press.
    // Session lookup and time behind a previous click consume the same
    // budget as the OS operation. Never begin a stale command after lookup.
    let elapsed = permit.2.map_or(Duration::ZERO, |at| at.elapsed());
    if elapsed >= Duration::from_millis(750) {
        return Err(ERROR_TIMEOUT.to_hresult().into());
    }
    let transport = Duration::from_millis(1500) - elapsed;
    let accepted = match action {
        Media::Pause => within(s.TryPauseAsync()?, transport)?,
        Media::Shuffle(on) => within(s.TryChangeShuffleActiveAsync(on)?, transport)?,
        Media::Repeat(mode) => within(s.TryChangeAutoRepeatModeAsync(mode.native())?, transport)?,
        Media::Show => {
            use windows::Win32::UI::WindowsAndMessaging::*;
            let id = id.to_string_lossy();
            let groups = crate::desktop::dock::Tracker::default().snapshot()?;
            let target = groups
                .iter()
                .flat_map(|g| &g.windows)
                .find(|w| {
                    w.aumid
                        .as_ref()
                        .is_some_and(|value| value.eq_ignore_ascii_case(&id))
                        || (w.aumid.is_none()
                            && std::path::Path::new(&w.path)
                                .file_name()
                                .is_some_and(|v| v.eq_ignore_ascii_case(&id)))
                })
                .ok_or(E_INVALIDARG)?;
            let h = HWND(target.id as _);
            permit.check()?;
            // SAFETY: only an explicit click on the active session can focus its verified window.
            unsafe {
                let mut pid = 0;
                if GetWindowThreadProcessId(h, Some(&mut pid)) == 0 || pid != target.pid {
                    return Err(E_INVALIDARG.into());
                }
                if IsIconic(h).as_bool() {
                    ShowWindowAsync(h, SW_RESTORE).ok()?;
                }
                SetForegroundWindow(h).as_bool()
            }
        }
        Media::Previous => within(s.TrySkipPreviousAsync()?, transport)?,
        Media::Next => within(s.TrySkipNextAsync()?, transport)?,
        Media::Toggle => within(s.TryTogglePlayPauseAsync()?, transport)?,
        Media::Seek(value) | Media::SeekMs(value) => {
            let unit = if matches!(action, Media::SeekMs(_)) {
                10_000
            } else {
                10_000_000
            };
            let t = s.GetTimelineProperties()?;
            let offset = i64::try_from(value)
                .ok()
                .and_then(|n| n.checked_mul(unit))
                .ok_or(E_INVALIDARG)?;
            let position = t
                .StartTime()?
                .Duration
                .checked_add(offset)
                .ok_or(E_INVALIDARG)?;
            if position > t.EndTime()?.Duration {
                return Err(E_INVALIDARG.into());
            }
            permit.check()?;
            within(s.TryChangePlaybackPositionAsync(position)?, transport)?
        }
    };
    if accepted {
        Ok(())
    } else {
        Err(E_NOTIMPL.into())
    }
}
/// Wait at most `limit` for a WinRT operation. A late answer is dropped, never blocks the worker.
pub(crate) fn within<T: windows_core::RuntimeType + 'static>(
    op: windows_future::IAsyncOperation<T>,
    limit: Duration,
) -> windows::core::Result<T> {
    let (tx, rx) = mpsc::sync_channel(1);
    op.when(move |_| {
        let _ = tx.send(());
    })?;
    if rx.recv_timeout(limit).is_err() {
        let _ = op.Cancel();
        return Err(ERROR_TIMEOUT.to_hresult().into());
    }
    op.GetResults()
}
const ASK: Duration = Duration::from_secs(3);
fn radio(kind: RadioKind, on: bool, permit: &Permit) -> windows::core::Result<()> {
    static ASKED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
    use std::sync::atomic::Ordering::Relaxed;
    if !ASKED.load(Relaxed) {
        // Only a clear "no" stops here (privacy setting); an error still lets SetStateAsync answer.
        match Radio::RequestAccessAsync().and_then(|op| within(op, ASK)) {
            Ok(RadioAccessStatus::Allowed) | Err(_) => ASKED.store(true, Relaxed),
            Ok(_) => return Err(E_ACCESSDENIED.into()),
        }
    }
    let radios = within(Radio::GetRadiosAsync()?, ASK)?;
    for i in 0..radios.Size()? {
        let r = radios.GetAt(i)?;
        if r.Kind()? != kind {
            continue;
        }
        let desired = if on { RadioState::On } else { RadioState::Off };
        match r.State()? {
            state if state == desired => return Ok(()),
            // Hardware switch or driver off: no app can turn it on.
            RadioState::Disabled => return Err(E_NOTIMPL.into()),
            _ => {}
        }
        let (tx, changed) = mpsc::channel();
        let token = r.StateChanged(&windows::Foundation::TypedEventHandler::new(move |_, _| {
            let _ = tx.send(());
            Ok(())
        }))?;
        let result = permit.check().and_then(|_| {
            let end = Instant::now() + Duration::from_secs(8);
            if within(r.SetStateAsync(desired)?, Duration::from_secs(6))?
                != RadioAccessStatus::Allowed
            {
                return Err(E_ACCESSDENIED.into());
            }
            // Done when the radio says so, not when the request returns.
            while r.State()? != desired {
                changed
                    .recv_timeout(end.saturating_duration_since(Instant::now()))
                    .map_err(|_| ERROR_TIMEOUT.to_hresult())?;
            }
            Ok(())
        });
        let _ = r.RemoveStateChanged(token);
        return result;
    }
    Err(E_NOTIMPL.into())
}
fn connected(networks: &[panel_data::Item]) -> Option<String> {
    networks
        .iter()
        .find(|n| n.connected)
        .map(|n| n.name.clone())
}
/// Drain one kind of queued command (fast or slow) and publish each result.
fn actions(s: &Shared, wake: &dyn Fn(), refresh: &[SyncSender<()>; 2], slow: bool) {
    let (mut changed, mut switched) = (false, false);
    loop {
        let (epoch, cmd, targets) = {
            let Ok(mut queue) = s.queue.lock() else {
                return;
            };
            let Some((epoch, cmd)) = queue.take(slow) else {
                break;
            };
            (epoch, cmd, queue.targets.clone())
        };
        let seek_target = if matches!(cmd, Command::Media(Media::SeekMs(_))) {
            targets
                .media
                .as_ref()
                .map(|(id, title)| (id.to_string_lossy(), title.to_string_lossy()))
        } else {
            None
        };
        let result = dispatch(
            &s.queue,
            epoch,
            &cmd,
            &mut Windows(targets, Permit(&s.queue, epoch, None)),
        );
        if matches!(result, Err(Failure::Disabled)) {
            continue;
        }
        changed |= result.is_ok();
        switched |= matches!(cmd, Command::Toggle(..));
        if result.is_ok()
            && matches!(cmd, Command::Wifi(true) | Command::Bluetooth(true))
            && let Some(radios) = s.radios.get()
        {
            // The page's watcher stopped with the radio: start it again (and scan).
            s.restart.store(true, std::sync::atomic::Ordering::Release);
            signal(radios);
        }
        s.publish(wake, |u| {
            if let Command::Media(Media::SeekMs(ms)) = cmd
                && result.is_ok()
            {
                u.accepted_seek_ms = Some(ms);
                u.seek_target = seek_target;
            }
            u.result = Some(result);
            u.done.push((cmd, result));
        });
    }
    if changed {
        signal(&refresh[0]);
    }
    // Windows' real state after a switch, whether it took or not.
    if switched {
        signal(&refresh[1]);
    }
}
/// The Wi-Fi page's live line ticks each second; a fresh scan every 10th tick.
const TICK: Duration = Duration::from_secs(1);
const RESCAN_TICKS: u32 = 10;
/// Owns the open page's watcher. Lists go out as soon as Windows reports a change.
fn radios(s: &Arc<Shared>, wake: &Wake, own: &SyncSender<()>, rx: &Receiver<()>) {
    let Ok(_com) = status::Worker::new() else {
        return;
    };
    let (mut page, mut wifi, mut _bluetooth) = (None, None, None);
    let (mut live, mut list, mut ticks) = (crate::wifi::Live::default(), Vec::new(), 0u32);
    loop {
        let first = if wifi.is_some() {
            rx.recv_timeout(TICK)
        } else {
            rx.recv().map_err(|_| RecvTimeoutError::Disconnected)
        };
        if s.closed.load(std::sync::atomic::Ordering::Acquire) {
            return;
        }
        let Ok(next) = s.watching.lock().map(|v| *v) else {
            return;
        };
        let start = s.restart.swap(false, std::sync::atomic::Ordering::AcqRel) || next != page;
        page = next;
        match first {
            Err(RecvTimeoutError::Disconnected) => return,
            Err(RecvTimeoutError::Timeout) if !start => {
                if let Some(w) = &wifi {
                    ticks = ticks.wrapping_add(1);
                    // Windows scans rarely while connected; keep the open list fresh.
                    if ticks % RESCAN_TICKS == 0 {
                        let _ = panel_data::Wlan::scan(w);
                    }
                    if live.sample(w, &mut list) {
                        patch(s, &**wake, 0, list.clone());
                    }
                }
                continue;
            }
            _ => {}
        }
        if start {
            // Dropping stops them: no scans or discovery while no page shows them.
            (wifi, _bluetooth) = (None, None);
            live = crate::wifi::Live::default();
            if let Ok(mut lists) = s.lists.lock() {
                *lists = [None, None];
            }
            match page {
                Some(Watch::Wifi) => {
                    let own = own.clone();
                    wifi = panel_data::Wlan::open()
                        .and_then(|mut w| {
                            w.listen(move |note| !crate::wifi::lists(note.code) || signal(&own))?;
                            let _ = w.scan();
                            Ok(w)
                        })
                        .ok();
                }
                Some(Watch::Bluetooth) => {
                    let (s, wake) = (s.clone(), wake.clone());
                    _bluetooth =
                        crate::bluetooth::Watch::start(move |items| patch(&s, &*wake, 1, items))
                            .ok();
                }
                None => {}
            }
        }
        // Windows' cached list answers at once; the scan's result follows as a notification.
        if let Some(w) = &wifi
            && let Ok(fresh) = w.networks()
        {
            list = fresh;
            // The network in use may have changed: read its link again.
            live.link = None;
            live.sample(w, &mut list);
            patch(s, &**wake, 0, list.clone());
        }
    }
}
fn patch(s: &Shared, wake: &dyn Fn(), slot: usize, items: Vec<panel_data::Item>) {
    if let Ok(mut lists) = s.lists.lock() {
        lists[slot] = Some(items.clone());
    }
    s.publish(wake, |u| {
        if slot == 0 {
            u.networks = Some(items)
        } else {
            u.devices = Some(items)
        }
    });
}
fn audio(
    command: &Command,
    targets: &panel_data::Targets,
    permit: &Permit,
) -> windows::core::Result<()> {
    let scale = |v: u8| f32::from(v) / 100.;
    // SAFETY: COM worker, endpoint IDs are checked by the enumerator. No
    // callbacks or borrowed interfaces survive this synchronous call.
    unsafe {
        let devices: IMMDeviceEnumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)?;
        let device = match command {
            Command::MicMute(_) => devices.GetDefaultAudioEndpoint(eCapture, eCommunications)?,
            Command::OutputVolume(id, _) => {
                if id.is_empty() || id.contains('\0') {
                    return Err(E_INVALIDARG.into());
                }
                let d = devices.GetDevice(&HSTRING::from(id))?;
                if d.cast::<IMMEndpoint>()?.GetDataFlow()? != eRender {
                    return Err(E_INVALIDARG.into());
                }
                d
            }
            _ => devices.GetDefaultAudioEndpoint(eRender, eMultimedia)?,
        };
        let expected = match command {
            Command::MicMute(_) => targets.mic.as_ref(),
            Command::OutputVolume(id, _) => Some(id),
            _ => targets.output.as_ref(),
        };
        if expected != Some(&panel_data::device_id(&device)?) {
            return Err(E_INVALIDARG.into());
        }
        if let Command::AppVolume(pid, _) | Command::AppMute(pid, _) = command {
            let manager: IAudioSessionManager2 = device.Activate(CLSCTX_ALL, None)?;
            let sessions = manager.GetSessionEnumerator()?;
            let mut changed = false;
            for i in 0..sessions.GetCount()? {
                let session = sessions.GetSession(i)?;
                if session.cast::<IAudioSessionControl2>()?.GetProcessId()? == *pid {
                    permit.check()?;
                    let volume = session.cast::<ISimpleAudioVolume>()?;
                    match command {
                        Command::AppMute(_, mute) => volume.SetMute(*mute, std::ptr::null())?,
                        Command::AppVolume(_, value) => {
                            volume.SetMasterVolume(scale(*value), std::ptr::null())?
                        }
                        _ => return Err(E_INVALIDARG.into()),
                    }
                    changed = true;
                }
            }
            return if changed {
                Ok(())
            } else {
                Err(E_NOTIMPL.into())
            };
        }
        let endpoint: IAudioEndpointVolume = device.Activate(CLSCTX_ALL, None)?;
        permit.check()?;
        match command {
            Command::Volume(v) | Command::OutputVolume(_, v) => {
                endpoint.SetMasterVolumeLevelScalar(scale(*v), std::ptr::null())
            }
            Command::Mute(v) | Command::MicMute(v) => endpoint.SetMute(*v, std::ptr::null()),
            _ => Err(E_INVALIDARG.into()),
        }
    }
}

fn brightness(value: u8, permit: &Permit) -> windows::core::Result<()> {
    // SAFETY: fixed local WMI class and method, fully owned variants. Set
    // only the active integrated panel, with an immediate transition.
    unsafe {
        let locator: IWbemLocator = CoCreateInstance(&WbemLocator, None, CLSCTX_INPROC_SERVER)?;
        let empty = BSTR::new();
        let svc = locator.ConnectServer(
            &BSTR::from(r"ROOT\WMI"),
            &empty,
            &empty,
            &empty,
            0,
            &empty,
            None,
        )?;
        CoSetProxyBlanket(
            &svc,
            10,
            0,
            None,
            RPC_C_AUTHN_LEVEL_CALL,
            RPC_C_IMP_LEVEL_IMPERSONATE,
            None,
            EOAC_NONE,
        )?;
        let rows = svc.ExecQuery(
            &BSTR::from("WQL"),
            &BSTR::from("SELECT * FROM WmiMonitorBrightnessMethods WHERE Active = TRUE"),
            WBEM_FLAG_FORWARD_ONLY | WBEM_FLAG_RETURN_IMMEDIATELY,
            None,
        )?;
        let mut row = [None];
        let mut count = 0;
        rows.Next(1500, &mut row, &mut count).ok()?;
        let mut path = VARIANT::default();
        row[0]
            .as_ref()
            .ok_or(E_NOTIMPL)?
            .Get(w!("__PATH"), 0, &mut path, None, None)?;
        let path = BSTR::try_from(&path)?;
        let mut class = None;
        svc.GetObject(
            &BSTR::from("WmiMonitorBrightnessMethods"),
            WBEM_GENERIC_FLAG_TYPE(0),
            None,
            Some(&mut class),
            None,
        )?;
        let (mut input, mut output) = (None, None);
        class
            .ok_or(E_NOTIMPL)?
            .GetMethod(w!("WmiSetBrightness"), 0, &mut input, &mut output)?;
        let args = input.ok_or(E_NOTIMPL)?.SpawnInstance(0)?;
        args.Put(w!("Timeout"), 0, &VARIANT::from(0i32), 0)?;
        args.Put(w!("Brightness"), 0, &VARIANT::from(value), 0)?;
        let mut reply = None;
        permit.check()?;
        svc.ExecMethod(
            &path,
            &BSTR::from("WmiSetBrightness"),
            WBEM_GENERIC_FLAG_TYPE(0),
            None,
            &args,
            Some(&mut reply),
            None,
        )?;
        let mut result = VARIANT::default();
        reply
            .ok_or(E_FAIL)?
            .Get(w!("ReturnValue"), 0, &mut result, None, None)?;
        if u32::try_from(&result)? != 0 {
            return Err(E_FAIL.into());
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[derive(Default)]
    struct Fake(Vec<Command>);
    impl Controls for Fake {
        fn apply(&mut self, c: &Command) -> Result<(), Failure> {
            self.0.push(c.clone());
            Ok(())
        }
    }
    #[test]
    fn no_writes_when_disabled_or_after_revocation() {
        let queue = Mutex::new(Queue::default());
        let mut fake = Fake::default();
        let commands = [
            Command::Volume(0),
            Command::Mute(false),
            Command::MicMute(true),
            Command::AppVolume(1, 99),
            Command::OutputVolume("speaker".into(), 45),
            Command::Brightness(100),
            Command::Wifi(false),
            Command::Bluetooth(true),
            Command::PowerPlan(1),
            Command::Studio(2, true),
            Command::ConnectWifi("fixture".into()),
            Command::DisconnectWifi,
            Command::ConnectDevice("fixture".into()),
            Command::DisconnectDevice("fixture".into()),
            Command::PairDevice("fixture".into()),
            Command::Media(Media::Next),
            Command::Toggle(Toggle::Airplane, true),
            Command::Toggle(Toggle::Awake, true),
            Command::Power(Power::ShutDown),
            Command::Open(Open::File("C:\\a.txt".into())),
            Command::Tray("7:3".into(), true),
        ];
        for command in commands {
            let (epoch, job) = {
                let mut state = queue.lock().expect("queue");
                state.gate(false);
                assert!(!state.push(command.clone()));
                state.gate(true);
                assert!(state.push(command.clone()));
                state.take(command.slow()).expect("job")
            };
            {
                let mut state = queue.lock().expect("queue");
                state.gate(false);
                state.gate(true);
            }
            assert_eq!(
                dispatch(&queue, epoch, &job, &mut fake),
                Err(Failure::Disabled)
            );
            assert!(Permit(&queue, epoch, None).check().is_err());
            let next = queue.lock().expect("queue").epoch;
            assert!(Permit(&queue, next, None).check().is_ok());
            assert!(dispatch(&queue, next, &job, &mut fake).is_ok());
            assert!(fake.0 == [command]);
            fake.0.clear();
        }
    }
    #[test]
    fn changing_targets_invalidates_queued_commands() {
        let mut state = Queue::default();
        state.gate(true);
        assert!(state.push(Command::Volume(15)));
        state.bind(Arc::new(panel_data::Targets {
            output: Some("Headset".into()),
            ..Default::default()
        }));
        assert!(state.take(false).is_none());
        assert!(state.push(Command::Volume(70)));
        state.bind(state.targets.clone());
        assert!(state.take(false).is_some());
    }
    #[test]
    fn bounded_independent_sliders() {
        let mut state = Queue::default();
        state.gate(true);
        for v in 0..=100 {
            assert!(state.push(Command::Volume(v)));
            assert!(state.push(Command::AppVolume(7, 100 - v)));
            assert!(state.push(Command::Brightness(v)));
        }
        assert!(!state.push(Command::Volume(101)));
        assert!(!state.push(Command::Studio(4, true)));
        assert!(!state.push(Command::PowerPlan(5)));
        assert!(
            state.commands
                == [
                    Command::Volume(100),
                    Command::AppVolume(7, 0),
                    Command::Brightness(100)
                ]
        );
        for _ in 0..29 {
            assert!(state.push(Command::Media(Media::Next)))
        }
        assert!(!state.push(Command::Media(Media::Next)));
        assert!(state.push(Command::Volume(77)));
        state.gate(false);
        assert!(state.take(false).is_none())
    }
    #[test]
    fn player_does_not_wait_for_a_panel_snapshot() {
        // Install an inert receiver before enabling the queue. No Windows
        // transport or player discovery runs in this test.
        let worker = Worker::new(false, || {}).expect("inert worker");
        let (tx, rx) = mpsc::sync_channel(1);
        assert!(worker.player.set(Some(tx)).is_ok());
        assert!(!worker.submit_player(Media::Next, "fixture", ""));
        worker.set_live(true);
        assert!(!worker.submit_player(Media::Next, "", ""));
        assert!(!worker.submit_player(Media::Seek(3), "fixture", ""));
        assert!(worker.submit_player(Media::Next, "fixture", ""));
        assert!(worker.submit_player(Media::Next, "fixture", ""));
        rx.try_recv().expect("one wake for both taps");
        let epoch = {
            let mut requests = worker.shared.transport.lock().expect("transport queue");
            assert_eq!(requests.len(), 2);
            assert!(
                requests
                    .iter()
                    .all(|r| r.source == "fixture" && r.action == Media::Next)
            );
            let epoch = requests[0].epoch;
            requests.clear();
            epoch
        };
        for action in [Media::Shuffle(true), Media::Repeat(RepeatMode::One)] {
            assert!(worker.submit_player(action, "fixture", ""));
            assert!(worker.submit_player(action, "fixture", ""));
            rx.try_recv().expect("direct player mode");
            let mut requests = worker.shared.transport.lock().expect("transport queue");
            assert_eq!(requests.len(), 1);
            assert_eq!(
                requests.pop_front().expect("one absolute action").action,
                action
            );
        }
        worker.set_live(false);
        assert!(Permit(&worker.shared.queue, epoch, None).check().is_err());
    }
    #[test]
    fn player_presses_survive_a_song_change_and_go_out_at_once() {
        let targets = panel_data::Targets {
            media: Some(("Spotify.exe".into(), "Old song".into())),
            ..Default::default()
        };
        // The card already shows the next song; Windows' targets still name the old one.
        for a in [Media::Toggle, Media::Next, Media::Previous, Media::Pause] {
            assert!(aimed(&targets, a, "Spotify.exe", "New song"), "{a:?}");
            assert!(!aimed(&targets, a, "chrome.exe", "New song"), "{a:?}");
        }
        assert!(!aimed(&targets, Media::Seek(5), "Spotify.exe", "New song"));
        assert!(aimed(&targets, Media::Seek(5), "Spotify.exe", "Old song"));
        // Press to the command thread picking it up: well under a frame-and-a-half budget.
        let (tx, rx) = mpsc::channel();
        let worker = spawn("glass-controls-test", move || {
            let _ = tx.send(std::time::Instant::now());
        })
        .expect("test thread");
        let mut worst = std::time::Duration::ZERO;
        for _ in 0..20 {
            let at = std::time::Instant::now();
            assert!(signal(&worker));
            let picked = rx
                .recv_timeout(std::time::Duration::from_secs(1))
                .expect("picked up within a second");
            worst = worst.max(picked - at);
        }
        assert!(worst.as_millis() < 50, "worst pickup {worst:?}");
    }
    #[test]
    fn radio_work_never_holds_up_sliders() {
        let mut state = Queue::default();
        state.gate(true);
        for c in [
            Command::Wifi(true),
            Command::Volume(10),
            Command::ConnectDevice("fixture".into()),
            Command::Brightness(20),
            Command::PairDevice("nearby".into()),
        ] {
            assert!(state.push(c));
        }
        assert!(!state.push(Command::ConnectDevice(String::new())));
        assert!(!state.push(Command::PairDevice("a\0b".into())));
        assert!(!state.push(Command::Open(Open::File(String::new()))));
        assert!(!state.push(Command::Tray(String::new(), false)));
        // Keep awake belongs to the one fast worker (Windows ties it to the thread).
        assert!(!Command::Toggle(Toggle::Awake, true).slow());
        assert!(Command::Toggle(Toggle::Hotspot, true).slow());
        let fast: Vec<_> = std::iter::from_fn(|| state.take(false).map(|j| j.1)).collect();
        assert!(fast == [Command::Volume(10), Command::Brightness(20)]);
        let slow: Vec<_> = std::iter::from_fn(|| state.take(true).map(|j| j.1)).collect();
        assert!(
            slow == [
                Command::Wifi(true),
                Command::ConnectDevice("fixture".into()),
                Command::PairDevice("nearby".into())
            ]
        );
    }
    #[test]
    fn async_calls_are_time_boxed() {
        use windows_future::IAsyncOperation;
        let ready = IAsyncOperation::<u32>::ready(Ok(7));
        assert_eq!(within(ready, Duration::from_millis(50)).ok(), Some(7));
        let slow = IAsyncOperation::<u32>::spawn(|| {
            thread::sleep(Duration::from_millis(400));
            Ok(1)
        });
        let t = Instant::now();
        assert_eq!(
            within(slow, Duration::from_millis(40)).map_err(|e| e.code()),
            Err(ERROR_TIMEOUT.to_hresult())
        );
        assert!(t.elapsed() < Duration::from_millis(300));
    }
}
