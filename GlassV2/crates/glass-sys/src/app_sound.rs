//! Sound per app: who plays, one app's volume and mute, and "only this app makes sound" (solo).
//! For Control Center's Sound page and the Dock, both in the shell's process: use it from no
//! other process, the list of our mutes on disk has one owner.
//!
//! One worker, only while someone listens or a mute of ours is still set. It sleeps on Windows'
//! own notifications. Only the peak meters are read on a timer ([`METER`]), and only while a
//! surface that shows activity is open ([`Watch::show_activity`]), an app has a running stream,
//! the screen is on and no game holds it.
//!
//! Windows remembers a mute after the app and the PC restart, so a forgotten one silences an app
//! for good. Each mute is therefore written down (as hashes) before it is made, and taken back by
//! [`Guard`] at the end, or by [`AppSound::restore_after_crash`] at the next start. An app that
//! has closed in between stays on the list and is unmuted when it is back.
//!
//! App keys and paths are for matching only: never log or store them (no type here is `Debug`).
use std::{
    collections::HashMap,
    path::PathBuf,
    sync::{Arc, Condvar, Mutex, MutexGuard, OnceLock, PoisonError, mpsc},
    time::{Duration, Instant},
};
use windows::{
    Win32::{
        Foundation::{PROPERTYKEY, S_OK},
        Media::Audio::{Endpoints::IAudioMeterInformation, *},
        System::Com::{CLSCTX_ALL, CoCreateInstance, CoTaskMemFree},
    },
    core::{BOOL, GUID, IUnknown, Interface, PCWSTR, PWSTR, Ref, Result, implement},
};

/// The shortest time between two peak reads: four a second.
pub const METER: Duration = Duration::from_millis(250);
/// About -60 dB: quieter is silence.
const LOUD: f32 = 0.001;
/// Silent reads in a row before an app counts as quiet, so a gap in speech does not flicker.
const HOLD: u8 = 4;
/// Reads tried again after Windows' audio service failed (1, 2, 4 ... s), then only on news.
const TRIES: u32 = 6;

/// One app: all sound sessions of one program (a browser's many are one app).
#[derive(Clone, Default, PartialEq)]
pub struct App {
    /// What the commands take. Good for this run of Glass only.
    pub key: String,
    pub pids: Vec<u32>,
    /// The exe, to find its Dock icon; empty when Windows does not tell.
    pub path: String,
    /// Heard right now. Always false while no [`Watch`] shows activity.
    pub playing: bool,
    /// 0 to 1: its loudest session.
    pub volume: f32,
    /// All its sessions are muted.
    pub muted: bool,
}
/// The default playback device's apps.
#[derive(Clone, Default, PartialEq)]
pub struct Snapshot {
    pub apps: Vec<App>,
    /// Windows' own sounds: never muted by solo.
    pub system: Option<App>,
    /// The key of the only app that may make sound.
    pub solo: Option<String>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    App,
    /// Windows' own sounds.
    System,
    /// Glass itself: listed, but solo leaves it alone, or a timer would end without a sound.
    Glass,
}
/// One sound session. `id` stays the same when the app restarts, `instance` does not; both are
/// hashes of what Windows calls them.
#[derive(Clone)]
pub struct Session {
    pub id: String,
    pub instance: String,
    pub app: String,
    pub pid: u32,
    pub path: String,
    pub kind: Kind,
    /// On the default playback device.
    pub default: bool,
    /// Its stream runs (it can still be silent).
    pub active: bool,
    pub volume: f32,
    pub muted: bool,
}
/// Everything that touches Windows' audio.
trait Backend {
    /// The sessions of all playback devices in use, without the ended ones. `rebind`: the
    /// devices changed.
    fn read(&mut self, rebind: bool) -> Result<Vec<Session>>;
    fn set_mute(&mut self, instance: &str, on: bool) -> bool;
    fn set_volume(&mut self, instance: &str, value: f32) -> bool;
    fn peak(&mut self, instance: &str) -> f32;
}
fn mark(text: &str) -> Option<String> {
    let key = crate::notifications::pause_key(text)?;
    key.strip_prefix("notify_pause_").map(String::from)
}

// ---- The mutes this module set.

#[derive(Clone, Copy, PartialEq, Eq)]
enum Why {
    Solo,
    /// Asked for this app itself.
    Hand,
    /// To be taken back as soon as its session is there.
    Owed,
}
#[derive(Clone)]
struct Entry {
    id: String,
    instance: String,
    why: Why,
    /// Seen muted since: found unmuted later, the owner did it himself.
    seen: bool,
}
impl Entry {
    /// Its session, or the same app's after a restart (it starts with the remembered mute).
    // shortcut: a second session of one app that the owner muted alone counts as ours if the
    // first one ended meanwhile; note every session's own state if that ever matters.
    fn owns(&self, live: &[Session]) -> Vec<usize> {
        let find = |same: &dyn Fn(&Session) -> bool| -> Vec<usize> {
            (0..live.len()).filter(|&i| same(&live[i])).collect()
        };
        let own = find(&|s| s.instance == self.instance);
        if own.is_empty() {
            find(&|s| s.id == self.id)
        } else {
            own
        }
    }
}
struct Ledger {
    /// None: nowhere (fakes).
    path: Option<PathBuf>,
    /// False until an existing file was read: no new mute before, it would overwrite the list.
    ready: bool,
    list: Vec<Entry>,
}
impl Ledger {
    fn new(path: Option<PathBuf>) -> Self {
        let mut new = Self {
            path,
            ready: false,
            list: vec![],
        };
        new.load();
        new
    }
    /// What an earlier run left is owed.
    fn load(&mut self) {
        let text = match &self.path {
            None => Ok(String::new()),
            Some(p) => std::fs::read_to_string(p),
        };
        let text = match text {
            Ok(text) => text,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => String::new(),
            // Not text at all: nothing in it can be used.
            Err(e) if e.kind() == std::io::ErrorKind::InvalidData => String::new(),
            Err(_) => return,
        };
        let hash = |s: &str| s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit());
        self.list = text
            .lines()
            .filter_map(|line| line.split_once(' '))
            .filter(|(id, instance)| hash(id) && hash(instance))
            .map(|(id, instance)| Entry {
                id: id.into(),
                instance: instance.into(),
                why: Why::Owed,
                seen: false,
            })
            .collect();
        self.ready = true;
    }
    fn save(&self) -> bool {
        use std::io::Write;
        let Some(path) = &self.path else { return true };
        if !self.ready {
            return false;
        }
        if self.list.is_empty() {
            return std::fs::remove_file(path).is_ok() || !path.exists();
        }
        let write = || -> std::io::Result<()> {
            if let Some(dir) = path.parent() {
                std::fs::create_dir_all(dir)?;
            }
            let tmp = path.with_extension("tmp");
            let mut file = std::fs::File::create(&tmp)?;
            for e in &self.list {
                writeln!(file, "{} {}", e.id, e.instance)?;
            }
            file.sync_all()?;
            drop(file);
            std::fs::rename(&tmp, path)
        };
        write().is_ok()
    }
}

