//! Preview actions require explicit opt-in and run off the UI thread.
pub use crate::wifi::renew_alias;
use crate::{app_menus, panel_data};
use std::io;
// shortcut: declared here because lib.rs belongs to another writer; move it there.
#[path = "studio_levels.rs"]
pub mod studio_levels;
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
    /// Make an output / microphone (`Item::id`) the default for every role.
    DefaultOutput(String),
    DefaultInput(String),
    /// The default communications microphone's level.
    MicVolume(u8),
    Brightness(u8),
    /// Wheel notches over a bar icon: percent added to what Windows has now.
    VolumeStep(i8),
    BrightnessStep(i8),
    Wifi(bool),
    Bluetooth(bool),
    PowerPlan(u8),
    Studio(u8, bool),
    /// One choice of a Studio Effect ([`studio_levels::Level::flags`]; 0 is off).
    StudioLevel(u8, u64),
    /// The Display page's rate, HDR, scale or night light warmth.
    Display(crate::display::Change),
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
    /// The network can't be heard from here.
    OutOfRange,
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
    /// Microphones, sent with each `data`: `connected` is the default, `level` its input level.
    pub inputs: Option<Vec<panel_data::Item>>,
    /// Live lists from the open page's watcher; newer than `data`'s.
    pub networks: Option<Vec<panel_data::Item>>,
    pub devices: Option<Vec<panel_data::Item>>,
    /// The open radio page started (true) or finished (false) looking for new rows.
    pub scanning: Option<bool>,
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
        atomic::{AtomicU8, Ordering::Relaxed},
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

/// A volume step: the new level (0..1) and whether to unmute (turning up does, as the key).
fn stepped_volume(level: f32, step: i8) -> (f32, bool) {
    ((level + f32::from(step) / 100.).clamp(0., 1.), step > 0)
}
/// A brightness step from the panel's level (0..1), in percent.
fn stepped_brightness(level: f32, step: i8) -> u8 {
    ((level * 100.).round() as i16 + i16::from(step)).clamp(0, 100) as u8
}

trait Controls {
    fn apply(&mut self, command: &Command) -> Result<(), Failure>;
}