// ---- The rules, on the worker.

enum Command {
    Mute(String, bool),
    Volume(String, f32),
    Solo(String),
    Unsolo,
    Restore(mpsc::Sender<bool>),
}
struct Core {
    backend: Box<dyn Backend>,
    ledger: Ledger,
    live: Vec<Session>,
    solo: Option<String>,
    /// Apps heard lately: silent reads left before they count as quiet.
    heard: HashMap<String, u8>,
}
impl Core {
    fn new(backend: Box<dyn Backend>, ledger: Ledger) -> Self {
        Self {
            backend,
            ledger,
            live: vec![],
            solo: None,
            heard: HashMap::new(),
        }
    }
    /// Something of ours is still set.
    fn busy(&self) -> bool {
        self.solo.is_some() || !self.ledger.list.is_empty()
    }
    fn sync(&mut self, rebind: bool) -> Result<()> {
        if !self.ledger.ready {
            self.ledger.load();
        }
        self.live = self.backend.read(rebind)?;
        let has = |key: &String| self.live.iter().any(|s| s.app == *key);
        if self.solo.as_ref().is_some_and(|key| !has(key)) {
            // Its app has closed: nobody would be left to make a sound, or to click it off.
            self.end_solo();
        }
        self.settle();
        Ok(())
    }
    /// Takes back what is owed and forgets the mutes the owner took back himself.
    fn settle(&mut self) {
        let before = self.ledger.list.len();
        let (live, backend) = (&mut self.live, &mut self.backend);
        self.ledger.list.retain_mut(|e| {
            let own = e.owns(live);
            if own.is_empty() {
                return true;
            }
            if e.why == Why::Owed {
                let mut left = false;
                for i in own {
                    if backend.set_mute(&live[i].instance, false) {
                        live[i].muted = false;
                    } else {
                        left = true;
                    }
                }
                return left;
            }
            let muted = own.iter().any(|&i| live[i].muted);
            let keep = muted || !e.seen;
            e.seen |= muted;
            keep
        });
        if self.ledger.list.len() != before {
            self.ledger.save();
        }
    }
    fn change(&mut self, from: Option<Why>, to: Why, app: Option<&str>) {
        let live = &self.live;
        for e in &mut self.ledger.list {
            if from.is_none_or(|w| w == e.why)
                && app.is_none_or(|a| e.owns(live).iter().any(|&i| live[i].app == a))
            {
                e.why = to;
            }
        }
    }
    /// Mutes sessions that are not muted; false (and nothing done) if it cannot be written down.
    fn silence(&mut self, which: impl Fn(&Session) -> bool, why: Why) -> bool {
        let old = self.ledger.list.len();
        let new = self.live.iter().filter(|s| !s.muted && which(s));
        self.ledger.list.extend(new.map(|s| Entry {
            id: s.id.clone(),
            instance: s.instance.clone(),
            why,
            seen: false,
        }));
        if self.ledger.list.len() == old {
            return true;
        }
        if !self.ledger.save() {
            self.ledger.list.truncate(old);
            return false;
        }
        let mut failed = false;
        for s in self.live.iter_mut().filter(|s| !s.muted && which(s)) {
            s.muted = self.backend.set_mute(&s.instance, true);
            if !s.muted {
                failed = true;
                self.ledger.list.retain(|e| e.instance != s.instance);
            }
        }
        if failed {
            self.ledger.save();
        }
        true
    }
    fn end_solo(&mut self) {
        self.solo = None;
        self.change(Some(Why::Solo), Why::Owed, None);
    }
    fn run(&mut self, command: Command) {
        match command {
            Command::Solo(key) => {
                // Never silence everyone for an app that is not there.
                let there = |s: &Session| s.app == key && s.kind == Kind::App;
                if !self.live.iter().any(there) {
                    return;
                }
                self.change(Some(Why::Solo), Why::Owed, Some(&key));
                self.settle();
                if self.silence(|s| s.kind == Kind::App && s.app != key, Why::Solo) {
                    self.solo = Some(key);
                } else {
                    self.end_solo();
                    self.settle();
                }
            }
            Command::Unsolo => {
                self.end_solo();
                self.settle();
            }
            Command::Mute(key, true) => {
                self.change(None, Why::Hand, Some(&key));
                self.silence(|s| s.app == key, Why::Hand);
            }
            Command::Mute(key, false) => {
                self.change(None, Why::Owed, Some(&key));
                self.settle();
                for s in self.live.iter_mut().filter(|s| s.muted && s.app == key) {
                    s.muted = !self.backend.set_mute(&s.instance, false);
                }
            }
            Command::Volume(key, value) => {
                for s in self.live.iter_mut().filter(|s| s.app == key) {
                    if self.backend.set_volume(&s.instance, value) {
                        s.volume = value;
                    }
                }
            }
            Command::Restore(done) => {
                self.solo = None;
                self.change(None, Why::Owed, None);
                self.settle();
                let live = &self.live;
                let left = self.ledger.list.iter().any(|e| !e.owns(live).is_empty());
                let _ = done.send(self.ledger.ready && !left);
            }
        }
    }
    fn streams(&self) -> impl Iterator<Item = &Session> {
        self.live.iter().filter(|s| s.default && s.active)
    }
    fn meter(&mut self) {
        let mut loud: HashMap<String, bool> = HashMap::new();
        for s in self.live.iter().filter(|s| s.default && s.active) {
            *loud.entry(s.app.clone()).or_default() |= self.backend.peak(&s.instance) > LOUD;
        }
        self.heard.retain(|app, left| {
            *left -= 1;
            *left > 0 && loud.contains_key(app)
        });
        let loud = loud.into_iter().filter(|l| l.1);
        self.heard.extend(loud.map(|l| (l.0, HOLD)));
    }
    fn snapshot(&self) -> Snapshot {
        let mut snap = Snapshot {
            solo: self.solo.clone(),
            ..Default::default()
        };
        for s in self.live.iter().filter(|s| s.default) {
            let app = if s.kind == Kind::System {
                snap.system.as_mut()
            } else {
                snap.apps.iter_mut().find(|a| a.key == s.app)
            };
            if let Some(a) = app {
                a.volume = a.volume.max(s.volume);
                a.muted &= s.muted;
                if !a.pids.contains(&s.pid) {
                    a.pids.push(s.pid);
                }
                continue;
            }
            let new = App {
                key: s.app.clone(),
                pids: vec![s.pid],
                path: s.path.clone(),
                playing: self.heard.contains_key(&s.app),
                volume: s.volume,
                muted: s.muted,
            };
            if s.kind == Kind::System {
                snap.system = Some(new);
            } else {
                snap.apps.push(new);
            }
        }
        snap
    }
}

// ---- The worker and its listeners.

type Wake = Arc<dyn Fn() + Send + Sync>;
struct Listener {
    id: u64,
    wake: Wake,
    activity: bool,
}
#[derive(Default)]
struct State {
    running: bool,
    /// Something changed: read the sessions again.
    dirty: bool,
    /// The devices did.
    rebind: bool,
    commands: Vec<Command>,
    listeners: Vec<Listener>,
    next: u64,
    latest: Option<Arc<Snapshot>>,
}
#[derive(Default)]
struct Job {
    dirty: bool,
    rebind: bool,
    commands: Vec<Command>,
    activity: bool,
}
type Open = Box<dyn Fn(&Arc<Hub>) -> Result<Box<dyn Backend>> + Send + Sync>;
struct Hub {
    state: Mutex<State>,
    bell: Condvar,
    path: Option<PathBuf>,
    open: Open,
    /// No timed read now: a game, a full-screen video, or nobody can see the screen.
    held: fn() -> bool,
}
impl Hub {
    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }
    /// All a Windows callback does.
    fn ring(&self, rebind: bool) {
        let mut s = self.state();
        s.dirty = true;
        s.rebind |= rebind;
        self.bell.notify_all();
    }
    fn left_over(&self) -> bool {
        self.path.as_ref().is_some_and(|p| p.exists())
    }
    fn start(self: &Arc<Self>, s: &mut State) {
        if !s.running {
            let hub = self.clone();
            s.running = std::thread::Builder::new()
                .name("glass-app-sound".into())
                .spawn(move || work(&hub))
                .is_ok();
            if !s.running {
                s.commands.clear();
            }
        }
        self.bell.notify_all();
    }
    /// Sleeps until there is work. None: nobody listens and nothing is owed, the worker ends.
    fn wait(&self, until: Option<Instant>, busy: bool) -> Option<Job> {
        let mut s = self.state();
        loop {
            if s.commands.is_empty() && s.listeners.is_empty() && !busy {
                let next = s.next;
                *s = State {
                    next,
                    ..Default::default()
                };
                return None;
            }
            let left = until.map(|t| t.saturating_duration_since(Instant::now()));
            if s.dirty || s.rebind || !s.commands.is_empty() || left == Some(Duration::ZERO) {
                return Some(Job {
                    dirty: std::mem::take(&mut s.dirty),
                    rebind: std::mem::take(&mut s.rebind),
                    commands: std::mem::take(&mut s.commands),
                    activity: s.listeners.iter().any(|l| l.activity),
                });
            }
            s = match left {
                None => self.bell.wait(s).unwrap_or_else(PoisonError::into_inner),
                Some(t) => {
                    let r = self.bell.wait_timeout(s, t);
                    r.unwrap_or_else(PoisonError::into_inner).0
                }
            };
        }
    }
    fn publish(&self, snap: Snapshot) {
        let mut s = self.state();
        if s.latest.as_deref() == Some(&snap) {
            return;
        }
        s.latest = Some(Arc::new(snap));
        let wakes: Vec<Wake> = s.listeners.iter().map(|l| l.wake.clone()).collect();
        drop(s);
        for wake in wakes {
            wake()
        }
    }
}
fn work(hub: &Arc<Hub>) {
    let Ok(backend) = (hub.open)(hub) else {
        // The list on disk stays for the next try.
        let mut s = hub.state();
        s.running = false;
        s.commands.clear();
        return;
    };
    let mut core = Core::new(backend, Ledger::new(hub.path.clone()));
    let own = hub.clone();
    // Back on: the meters may go on.
    let _screen = crate::screen::subscribe(move || own.ring(false));
    let (mut first, mut tries, mut metered) = (true, 0, None::<Instant>);
    let mut until = None;
    // (A list that cannot be read yet is worth a few more tries.)
    let busy = |core: &Core, tries| core.busy() || !core.ledger.ready && tries < TRIES;
    while let Some(job) = hub.wait(until, busy(&core, tries)) {
        let now = Instant::now();
        until = None;
        if first || tries > 0 || job.dirty || job.rebind || !job.commands.is_empty() {
            let rebind = first || job.rebind || tries > 0;
            first = false;
            let read = core.sync(rebind).or_else(|_| core.sync(true));
            if read.is_ok() && core.ledger.ready {
                tries = 0;
            } else if tries < TRIES {
                until = Some(now + Duration::from_secs(1 << tries));
                tries += 1;
            }
        }
        for command in job.commands {
            core.run(command);
        }
        if job.activity && core.streams().next().is_some() && !(hub.held)() {
            if metered.is_none_or(|t| now >= t + METER) {
                core.meter();
                metered = Some(now);
            }
            let next = metered.map(|t| t + METER);
            until = until.into_iter().chain(next).min();
        } else {
            core.heard.clear();
        }
        hub.publish(core.snapshot());
    }
}

// ---- What the surfaces use.