impl Command {
    fn valid(&self) -> bool {
        use Command::*;
        match self {
            Volume(v) | Brightness(v) | AppVolume(_, v) | MicVolume(v) => *v <= 100,
            VolumeStep(v) | BrightnessStep(v) => (-100..=100).contains(v),
            Studio(i, _) => *i < 4,
            StudioLevel(i, flags) => studio_levels::valid(*i, *flags),
            Display(change) => change.valid(),
            PowerPlan(id) => *id <= 4,
            JoinWifi(name, key) => {
                !name.is_empty() && name.len() <= 96 && !name.contains('\0') && key.0.len() <= 128
            }
            ConnectWifi(id)
            | ConnectDevice(id)
            | DisconnectDevice(id)
            | PairDevice(id)
            | DefaultOutput(id)
            | DefaultInput(id)
            | Open(system::Open::File(id))
            | Tray(id, _) => !id.is_empty() && id.len() <= 1024 && !id.contains('\0'),
            _ => true,
        }
    }
    /// Radio work waits seconds for Windows; it runs on its own worker so sliders stay instant.
    pub fn slow(&self) -> bool {
        self.lane() == Lane::Slow
    }
    /// A click on a network or device row.
    pub fn link(&self) -> bool {
        self.lane() == Lane::Link
    }
    fn lane(&self) -> Lane {
        use Command::*;
        match self {
            ConnectWifi(_) | JoinWifi(..) | DisconnectWifi | ConnectDevice(_)
            | DisconnectDevice(_) | PairDevice(_) => Lane::Link,
            Wifi(_)
            | Bluetooth(_)
            | NetTool(self::Tool::FlushDns | self::Tool::RenewIp | self::Tool::ResetWinsock)
            | PowerPlan(_) => Lane::Slow,
            // The warmth slider follows the finger; the screen's own changes take seconds.
            Display(crate::display::Change::Warmth(_)) => Lane::Fast,
            Display(_) => Lane::Slow,
            Toggle(t, _) if t.slow() => Lane::Slow,
            _ => Lane::Fast,
        }
    }
    /// A wheel step: relative, so waiting ones add up and no panel read follows.
    pub fn is_step(&self) -> bool {
        matches!(self, Command::VolumeStep(_) | Command::BrightnessStep(_))
    }
    /// Two steps of one kind as one, clamped so a long scroll is never refused.
    fn merged(&self, waiting: &Self) -> Option<Self> {
        use Command::*;
        let sum = |a: i8, b: i8| a.saturating_add(b).clamp(-100, 100);
        match (self, waiting) {
            (VolumeStep(a), VolumeStep(b)) => Some(VolumeStep(sum(*a, *b))),
            (BrightnessStep(a), BrightnessStep(b)) => Some(BrightnessStep(sum(*a, *b))),
            _ => None,
        }
    }
    /// Picks the speaker or the microphone.
    fn is_default(&self) -> bool {
        matches!(self, Self::DefaultOutput(_) | Self::DefaultInput(_))
    }
    /// Windows' real state is read back after this one, whether it took or not.
    fn reads_system(&self) -> bool {
        matches!(self, Self::Toggle(..) | Self::Display(_))
    }
    fn replaces(&self, other: &Self) -> bool {
        use Command::*;
        match (self, other) {
            // The same kind of change: only the last one.
            (Display(a), Display(b)) => std::mem::discriminant(a) == std::mem::discriminant(b),
            (Volume(_), Volume(_) | VolumeStep(_))
            | (Brightness(_), Brightness(_) | BrightnessStep(_))
            | (
                Media(self::Media::Seek(_) | self::Media::SeekMs(_)),
                Media(self::Media::Seek(_) | self::Media::SeekMs(_)),
            ) => true,
            (AppVolume(a, _), AppVolume(b, _)) | (AppMute(a, _), AppMute(b, _)) => a == b,
            // Only the last pick counts.
            (DefaultOutput(_), DefaultOutput(_))
            | (DefaultInput(_), DefaultInput(_))
            | (MicVolume(_), MicVolume(_)) => true,
            _ => false,
        }
    }
}
/// What waits for what. A row's command waits for a device or network for up to 15 s, so each
/// runs on a thread of its own: a headset that is off holds up no other row and no switch.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Lane {
    Fast,
    Slow,
    Link,
}
#[derive(Default)]
struct Queue {
    live: bool,
    epoch: u64,
    commands: VecDeque<Command>,
    /// Row commands dropped unrun: their rows still wait for an answer.
    dropped: Vec<Command>,
    targets: Arc<panel_data::Targets>,
}
impl Queue {
    fn gate(&mut self, enabled: bool) {
        if enabled != self.live {
            self.epoch = self.epoch.wrapping_add(1);
            self.live = enabled;
            let dropped = self.commands.drain(..).filter(Command::link);
            self.dropped.extend(dropped);
        }
    }
    fn bind(&mut self, new: Arc<panel_data::Targets>) {
        if self.targets == new {
            return;
        }
        // Only what was aimed at the thing that changed is dropped. The epoch stays: work
        // already running checks its own target, and a half-done Airplane switch goes on.
        let old = std::mem::replace(&mut self.targets, new);
        let new = &self.targets;
        let dropped = &mut self.dropped;
        self.commands.retain(|c| {
            use Command::*;
            let keep = match c {
                Volume(_) | Mute(_) | AppVolume(..) | AppMute(..) => old.output == new.output,
                MicMute(_) | MicVolume(_) => old.mic == new.mic,
                DisconnectWifi => old.connected == new.connected,
                Media(action) => {
                    old.media == new.media
                        || !action.positional()
                            && old.media.as_ref().map(|m| &m.0) == new.media.as_ref().map(|m| &m.0)
                }
                _ => true,
            };
            if !keep && c.link() {
                dropped.push(c.clone())
            }
            keep
        });
    }
    fn push(&mut self, mut cmd: Command) -> bool {
        if !self.live || !cmd.valid() {
            return false;
        }
        if let Some((i, sum)) = self
            .commands
            .iter()
            .enumerate()
            .find_map(|(i, old)| Some((i, cmd.merged(old)?)))
        {
            self.commands.remove(i);
            cmd = sum;
        }
        self.commands.retain(|old| !cmd.replaces(old));
        if self.commands.len() >= 32 {
            return false;
        }
        self.commands.push_back(cmd);
        true
    }
    fn take(&mut self, lane: Lane) -> Option<(u64, Command)> {
        let i = self.commands.iter().position(|c| c.lane() == lane)?;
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
    /// Wi-Fi connects under way: no fresh scan disturbs them.
    joining: std::sync::atomic::AtomicUsize,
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
                    studio_levels::mark_read();
                }
                let (data, targets) = panel_data::read();
                publish_read(
                    &s,
                    &*w,
                    data,
                    targets,
                    panel_data::inputs().unwrap_or_default(),
                );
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
        let actions = |name, lane| {
            let (s, w, refresh) = (
                shared.clone(),
                wake.clone(),
                [panel.clone(), system.clone()],
            );
            spawn(name, move || actions(&s, &*w, &refresh, lane))
        };
        let (actions, radio_actions) = (
            actions("glass-controls", Lane::Fast)?,
            actions("glass-radio-controls", Lane::Slow)?,
        );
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
        let lane = command.lane();
        if !self.shared.queue.lock().is_ok_and(|mut q| q.push(command)) {
            return false;
        }
        match lane {
            Lane::Fast => signal(&self.actions),
            Lane::Slow => signal(&self.radio_actions),
            Lane::Link => {
                let (s, w) = (self.shared.clone(), self.wake.clone());
                let refresh = [self.panel.clone(), self.system.clone()];
                thread::Builder::new()
                    .name("glass-link".into())
                    .spawn(move || {
                        if let Ok(_com) = status::Worker::new() {
                            actions(&s, &*w, &refresh, Lane::Link)
                        }
                    })
                    .is_ok()
            }
        }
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
/// Commands that show and focus nothing and must not wait for full screen to end: the sleep
/// timer's pause and Keep awake's release.
fn over_fullscreen(command: &Command) -> bool {
    matches!(
        command,
        Command::Media(Media::Pause) | Command::Toggle(Toggle::Awake, false)
    )
}
#[test]
fn the_sleep_timer_and_keep_awake_release_work_in_full_screen() {
    assert!(over_fullscreen(&Command::Media(Media::Pause)));
    assert!(over_fullscreen(&Command::Toggle(Toggle::Awake, false)));
    for c in [
        Command::Media(Media::Show),
        Command::Media(Media::Next),
        Command::Toggle(Toggle::Awake, true),
    ] {
        assert!(!over_fullscreen(&c));
    }
    let source = include_str!("controls.rs");
    let apply = &source[source
        .find("\nimpl Controls for Windows<'_>")
        .expect("impl")..];
    let apply = &apply[..apply.find("\n}\n").expect("end")];
    assert!(
        apply.contains("!over_fullscreen(command)"),
        "apply ignores it"
    );
}
/// Over a game only the two radio switches run, and only while the bar peeks there.
fn through_peek(command: &Command, peeking: bool) -> bool {
    peeking && matches!(command, Command::Wifi(_) | Command::Bluetooth(_))
}
#[test]
fn a_peek_lets_only_the_radio_switches_through() {
    for on in [false, true] {
        assert!(through_peek(&Command::Wifi(on), true));
        assert!(through_peek(&Command::Bluetooth(on), true));
        assert!(!through_peek(&Command::Wifi(on), false));
        assert!(!through_peek(&Command::Bluetooth(on), false));
    }
    for c in [
        Command::PowerPlan(1),
        Command::Media(Media::Show),
        Command::Toggle(Toggle::Awake, true),
        Command::Volume(10),
        Command::DisconnectWifi,
    ] {
        assert!(!through_peek(&c, true));
    }
    let source = include_str!("controls.rs");
    let apply = &source[source
        .find("\nimpl Controls for Windows<'_>")
        .expect("impl")..];
    let apply = &apply[..apply.find("\n}\n").expect("end")];
    assert!(
        apply.contains("!through_peek(command, crate::desktop::over_game())"),
        "apply ignores the peek"
    );
}
struct Windows<'a>(Arc<panel_data::Targets>, Permit<'a>);
impl Controls for Windows<'_> {
    fn apply(&mut self, command: &Command) -> Result<(), Failure> {
        if !over_fullscreen(command)
            && !through_peek(command, crate::desktop::over_game())
            && crate::desktop::Fullscreen::default()
                .active(&[])
                .unwrap_or(true)
        {
            return Err(Failure::Busy);
        }
        apply(command, &self.0, &self.1).map_err(|e| match e.code() {
            E_ACCESSDENIED | E_NOTIMPL | E_INVALIDARG => Failure::Unavailable,
            c if c == ERROR_TIMEOUT.to_hresult() => Failure::TimedOut,
            c if c == ERROR_INVALID_PASSWORD.to_hresult() => Failure::Refused,
            c if c == ERROR_NOT_FOUND.to_hresult() => Failure::OutOfRange,
            _ => Failure::Failed,
        })
    }
}
/// Windows' own "set as default" (IPolicyConfig), for all three roles.
///
/// # Safety
/// COM is initialized on this thread.
pub(crate) unsafe fn set_default(id: &str) -> windows::core::Result<()> {
    const CLSID: windows::core::GUID =
        windows::core::GUID::from_u128(0x870af99c_171d_4f9e_af0d_e63df40c2bc9);
    const IID: windows::core::GUID =
        windows::core::GUID::from_u128(0xf8679f50_850a_41cf_9c72_430f290290c8);
    // Tests never change the machine's sound devices.
    if cfg!(test) {
        return Err(E_ACCESSDENIED.into());
    }
    let id = HSTRING::from(id);
    // SAFETY: IPolicyConfig's vtable has SetDefaultEndpoint at slot 13 and Release at 2
    // (stable since Vista); the queried pointer is released once.
    unsafe {
        let unknown: windows::core::IUnknown = CoCreateInstance(&CLSID, None, CLSCTX_ALL)?;
        let mut p: *mut std::ffi::c_void = std::ptr::null_mut();
        unknown.query(&IID, &mut p).ok()?;
        if p.is_null() {
            return Err(E_NOINTERFACE.into());
        }
        let table = *(p as *const *const usize);
        type Set = unsafe extern "system" fn(
            *mut std::ffi::c_void,
            windows::core::PCWSTR,
            i32,
        ) -> windows::core::HRESULT;
        type Release = unsafe extern "system" fn(*mut std::ffi::c_void) -> u32;
        let set: Set = std::mem::transmute(*table.add(13));
        let release: Release = std::mem::transmute(*table.add(2));
        let result =
            (0..3).try_for_each(|role| set(p, windows::core::PCWSTR(id.as_ptr()), role).ok());
        release(p);
        result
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
        BrightnessStep(step) => {
            // The built-in panel only, as `brightness` sets it.
            let now = status::panel_brightness()?.ok_or(E_NOTIMPL)?;
            brightness(stepped_brightness(now, *step), permit)
        }
        // Straight to Windows: it knows its saved networks, so nothing is listed first.
        ConnectWifi(profile) => panel_data::Wlan::open().and_then(|mut wlan| {
            permit.check()?;
            crate::wifi::connect(&mut wlan, profile)
        }),
        DisconnectWifi => panel_data::disconnect(targets.connected.as_ref(), permit),
        JoinWifi(name, key) => crate::wifi::join(name, key, permit),
        NetTool(tool) => crate::wifi::tool(*tool, permit),
        ConnectDevice(id) => crate::bluetooth::connect(id, true, permit),
        DisconnectDevice(id) => crate::bluetooth::connect(id, false, permit),
        PairDevice(id) => crate::bluetooth::pair(id, permit),
        Studio(index, on) => panel_data::studio(Some((*index, *on, None, permit))).map(|_| ()),
        StudioLevel(index, flags) => studio_levels::set(*index, *flags, permit),
        Display(change) => crate::display::set(*change, &|| permit.check()),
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
    set_power(slot, None)
}
/// ModePicker V2's arguments: `--mode <slot>`, and `--gpu <0 Eco | 1 Standard>` (G-Helper's own
/// numbers) when the GPU is chosen instead of paired with the mode.
fn mode_args(slot: u8, gpu: Option<u8>) -> Vec<String> {
    let mut args = vec!["--mode".into(), slot.to_string()];
    if let Some(gpu) = gpu {
        args.extend(["--gpu".into(), gpu.to_string()]);
    }
    args
}
/// [`set_power_mode`] with a chosen GPU mode, sent as one request. Only ModePicker V2 can do
/// that: without it, false.
pub fn set_power(slot: u8, gpu: Option<u8>) -> bool {
    use std::os::windows::process::CommandExt;
    if gpu.is_some_and(|g| g > 1) {
        return false;
    }
    let run = |exe: &std::path::Path| {
        std::process::Command::new(exe)
            .args(mode_args(slot, gpu))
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
            let found = groups.iter().flat_map(|g| &g.windows).find(|w| {
                w.aumid
                    .as_ref()
                    .is_some_and(|value| value.eq_ignore_ascii_case(&id))
                    || (w.aumid.is_none()
                        && std::path::Path::new(&w.path)
                            .file_name()
                            .is_some_and(|v| v.eq_ignore_ascii_case(&id)))
            });
            let Some(target) = found else {
                // Closed to the tray: no window to raise, so open it again.
                permit.check()?;
                return crate::desktop::dock::launch(&reopen(&id, crate::desktop::running_path));
            };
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
        Media::Previous => {
            skipping(action);
            within(s.TrySkipPreviousAsync()?, transport)?
        }
        Media::Next => {
            skipping(action);
            within(s.TrySkipNextAsync()?, transport)?
        }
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
/// What opens a player that has no window (closed to the tray): a program known by its file
/// name is started from where it runs, anything else by its app id.
fn reopen(id: &str, running: impl Fn(&str) -> Option<String>) -> crate::desktop::dock::Identity {
    use crate::desktop::dock::Identity;
    let program = id.to_ascii_lowercase().ends_with(".exe");
    match program.then(|| running(id)).flatten() {
        Some(path) => Identity::Exe(path),
        None => Identity::App(id.into()),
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
/// The last Previous or Next any Glass button sent: 0 none, 1 next, 2 previous.
static SKIP: AtomicU8 = AtomicU8::new(0);
/// Which way the last skip went, once: true for Previous. The island slides that way.
pub fn take_skip() -> Option<bool> {
    match SKIP.swap(0, Relaxed) {
        0 => None,
        way => Some(way == 2),
    }
}
/// Noted before Windows is asked: the new song can be reported before the call returns.
fn skipping(action: Media) {
    match action {
        Media::Next => SKIP.store(1, Relaxed),
        Media::Previous => SKIP.store(2, Relaxed),
        _ => {}
    }
}
const ASK: Duration = Duration::from_secs(3);
fn radio(kind: RadioKind, on: bool, permit: &Permit) -> windows::core::Result<()> {
    static ASKED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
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
/// Drain one lane's queued commands and publish each result.
fn actions(s: &Shared, wake: &dyn Fn(), refresh: &[SyncSender<()>; 2], lane: Lane) {
    let (mut changed, mut switched) = (false, false);
    let dropped = loop {
        let (epoch, cmd, targets) = {
            let Ok(mut queue) = s.queue.lock() else {
                return;
            };
            let Some((epoch, cmd)) = queue.take(lane) else {
                break std::mem::take(&mut queue.dropped);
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
        let joins = matches!(cmd, Command::ConnectWifi(_) | Command::JoinWifi(..));
        let joins = usize::from(joins);
        s.joining
            .fetch_add(joins, std::sync::atomic::Ordering::AcqRel);
        let result = dispatch(
            &s.queue,
            epoch,
            &cmd,
            &mut Windows(targets, Permit(&s.queue, epoch, None)),
        );
        s.joining
            .fetch_sub(joins, std::sync::atomic::Ordering::AcqRel);
        if matches!(result, Err(Failure::Disabled)) && lane != Lane::Link {
            continue;
        }
        // The bar's level follows Windows' own events; a read per notch would be waste.
        // A switch Windows refused is read back too: the old device may be gone.
        changed |= result.is_ok() && !cmd.is_step() || cmd.is_default();
        switched |= cmd.reads_system();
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
    };
    // A row whose command never ran gets its answer too, or it would wait for ever.
    for cmd in dropped {
        s.publish(wake, |u| u.done.push((cmd, Err(Failure::Disabled))));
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
        let first = if page == Some(Watch::Wifi) {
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
        // (Windows' Wi-Fi service did not open: asked again every tick, or no news would come.)
        let start = s.restart.swap(false, std::sync::atomic::Ordering::AcqRel)
            || next != page
            || (page == Some(Watch::Wifi) && wifi.is_none());
        page = next;
        match first {
            Err(RecvTimeoutError::Disconnected) => return,
            Err(RecvTimeoutError::Timeout) if !start => {
                if let Some(w) = &wifi {
                    ticks = ticks.wrapping_add(1);
                    // Windows scans rarely while connected; keep the open list fresh.
                    if ticks % RESCAN_TICKS == 0
                        && s.joining.load(std::sync::atomic::Ordering::Acquire) == 0
                    {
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
                    let (own, told, wakes) = (own.clone(), s.clone(), wake.clone());
                    wifi = panel_data::Wlan::open()
                        .and_then(|mut w| {
                            w.listen(move |note| {
                                if crate::wifi::scanned(note.code) {
                                    told.publish(&*wakes, |u| u.scanning = Some(false));
                                }
                                !crate::wifi::lists(note.code) || signal(&own)
                            })?;
                            s.publish(&**wake, |u| u.scanning = Some(true));
                            if w.scan().is_err() {
                                s.publish(&**wake, |u| u.scanning = Some(false));
                            }
                            Ok(w)
                        })
                        .ok();
                }
                Some(Watch::Bluetooth) => {
                    s.publish(&**wake, |u| u.scanning = Some(true));
                    let (s, wake) = (s.clone(), wake.clone());
                    _bluetooth = crate::bluetooth::Watch::start(move |items, all| {
                        patch(&s, &*wake, 1, items);
                        if all {
                            s.publish(&*wake, |u| u.scanning = Some(false));
                        }
                    })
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
            // Which network is in use goes out first; its link line takes twice as long to read.
            patch(s, &**wake, 0, list.clone());
            live.link = None;
            if live.sample(w, &mut list) {
                patch(s, &**wake, 0, list.clone());
            }
        }
    }
}
fn patch(s: &Shared, wake: &dyn Fn(), slot: usize, items: Vec<panel_data::Item>) {
    // (Held until it is sent, here and in `publish_read`: an older list never follows a newer one.)
    let Ok(mut lists) = s.lists.lock() else {
        return;
    };
    lists[slot] = Some(items.clone());
    s.publish(wake, |u| {
        if slot == 0 {
            u.networks = Some(items)
        } else {
            u.devices = Some(items)
        }
    });
}
/// A read of the whole panel, with the open page's live lists over its own older ones.
fn publish_read(
    s: &Shared,
    wake: &dyn Fn(),
    mut data: panel_data::Snapshot,
    mut targets: panel_data::Targets,
    inputs: Vec<panel_data::Item>,
) {
    let Ok(lists) = s.lists.lock() else {
        return;
    };
    if let Some(n) = &lists[0] {
        data.networks.clone_from(n);
        targets.connected = connected(n);
    }
    if let Some(d) = &lists[1] {
        data.devices.clone_from(d);
    }
    s.publish(wake, |u| {
        u.inputs = Some(inputs);
        u.data = Some(data);
        u.targets = Some(Arc::new(targets));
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
            Command::MicVolume(_) => devices.GetDefaultAudioEndpoint(eCapture, eCommunications)?,
            Command::DefaultOutput(id) | Command::DefaultInput(id) => {
                if id.is_empty() || id.contains('\0') {
                    return Err(E_INVALIDARG.into());
                }
                let d = devices.GetDevice(&HSTRING::from(id))?;
                let flow = if matches!(command, Command::DefaultInput(_)) {
                    eCapture
                } else {
                    eRender
                };
                if d.cast::<IMMEndpoint>()?.GetDataFlow()? != flow {
                    return Err(E_INVALIDARG.into());
                }
                d
            }
            _ => devices.GetDefaultAudioEndpoint(eRender, eMultimedia)?,
        };
        if let Command::DefaultOutput(id) | Command::DefaultInput(id) = command {
            // An unplugged device can still be named: only one in use now may be picked.
            if device.GetState()? != DEVICE_STATE_ACTIVE {
                return Err(E_INVALIDARG.into());
            }
            permit.check()?;
            return set_default(id);
        }
        let expected = match command {
            Command::MicMute(_) | Command::MicVolume(_) => targets.mic.as_ref(),
            _ => targets.output.as_ref(),
        };
        // A step acts on whatever is the default now, as the volume keys do.
        if !command.is_step() && expected != Some(&panel_data::device_id(&device)?) {
            return Err(E_INVALIDARG.into());
        }
        if let Command::AppVolume(pid, _) | Command::AppMute(pid, _) = command {
            let manager: IAudioSessionManager2 = device.Activate(CLSCTX_ALL, None)?;
            let sessions = manager.GetSessionEnumerator()?;
            let mut changed = false;
            let program = panel_data::program(*pid);
            for i in 0..sessions.GetCount()? {
                let session = sessions.GetSession(i)?;
                let one = session.cast::<IAudioSessionControl2>()?.GetProcessId()?;
                if panel_data::same_program((*pid, &program), (one, &panel_data::program(one))) {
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
            Command::Volume(v) | Command::MicVolume(v) => {
                endpoint.SetMasterVolumeLevelScalar(scale(*v), std::ptr::null())
            }
            Command::Mute(v) | Command::MicMute(v) => endpoint.SetMute(*v, std::ptr::null()),
            Command::VolumeStep(step) => {
                let (level, unmute) = stepped_volume(endpoint.GetMasterVolumeLevelScalar()?, *step);
                endpoint.SetMasterVolumeLevelScalar(level, std::ptr::null())?;
                if unmute {
                    endpoint.SetMute(false, std::ptr::null())?;
                }
                Ok(())
            }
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
            Command::Brightness(100),
            Command::VolumeStep(2),
            Command::BrightnessStep(-5),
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
                state.take(command.lane()).expect("job")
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
    fn waiting_steps_add_up() {
        use Command::*;
        let mut state = Queue::default();
        state.gate(true);
        for c in [
            VolumeStep(2),
            BrightnessStep(5),
            VolumeStep(2),
            BrightnessStep(-10),
        ] {
            assert!(state.push(c));
        }
        assert!(state.commands == [VolumeStep(4), BrightnessStep(-5)]);
        // A long scroll is clamped, never refused.
        for _ in 0..80 {
            assert!(state.push(VolumeStep(2)));
        }
        assert!(state.commands == [BrightnessStep(-5), VolumeStep(100)]);
        // A slider's absolute value overrides the steps still waiting.
        assert!(state.push(Volume(30)) && state.push(Brightness(40)));
        assert!(state.commands == [Volume(30), Brightness(40)]);
        // A step after it applies on top, in order.
        assert!(state.push(VolumeStep(2)));
        assert!(state.commands == [Volume(30), Brightness(40), VolumeStep(2)]);
    }
    #[test]
    fn a_step_moves_from_the_current_level_and_up_unmutes() {
        let near = |a: (f32, bool), b: (f32, bool)| (a.0 - b.0).abs() < 1e-6 && a.1 == b.1;
        assert!(near(stepped_volume(0.5, 2), (0.52, true)));
        assert!(near(stepped_volume(0.5, -2), (0.48, false)));
        assert!(near(stepped_volume(0.99, 4), (1., true)));
        assert!(near(stepped_volume(0.01, -4), (0., false)));
        assert_eq!(stepped_brightness(0.5, 5), 55);
        assert_eq!(stepped_brightness(0.98, 5), 100);
        assert_eq!(stepped_brightness(0.02, -5), 0);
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
        assert!(state.take(Lane::Fast).is_none());
        assert!(state.push(Command::Volume(70)));
        state.bind(state.targets.clone());
        assert!(state.take(Lane::Fast).is_some());
    }
    #[test]
    fn a_new_song_or_network_keeps_the_other_commands() {
        use Command::*;
        let song = |app: &str, title: &str| panel_data::Targets {
            output: Some("Speaker".into()),
            media: Some((app.into(), title.into())),
            ..Default::default()
        };
        let mut state = Queue::default();
        state.gate(true);
        state.bind(Arc::new(song("Player", "One")));
        let kept = [
            Volume(40),
            Toggle(super::Toggle::Airplane, true),
            ConnectWifi("fixture".into()),
            DisconnectWifi,
        ];
        for c in kept.clone() {
            assert!(state.push(c));
        }
        assert!(state.push(Media(super::Media::SeekMs(5))));
        let epoch = state.epoch;
        // A new song: only the seek aimed at the old one goes; work already running goes on.
        state.bind(Arc::new(song("Player", "Two")));
        assert!(state.commands.iter().eq(&kept));
        assert!(state.epoch == epoch, "Airplane would stop half way");
        // A new network: only the waiting disconnect goes, and its row is still answered.
        let mut next = song("Player", "Two");
        next.connected = Some("Other".into());
        state.bind(Arc::new(next.clone()));
        assert!(state.commands.iter().eq(&kept[..3]));
        assert!(state.dropped == [DisconnectWifi]);
        // A new output device: the volume meant for the old one goes, the switch stays.
        next.output = Some("Headset".into());
        state.bind(Arc::new(next));
        assert!(state.commands.iter().eq(&kept[1..3]));
        assert!(state.epoch == epoch);
        // A game starts: the volume and the switch just go, the row's click gets its answer.
        state.gate(false);
        assert!(state.dropped == [DisconnectWifi, ConnectWifi("fixture".into())]);
    }
    #[test]
    fn a_closed_player_is_opened_again_by_path_or_app_id() {
        use crate::desktop::dock::Identity;
        let running =
            |name: &str| (name == "Player.exe").then(|| r"D:\Apps\Player.exe".to_string());
        assert!(reopen("Player.exe", running) == Identity::Exe(r"D:\Apps\Player.exe".into()));
        assert!(reopen("Gone.exe", running) == Identity::App("Gone.exe".into()));
        assert!(reopen("Pub.Player_x!App", |_| None) == Identity::App("Pub.Player_x!App".into()));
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
        assert!(state.take(Lane::Fast).is_none())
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
        let mut all =
            |lane| -> Vec<_> { std::iter::from_fn(|| state.take(lane).map(|j| j.1)).collect() };
        assert!(all(Lane::Fast) == [Command::Volume(10), Command::Brightness(20)]);
        // A device that never answers holds up neither the Wi-Fi switch nor another row.
        assert!(all(Lane::Slow) == [Command::Wifi(true)]);
        assert!(
            all(Lane::Link)
                == [
                    Command::ConnectDevice("fixture".into()),
                    Command::PairDevice("nearby".into())
                ]
        );
        assert!(Command::DisconnectWifi.link() && !Command::Bluetooth(true).link());
    }
    #[test]
    fn a_slow_read_never_sends_an_older_list_after_a_newer_one() {
        let device = |on| panel_data::Item {
            id: "buds".into(),
            connected: on,
            ..Default::default()
        };
        let s = Shared::default();
        // Nothing can change the live list between its copy and the send.
        let held = || assert!(s.lists.try_lock().is_err());
        patch(&s, &held, 1, vec![device(true)]);
        s.update.lock().expect("update").take();
        let old = panel_data::Snapshot {
            devices: vec![device(false)],
            ..Default::default()
        };
        publish_read(&s, &held, old, Default::default(), vec![]);
        let sent = s.update.lock().expect("update").take().and_then(|u| u.data);
        assert!(sent.is_some_and(|d| d.devices[0].connected));
    }
    #[test]
    fn a_dropped_row_command_is_answered_and_runs_beside_the_slow_lane() {
        let worker = Worker::new(true, || {}).expect("worker");
        // Never sent to Windows: the bar was blocked while the click waited.
        {
            let mut q = worker.shared.queue.lock().expect("queue");
            assert!(q.push(Command::ConnectDevice("fixture".into())));
            q.gate(false);
        }
        assert!(!worker.submit(Command::DisconnectWifi), "blocked");
        let refresh = [worker.panel.clone(), worker.system.clone()];
        actions(&worker.shared, &|| {}, &refresh, Lane::Link);
        let done = worker.try_take().map(|u| u.done).unwrap_or_default();
        assert!(
            done == [(
                Command::ConnectDevice("fixture".into()),
                Err(Failure::Disabled)
            )]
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

#[test]
fn sound_device_commands_are_checked_and_queued() {
    assert!(Command::DefaultOutput("id".into()).valid());
    assert!(!Command::DefaultOutput(String::new()).valid());
    assert!(!Command::DefaultInput("a\0".into()).valid());
    assert!(!Command::MicVolume(101).valid());
    assert!(Command::MicVolume(40).replaces(&Command::MicVolume(10)));
    assert!(Command::DefaultOutput("b".into()).replaces(&Command::DefaultOutput("a".into())));
    assert!(Command::DefaultInput("b".into()).replaces(&Command::DefaultInput("a".into())));
    assert!(!Command::DefaultInput("b".into()).replaces(&Command::DefaultOutput("a".into())));
    assert!(Command::DefaultOutput("a".into()).is_default() && !Command::Volume(1).is_default());
    let mut queue = Queue::default();
    queue.gate(true);
    queue.bind(Arc::new(panel_data::Targets {
        mic: Some("one".into()),
        ..Default::default()
    }));
    assert!(queue.push(Command::MicVolume(10)));
    queue.bind(Arc::new(panel_data::Targets {
        mic: Some("two".into()),
        ..Default::default()
    }));
    assert!(
        queue.take(Lane::Fast).is_none(),
        "aimed at the old microphone"
    );
}

#[test]
fn display_and_studio_choices_are_checked_queued_and_read_back() {
    use crate::display::Change;
    let rate = Command::Display(Change::Rate(60));
    let warm = Command::Display(Change::Warmth(40));
    assert!(rate.valid() && warm.valid());
    assert!(!Command::Display(Change::Scale(180)).valid());
    assert!(Command::StudioLevel(0, 5).valid() && !Command::StudioLevel(0, 1 << 40).valid());
    assert!(rate.lane() == Lane::Slow && warm.lane() == Lane::Fast);
    assert!(rate.replaces(&Command::Display(Change::Rate(120))));
    assert!(!rate.replaces(&warm));
    // What actions() reads to ask Windows again.
    assert!(rate.reads_system() && warm.reads_system());
    assert!(!Command::Volume(1).reads_system());
    // A game or full screen holds them back like every switch.
    assert!(!over_fullscreen(&rate));
    assert_eq!(mode_args(2, None), ["--mode", "2"]);
    assert_eq!(mode_args(0, Some(1)), ["--mode", "0", "--gpu", "1"]);
    assert!(!set_power(0, Some(2)), "Ultimate needs a restart");
}
#[test]
fn a_skip_remembers_its_way_once() {
    skipping(Media::Previous);
    assert_eq!(take_skip(), Some(true));
    assert_eq!(take_skip(), None);
    skipping(Media::Previous);
    skipping(Media::Next);
    skipping(Media::Toggle);
    assert_eq!(take_skip(), Some(false));
}