/// The sound of the apps. All calls return at once (the worker does the work) but
/// [`AppSound::restore_all`].
#[derive(Clone)]
pub struct AppSound(Arc<Hub>);
impl AppSound {
    /// The real one, for the shell's process. A test takes [`AppSound::fake`].
    pub fn shared() -> Self {
        static ONE: OnceLock<AppSound> = OnceLock::new();
        ONE.get_or_init(|| {
            let path = std::env::var_os("LOCALAPPDATA")
                .map(|d| PathBuf::from(d).join(r"GlassV2\Settings\glass-v2-app-sound.txt"));
            Self::with(
                path,
                Box::new(|hub| Ok(Box::new(Windows::new(hub)?))),
                || crate::screen::off() || crate::desktop::game_holds_screen(),
            )
        })
        .clone()
    }
    fn with(path: Option<PathBuf>, open: Open, held: fn() -> bool) -> Self {
        Self(Arc::new(Hub {
            state: Mutex::default(),
            bell: Condvar::new(),
            path,
            open,
            held,
        }))
    }
    /// A made-up set of sessions for tests: nothing of Windows is touched and nothing is written.
    pub fn fake(sessions: Vec<Session>) -> (Self, Fake) {
        let fake = Fake::new(sessions);
        (Self::on_fake(&fake, None), fake)
    }
    fn on_fake(fake: &Fake, path: Option<PathBuf>) -> Self {
        let own = fake.clone();
        let sound = Self::with(path, Box::new(move |_| Ok(Box::new(own.clone()))), || false);
        fake.world().hub = Arc::downgrade(&sound.0);
        sound
    }
    /// Listen: `wake` runs on the worker after each change (post a message, set an event);
    /// then read [`Watch::snapshot`]. Drop it when the surface closes.
    #[must_use]
    pub fn watch(&self, wake: impl Fn() + Send + Sync + 'static) -> Watch {
        let mut s = self.0.state();
        s.next += 1;
        let id = s.next;
        s.listeners.push(Listener {
            id,
            wake: Arc::new(wake),
            activity: false,
        });
        s.dirty = true;
        self.0.start(&mut s);
        Watch(self.0.clone(), id)
    }
    fn send(&self, command: Command) {
        let mut s = self.0.state();
        // A dragged slider: only its last place counts.
        if let (Command::Volume(new, _), Some(Command::Volume(old, _))) =
            (&command, s.commands.last())
            && new == old
        {
            s.commands.pop();
        }
        s.commands.push(command);
        self.0.start(&mut s);
    }
    /// Mutes or unmutes all sessions of one app. A mute lasts until it is taken back here or
    /// elsewhere, or until Glass ends.
    pub fn set_mute(&self, key: &str, on: bool) {
        self.send(Command::Mute(key.into(), on));
    }
    /// Sets all sessions of one app to `value` (0 to 1). Not undone when Glass ends.
    pub fn set_volume(&self, key: &str, value: f32) {
        if value.is_finite() {
            self.send(Command::Volume(key.into(), value.clamp(0., 1.)));
        }
    }
    /// Only this app makes sound: mutes the sessions of all other apps that are not muted yet.
    /// An app that starts to play later is not muted. Ends by itself when the app closes.
    /// [`Snapshot::solo`] says whether it is on (it stays off if the list cannot be saved).
    pub fn solo(&self, key: &str) {
        self.send(Command::Solo(key.into()));
    }
    /// Unmutes exactly what [`AppSound::solo`] muted.
    pub fn unsolo(&self) {
        if self.0.state().running {
            self.send(Command::Unsolo);
        }
    }
    /// Takes back every mute set here and waits for it (2 s at most). False: some app could not
    /// be unmuted; it is on the list for the next start. So is an app that is closed now.
    pub fn restore_all(&self) -> bool {
        if !self.0.state().running && !self.0.left_over() {
            return true;
        }
        let (done, ready) = mpsc::channel();
        self.send(Command::Restore(done));
        ready.recv_timeout(Duration::from_secs(2)).unwrap_or(false)
    }
    /// Once at the shell's start: takes back what a killed Glass left muted, without waiting (no
    /// thread when there is nothing). Keep the guard: its drop is [`AppSound::restore_all`].
    #[must_use]
    pub fn restore_after_crash(&self) -> Guard {
        if self.0.left_over() {
            let mut s = self.0.state();
            s.dirty = true;
            self.0.start(&mut s);
        }
        Guard(self.clone())
    }
}
/// Takes back every mute when it is dropped.
pub struct Guard(AppSound);
impl Drop for Guard {
    fn drop(&mut self) {
        self.0.restore_all();
    }
}
/// A listener; dropping it stops the calls.
pub struct Watch(Arc<Hub>, u64);
impl Watch {
    /// The newest state; None until the first read is done (`wake` tells).
    pub fn snapshot(&self) -> Option<Arc<Snapshot>> {
        self.0.state().latest.clone()
    }
    /// Whether [`App::playing`] is wanted: only while the surface that shows it is visible.
    pub fn show_activity(&self, on: bool) {
        let mut s = self.0.state();
        if let Some(l) = s.listeners.iter_mut().find(|l| l.id == self.1)
            && l.activity != on
        {
            l.activity = on;
            s.dirty = true;
            self.0.bell.notify_all();
        }
    }
}
impl Drop for Watch {
    fn drop(&mut self) {
        let mut s = self.0.state();
        s.listeners.retain(|l| l.id != self.1);
        s.dirty = true;
        self.0.bell.notify_all();
    }
}

// ---- The fake.

impl Session {
    /// For [`AppSound::fake`]: an unmuted, running session of the program at `path`; `pid` also
    /// tells its sessions apart.
    pub fn fake(pid: u32, path: &str) -> Self {
        Self {
            id: mark(path).unwrap_or_default(),
            instance: mark(&format!("{path}|{pid}")).unwrap_or_default(),
            app: path.to_ascii_lowercase(),
            pid,
            path: path.into(),
            kind: Kind::App,
            default: true,
            active: true,
            volume: 1.,
            muted: false,
        }
    }
}
/// What a fake Windows holds and counts.
pub struct World {
    pub sessions: Vec<Session>,
    /// The processes that are heard.
    pub loud: Vec<u32>,
    /// Session lists and peaks read so far.
    pub reads: usize,
    pub peaks: usize,
    /// Every change is refused.
    pub refuse: bool,
    hub: std::sync::Weak<Hub>,
}
#[derive(Clone)]
pub struct Fake(Arc<Mutex<World>>);
impl Fake {
    fn new(sessions: Vec<Session>) -> Self {
        Self(Arc::new(Mutex::new(World {
            sessions,
            loud: vec![],
            reads: 0,
            peaks: 0,
            refuse: false,
            hub: Default::default(),
        })))
    }
    pub fn world(&self) -> MutexGuard<'_, World> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }
    /// Changes the world, then tells as Windows does.
    pub fn change(&self, edit: impl FnOnce(&mut World)) {
        let mut world = self.world();
        edit(&mut world);
        let hub = world.hub.upgrade();
        drop(world);
        if let Some(hub) = hub {
            hub.ring(false);
        }
    }
    fn set(&self, instance: &str, edit: impl Fn(&mut Session)) -> bool {
        let mut world = self.world();
        if world.refuse {
            return false;
        }
        let mut found = world.sessions.iter_mut().filter(|s| s.instance == instance);
        found.next().map(edit).is_some()
    }
}
impl Backend for Fake {
    fn read(&mut self, _: bool) -> Result<Vec<Session>> {
        let mut world = self.world();
        world.reads += 1;
        Ok(world.sessions.clone())
    }
    fn set_mute(&mut self, instance: &str, on: bool) -> bool {
        self.set(instance, |s| s.muted = on)
    }
    fn set_volume(&mut self, instance: &str, value: f32) -> bool {
        self.set(instance, |s| s.volume = value)
    }
    fn peak(&mut self, instance: &str) -> f32 {
        let mut world = self.world();
        world.peaks += 1;
        let own = world.sessions.iter().find(|s| s.instance == instance);
        f32::from(own.is_some_and(|s| world.loud.contains(&s.pid)))
    }
}

// ---- Windows.

/// Windows' callbacks only ring the worker.
#[implement(IAudioSessionNotification, IAudioSessionEvents, IMMNotificationClient)]
struct Nudge(Arc<Hub>);
impl IAudioSessionNotification_Impl for Nudge_Impl {
    fn OnSessionCreated(&self, _: Ref<IAudioSessionControl>) -> Result<()> {
        self.0.ring(false);
        Ok(())
    }
}
impl IAudioSessionEvents_Impl for Nudge_Impl {
    fn OnDisplayNameChanged(&self, _: &PCWSTR, _: *const GUID) -> Result<()> {
        Ok(())
    }
    fn OnIconPathChanged(&self, _: &PCWSTR, _: *const GUID) -> Result<()> {
        Ok(())
    }
    fn OnSimpleVolumeChanged(&self, _: f32, _: BOOL, _: *const GUID) -> Result<()> {
        self.0.ring(false);
        Ok(())
    }
    fn OnChannelVolumeChanged(&self, _: u32, _: *const f32, _: u32, _: *const GUID) -> Result<()> {
        Ok(())
    }
    fn OnGroupingParamChanged(&self, _: *const GUID, _: *const GUID) -> Result<()> {
        Ok(())
    }
    fn OnStateChanged(&self, _: AudioSessionState) -> Result<()> {
        self.0.ring(false);
        Ok(())
    }
    fn OnSessionDisconnected(&self, _: AudioSessionDisconnectReason) -> Result<()> {
        // The device went, or Windows' audio service.
        self.0.ring(true);
        Ok(())
    }
}
impl IMMNotificationClient_Impl for Nudge_Impl {
    fn OnDeviceStateChanged(&self, _: &PCWSTR, _: DEVICE_STATE) -> Result<()> {
        self.0.ring(true);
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
            self.0.ring(true);
        }
        Ok(())
    }
    fn OnPropertyValueChanged(&self, _: &PCWSTR, _: &PROPERTYKEY) -> Result<()> {
        Ok(())
    }
}
struct Known {
    control: IAudioSessionControl,
    volume: ISimpleAudioVolume,
    meter: Option<IAudioMeterInformation>,
    session: Session,
}
struct Windows {
    nudge: IUnknown,
    devices: IMMDeviceEnumerator,
    /// Each playback device in use, and whether it is the default one.
    managers: Vec<(bool, IAudioSessionManager2)>,
    /// By instance hash.
    known: HashMap<String, Known>,
    /// Glass's own program.
    glass: String,
    // Last: COM ends after the objects above are gone.
    _com: crate::status::Worker,
}
/// Copies and frees a string Windows gave us.
fn take(text: PWSTR) -> Option<String> {
    // SAFETY: a CoTaskMem string this call owns, read once and freed once.
    unsafe {
        let own = text.to_string().ok();
        CoTaskMemFree(Some(text.0.cast()));
        own
    }
}
impl Windows {
    fn new(hub: &Arc<Hub>) -> Result<Self> {
        let com = crate::status::Worker::new()?;
        let nudge: IUnknown = Nudge(hub.clone()).into();
        // SAFETY: typed activation in the worker's own apartment; unregistered in Drop.
        let devices: IMMDeviceEnumerator = unsafe {
            let d: IMMDeviceEnumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)?;
            d.RegisterEndpointNotificationCallback(&nudge.cast::<IMMNotificationClient>()?)?;
            d
        };
        Ok(Self {
            nudge,
            devices,
            managers: vec![],
            known: HashMap::new(),
            glass: crate::panel_data::program(std::process::id()),
            _com: com,
        })
    }
    fn forget(&self, known: &Known) {
        if let Ok(events) = self.nudge.cast::<IAudioSessionEvents>() {
            // SAFETY: registered with this same callback in `read`.
            unsafe {
                let _ = known.control.UnregisterAudioSessionNotification(&events);
            }
        }
    }
    fn unbind(&mut self) {
        for (_, known) in std::mem::take(&mut self.known) {
            self.forget(&known);
        }
        if let Ok(notify) = self.nudge.cast::<IAudioSessionNotification>() {
            for (_, m) in self.managers.drain(..) {
                // SAFETY: registered with this same callback in `bind`.
                unsafe {
                    let _ = m.UnregisterSessionNotification(&notify);
                }
            }
        }
    }
    fn bind(&mut self) -> Result<()> {
        use crate::panel_data::device_id;
        self.unbind();
        let notify: IAudioSessionNotification = self.nudge.cast()?;
        // SAFETY: COM calls on the worker; no stream is opened, registrations end in `unbind`.
        unsafe {
            // (None: no playback device at all.)
            let default = self.devices.GetDefaultAudioEndpoint(eRender, eMultimedia);
            let default = default.and_then(|d| device_id(&d)).ok();
            let all = self
                .devices
                .EnumAudioEndpoints(eRender, DEVICE_STATE_ACTIVE)?;
            for i in 0..all.GetCount()? {
                let Ok(device) = all.Item(i) else { continue };
                let Ok(m) = device.Activate::<IAudioSessionManager2>(CLSCTX_ALL, None) else {
                    continue;
                };
                // (Windows sends session notifications only after one enumeration.)
                let _ = m.GetSessionEnumerator();
                if m.RegisterSessionNotification(&notify).is_ok() {
                    let own = default.is_some() && device_id(&device).ok() == default;
                    self.managers.push((own, m));
                }
            }
        }
        Ok(())
    }
    /// A session not seen before: who it is, and a listener on it.
    fn meet(&self, s: IAudioSessionControl, instance: &str, default: bool) -> Result<Known> {
        use crate::panel_data::{program, same_program};
        let s2: IAudioSessionControl2 = s.cast()?;
        // SAFETY: queries on a live session; the events are unregistered in `forget`.
        let (id, pid, system) = unsafe {
            s.RegisterAudioSessionNotification(&self.nudge.cast::<IAudioSessionEvents>()?)?;
            (
                take(s2.GetSessionIdentifier()?),
                s2.GetProcessId().unwrap_or_default(),
                s2.IsSystemSoundsSession() == S_OK,
            )
        };
        let own = program(pid);
        let kind = if system {
            Kind::System
        } else if same_program((std::process::id(), &self.glass), (pid, &own)) {
            Kind::Glass
        } else {
            Kind::App
        };
        let app = match kind {
            Kind::System => "system sounds".into(),
            _ if own.is_empty() => format!("pid {pid}"),
            _ => own.to_ascii_lowercase(),
        };
        Ok(Known {
            volume: s.cast()?,
            meter: s.cast().ok(),
            session: Session {
                id: id.and_then(|id| mark(&id)).unwrap_or_default(),
                instance: instance.into(),
                app,
                pid,
                path: crate::desktop::process_file(pid).unwrap_or_default(),
                kind,
                default,
                active: false,
                volume: 0.,
                muted: false,
            },
            control: s,
        })
    }
}
impl Backend for Windows {
    fn read(&mut self, rebind: bool) -> Result<Vec<Session>> {
        if rebind || self.managers.is_empty() {
            self.bind()?;
        }
        let mut found = vec![];
        for (default, m) in self.managers.clone() {
            // SAFETY: enumeration on the worker that owns these objects.
            unsafe {
                let list = m.GetSessionEnumerator()?;
                for i in 0..list.GetCount()? {
                    // One that ends while we look is skipped.
                    let mut read = || -> Result<Option<Session>> {
                        let s = list.GetSession(i)?;
                        let state = s.GetState()?;
                        let name = s
                            .cast::<IAudioSessionControl2>()?
                            .GetSessionInstanceIdentifier()?;
                        let Some(instance) = take(name).and_then(|n| mark(&n)) else {
                            return Ok(None);
                        };
                        if state == AudioSessionStateExpired {
                            return Ok(None);
                        }
                        if !self.known.contains_key(&instance) {
                            let new = self.meet(s, &instance, default)?;
                            self.known.insert(instance.clone(), new);
                        }
                        let Some(k) = self.known.get_mut(&instance) else {
                            return Ok(None);
                        };
                        k.session.active = state == AudioSessionStateActive;
                        k.session.volume = k.volume.GetMasterVolume()?.clamp(0., 1.);
                        k.session.muted = k.volume.GetMute()?.as_bool();
                        // Without its hash a mute could not be written down.
                        Ok((!k.session.id.is_empty()).then(|| k.session.clone()))
                    };
                    if let Ok(Some(session)) = read() {
                        found.push(session);
                    }
                }
            }
        }
        let gone: Vec<String> = self
            .known
            .keys()
            .filter(|k| !found.iter().any(|s| s.instance == **k))
            .cloned()
            .collect();
        for key in gone {
            if let Some(known) = self.known.remove(&key) {
                self.forget(&known);
            }
        }
        Ok(found)
    }
    fn set_mute(&mut self, instance: &str, on: bool) -> bool {
        self.known
            .get(instance)
            // SAFETY: a live session's own volume object, on its worker.
            .is_some_and(|k| unsafe { k.volume.SetMute(on, std::ptr::null()) }.is_ok())
    }
    fn set_volume(&mut self, instance: &str, value: f32) -> bool {
        self.known
            .get(instance)
            // SAFETY: as above; the value was checked to be 0 to 1.
            .is_some_and(|k| unsafe { k.volume.SetMasterVolume(value, std::ptr::null()) }.is_ok())
    }
    fn peak(&mut self, instance: &str) -> f32 {
        let meter = self.known.get(instance).and_then(|k| k.meter.as_ref());
        // SAFETY: reads one number from a live session's meter.
        meter.map_or(0., |m| unsafe { m.GetPeakValue() }.unwrap_or(0.))
    }
}
impl Drop for Windows {
    fn drop(&mut self) {
        self.unbind();
        if let Ok(client) = self.nudge.cast::<IMMNotificationClient>() {
            // SAFETY: registered in `new` with this client.
            unsafe {
                let _ = self.devices.UnregisterEndpointNotificationCallback(&client);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const WEB: &str = r"C:\x\Browser.exe";
    const SONG: &str = r"C:\x\song.exe";
    const CHAT: &str = r"C:\x\chat.exe";
    fn key(path: &str) -> String {
        path.to_ascii_lowercase()
    }
    /// Two browser sessions, a player and a chat the owner has muted himself, Windows' sounds and
    /// Glass.
    fn desk() -> Vec<Session> {
        let mut chat = Session::fake(4, CHAT);
        chat.muted = true;
        let mut system = Session::fake(5, "system sounds");
        system.kind = Kind::System;
        let mut glass = Session::fake(6, r"C:\x\glass.exe");
        glass.kind = Kind::Glass;
        vec![
            Session::fake(1, WEB),
            Session::fake(2, WEB),
            Session::fake(3, SONG),
            chat,
            system,
            glass,
        ]
    }
    fn core(fake: &Fake, path: Option<PathBuf>) -> Core {
        let mut core = Core::new(Box::new(fake.clone()), Ledger::new(path));
        core.sync(true).expect("fake");
        core
    }
    fn muted(fake: &Fake) -> Vec<u32> {
        let world = fake.world();
        world
            .sessions
            .iter()
            .filter(|s| s.muted)
            .map(|s| s.pid)
            .collect()
    }
    /// An own empty folder, removed at the end.
    struct Dir(PathBuf);
    impl Dir {
        fn new(name: &str) -> Self {
            let name = format!("glass-app-sound-{}-{name}", std::process::id());
            let dir = std::env::temp_dir().join(name);
            let _ = std::fs::remove_dir_all(&dir);
            Self(dir)
        }
        fn file(&self) -> PathBuf {
            self.0.join("list.txt")
        }
    }
    impl Drop for Dir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }
    fn until(what: &str, done: impl Fn() -> bool) {
        let end = Instant::now() + Duration::from_secs(5);
        while !done() {
            assert!(Instant::now() < end, "never: {what}");
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    #[test]
    fn a_browsers_sessions_are_one_app_and_system_sounds_stand_apart() {
        let mut desk = desk();
        desk[0].volume = 0.25;
        desk[1].volume = 0.5;
        desk[1].muted = true;
        let mut away = Session::fake(7, r"C:\x\away.exe");
        away.default = false;
        desk.push(away);
        let fake = Fake::new(desk);
        let mut core = core(&fake, None);
        let snap = core.snapshot();
        let web = &snap.apps[0];
        assert!(web.key == key(WEB) && web.path == WEB && web.pids == [1, 2]);
        assert!(web.volume == 0.5 && !web.muted, "one of the two is heard");
        assert_eq!(snap.apps.len(), 4, "not the one on another device");
        assert!(snap.system.is_some_and(|s| s.pids == [5]));

        core.run(Command::Mute(key(WEB), true));
        core.run(Command::Volume(key(WEB), 0.75));
        let web = core.snapshot().apps.remove(0);
        assert!(web.muted && web.volume == 0.75);
        assert_eq!(muted(&fake), [1, 2, 4]);
        core.run(Command::Mute(key(WEB), false));
        assert_eq!(muted(&fake), [4], "both back, no other touched");
        assert!(!core.busy());
    }

    #[test]
    fn solo_and_back_keeps_the_owners_own_mutes() {
        let fake = Fake::new(desk());
        let mut core = core(&fake, None);
        core.run(Command::Solo(key(WEB)));
        assert_eq!(muted(&fake), [3, 4], "never Windows' sounds, never Glass");
        assert!(core.snapshot().solo == Some(key(WEB)));
        // On to another app: the first goes silent, the second is back.
        core.run(Command::Solo(key(SONG)));
        assert_eq!(muted(&fake), [1, 2, 4]);
        core.run(Command::Unsolo);
        assert_eq!(muted(&fake), [4]);
        assert!(core.snapshot().solo.is_none() && !core.busy());
        // An app that is not there silences nobody.
        core.run(Command::Solo("gone".into()));
        assert_eq!(muted(&fake), [4]);
    }

    #[test]
    fn what_the_owner_does_during_solo_stays() {
        let fake = Fake::new(desk());
        let mut core = core(&fake, None);
        core.run(Command::Solo(key(WEB)));
        // He mutes one here: it outlives solo.
        core.run(Command::Mute(key(SONG), true));
        core.run(Command::Unsolo);
        assert_eq!(muted(&fake), [3, 4]);
        core.run(Command::Mute(key(SONG), false));
        // He unmutes one elsewhere, and later mutes it again: from then on it is his.
        core.run(Command::Solo(key(WEB)));
        core.sync(false).expect("fake");
        for on in [false, true] {
            fake.world().sessions[2].muted = on;
            core.sync(false).expect("fake");
        }
        core.run(Command::Unsolo);
        assert_eq!(muted(&fake), [3, 4]);
    }

    #[test]
    fn a_fresh_mute_not_yet_seen_is_never_forgotten() {
        let fake = Fake::new(desk());
        let mut core = core(&fake, None);
        core.run(Command::Solo(key(WEB)));
        // Windows still says "not muted" once.
        fake.world().sessions[2].muted = false;
        core.sync(false).expect("fake");
        fake.world().sessions[2].muted = true;
        core.run(Command::Unsolo);
        assert_eq!(muted(&fake), [4]);
    }

    #[test]
    fn solo_ends_with_its_app() {
        let fake = Fake::new(desk());
        let mut core = core(&fake, None);
        core.run(Command::Solo(key(SONG)));
        assert_eq!(muted(&fake), [1, 2, 4]);
        fake.world().sessions.retain(|s| s.pid != 3);
        core.sync(false).expect("fake");
        assert_eq!(muted(&fake), [4]);
        assert!(core.snapshot().solo.is_none());
    }

    #[test]
    fn an_app_that_closed_while_muted_is_unmuted_when_it_is_back() {
        let fake = Fake::new(desk());
        let mut core = core(&fake, None);
        core.run(Command::Solo(key(WEB)));
        let mut song = fake.world().sessions.remove(2);
        core.sync(false).expect("fake");
        core.run(Command::Unsolo);
        assert!(core.busy(), "still owed");
        // Windows starts it again with the mute it remembers.
        song.pid = 30;
        song.instance = mark("song again").expect("hash");
        fake.world().sessions.push(song);
        core.sync(false).expect("fake");
        assert_eq!(muted(&fake), [4]);
        assert!(!core.busy());
    }

    #[test]
    fn the_list_is_hashes_only_and_comes_back_whole() {
        let dir = Dir::new("round-trip");
        let fake = Fake::new(desk());
        let mut core = core(&fake, Some(dir.file()));
        core.run(Command::Solo(key(SONG)));
        let text = std::fs::read_to_string(dir.file()).expect("list");
        assert_eq!(text.lines().count(), 2);
        assert!(
            text.bytes()
                .all(|b| b.is_ascii_hexdigit() || b" \n".contains(&b))
        );
        // A damaged line costs only itself.
        std::fs::write(dir.file(), format!("half a line\n{text}zz zz\n")).expect("write");
        let again = Ledger::new(Some(dir.file()));
        assert_eq!(again.list.len(), 2);
        assert!(again.list.iter().all(|e| e.why == Why::Owed));
        core.run(Command::Unsolo);
        assert!(!dir.file().exists(), "nothing owed, no file");
    }

    #[test]
    fn no_mute_that_cannot_be_written_down() {
        let dir = Dir::new("no-disk");
        // A folder where the file should be: it can be neither read nor written.
        std::fs::create_dir_all(dir.file()).expect("dir");
        let fake = Fake::new(desk());
        let mut core = core(&fake, Some(dir.file()));
        core.run(Command::Solo(key(WEB)));
        core.run(Command::Mute(key(SONG), true));
        assert_eq!(muted(&fake), [4]);
        assert!(core.snapshot().solo.is_none());
    }

    #[test]
    fn a_refused_change_stays_on_the_list() {
        let fake = Fake::new(desk());
        let mut core = core(&fake, None);
        core.run(Command::Solo(key(WEB)));
        fake.world().refuse = true;
        let (done, ready) = mpsc::channel();
        core.run(Command::Restore(done));
        assert_eq!(ready.recv(), Ok(false));
        fake.world().refuse = false;
        core.sync(false).expect("fake");
        assert_eq!(muted(&fake), [4]);
    }

    #[test]
    fn the_next_start_takes_back_what_a_killed_glass_left() {
        let dir = Dir::new("crash");
        let fake = Fake::new(desk());
        {
            let mut core = core(&fake, Some(dir.file()));
            core.run(Command::Solo(key(WEB)));
            core.run(Command::Mute(key(WEB), true));
            assert_eq!(muted(&fake), [1, 2, 3, 4]);
            // Killed here: nothing is taken back.
        }
        let sound = AppSound::on_fake(&fake, Some(dir.file()));
        let guard = sound.restore_after_crash();
        until("restored", || muted(&fake) == [4] && !dir.file().exists());
        until("ended", || !sound.0.state().running);
        // And at a normal end the guard does it.
        sound.solo(&key(WEB));
        until("solo", || muted(&fake) == [3, 4]);
        drop(guard);
        assert_eq!(muted(&fake), [4]);
        assert!(!dir.file().exists());
    }

    #[test]
    fn nothing_runs_when_nobody_listens() {
        let (sound, fake) = AppSound::fake(desk());
        let guard = sound.restore_after_crash();
        sound.unsolo();
        assert!(sound.restore_all());
        assert!(!sound.0.state().running && fake.world().reads == 0);

        let (tell, told) = mpsc::channel();
        let watch = sound.watch(move || {
            let _ = tell.send(());
        });
        let wait = || told.recv_timeout(Duration::from_secs(5)).expect("wake");
        wait();
        assert!(watch.snapshot().is_some_and(|s| s.apps.len() == 4));
        // Open, but nothing changes: no read, no meter, no wake.
        std::thread::sleep(METER * 2);
        let reads = fake.world().reads;
        std::thread::sleep(METER * 2);
        assert!(fake.world().reads == reads && fake.world().peaks == 0);
        assert!(told.try_recv().is_err());
        // Windows tells of a change.
        fake.change(|w| w.sessions[2].volume = 0.5);
        wait();
        assert!(watch.snapshot().is_some_and(|s| s.apps[1].volume == 0.5));
        // Closed: the worker ends, and news reads nothing.
        drop(watch);
        until("ended", || !sound.0.state().running);
        let reads = fake.world().reads;
        fake.change(|_| ());
        std::thread::sleep(Duration::from_millis(50));
        assert_eq!(fake.world().reads, reads);
        drop(guard);
    }

    #[test]
    fn meters_run_only_while_shown_and_at_most_four_times_a_second() {
        let (sound, fake) = AppSound::fake(vec![Session::fake(3, SONG)]);
        fake.world().loud = vec![3];
        let watch = sound.watch(|| ());
        let playing = || watch.snapshot().is_some_and(|s| s.apps[0].playing);
        until("read", || watch.snapshot().is_some());
        assert!(!playing(), "not asked for");
        let start = Instant::now();
        watch.show_activity(true);
        until("heard", playing);
        // News in between does not make it read more often.
        while start.elapsed() < METER * 4 {
            fake.change(|_| ());
            std::thread::sleep(Duration::from_millis(5));
        }
        let peaks = fake.world().peaks;
        let most = start.elapsed().as_millis() / METER.as_millis() + 1;
        assert!(peaks >= 2 && peaks as u128 <= most, "{peaks} of {most}");
        // Its stream stops: no timer is left.
        fake.change(|w| w.sessions[0].active = false);
        until("quiet", || !playing());
        let peaks = fake.world().peaks;
        std::thread::sleep(METER * 2);
        assert_eq!(fake.world().peaks, peaks);
        // It plays again, but the surface is hidden.
        watch.show_activity(false);
        fake.change(|w| w.sessions[0].active = true);
        std::thread::sleep(METER * 2);
        assert!(fake.world().peaks == peaks && !playing());
    }

    #[test]
    fn a_game_or_a_dark_screen_stops_the_meters() {
        let fake = Fake::new(vec![Session::fake(3, SONG)]);
        fake.world().loud = vec![3];
        let own = fake.clone();
        let sound = AppSound::with(None, Box::new(move |_| Ok(Box::new(own.clone()))), || true);
        let watch = sound.watch(|| ());
        watch.show_activity(true);
        until("read", || watch.snapshot().is_some());
        std::thread::sleep(METER * 2);
        assert_eq!(fake.world().peaks, 0);
    }

    #[test]
    fn a_short_gap_is_not_silence() {
        let fake = Fake::new(vec![Session::fake(3, SONG)]);
        let mut core = core(&fake, None);
        fake.world().loud = vec![3];
        core.meter();
        fake.world().loud.clear();
        for _ in 1..HOLD {
            core.meter();
            assert!(core.snapshot().apps[0].playing);
        }
        core.meter();
        assert!(!core.snapshot().apps[0].playing);
    }

    #[test]
    #[ignore = "reads this PC's real sound sessions; changes nothing and prints only counts"]
    fn live_session_list() {
        assert!(!crate::desktop::game_holds_screen());
        // No list on disk, so nothing is ever taken back here either.
        let sound = AppSound::with(
            None,
            Box::new(|hub| Ok(Box::new(Windows::new(hub)?))),
            || false,
        );
        let watch = sound.watch(|| ());
        watch.show_activity(true);
        until("the real list", || watch.snapshot().is_some());
        std::thread::sleep(METER * 3);
        let snap = watch.snapshot().expect("list");
        let count = |f: &dyn Fn(&App) -> bool| snap.apps.iter().filter(|a| f(a)).count();
        eprintln!(
            "apps={} sessions' processes={} with a path={} playing={} muted={} system={}",
            snap.apps.len(),
            snap.apps.iter().map(|a| a.pids.len()).sum::<usize>(),
            count(&|a| !a.path.is_empty()),
            count(&|a| a.playing),
            count(&|a| a.muted),
            snap.system.is_some()
        );
        assert!(snap.apps.iter().all(|a| (0. ..=1.).contains(&a.volume)));
        drop(watch);
        until("ended", || !sound.0.state().running);
    }
}
