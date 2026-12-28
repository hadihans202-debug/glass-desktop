#![forbid(unsafe_code)]
mod actions;
mod away;
pub mod budget;
mod draw;
mod files;
pub mod folder;
mod menu;
mod motion;
mod popups;
mod progress;
mod sound;
use glass_core::dock::{Edge, Item, Key, Model};
use glass_sys::folder_look::{self, Look as Worn};
use glass_sys::{
    desktop::{
        Fullscreen, WindowEvents,
        dock::{Identity, Tracker},
    },
    pilot_data::{self, Image},
    preview, status,
};
use glass_ui::{Event, Host, Input, Kind, Motion, Node, Preset, Ui};
pub use popups::{lift, quick_look, text};
use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::{Mutex, PoisonError, mpsc},
    time::Duration,
};

use glass_ui::pacing::FrameClock as HoverClock;
fn needs_frame(follow: bool, flight: bool, fading: bool, event: Option<(usize, Event)>) -> bool {
    (follow || flight || fading)
        && matches!(
            event,
            None | Some((_, Event::Hover(_) | Event::Move(_) | Event::Drag(..)))
        )
}

#[test]
fn one_frame_gate_for_overlapping_effects() {
    for mask in 0..8 {
        let gate = |e| needs_frame(mask & 1 != 0, mask & 2 != 0, mask & 4 != 0, e);
        assert_eq!(gate(None), mask != 0);
        assert_eq!(gate(Some((0, Event::Hover(Some(1))))), mask != 0);
        assert!(!gate(Some((0, Event::Press(1)))));
        assert!(!gate(Some((0, Event::Release(1)))));
    }
}

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;
/// Names the Dock call that failed in `Logs\dock-sites.txt` (time, a fixed site name and the
/// HRESULT only, never data): the shell's own log shows just the code (live 0x8001010E).
fn at<E: Into<Box<dyn std::error::Error>>>(
    site: &'static str,
) -> impl FnOnce(E) -> Box<dyn std::error::Error> {
    move |e| {
        let e = e.into();
        let code = glass_sys::search::hresult(e.as_ref()).map_or(0, |c| c as u32);
        let now = preview::time();
        let line = format!(
            "{:02}:{:02}:{:02} {site} 0x{code:08X} shell={}\n",
            now.wHour,
            now.wMinute,
            now.wSecond,
            preview::in_shell()
        );
        if let Some(dir) = std::env::var_os("LOCALAPPDATA") {
            use std::io::Write;
            let path = PathBuf::from(dir).join(r"GlassV2\Logs\dock-sites.txt");
            // Kept small: a crash loop restarts at most once a minute.
            if path.metadata().map_or(0, |m| m.len()) < 64 * 1024
                && let Ok(mut f) = std::fs::OpenOptions::new()
                    .append(true)
                    .create(true)
                    .open(path)
            {
                let _ = f.write_all(line.as_bytes());
            }
        }
        e
    }
}
#[derive(Clone)]
struct Slot {
    id: usize,
    item: Item,
    image: Option<Image>,
    badge: u32,
    /// Calmed in ModePicker (or Task Manager's efficiency mode).
    calm: bool,
    downloading: bool,
    /// The download bar under the icon (progress.rs `bar_for`).
    bar: Option<Option<f32>>,
    /// Heard now, or muted (sound.rs).
    sound: sound::Mark,
    /// The colour and symbol its owner gave a folder, and which pick melts it now (0: none).
    look: Worn,
    turn: usize,
    name: String,
}
#[derive(Default)]
struct Cache {
    next: usize,
    ids: HashMap<Key, usize>,
    images: HashMap<Key, (Option<IconSource>, Image)>,
    names: HashMap<Key, (Option<IconSource>, String)>,
}
// One Chrome process can own several profiles. An EXE pin can therefore
// switch profile without changing PID when a browser window closes.
#[derive(Clone, PartialEq, Eq)]
struct IconSource(u32, Option<String>);
impl IconSource {
    fn of(w: &glass_sys::desktop::dock::AppWindow) -> Self {
        Self(w.pid, w.chrome_profile_id().map(str::to_owned))
    }
}
fn profile_label(source: Option<&IconSource>, display: Option<&str>) -> Option<String> {
    source?.1.as_ref()?;
    Some(display.unwrap_or("Google Chrome").to_owned())
}
/// The tooltip text. Shell names are looked up once per key on the worker thread.
fn title(key: &Key) -> String {
    use glass_core::dock::Fixed;
    match key {
        Key::Fixed(f) => match f {
            Fixed::Apps => "Apps",
            Fixed::Mission => "Mission Control",
            Fixed::Games => "Games",
            Fixed::Downloads => "Downloads",
            Fixed::Control => "Control Center",
            Fixed::Trash => "Trash",
        }
        .into(),
        Key::Folder(p) => Path::new(p)
            .file_name()
            .map_or_else(|| p.clone(), |n| n.to_string_lossy().into_owned()),
        Key::App(Identity::App(id)) if glass_sys::desktop::dock::is_chrome_profile(id) => {
            "Google Chrome".into()
        }
        Key::App(id) => glass_sys::desktop::dock::shell::display_name(id).unwrap_or_else(|| {
            let (Identity::App(v) | Identity::Exe(v)) = id;
            let stem = Path::new(v.split('!').next().unwrap_or(v))
                .file_stem()
                .map_or_else(|| v.clone(), |n| n.to_string_lossy().into_owned());
            let mut c = stem.chars();
            c.next()
                .map(|f| f.to_uppercase().chain(c).collect())
                .unwrap_or_default()
        }),
    }
}
fn app_art(id: &str) -> Option<Image> {
    glass_sys::desktop::dock::shell::app_icon(id)
        .or_else(|| pilot_data::app_icon(id).ok())
        .and_then(draw::crop)
}
fn file_art(path: &str) -> Option<Image> {
    glass_sys::desktop::dock::shell::icon(path)
        .or_else(|| pilot_data::icon(path).ok())
        .and_then(draw::crop)
}
// Some package icons are black stencil glyphs. Prefer the complete
// desktop artwork only when it has both dark ink and a light backing.
// A generic coloured EXE fallback must not replace real package art.
fn packaged_icon(id: &str, exe: &str) -> Option<Image> {
    let shell = app_art(id)?;
    let visible = |p: &&[u8; 4]| p[3] >= 128;
    if shell
        .pixels
        .as_chunks::<4>()
        .0
        .iter()
        .filter(visible)
        .any(|p| p[..3].iter().any(|v| *v > 48))
    {
        return Some(shell);
    }
    if let Some(alt) = file_art(exe) {
        let (mut dark, mut light, mut total) = (0, 0, 0);
        for p in alt.pixels.as_chunks::<4>().0.iter().filter(visible) {
            total += 1;
            if p[..3].iter().all(|v| *v <= 60) {
                dark += 1;
            }
            if p[..3].iter().all(|v| *v >= 190) {
                light += 1;
            }
        }
        if dark * 5 > total && light * 5 > total {
            return Some(alt);
        }
    }
    Some(shell)
}

impl Cache {
    fn slots(&mut self, items: Vec<Item>, badges: &HashMap<String, u32>) -> Vec<Slot> {
        self.ids.retain(|k, _| items.iter().any(|i| i.key == *k));
        self.names.retain(|k, _| self.ids.contains_key(k));
        // Drop only departed apps. Pins keep their artwork across close and reopen.
        self.images.retain(|k, _| self.ids.contains_key(k));
        items
            .into_iter()
            .map(|item| {
                let id = *self.ids.entry(item.key.clone()).or_insert_with(|| {
                    self.next += 16;
                    self.next
                });
                let path = match &item.key {
                    Key::App(Identity::Exe(p)) => Some(p.as_str()),
                    Key::App(Identity::App(a)) => Some(a.as_str()),
                    _ => None,
                };
                let window = item.windows.first();
                let pid = window.map(|w| w.pid);
                let origin = window.map(IconSource::of);
                let relaunch = std::cell::OnceCell::new();
                let profile = || relaunch.get_or_init(|| window?.chrome_profile()).as_ref();
                let package = std::cell::OnceCell::new();
                let package_id = || {
                    package
                        .get_or_init(|| glass_sys::app_names::app_id(pid?))
                        .as_deref()
                };
                let image = path.and_then(|p| {
                    // A pinned EXE may gain a package identity only once it opens.
                    // Keep grouping and launch keys intact. Resolve on this worker
                    // once per process, never in the animation loop.
                    if let Some((source, img)) = self.images.get(&item.key)
                        && (origin.is_none() || *source == origin)
                    {
                        return Some(img.clone());
                    }
                    let explicit = match &item.key {
                        Key::App(Identity::App(id)) => Some(id.as_str()),
                        _ => window.and_then(|w| w.aumid.as_deref()),
                    };
                    let img = profile()
                        .and_then(|(_, img)| img.clone())
                        .and_then(draw::crop)
                        .or_else(|| explicit.and_then(app_art))
                        .or_else(|| packaged_icon(package_id()?, &window?.path))
                        .or_else(|| {
                            let path = match &item.key {
                                Key::App(Identity::Exe(_)) => p,
                                _ => &window?.path,
                            };
                            file_art(path)
                        })?;
                    // Over capacity, still draw the icon without evicting all active apps.
                    if self.images.len() < 96 || self.images.contains_key(&item.key) {
                        self.images
                            .insert(item.key.clone(), (origin.clone(), img.clone()));
                    }
                    Some(img)
                });
                let badge = match &item.key {
                    Key::App(Identity::App(a)) => badges.get(a).copied(),
                    Key::App(_) => item
                        .windows
                        .iter()
                        .filter_map(|w| w.aumid.as_ref())
                        .find_map(|a| badges.get(&a.to_lowercase()).copied()),
                    _ => None,
                }
                .unwrap_or_default();
                // An EXE pin has no package identity until its first window opens.
                // Keep the resolved label when the last window goes away.
                let cached = self
                    .names
                    .entry(item.key.clone())
                    .or_insert_with(|| (None, String::new()));
                if cached.1.is_empty() || (origin.is_some() && cached.0 != origin) {
                    let friendly =
                        profile_label(origin.as_ref(), profile().map(|(name, _)| name.as_str()))
                            .or_else(|| match &item.key {
                                Key::App(Identity::Exe(_)) => window
                                    .and_then(|w| w.aumid.as_deref())
                                    .or_else(package_id)
                                    .and_then(glass_sys::app_names::of_app)
                                    .filter(|name| !name.trim().is_empty()),
                                _ => None,
                            });
                    *cached = (origin, friendly.unwrap_or_else(|| title(&item.key)));
                }
                let name = cached.1.clone();
                Slot {
                    id,
                    calm: item.windows.iter().any(|w| glass_sys::calm::is_calm(w.pid)),
                    item,
                    image,
                    badge,
                    downloading: false,
                    bar: None,
                    sound: sound::Mark::None,
                    look: Worn::default(),
                    turn: 0,
                    name,
                }
            })
            .collect()
    }
}
#[test]
fn chrome_profile_labels_and_badges_follow_a_shared_process() {
    let mut w = glass_sys::desktop::dock::AppWindow {
        id: 0,
        pid: 7,
        path: r"C:\Browser\chrome.exe".into(),
        aumid: Some("Chrome.UserData.Profile1".into()),
        minimized: false,
        foreground: false,
        tucked: false,
    };
    let one = IconSource::of(&w);
    assert_eq!(title(&Key::App(w.identity())), "Google Chrome");
    assert_eq!(
        profile_label(Some(&one), Some("Work - Chrome")).as_deref(),
        Some("Work - Chrome")
    );
    assert_eq!(
        profile_label(Some(&one), None).as_deref(),
        Some("Google Chrome")
    );
    w.aumid = Some("Chrome.UserData.Profile2".into());
    assert!(one != IconSource::of(&w));
    w.path = r"C:\Browser\other.exe".into();
    assert!(profile_label(Some(&IconSource::of(&w)), None).is_none());
}
#[test]
fn dock_cache_releases_departed_icons_without_churning_pins() {
    let mut cache = Cache::default();
    let pin = Item {
        key: Key::App(Identity::Exe("retained.exe".into())),
        pinned: true,
        windows: vec![],
    };
    let image = Image {
        width: 1,
        height: 1,
        pixels: vec![255u8; 4].into(),
    };
    cache.ids.insert(pin.key.clone(), 8);
    cache.names.insert(
        pin.key.clone(),
        (Some(IconSource(1, None)), "Pinned".into()),
    );
    cache
        .images
        .insert(pin.key.clone(), (Some(IconSource(1, None)), image.clone()));
    for n in 0..100 {
        let closed = Key::App(Identity::App(format!("departed-{n}")));
        cache.ids.insert(closed.clone(), 16);
        cache
            .images
            .insert(closed, (Some(IconSource(2, None)), image.clone()));
        let slots = cache.slots(vec![pin.clone()], &HashMap::new());
        assert_eq!(cache.images.len(), 1);
        assert!(std::sync::Arc::ptr_eq(
            &slots[0].image.as_ref().expect("active pin retained").pixels,
            &image.pixels
        ));
    }
    cache.slots(vec![], &HashMap::new());
    assert!(cache.images.is_empty());
}
fn same_slots(a: &[Slot], b: &[Slot]) -> bool {
    a.len() == b.len()
        && a.iter().zip(b).all(|(a, b)| {
            a.id == b.id
                && a.item.windows == b.item.windows
                && a.item.pinned == b.item.pinned
                && a.name == b.name
                && a.look == b.look
                && a.sound == b.sound
                && a.badge == b.badge
                && a.calm == b.calm
                && a.downloading == b.downloading
                // (how far it is only moves the fill)
                && a.bar.map(|f| f.is_some()) == b.bar.map(|f| f.is_some())
                && match (&a.image, &b.image) {
                    (Some(x), Some(y)) => std::sync::Arc::ptr_eq(&x.pixels, &y.pixels),
                    (None, None) => true,
                    _ => false,
                }
        })
}
/// Puts the folders' looks on, as saved now. `picked`: the tile that melts into its new one.
fn dress(slots: &mut [Slot], looks: &folder_look::Looks, picked: Option<usize>) {
    for s in slots {
        if let Some(id) = folder::identity(&s.item.key) {
            s.look = looks.of(&id);
        }
        if picked == Some(s.id) {
            s.turn += 1;
        }
    }
}
/// How long a redraw for a title change still waits; `sent`: the last request.
fn title_hold(sent: Option<std::time::Instant>, now: std::time::Instant, urgent: bool) -> Duration {
    match sent {
        Some(sent) if !urgent => TITLE_GAP.saturating_sub(now.saturating_duration_since(sent)),
        _ => Duration::ZERO,
    }
}
// shortcut: holds every window event, not only title changes (up to 250 ms late right after
// another); split the event counter if a late tile or dot is ever noticed.
const TITLE_GAP: Duration = Duration::from_millis(250);
/// How soon the pointer is looked at again; None: no need. Nobody can touch the Dock with the
/// screen off or locked. `covered`: by a window, or asked away; `waiting`: kept up for now, which
/// a pointer on it, a press and an open popup renew at every look; `moved`: since the last look.
fn pointer_poll(covered: bool, waiting: bool, moved: bool, screen_off: bool) -> Option<Duration> {
    if screen_off || !(covered || waiting) {
        None
    } else if waiting || moved {
        Some(away::POLL)
    } else {
        Some(away::REST)
    }
}
fn inside([x, y]: [i32; 2], [l, t, w, h]: [i32; 4]) -> bool {
    x >= l && x < l + w && y >= t && y < t + h
}
/// The pin an app id stands for: a full `.exe` path or an AppUserModelID, spelled as the saved
/// pins are (glass-core dock.rs). None for anything else: `|` or a line break would split the list.
fn pin_key(id: &str) -> Option<Key> {
    let id = id.trim().replace('/', "\\").to_lowercase();
    if id.is_empty() || id.contains(['|', '\r', '\n', '\0']) {
        None
    } else if id.ends_with(".exe") && id.contains('\\') {
        Some(Key::App(Identity::Exe(id)))
    } else {
        (!id.contains('\\')).then_some(Key::App(Identity::App(id)))
    }
}
/// The pin a folder stands for, spelled as the saved pins are. None: it would be read back as
/// something else (no `\`: an app id; a name in `.exe`: an app), or would split the list.
fn folder_key(path: &std::path::Path) -> Option<Key> {
    let mut id = path.to_str()?.replace('/', "\\").to_lowercase();
    // (`d:\` keeps its only one)
    while id.ends_with('\\') && id.matches('\\').count() > 1 {
        id.pop();
    }
    let good = id.contains('\\') && !id.ends_with(".exe") && !id.contains(['|', '\r', '\n', '\0']);
    good.then_some(Key::Folder(id))
}
type Asked = (Box<dyn Fn() + Send>, Vec<Key>);
/// The running Dock: how to wake it, and the apps it was asked to keep.
static ASKS: Mutex<Option<Asked>> = Mutex::new(None);
fn asks() -> std::sync::MutexGuard<'static, Option<Asked>> {
    ASKS.lock().unwrap_or_else(PoisonError::into_inner)
}
/// Open while the Dock runs.
struct Asks;
impl Asks {
    fn open(wake: impl Fn() + Send + 'static) -> Self {
        *asks() = Some((Box::new(wake), Vec::new()));
        Asks
    }
    fn take(&self) -> Vec<Key> {
        asks()
            .as_mut()
            .map_or_else(Vec::new, |a| std::mem::take(&mut a.1))
    }
}
impl Drop for Asks {
    fn drop(&mut self) {
        *asks() = None;
    }
}
/// "Keep in Dock" for another part of the shell (Spotlight, Apps): an `.exe` path or an
/// AppUserModelID. The Dock's own worker saves it. False: not a pinnable id, or no Dock runs.
/// shortcut: same process only (the shell); a stand-alone preview of another part gets false.
pub fn pin_app(id: &str) -> bool {
    let Some(key) = pin_key(id) else {
        return false;
    };
    let mut asks = asks();
    let Some((wake, asked)) = asks.as_mut() else {
        return false;
    };
    asked.push(key);
    wake();
    true
}
/// Keeps `key` at the end of the Dock; one already there stays where it is.
fn keep(model: &mut Model, settings: &mut glass_core::Settings, key: Key) -> std::io::Result<()> {
    if model.pins().contains(&key) {
        return Ok(());
    }
    model.pin(settings, key, usize::MAX)
}
/// How long after an unlock the Dock may still rise (it can be rebuilt behind the lock screen).
const RISE_WITHIN: Duration = Duration::from_secs(3);
/// What an unlock still owes the Dock. `shown`: its slid-away flag, None while there is no Dock
/// (or a game holds the screen). Some(true): rise now; Some(false): forget it; None: wait.
fn rise_due(shown: Option<bool>, screen_off: bool, waited: Duration) -> Option<bool> {
    if screen_off || waited > RISE_WITHIN {
        return Some(false);
    }
    shown.map(|away| !away)
}
/// Animations on, no Reduce motion, no game, and not on a low battery.
fn rise_allowed(motion: Motion, ac: Option<bool>, percent: Option<u8>) -> bool {
    !motion.instant && !motion.fade && !(ac == Some(false) && percent.is_some_and(|p| p <= 20))
}
/// Left to right: 30 ms a tile, the whole stagger at most 350 ms.
fn rise_delay(index: usize, count: usize) -> f32 {
    index as f32 * (350. / count.saturating_sub(1).max(1) as f32).min(30.)
}
#[test]
fn a_folder_pin_is_spelled_as_it_is_read_back() {
    let key = |p: &str| folder_key(std::path::Path::new(p));
    for (path, pin) in [
        (r"D:\", r"d:\"),
        ("C:/Test/Folder/", r"c:\test\folder"),
        (r"C:\Test", r"c:\test"),
    ] {
        assert!(
            matches!(key(path), Some(Key::Folder(p)) if p == pin),
            "{path}"
        );
    }
    for bad in [
        "",
        "folder",
        r"c:\a|b",
        "c:\\a\nb",
        r"c:\x.exe",
        r"c:\X.EXE\",
    ] {
        assert!(key(bad).is_none(), "{bad:?}");
    }
}
#[test]
fn another_part_pins_an_app_through_the_dock() -> std::io::Result<()> {
    assert!(
        matches!(pin_key(r"C:/Apps/One.EXE"), Some(Key::App(Identity::Exe(p))) if p == r"c:\apps\one.exe")
    );
    assert!(
        matches!(pin_key("Vendor.App!App"), Some(Key::App(Identity::App(a))) if a == "vendor.app!app")
    );
    for bad in ["", "  ", r"c:\folder", "a|b", "a\nb"] {
        assert!(pin_key(bad).is_none(), "{bad:?}");
    }
    assert!(!pin_app("Vendor.App!App"), "no Dock in this process");
    let waker = Asks::open(|| {});
    assert!(pin_app("Vendor.App!App"));
    assert!(!pin_app("a|b"));
    assert_eq!(waker.take().len(), 1);
    assert!(waker.take().is_empty());
    drop(waker);
    assert!(!pin_app("Vendor.App!App"), "the Dock left");

    let dir = std::env::temp_dir().join(format!("dock-pin-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir)?;
    let mut settings = glass_core::Settings::open(&dir, None)?;
    settings.set("dock_pins", r"c:\a.exe|c:\b.exe")?;
    let mut model = Model::load(&settings, None)?;
    keep(
        &mut model,
        &mut settings,
        pin_key(r"c:\new.exe").expect("key"),
    )?;
    keep(
        &mut model,
        &mut settings,
        pin_key(r"c:\a.exe").expect("key"),
    )?;
    assert_eq!(
        settings.get("dock_pins"),
        Some(r"::apps|c:\a.exe|c:\b.exe|c:\new.exe")
    );
    std::fs::remove_dir_all(&dir)
}
#[test]
fn icons_rise_once_after_an_unlock_and_only_when_seen() {
    let soon = Duration::from_millis(100);
    assert_eq!(rise_due(Some(false), false, soon), Some(true));
    assert_eq!(
        rise_due(None, false, soon),
        None,
        "a game or no Dock yet: wait"
    );
    assert_eq!(
        rise_due(None, false, RISE_WITHIN * 2),
        Some(false),
        "too late"
    );
    assert_eq!(rise_due(Some(false), false, RISE_WITHIN * 2), Some(false));
    assert_eq!(rise_due(Some(true), false, soon), Some(false), "slid away");
    assert_eq!(rise_due(Some(false), true, soon), Some(false), "dark again");

    let motion = |off: &str, windows, battery, game| {
        Motion::resolve(
            Preset::Default,
            "layout",
            |k| (k == off).then_some("0"),
            windows,
            battery,
            game,
        )
    };
    let on = motion("", true, false, false);
    assert!(rise_allowed(on, Some(true), Some(5)), "charging");
    assert!(
        rise_allowed(motion("", true, true, false), Some(false), Some(60)),
        "battery"
    );
    assert!(!rise_allowed(on, Some(false), Some(20)), "low battery");
    assert!(!rise_allowed(
        motion("anim", true, false, false),
        Some(true),
        None
    ));
    assert!(
        !rise_allowed(motion("", false, false, false), Some(true), None),
        "reduce motion"
    );
    assert!(
        !rise_allowed(motion("", true, false, true), Some(true), None),
        "game"
    );

    assert_eq!(rise_delay(0, 8), 0., "left first");
    assert!(rise_delay(1, 8) > 0. && rise_delay(7, 8) > rise_delay(6, 8));
    assert_eq!(rise_delay(1, 4), 30.);
    assert!(rise_delay(29, 30) <= 350.);
    assert_eq!(rise_delay(0, 1), 0.);
    // The loop asks these before it plays.
    let source = include_str!("lib.rs");
    let body = &source[source.find("fn run_once()").expect("loop")..];
    for call in [
        "rise_due(",
        "rise_allowed(",
        ".rise_icons(",
        "Asks::open(",
        "keep(&mut model",
    ] {
        assert!(body.contains(call), "{call}");
    }
}
/// What Settings can change about a running Dock.
#[derive(Clone, PartialEq)]
struct Look {
    size: u32,
    edge: Edge,
    magnify: bool,
    by_date: bool,
    file_drop: bool,
    wash: u32,
    frosted: bool,
}
impl Look {
    fn of(m: &Model) -> Self {
        Self {
            size: m.size,
            edge: m.edge,
            magnify: m.magnify,
            by_date: m.by_date,
            file_drop: m.file_drop,
            wash: m.wash,
            frosted: m.frosted,
        }
    }
}
/// The fixed tiles the shared (Settings) file wants shown.
fn shared_fixed(dir: Option<&Path>) -> Option<[bool; 6]> {
    let model = Model::load(&glass_core::Settings::open(dir?, None).ok()?, None).ok()?;
    Some(glass_core::dock::FIXED.map(|f| model.enabled(f)))
}
/// Tiles to flip: Settings moved them and the Dock does not show them that way yet.
fn flips(before: [bool; 6], now: [bool; 6], shown: [bool; 6]) -> Vec<usize> {
    (0..6)
        .filter(|&i| before[i] != now[i] && shown[i] != now[i])
        .collect()
}
/// Showing a window also raises it to the top, over a panel or Mission Control opened after
/// the Dock: a redraw shows it only when it is not on screen.
fn raises(away: bool, visible: bool) -> bool {
    !away && !visible
}
/// How long the old layout is still drawn after a new one (layout spring and icon exits).
const SETTLE: Duration = Duration::from_millis(700);
#[test]
fn nothing_rebuilds_the_dock_between_two_flight_frames() {
    let source = include_str!("lib.rs");
    let pass = &source[source.find("\nfn run_once()").expect("the loop")..];
    let gate = pass
        .find("calm = !actions.flying()")
        .expect("a flight holds rebuilds");
    let tint = pass
        .find("tint != glass_sys::tint::generation()")
        .expect("tint");
    let slots = pass.find("rx.try_recv()").expect("the worker's slots");
    assert!(gate < tint && tint < slots, "both wait for the flight");
    assert!(pass.contains("let fresh = if calm {") && pass.contains("if calm && !blocked"));
    // The live glass needs no refresh of a still picture.
    assert!(!source.contains(concat!("clear_", "lens")));
}
/// B148: a picker neither counts as full screen (the Dock was torn down for it) nor lets the
/// pass go on to slide, show or rebuild the Dock.
#[test]
fn a_picker_leaves_the_dock_alone() {
    let source = include_str!("lib.rs").replace("\r\n", "\n");
    assert!(!source.contains(concat!(".unwrap_or(blocked) ", "|| capture")));
    let from = &source[source
        .find(concat!("if capture ", "&& !blocked {"))
        .expect("the hold")..];
    let held = &from[..from.find("Input::wait_events").expect("its end")];
    for gone in ["scene = None", "slide(", "present(", "show_inactive"] {
        assert!(!held.contains(gone), "{gone}");
    }
    assert!(held.contains("under_picker("));
    // A window coming back is not stepped under it: its last steps read the screen.
    assert!(include_str!("actions.rs").contains(concat!("flight.restores() ", "||")));
}
#[test]
fn a_redraw_never_lifts_the_dock_over_what_opened_after_it() {
    assert!(raises(false, false), "coming onto the screen");
    assert!(
        !raises(false, true),
        "a panel or Mission Control opened since stays above"
    );
    assert!(!raises(true, false) && !raises(true, true));
    assert!(include_str!("lib.rs").contains(concat!("else if raises", "(away, host.visible())")));
}
#[test]
fn the_dock_window_takes_input_only_where_it_draws() -> Result<()> {
    let ui = Ui::new_proof()?;
    let slots = Cache::default().slots(
        glass_core::dock::FIXED
            .into_iter()
            .map(|f| Item {
                key: Key::Fixed(f),
                pinned: true,
                windows: vec![],
            })
            .collect(),
        &HashMap::new(),
    );
    let style = (48, glass_ui::Material::default(), 0x182233);
    let motion = Motion::resolve(Preset::Default, "layout", |_| None, true, false, false);
    let fewer = slots[..4].to_vec();
    let scene = Scene::present(&ui, None, slots, style, Edge::Bottom, motion, true)?;
    let [_, y, w, h] = scene.clipped;
    assert!(
        w < scene.extent[0] && h < scene.extent[1] && y > 0,
        "{:?}",
        scene.clipped
    );
    // Fewer icons: the wider plate is still on its way there, so it stays drawn whole.
    let next = Scene::present(&ui, Some(scene), fewer, style, Edge::Bottom, motion, true)?;
    assert!(
        next.settle.is_some() && next.clipped[2] == w,
        "{:?}",
        next.clipped
    );
    // Letting go of a dragged tile: the region was lifted, the old plate still flies.
    let mut dragged = next;
    dragged.clipped = [0; 4];
    let dropped = dragged.slots[..3].to_vec();
    let next = Scene::present(
        &ui,
        Some(dragged),
        dropped,
        style,
        Edge::Bottom,
        motion,
        true,
    )?;
    assert!(next.settle.is_some(), "{:?}", next.clipped);
    assert!(!next.host.visible());
    Ok(())
}
/// The pointer resting just above a magnified Dock is off it: no empty strip holds it there.
#[test]
fn a_magnified_dock_takes_no_more_than_its_plate() -> Result<()> {
    let ui = Ui::new_proof()?;
    let slots = Cache::default().slots(
        glass_core::dock::FIXED
            .into_iter()
            .map(|f| Item {
                key: Key::Fixed(f),
                pinned: true,
                windows: vec![],
            })
            .collect(),
        &HashMap::new(),
    );
    let style = (48, glass_ui::Material::default(), 0x182233);
    let mut motion = Motion::resolve(Preset::Default, "layout", |_| None, true, false, false);
    motion.instant = true;
    let mut s = Scene::present(&ui, None, slots, style, Edge::Bottom, motion, true)?;
    s.fx.sweep = Some(s.centers[1]);
    s.tick(motion, true, Edge::Bottom)?;
    let top = s.areas.iter().map(|a| a.1[1]).min().ok_or("areas")?;
    assert!(s.fx.magnified(), "the wave is up");
    assert_eq!(
        s.clipped[1],
        top - 2,
        "only the rim's smoothing above the plate"
    );
    // What is in the window but on no tile answers too, as nothing: the hover ends there.
    let mut hits = s.spots();
    assert_eq!(hits.pop(), Some((usize::MAX, s.clipped)));
    assert_eq!(hits.split_off(1), s.areas);
    Ok(())
}
/// Many apps gone at once (another desktop, a quit): the wide Dock of before still shrinks
/// inside the small window, and nothing fails.
#[test]
fn a_dock_that_loses_most_tiles_at_once_stays() -> Result<()> {
    let ui = Ui::new_proof()?;
    let apps = |n: usize| {
        let item = |i| Item {
            key: Key::App(Identity::Exe(format!(r"c:\test\{i}.exe"))),
            pinned: true,
            windows: vec![],
        };
        Cache::default().slots((0..n).map(item).collect(), &HashMap::new())
    };
    let style = (48, glass_ui::Material::default(), 0x182233);
    let motion = Motion::resolve(Preset::Default, "layout", |_| None, true, false, false);
    for edge in [Edge::Bottom, Edge::Left, Edge::Right] {
        let wide = Scene::present(&ui, None, apps(9), style, edge, motion, true)?;
        let small = Scene::present(&ui, Some(wide), apps(2), style, edge, motion, true)?;
        assert_eq!(small.slots.len(), 2);
    }
    Ok(())
}
#[test]
fn title_changes_redraw_at_once_then_every_quarter_second() {
    let now = std::time::Instant::now();
    let ms = Duration::from_millis;
    assert_eq!(
        title_hold(None, now, false),
        Duration::ZERO,
        "first at once"
    );
    assert_eq!(title_hold(Some(now), now + ms(100), false), ms(150));
    assert_eq!(title_hold(Some(now), now + ms(250), false), Duration::ZERO);
    assert_eq!(
        title_hold(Some(now), now, true),
        Duration::ZERO,
        "a badge or the front"
    );
}
#[test]
fn no_pointer_poll_with_the_screen_off() {
    assert_eq!(pointer_poll(true, true, true, true), None);
    assert_eq!(
        pointer_poll(false, false, true, false),
        None,
        "bare desktop"
    );
    assert_eq!(
        pointer_poll(false, true, false, false),
        Some(away::POLL),
        "kept up"
    );
    assert_eq!(pointer_poll(true, false, true, false), Some(away::POLL));
    assert_eq!(
        pointer_poll(true, false, false, false),
        Some(away::REST),
        "the mouse wakes it"
    );
}
#[test]
fn a_dock_under_a_resting_pointer_keeps_its_grace() {
    let screen = [0, 0, 1920, 1080];
    let spot = [700, 900, 520, 80];
    let t0 = std::time::Instant::now();
    let mut a = away::Away::default();
    // One look: what the Dock does, and how soon it looks again.
    let mut look = |at, pointer| {
        let now = t0 + Duration::from_millis(at);
        let step = a.step(now, true, pointer, [spot, screen], Edge::Bottom, false);
        (step, pointer_poll(true, a.waiting(now), false, false))
    };
    let (on, off) = ([960, 950], [960, 500]);
    let (poll, rest) = (Some(away::POLL), Some(away::REST));
    assert_eq!(look(0, on), (None, poll));
    assert_eq!(look(5000, on), (None, poll), "resting on it: no long wait");
    assert_eq!(look(5100, off), (None, poll), "left: its 0.8 s run");
    assert_eq!(look(5900, off), (Some(true), rest), "then away, and asleep");
    assert_eq!(look(6900, off), (None, rest));
    assert_eq!(look(7000, [960, 1079]), (Some(false), poll), "the edge");
}
#[test]
fn an_app_that_hides_the_dock_only_slides_it_away() {
    let source = include_str!("lib.rs");
    let pass = &source[source.find("\nfn run_once()").expect("the loop")..];
    // Kept out of `covered`, which also says what lies behind the plate and its rim.
    assert!(pass.contains("let away = covered || glass_sys::tint::app_hidden();"));
    assert!(pass.contains("aw.step(now, away, pointer,"));
    assert!(pass.contains("pointer_poll(away, aw.waiting(now),"));
    assert_eq!(pass.matches(concat!("app_", "hidden()")).count(), 1);
    // The wake goes with the scene (a game drops it) and with the need.
    assert!(pass.contains("mouse.disarm();"));
}
#[test]
fn an_apps_glass_changes_the_dock_plate_and_no_menu_of_it() {
    use glass_sys::tint::{AppLook, Surface, draw_as, look_of, set_app_look, thread_level};
    let was = draw_as(Some(Surface::Dock));
    let before = glass_sys::tint::generation();
    set_app_look(AppLook::Clear);
    assert_eq!(thread_level(), Some(0));
    assert!(
        glass_sys::tint::generation() != before,
        "the running Dock draws its plate again"
    );
    set_app_look(AppLook::Solid);
    assert_eq!(thread_level(), Some(100));
    draw_as(Some(Surface::Menus));
    assert_eq!(look_of(Some(Surface::Menus)), glass_sys::tint::liquid());
    assert_eq!(thread_level(), Some(100 - glass_sys::tint::liquid()));
    set_app_look(AppLook::Same);
    draw_as(was);
}
#[test]
fn settings_changes_reach_the_running_dock() -> std::io::Result<()> {
    let dir = std::env::temp_dir().join(format!("dock-look-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir)?;
    let mut shared = glass_core::Settings::open(&dir, None)?;
    shared.set("dock_fixed_games", "0")?;
    let was = shared_fixed(Some(&dir)).expect("shared");
    assert!(was[0] && !was[2]);
    shared.set("dock_fixed_games", "1")?;
    let now = shared_fixed(Some(&dir)).expect("shared");
    assert_eq!(flips(was, now, was), [2]);
    assert!(flips(was, now, now).is_empty(), "already shown so");
    assert!(flips(now, now, was).is_empty(), "Settings did not move it");
    drop(shared);
    std::fs::remove_dir_all(&dir)
}
#[test]
fn keep_in_dock_redraws_the_tile() {
    let item = Item {
        key: Key::App(Identity::Exe(r"c:\test\one.exe".into())),
        pinned: false,
        windows: vec![],
    };
    let slots = Cache::default().slots(vec![item], &HashMap::new());
    let mut pinned = slots.clone();
    pinned[0].item.pinned = true;
    assert!(!same_slots(&slots, &pinned));
}
/// The Dock's settings as saved now.
fn reread(dir: &Path, shared: Option<&Path>) -> Option<Model> {
    glass_core::Settings::open(dir, None)
        .and_then(|s| Model::load(&s, shared.filter(|p| p.is_file())))
        .ok()
}
#[test]
fn a_dock_motion_switch_is_read_again() -> std::io::Result<()> {
    // A folder of its own: a process id comes back, and a folder that Windows still deletes
    // refuses the next run.
    let stamp = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH);
    let stamp = stamp.unwrap_or_default().as_nanos();
    let dir = std::env::temp_dir().join(format!("dock-motion-{}-{stamp}", std::process::id()));
    std::fs::create_dir_all(&dir)?;
    let mut own = glass_core::Settings::open(&dir, None)?;
    own.set("anim_dock_launch", "1")?;
    let prefs = |dir: &Path| reread(dir, None).map(|m| m.motion);
    let was = prefs(&dir);
    own.set("anim_dock_launch", "0")?;
    let now = prefs(&dir).expect("readable");
    assert!(was.as_ref() != Some(&now));
    assert_eq!(now["anim_dock_launch"], "0");
    drop(own);
    std::fs::remove_dir_all(&dir)
}
/// One motion per Dock switch on the Animations page; `layout` times everything else.
#[derive(Clone, Copy)]
struct Motions {
    layout: Motion,
    magnify: Motion,
    launch: Motion,
    minimize: Motion,
    squash: Motion,
    dive: Motion,
    bell: Motion,
    download: Motion,
    progress: Motion,
    trash: Motion,
    colour: Motion,
}
impl Motions {
    fn of(read: impl Fn(&str) -> Motion) -> Self {
        Self {
            layout: read("layout"),
            magnify: read("dock_magnify"),
            launch: read("dock_launch"),
            minimize: read("minimize"),
            squash: read("dock_squash"),
            dive: read("minimize_dive"),
            bell: read("bell"),
            download: read("download"),
            progress: read("dock_progress"),
            trash: read("trash"),
            colour: read("glass_colour"),
        }
    }
    /// The genie flight needs the Dock moving and "Minimise window" on.
    fn genie(&self) -> bool {
        !self.layout.fade && !self.layout.instant && !self.minimize.instant
    }
    /// The flight as V1's dive, turned for the Dock's side (-1 left, 0 bottom, 1 right);
    /// None keeps the plain genie.
    fn dive(&self, edge: Edge) -> Option<i32> {
        (self.genie() && self.dive.live).then_some(match edge {
            Edge::Bottom => 0,
            Edge::Left => -1,
            Edge::Right => 1,
        })
    }
}
/// Every switch alike (tests and proofs).
impl From<Motion> for Motions {
    fn from(m: Motion) -> Self {
        Self {
            layout: m,
            magnify: m,
            launch: m,
            minimize: m,
            squash: m,
            dive: m,
            bell: m,
            download: m,
            progress: m,
            trash: m,
            colour: m,
        }
    }
}
struct Scene<'a> {
    /// Files dragged over it (declared first: the window's hook goes before the window).
    drops: Option<files::Hold>,
    files: std::rc::Rc<files::Files>,
    /// The app tile lit by such a drag.
    lit: Option<usize>,
    /// Slid away (or sliding) because a window covers it; `leaving` hides it once out.
    away: bool,
    leaving: Option<glass_ui::Done>,
    host: Host<'a>,
    input: Input,
    keys: Vec<usize>,
    /// All that answers the pointer: the tiles, and the dividers (`draw::SPLIT`).
    hits: Vec<usize>,
    slots: Vec<Slot>,
    targets: HashMap<usize, [i32; 4]>,
    animate: bool,
    /// Set while "Minimise dive" is live: the flight takes V1's path (`Motions::dive`).
    dive: Option<i32>,
    size: f32,
    /// How far icons magnify now, as a share of `size` (0 with magnification off).
    grow: f32,
    areas: Vec<(usize, [u32; 4])>,
    span: u32,
    /// Unmagnified tile centres along the dock and the slot pitch, in DIP.
    centers: Vec<f32>,
    pitch: f32,
    /// Physical screen origin of the dock window.
    origin: [i32; 2],
    /// The window's content size in DIP, its edge and the empty strip under the tiles.
    extent: [u32; 2],
    edge: Edge,
    foot: u32,
    /// The window region in use; the earlier one still drawn.
    clipped: [u32; 4],
    /// The scale the region was made at (a DPI change moves it in pixels).
    clip_scale: f32,
    settle: Option<([u32; 4], std::time::Instant)>,
    fx: motion::MotionState,
    /// The slots whose download segment slides now (`slide_bars`).
    sliding: Vec<usize>,
    /// What the plate's rim shows (`Host::backing`); None: asked again.
    rim: Option<bool>,
    /// The glass plate at rest, in the window (DIP).
    plate: [u32; 4],
    /// The opacity it rests at now (`glass_sys::rest`); 1 again after each slide.
    dim: f32,
    /// When it last came in.
    came: std::time::Instant,
}
thread_local! {
    /// OLED care: how far the Dock stands from its place, along its screen edge (px).
    static SHIFT: std::cell::Cell<i32> = const { std::cell::Cell::new(0) };
}
/// `origin` moved by the OLED step: along the edge only, so no dead row opens under the icons.
fn shifted(mut origin: [i32; 2], edge: Edge, by: i32) -> [i32; 2] {
    origin[usize::from(edge != Edge::Bottom)] += by;
    origin
}
/// How bright the Dock is while nobody uses it.
fn dimmed(level: glass_sys::rest::Level) -> f32 {
    use glass_sys::rest::Level;
    match level {
        Level::Awake => 1.,
        Level::Still => 0.70,
        Level::Idle => 0.55,
    }
}
/// An entrance owns the opacity until well after it has landed.
const LANDED: Duration = Duration::from_secs(1);
/// `called`: something covers its place, so only the pointer has it out: full strength,
/// until nobody has been there for the whole idle time.
fn rest_opacity(level: glass_sys::rest::Level, called: bool, since: Duration) -> f32 {
    use glass_sys::rest::{IDLE, Level};
    if since < LANDED || (called && (level != Level::Idle || since < IDLE)) {
        1.
    } else {
        dimmed(level)
    }
}
/// The desktop no longer lands snow on the Dock once its loop has ended.
struct NoPlate;
impl Drop for NoPlate {
    fn drop(&mut self) {
        glass_sys::desktop::set_dock_plate(None);
    }
}
impl<'a> Scene<'a> {
    /// Eases to the brightness of the rest level: slowly into rest, at once out of it.
    fn dim(&mut self, to: f32, motion: Motion) -> Result<()> {
        // (a slide owns the same opacity)
        if self.dim == to || self.away || self.leaving.is_some() {
            return Ok(());
        }
        let (ms, curve) = if to < self.dim {
            (900., glass_ui::Curve::Standard)
        } else {
            (180., glass_ui::Curve::Out)
        };
        (self.host).ease(draw::ROOT, "Opacity", to, ms, curve, motion)?;
        self.dim = to;
        Ok(())
    }
    /// Where the plate stands on the screen, for what lands on it; None while it is away.
    fn stands(&self) -> Option<glass_sys::desktop::DockPlate> {
        let [x, y, w, h] = self.plate;
        let scale = self.host.scale();
        let at = |i: usize, v: u32| self.origin[i] + (v as f32 * scale).round() as i32;
        (!self.away).then(|| glass_sys::desktop::DockPlate {
            rect: [at(0, x), at(1, y), at(0, x + w), at(1, y + h)],
            pointer: self.fx.hover.is_some(),
        })
    }
    /// The middle of icon `i` at rest, in DIPs from the start of the screen along the Dock.
    fn middle(&self, i: usize) -> u32 {
        let axis = usize::from(self.edge != Edge::Bottom);
        (self.origin[axis] as f32 / self.host.scale() + self.centers[i]).round() as u32
    }
    /// The middle of tile `id` as the wave has it now, in DIPs from the start of the screen.
    fn center(&self, id: usize) -> Option<f32> {
        let axis = usize::from(self.edge != Edge::Bottom);
        let i = self.keys.iter().position(|k| *k == id)?;
        let moved = self.host.layer(id + 2).ok()?.Offset().ok()?;
        let moved = [moved.X, moved.Y][axis];
        Some((self.origin[axis] as f32 + moved) / self.host.scale() + self.centers[i])
    }
    /// While nobody sees it, the plate gets what it will slide back onto: the screen's own picture
    /// over a window (read as it is shown), the wallpaper over the bare desktop. Else it would
    /// change tint on screen.
    fn over_window(&mut self, covered: bool) -> Result<()> {
        if self.rim != Some(!covered) && self.host.backing(!covered)? {
            self.rim = Some(!covered);
        }
        Ok(())
    }
    /// Where a window must be to cover the Dock (physical px).
    fn spot(&self) -> Option<[i32; 4]> {
        away::spot(
            self.targets.values().copied(),
            (12. * self.host.scale()) as i32,
        )
    }
    /// What answers the pointer, first match first, for hover, click and right-click alike: the
    /// strip round each divider, the tiles, and the rest of the window's region. A gap that
    /// answered nothing would leave the tile beside it lit (Windows then sends neither a move nor
    /// a leave).
    fn spots(&self) -> Vec<(usize, [u32; 4])> {
        // `clipped` still holds the wider Dock of before for a moment: cut to the window.
        let ([x, y, w, h], extent) = (self.clipped, self.extent);
        let (x, y) = (x.min(extent[0] - 1), y.min(extent[1] - 1));
        let whole = [x, y, w.min(extent[0] - x), h.min(extent[1] - y)];
        let axis = usize::from(self.edge != Edge::Bottom);
        let split = |id: &usize| {
            let (_, mut area) = *self.areas.iter().find(|(tile, _)| tile == id)?;
            area[axis] = area[axis].saturating_sub(5);
            area[2 + axis] = 10;
            Some((draw::SPLIT + id, area))
        };
        (self.fx.dividers.iter().filter_map(split))
            .chain(self.areas.iter().copied())
            .chain([(usize::MAX, whole)])
            .collect()
    }
    /// Sets the window region to what the Dock draws now (`draw::reach`).
    fn clip_input(&mut self) -> Result<()> {
        // A dragged tile may be anywhere in the window.
        if self.fx.dragging() {
            if self.clipped != [0; 4] {
                self.host.hit_area(&[])?;
                self.clipped = [0; 4];
            }
            return Ok(());
        }
        // (magnified icons stay inside the plate, which grows with them)
        let lift = if self.fx.hops() { 13 } else { 0 };
        let mut want = draw::reach(&self.areas, self.edge, lift, self.extent);
        if let Some((held, until)) = self.settle {
            if std::time::Instant::now() < until {
                want = draw::union(held, want);
            } else {
                self.settle = None;
            }
        }
        if want != self.clipped || self.host.scale() != self.clip_scale {
            self.host.hit_area(&[want])?;
            (self.clipped, self.clip_scale) = (want, self.host.scale());
            self.host.regions(&self.spots())?;
        }
        Ok(())
    }
    /// After an unlock the icons rise in once, left to right (top to bottom on a side Dock).
    fn rise_icons(&self, edge: Edge, motion: Motion) -> Result<()> {
        let offset = match edge {
            Edge::Bottom => [0., 12.],
            Edge::Left => [-12., 0.],
            Edge::Right => [12., 0.],
        };
        for (i, slot) in self.slots.iter().enumerate() {
            let rise = glass_ui::Appear {
                ms: 220.,
                delay: rise_delay(i, self.slots.len()),
                offset,
                scale: 1.,
                curve: glass_ui::Curve::Enter,
            };
            self.host.transition(slot.id, rise, false, motion)?;
        }
        Ok(())
    }
    /// Built while a window covers it: it stands where its slide-in starts, so the first frame
    /// after the window shows is that one and not the finished Dock.
    fn stow(host: &Host, size: f32, edge: Edge, motion: Motion) -> Result<()> {
        let now = Motion {
            instant: true,
            ..motion
        };
        Ok(host.transition(draw::ROOT, Self::away_pose(size, edge), true, now)?)
    }
    fn away_pose(size: f32, edge: Edge) -> glass_ui::Appear {
        let depth = size + 42.;
        glass_ui::Appear {
            offset: match edge {
                Edge::Bottom => [0., depth],
                Edge::Left => [-depth, 0.],
                Edge::Right => [depth, 0.],
            },
            scale: 1.,
            ..glass_ui::Appear::ENTER
        }
    }
    /// Slides out over its screen edge, then hides so nothing of it catches a click; slides
    /// back from where it is (V1 SlideOut 220 ms ease-in / SlideIn). Exit ~2/3 of the entry.
    fn slide(&mut self, away: bool, edge: Edge, motion: Motion) -> Result<()> {
        if self.away == away {
            return Ok(());
        }
        self.away = away;
        self.dim = 1.;
        // Sliding away it stays a window: what opens over it must not keep it in its glass.
        self.host.out_of_reads(away);
        let mut a = glass_ui::Appear {
            ms: 330.,
            curve: glass_ui::Curve::Enter,
            ..Self::away_pose(self.size, edge)
        };
        if away {
            a.ms = 220.;
            a.curve = glass_ui::Curve::Exit;
            self.leaving = Some(
                self.host
                    .batched(|h| h.transition(draw::ROOT, a, true, motion))?,
            );
        } else {
            self.leaving = None;
            self.came = std::time::Instant::now();
            if !cfg!(test) {
                self.host.show_inactive()?;
            }
            self.host.transition(draw::ROOT, a, false, motion)?;
        }
        Ok(())
    }
    /// The light of a fresh pick crosses the tile, over the colour's own crossfade.
    fn melt(&self, id: usize, motion: Motion) -> Result<()> {
        let Some(slot) = self.slots.iter().find(|s| s.id == id && s.turn > 0) else {
            return Ok(());
        };
        let side = draw::face(self.size as u32);
        folder::sweep(&self.host, side, slot.turn, draw::worn(id), motion)
    }
    fn present(
        ui: &'a Ui,
        mut old: Option<Self>,
        slots: Vec<Slot>,
        style: (u32, glass_ui::Material, u32),
        edge: Edge,
        motion: impl Into<Motions>,
        hidden: bool,
    ) -> Result<Self> {
        let motions: Motions = motion.into();
        let motion = motions.layout;
        let d = preview::display();
        let scale = d.percent as f32 / 100.;
        let height = preview::screen_height() as i32;
        // V1's 8-DIP gap from the screen edge; a preview sits 120 DIP in, clear of V1's Dock.
        let gap = if preview::in_shell() { 8. } else { 120. };
        let bottom = height - (gap * scale) as i32;
        // In the shell the window reaches the screen edge itself, so the edge under an icon
        // answers too (a preview keeps clear of V1's Dock).
        let foot = if edge == Edge::Bottom && preview::in_shell() {
            gap as u32
        } else {
            0
        };
        let limit = if edge == Edge::Bottom {
            d.width
        } else {
            (bottom as f32 / scale) as u32
        };
        let frame = draw::layout(
            ui,
            &slots,
            style,
            edge,
            limit,
            Some(old.as_ref().map_or(0, |s| s.span)),
            foot,
        )
        .map_err(at("frame"))?;
        let tree_size = frame.tree.size();
        let (w, h) = tree_size;
        let span = if edge == Edge::Bottom { w } else { h };
        // Pointer spring coordinates are local DIPs divided by pitch. App
        // arrivals can move the first slot without changing this space.
        let pitch_dip = frame
            .areas
            .first()
            .map_or(1, |a| a.1[2 + usize::from(edge != Edge::Bottom)]);
        let (w, h) = (
            (w as f32 * scale).round() as i32,
            (h as f32 * scale).round() as i32,
        );
        let origin = match edge {
            Edge::Bottom => [
                (d.pixels - w) / 2,
                if foot > 0 { height - h } else { bottom - h },
            ],
            Edge::Left => [(gap * scale) as i32, (bottom - h) / 2],
            Edge::Right => [d.pixels - w - (gap * scale) as i32, (bottom - h) / 2],
        };
        let origin = shifted(origin, edge, SHIFT.get());
        let plate = frame.tree.rect_of(draw::PLATE).unwrap_or_default();
        let continued = old
            .as_ref()
            .map(|s| {
                s.slots
                    .iter()
                    .filter(|x| x.downloading)
                    .map(|x| x.id)
                    .collect::<Vec<_>>()
            })
            .unwrap_or_default();
        let quiet: Vec<usize> = old
            .iter()
            .flat_map(|s| &s.slots)
            .filter(|x| x.badge == 0)
            .map(|x| x.id)
            .collect();
        let sounding: Vec<usize> = old
            .iter()
            .flat_map(|s| &s.slots)
            .filter(|x| x.sound != sound::Mark::Muted)
            .map(|x| x.id)
            .collect();
        // Their loops go on through a redraw; another tile size needs another travel.
        let sliding = old
            .as_mut()
            .filter(|s| s.pitch == pitch_dip as f32)
            .map(|s| std::mem::take(&mut s.sliding))
            .unwrap_or_default();
        let fresh = old.is_none();
        // The old layout is still drawn while it flies to the new one.
        // From the old layout, not the region in use: a drag lifts that one.
        let held = old.as_ref().map(|s| {
            let [dx, dy] = [0, 1].map(|i| ((s.origin[i] - origin[i]) as f32 / scale) as i64);
            let [x, y, w, h] = draw::reach(&s.areas, s.edge, 13, s.extent);
            let at = |v: u32, d: i64| (i64::from(v) + d).max(0) as u32;
            [at(x, dx), at(y, dy), w, h]
        });
        let dim = old.as_ref().map_or(1., |s| s.dim);
        let came = (old.as_ref()).map_or_else(std::time::Instant::now, |s| s.came);
        let kept = old
            .as_ref()
            .map(|s| (s.away, s.files.clone(), s.lit))
            .unwrap_or_default();
        let (mut host, input, mut fx, drops, leaving) = if let Some(mut s) = old {
            if !s
                .slots
                .iter()
                .map(|slot| (slot.id, slot.item.pinned))
                .eq(slots.iter().map(|slot| (slot.id, slot.item.pinned)))
            {
                s.cancel_drag(motion);
            }
            // place() also commits a static tree. Never do that after a FLIP,
            // or the layout spring gets a second nonanimated commit.
            if s.origin != origin {
                s.host.place(origin, 0., 0).map_err(at("place"))?;
            }
            s.host
                .animate_tree(frame.tree, motion)
                .map_err(at("layout"))?;
            (s.host, s.input, s.fx, s.drops.take(), s.leaving.take())
        } else {
            (
                ui.host(
                    Kind::Bar,
                    &frame.tree,
                    if hidden { d.percent } else { 0 },
                    false,
                )
                .map_err(at("host"))?,
                Input::default(),
                motion::MotionState::default(),
                None,
                None,
            )
        };
        if fresh {
            host.place(origin, 0., 0).map_err(at("place"))?;
        }
        host.regions(&frame.areas).map_err(at("regions"))?;
        let mut input = input;
        input.report_moves(true);
        let targets = frame
            .areas
            .iter()
            .map(|(id, [x, y, w, h])| {
                let side = (*w).min(h - foot).saturating_sub(10);
                let px = |n: u32| (n as f32 * host.scale()).round() as i32;
                (
                    *id,
                    [
                        origin[0] + px(x + (w - side) / 2),
                        origin[1] + px(y + (h - foot - side) / 2),
                        px(side),
                        px(side),
                    ],
                )
            })
            .collect::<HashMap<_, _>>();
        let (mut away, files, lit) = kept;
        files.place(&slots, &targets);
        let drops = drops.or_else(|| (!hidden).then(|| files::accept(&host, &files)).flatten());
        // Coming back (start, after a game) over a maximised window, or in front of an app that
        // hides it: it stays away, no flash.
        if fresh && (!hidden || cfg!(test)) {
            away = glass_sys::tint::app_hidden()
                || away::spot(targets.values().copied(), (12. * scale) as i32)
                    .is_some_and(window_over);
        }
        fx.bind(&host, &slots, edge, (origin, pitch_dip))
            .map_err(at("bind"))?;
        for slot in slots
            .iter()
            .filter(|s| s.downloading && !continued.contains(&s.id))
        {
            host.download(slot.id + 7, motions.download)
                .map_err(at("download"))?;
        }
        // A first notification swings the icon; the badge pops in as it swings.
        for slot in slots
            .iter()
            .filter(|s| s.badge > 0 && quiet.contains(&s.id) && !fx.hopping(s.id))
        {
            host.bell(slot.id + 4, motions.bell).map_err(at("bell"))?;
        }
        for slot in slots
            .iter()
            .filter(|s| s.sound == sound::Mark::Muted && sounding.contains(&s.id))
        {
            sound::pop(&mut host, slot.id, motion).map_err(at("mute"))?;
        }
        let hits = (slots.iter().map(|s| s.id))
            .chain(fx.dividers.iter().map(|id| draw::SPLIT + id))
            .collect();
        let vertical = edge != Edge::Bottom;
        let centers = frame
            .areas
            .iter()
            .map(|(_, [x, y, w, h])| {
                if vertical {
                    *y as f32 + *h as f32 / 2.
                } else {
                    *x as f32 + *w as f32 / 2.
                }
            })
            .collect();
        let pitch = pitch_dip as f32;
        let size = (style.0 as f32).min(pitch - 4.);
        if fresh && away {
            Self::stow(&host, size, edge, motion).map_err(at("stow"))?;
        }
        if fresh && !hidden && !away {
            // Back after a fullscreen app (or at start): rise 24 px from the screen edge.
            let offset = match edge {
                Edge::Bottom => [0., 24.],
                Edge::Left => [-24., 0.],
                Edge::Right => [24., 0.],
            };
            let rise = glass_ui::Appear {
                ms: 260.,
                offset,
                scale: 1.,
                curve: glass_ui::Curve::Enter,
                ..glass_ui::Appear::ENTER
            };
            host.transition(draw::ROOT, rise, false, motion)
                .map_err(at("rise"))?;
        }
        if hidden {
            if host.visible() {
                return Err(at("hidden")("hidden host"));
            }
        } else if raises(away, host.visible()) {
            host.show_inactive().map_err(at("show"))?;
        }
        let (w, h) = tree_size;
        let mut scene = Self {
            extent: [w, h],
            edge,
            foot,
            clipped: [0; 4],
            clip_scale: 0.,
            settle: held.map(|r| (r, std::time::Instant::now() + SETTLE)),
            drops,
            files,
            lit,
            away,
            leaving,
            host,
            input,
            targets,
            animate: motions.genie(),
            dive: motions.dive(edge),
            size,
            grow: motion::GROW,
            areas: frame.areas,
            span,
            centers,
            pitch,
            origin,
            fx,
            keys: slots.iter().map(|v| v.id).collect(),
            hits,
            slots,
            sliding,
            rim: None,
            plate,
            dim,
            came,
        };
        scene.clip_input().map_err(at("region"))?;
        Ok(scene)
    }
}
#[cfg(not(test))]
use glass_sys::desktop::dock::covered as window_over;
#[cfg(test)]
thread_local! {static OVER: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };}
/// (a test never asks for the real windows)
#[cfg(test)]
fn window_over(_: [i32; 4]) -> bool {
    OVER.get()
}
#[test]
fn a_dock_built_under_a_window_waits_where_its_slide_starts() -> Result<()> {
    let ui = Ui::new_proof()?;
    let item = Item {
        key: Key::Fixed(glass_core::dock::Fixed::Apps),
        pinned: true,
        windows: vec![],
    };
    let slots = Cache::default().slots(vec![item], &HashMap::new());
    let style = (48, glass_ui::Material::default(), 0x182233);
    let motion = Motion::resolve(Preset::Default, "layout", |_| None, true, false, false);
    for (over, opacity) in [(true, 0.), (false, 1.)] {
        OVER.set(over);
        let mut s = Scene::present(&ui, None, slots.clone(), style, Edge::Bottom, motion, true)?;
        assert_eq!(s.away, over);
        assert_eq!(s.host.layer(draw::ROOT)?.Opacity()?, opacity);
        // Gone under a window it lets go of the wallpaper; with none there it keeps it.
        s.rim = Some(true);
        s.over_window(over)?;
        assert_eq!(s.rim, Some(!over));
        // Back over the bare desktop, the wallpaper is in before it slides.
        s.rim = Some(false);
        s.over_window(false)?;
        assert_eq!(s.rim, Some(true));
        // A redraw while it is away does not bring it out.
        let mut more = slots.clone();
        more[0].badge = 1;
        let s = Scene::present(&ui, Some(s), more, style, Edge::Bottom, motion, true)?;
        assert_eq!(s.host.layer(draw::ROOT)?.Opacity()?, opacity);
    }
    OVER.set(false);
    Ok(())
}
/// The ground tone the plate goes by: the window that lies there (`behind`), else the wallpaper
/// its rim shows (`seen`). With no rim picture the wallpaper under `spot` is asked for.
fn ground(behind: Option<glass_ui::Tone>, seen: Option<glass_ui::Tone>, spot: [i32; 4]) -> u32 {
    behind
        .or(seen)
        .unwrap_or_else(|| glass_ui::wall_tone(spot))
        .ground()
}
#[test]
fn the_plate_goes_by_the_picture_in_its_own_rim() {
    use glass_ui::Tone;
    for seen in [Tone::Dark, Tone::Light] {
        assert_eq!(ground(None, Some(seen), [0; 4]), seen.ground());
        for window in [Tone::Dark, Tone::Light] {
            assert_eq!(ground(Some(window), Some(seen), [0; 4]), window.ground());
        }
    }
    // Not a second strip of the wallpaper, which would come later and turn the Dock over.
    let source = include_str!("lib.rs");
    assert!(source.contains(concat!("ground(over, s.host.", "tone(),")));
    // The window behind is looked at once, before the Dock comes back over it, and the plate
    // has its colour before it slides.
    let at = |s: &str| source.find(s).expect(s);
    let look = at(concat!("glass_ui::tone_", "at(spot"));
    assert!(look < at(concat!("s.slide(", "hide,")));
    assert_eq!(source.matches(concat!("glass_ui::tone_", "at(")).count(), 1);
}
/// The plate knows a window lies under it before it slides in, so its first frame already has
/// that window's picture; told after the slide it came in as a flat plate (B63).
#[test]
fn the_dock_knows_what_lies_under_it_before_it_slides_in() {
    let source = include_str!("lib.rs");
    let pass = &source[source.find("\nfn run_once()").expect("the loop")..];
    let at = |s: &str| pass.find(s).expect(s);
    assert!(at(concat!("s.over_window(", "covered)")) < at(concat!("s.slide(", "hide,")));
}
/// "Minimise windows into the Dock" (on unless switched off): windows' own minimise buttons,
/// where Windows' animation is off (`glass_flies`).
fn takes_minimise(shared: Option<&Path>) -> bool {
    switched(shared, "minimize_fx")
}
/// A switch of the shared settings that is on unless turned off.
fn switched(shared: Option<&Path>, key: &str) -> bool {
    let text = shared.and_then(|p| std::fs::read_to_string(p).ok());
    !matches!(
        glass_sys::quick::value(&text.unwrap_or_default(), key),
        Some("0" | "false" | "off")
    )
}
#[test]
fn the_settings_switch_gives_minimising_back_to_windows() -> std::io::Result<()> {
    let file = std::env::temp_dir().join(format!("dock-minimise-{}.txt", std::process::id()));
    std::fs::write(&file, "minimize_fx=0\n")?;
    let off = takes_minimise(Some(&file));
    std::fs::write(&file, "minimize_fx=1\n")?;
    let on = takes_minimise(Some(&file));
    std::fs::remove_file(&file)?;
    assert!(!off && on && takes_minimise(None));
    // One place starts and ends it, after the switches were read again.
    let source = include_str!("lib.rs");
    assert_eq!(
        source.matches(concat!("MinimiseWatch::", "start")).count(),
        1
    );
    assert!(source.contains(concat!("motion.genie() && ", "to_dock")));
    Ok(())
}
/// The Dock, started again at once after a one-off failure (logged by `at`), so it is back
/// in a moment instead of after the shell's 1-60 s back-off; failing again within 30 s
/// hands the error to the shell.
pub fn run() -> Result<()> {
    let mut last: Option<std::time::Instant> = None;
    loop {
        match run_once() {
            Err(e) if last.is_none_or(|t| t.elapsed() >= Duration::from_secs(30)) => {
                last = Some(std::time::Instant::now());
                drop(e);
                std::thread::sleep(Duration::from_millis(200));
            }
            done => return done,
        }
    }
}
/// A picker is up (B148): only what ends a hover or a hold is heard, and what already moves
/// plays out. Nothing is shown, raised or read. True while something still moves, and when to
/// look again.
fn under_picker<'a>(
    s: &mut Scene,
    popups: &mut popups::Popups<'a>,
    actions: &mut actions::Actions,
    event: Option<(usize, Event)>,
    motion: Motions,
    magnify: bool,
    edge: Edge,
) -> Result<(bool, Duration)> {
    match event {
        // The picker took the pointer (0: the Dock, 3: a window preview).
        Some((0 | 3, Event::Hover(None))) => {
            actions.hover(None, std::time::Instant::now());
            s.fx.hover = None;
            popups.quiet(motion.layout);
        }
        // A tile in the hand is put back: its release is lost to the picker.
        Some((0, Event::Release(_) | Event::Cancel)) => {
            s.cancel_drag(motion.layout);
            s.fx.pressed = None;
        }
        _ => {}
    }
    popups.fading = popups.fade_thumbnails(motion.layout, 0.);
    let next = s.tick(motion, magnify, edge)?;
    actions.fly_on();
    Ok((
        s.fx.frame.is_some() || popups.fading || actions.flying(),
        next,
    ))
}
#[test]
fn a_pointer_that_leaves_under_a_picker_is_not_forgotten() -> Result<()> {
    let ui = Ui::new_proof()?;
    let item = |i| Item {
        key: Key::App(glass_sys::desktop::dock::Identity::Exe(format!(
            r"c:\test\{i}.exe"
        ))),
        pinned: true,
        windows: vec![],
    };
    let slots = Cache::default().slots((0..3).map(item).collect(), &HashMap::new());
    let motion = Motion::resolve(Preset::Default, "layout", |_| None, true, false, false);
    let style = (48, Default::default(), 0x182233);
    let mut s = Scene::present(&ui, None, slots, style, Edge::Bottom, motion, true)?;
    let id = s.keys[1];
    (s.fx.hover, s.fx.pressed) = (Some(id), Some(id));
    let (mut popups, mut actions) = (popups::Popups::default(), actions::Actions::default());
    for event in [Event::Hover(None), Event::Cancel] {
        under_picker(
            &mut s,
            &mut popups,
            &mut actions,
            Some((0, event)),
            motion.into(),
            true,
            Edge::Bottom,
        )?;
    }
    assert_eq!((s.fx.hover, s.fx.pressed), (None, None));
    Ok(())
}
fn run_once() -> Result<()> {
    let ui = Ui::new().map_err(at("ui"))?;
    // The plate follows the owner's Dock glass level (liquid by default).
    glass_sys::tint::draw_as(Some(glass_sys::tint::Surface::Dock));
    let Some(mut watch) = preview::Watch::new().map_err(at("watch"))? else {
        return Ok(());
    };
    let events = WindowEvents::watch().map_err(at("events"))?;
    let mut fullscreen = Fullscreen::default();
    let dir = std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .ok_or("profile")
        .map_err(at("profile"))?
        .join(r"GlassV2\Dock");
    // Defaults from the shared V2 settings (V1 imported there once), never V1's file itself.
    let _ = glass_core::shared();
    let shared = glass_core::settings_dir().map(|d| d.join("glass-v2-settings.txt"));
    let _ = glass_sys::desktop::dock::recover_animation();
    let mut settings = glass_core::Settings::open(&dir, None).map_err(at("settings"))?;
    let mut model =
        Model::load(&settings, shared.as_deref().filter(|p| p.is_file())).map_err(at("model"))?;
    let mut popups = popups::Popups::default();
    let games = std::mem::take(&mut model.games);
    let (toggle, changes) = mpsc::channel();
    let (edit, edits) = mpsc::channel::<motion::Edit>();
    let mut look = Look::of(&model);
    let (mut by_date, mut magnify) = (look.by_date, look.magnify);
    let shared_dir = glass_core::settings_dir();
    let mut settings_fixed = shared_fixed(shared_dir.as_deref());
    let mut epoch = glass_ui::preferences_epoch();
    // The Control Center's Glass slider, saved level first (glass_core::glass_fill reads it).
    if glass_sys::tint::generation() == 0 {
        glass_sys::tint::load()
    }
    let mut tint = glass_sys::tint::generation();
    let mut style = (
        model.size,
        glass_ui::Material {
            wash: model.wash,
            frosted: model.frosted,
            ..Default::default()
        },
        // (until the plate stands somewhere and its rim has the wallpaper there)
        glass_ui::Tone::windows().ground(),
    );
    let mut edge = look.edge;
    let mut prefs = model.motion.clone();
    // Refresh on appearance and Windows preference/power events. The loop
    // already checks fullscreen, so re-entering a tile needs no second scan.
    let fresh_motion = |prefs: &std::collections::HashMap<String, String>| {
        Motions::of(|id| Motion::current(Preset::Default, id, |k| prefs.get(k).map(String::as_str)))
    };
    let mut motion = fresh_motion(&prefs);
    use glass_sys::desktop::dock::MinimiseWatch;
    let mut minimises = None;
    let mut to_dock = takes_minimise(shared.as_deref());
    // Settings saves motion keys to the Dock's file, else only to the shared one.
    let retune = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let _retune_watch: Vec<_> = [Some(dir.clone()), glass_core::settings_dir()]
        .into_iter()
        .flatten()
        .filter_map(|folder| {
            let (flag, wake) = (retune.clone(), preview::wake());
            preview::Changes::new(&folder, move || {
                flag.store(true, std::sync::atomic::Ordering::Release);
                wake();
            })
            .ok()
        })
        .collect();
    // true: send the slots even when nothing changed.
    let (req, requests) = mpsc::sync_channel::<bool>(1);
    let (tx, rx) = mpsc::sync_channel(1);
    let wake = preview::wake();
    let notice = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let flag = notice.clone();
    let signal = preview::wake();
    glass_sys::named("dock-slots", move || {
        let Ok(_com) = status::Worker::new() else {
            wake();
            return;
        };
        // Lifted pictures an app took last time.
        glass_sys::file_tools::lift::sweep();
        let mut cache = Cache::default();
        let mut badges = pilot_data::Badges::default();
        let moved = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let toasted = moved.clone();
        let _badges = pilot_data::watch_badges(move || {
            toasted.store(true, std::sync::atomic::Ordering::Release);
            flag.store(true, std::sync::atomic::Ordering::Release);
            signal();
        })
        .ok();
        let mut tracker = Tracker::default();
        let mut previous = Vec::new();
        while let Ok(force) = requests.recv() {
            let mut asked = force;
            for fixed in changes.try_iter() {
                asked = true;
                let enabled = !model.enabled(fixed);
                let _ = model.set_fixed(&mut settings, fixed, enabled);
            }
            for change in edits.try_iter() {
                asked = true;
                let _ = match change {
                    motion::Edit::Move(key, after) => {
                        let index = motion::index_after(model.pins(), &key, after.as_ref());
                        model.move_pin(&mut settings, &key, index)
                    }
                    motion::Edit::Pin(key, after) => {
                        let index = motion::index_after(model.pins(), &key, after.as_ref());
                        model.pin(&mut settings, key, index)
                    }
                    motion::Edit::Unpin(key) => model.unpin(&mut settings, &key),
                    motion::Edit::Keep(key) => keep(&mut model, &mut settings, key),
                };
            }
            // An open app whose icon could not be read yet is asked again.
            let bare = |s: &Slot| s.image.is_none() && !s.item.windows.is_empty();
            asked |= moved.load(std::sync::atomic::Ordering::Acquire) || previous.iter().any(bare);
            // Most window events (a title, another app's tooltip) change no slot: a look at the
            // handles answers that, without reading a process or its properties.
            if !asked && tracker.unchanged() {
                continue;
            }
            let Ok(groups) = tracker.snapshot() else {
                continue;
            };
            let items = model.reconcile(groups);
            let changed = moved.swap(false, std::sync::atomic::Ordering::AcqRel);
            let slots = cache.slots(items, &badges.counts(changed));
            if !force && same_slots(&previous, &slots) {
                continue;
            }
            previous = slots.clone();
            if tx.send(slots).is_err() {
                break;
            }
            wake();
        }
    });
    glass_sys::desktop::dock::watch_attention(preview::wake());
    let mut actions = actions::Actions::default();
    // The downloads: read by the bar's live worker, which wakes this loop on a change. What
    // finished before the Dock started is no news.
    let waker = preview::wake();
    glass_sys::live::watch_downloads(move |_| waker());
    let mut marked = glass_sys::live::download_generation();
    let mut marks = glass_sys::live::download_marks();
    let mut redo = false;
    let looks = folder_look::live();
    let mut ear: Option<sound::Ear> = None;
    let mut sound_marks = switched(shared.as_deref(), sound::MARKS);
    // The folder that melts into its new look with the next redraw.
    let mut melting = None;
    let mut generation = None;
    let mut seen = None;
    let mut blocked = false;
    // A picker (Win+Shift+S, ShareX) is up.
    let mut capture = false;
    let mut scene: Option<Scene> = None;
    // Slide-away (away.rs): the last cover answer, the window state it was taken at, and when.
    let (mut aw, mut covered) = (away::Away::default(), false);
    // Where the pointer was at the last look; at rest the mouse itself wakes this loop.
    let mut pointed: Option<[i32; 2]> = None;
    let mouse = glass_sys::raw_input::PointerWake::new(preview::wake());
    // What the window over the Dock's place looked like as the Dock came back.
    let mut behind: Option<glass_ui::Tone> = None;
    let (mut cover_seen, mut cover_at) = (None, std::time::Instant::now());
    let mut failures: Vec<std::time::Instant> = Vec::new();
    let mut hover_clock = HoverClock::default();
    let mut rim = away::Rim {
        moved: std::time::Instant::now(),
    };
    let mut repaint = false;
    // When the last snapshot was asked for (title changes are held to one per quarter second).
    let mut sent = None;
    let asked = Asks::open(preview::wake());
    // An unlock with the screen lit: the icons rise once (`rise_due`).
    let mut unlocks = glass_sys::screen::unlocks();
    let mut rising: Option<std::time::Instant> = None;
    // The screen coming back starts the pointer poll again at once.
    let _screen = glass_sys::screen::subscribe(preview::wake());
    // OLED care: the shell says when nobody is there; the Dock dims and steps 1 px aside.
    let _rest = glass_sys::rest::subscribe(preview::wake());
    let mut oled = switched(shared.as_deref(), "oled_protection");
    let _plate = preview::in_shell().then_some(NoPlate);
    while !watch.stopped() {
        let started = std::time::Instant::now();
        // One pass; Ok(true): the worker is gone. (A closure so a failed pass can be recovered below.)
        let pass = (|| -> Result<bool> {
            let event = if let Some(s) = scene.as_mut() {
                popups.pump(s).map_err(at("pump"))?
            } else {
                Input::pump(&mut []).map_err(at("pump"))?
            };
            // A hidden Dock window reads as Close. Our own hide after sliding away is one (it ended
            // the whole Dock part on every slide-away: the live "restarts" on foreground changes);
            // a window closed by someone else (End task) is built again, never the end of the Dock.
            if matches!(event, Some((0, Event::Close))) && scene.as_ref().is_some_and(|s| !s.away) {
                popups = popups::Popups::default();
                actions = actions::Actions::default();
                scene = None;
                generation = None;
            }
            let (changed, moved) = watch.changed();
            let current = events.generation();
            let stamp = (current, events.movement());
            if changed || moved || seen != Some(stamp) {
                capture = glass_sys::desktop::capture_overlay();
                // (the old answer is held: a picker in front is no full screen)
                if !capture {
                    blocked = fullscreen.active(&games).unwrap_or(blocked);
                }
                // ShareX's picker never takes the front: looked at again while one is up.
                seen = (!capture).then_some(stamp);
                if !capture && !blocked {
                    glass_sys::desktop::dock::remember_front();
                }
            }
            // A picker is up: the Dock stays as it is, neither sliding, hiding nor
            // rebuilding under it (B148).
            if capture && !blocked {
                generation = None; // asked again afterwards
                let mut wait = Duration::from_millis(250);
                if let Some(s) = &mut scene {
                    s.rim = None; // its picture was refused meanwhile: taken again afterwards
                    let (moves, next) =
                        under_picker(s, &mut popups, &mut actions, event, motion, magnify, edge)
                            .map_err(at("picker"))?;
                    wait = wait.min(next);
                    if moves && hover_clock.wait(&s.host, started).is_ok() {
                        return Ok(false);
                    }
                    if moves {
                        wait = wait.min(Duration::from_millis(16));
                    }
                }
                Input::wait_events(None, &[], wait).map_err(at("wait"))?;
                return Ok(false);
            }
            let down = glass_sys::desktop::dock::take_minimised();
            let mut held = Duration::ZERO;
            if blocked {
                popups = popups::Popups::default();
                scene = None;
                behind = None;
                actions = actions::Actions::default();
                generation = None;
            } else {
                let now = std::time::Instant::now();
                let noticed = notice.swap(false, std::sync::atomic::Ordering::AcqRel);
                let urgent = changed || noticed || generation.is_none();
                if generation != Some(current) || urgent {
                    held = title_hold(sent, now, urgent);
                    if held.is_zero() {
                        sent = Some(now);
                        generation = req.try_send(scene.is_none()).is_ok().then_some(current);
                    }
                }
            }
            let mut recolour = false;
            if retune.swap(false, std::sync::atomic::Ordering::AcqRel)
                && let Some(next) = reread(&dir, shared.as_deref())
            {
                to_dock = takes_minimise(shared.as_deref());
                oled = switched(shared.as_deref(), "oled_protection");
                let marks = switched(shared.as_deref(), sound::MARKS);
                redo |= marks != sound_marks;
                sound_marks = marks;
                if next.motion != prefs {
                    prefs.clone_from(&next.motion);
                    let ring = motion.download;
                    motion = fresh_motion(&prefs);
                    if let Some(s) = &mut scene {
                        s.turn_ring(ring, motion.download);
                        s.animate = motion.genie();
                        s.dive = motion.dive(edge);
                    }
                }
                if let Some(now) = shared_fixed(shared_dir.as_deref()) {
                    let shown = glass_core::dock::FIXED.map(|f| next.enabled(f));
                    if let Some(before) = settings_fixed {
                        for i in flips(before, now, shown) {
                            let _ = toggle.send(glass_core::dock::FIXED[i]);
                            generation = None;
                        }
                    }
                    settings_fixed = Some(now);
                }
                let now = Look::of(&next);
                if now != look {
                    let rebuild = now.size != look.size || now.edge != look.edge;
                    recolour = now.wash != look.wash || now.frosted != look.frosted;
                    (edge, magnify, by_date) = (now.edge, now.magnify, now.by_date);
                    style.0 = now.size;
                    style.1.wash = now.wash;
                    style.1.frosted = now.frosted;
                    look = now;
                    // Another size or screen edge: the Dock rises again as it would at start.
                    if rebuild {
                        popups = popups::Popups::default();
                        actions = actions::Actions::default();
                        scene = None;
                        generation = None;
                    }
                }
            }
            if !blocked && epoch != glass_ui::preferences_epoch() {
                epoch = glass_ui::preferences_epoch();
                let ring = motion.download;
                motion = fresh_motion(&prefs);
                generation = None;
                // The ring's and the bar's switch may have moved.
                redo = true;
                if let Some(s) = &mut scene {
                    s.turn_ring(ring, motion.download);
                    s.animate = motion.genie();
                    s.dive = motion.dive(edge);
                }
                if let Some(s) = &mut scene {
                    s.rim = None;
                }
            }
            let own = motion.genie() && to_dock;
            if own != minimises.is_some() {
                minimises = own.then(MinimiseWatch::start);
            }
            recolour |= std::mem::take(&mut repaint);
            if recolour
                && !blocked
                && let Some(s) = scene.take()
            {
                let slots = s.slots.clone();
                // Off the screen there is nothing to blend.
                let layout = Motion {
                    instant: motion.colour.instant || !s.host.visible(),
                    ..motion.colour
                };
                scene = Some(Scene::present(
                    &ui,
                    Some(s),
                    slots,
                    style,
                    edge,
                    // "Glass colour change" times the new wash.
                    Motions { layout, ..motion },
                    false,
                )?);
                if let Some(s) = &mut scene {
                    s.animate = motion.genie();
                    s.dive = motion.dive(edge);
                }
            }
            if !blocked && let Some(s) = &scene {
                actions.went_down(s, &down);
            }
            // The slider moved (its WM_NULL woke this loop): the plate takes the new tint now.
            // Not between two frames of a flight: this thread steps it. `tick` asks for a pass after.
            let calm = !actions.flying();
            if calm && !blocked && tint != glass_sys::tint::generation() {
                tint = glass_sys::tint::generation();
                if let Some(s) = scene.take() {
                    let slots = s.slots.clone();
                    scene = Some(Scene::present(
                        &ui,
                        Some(s),
                        slots,
                        style,
                        edge,
                        motion,
                        false,
                    )?);
                }
            }
            let shift = if oled { glass_sys::rest::shift() } else { 0 };
            let quiet = |s: &Scene| {
                s.fx.hover.is_none() && !s.fx.dragging() && s.leaving.is_none() && !s.files.busy()
            };
            if calm
                && !blocked
                && shift != SHIFT.get()
                && !popups.open()
                && let Some(s) = scene.take_if(|s| quiet(s))
            {
                SHIFT.set(shift);
                let slots = s.slots.clone();
                let next = Scene::present(&ui, Some(s), slots, style, edge, motion, false)?;
                scene = Some(next);
            }
            // Outside any scene: what ends during a game hops no icon afterwards.
            let at_mark = glass_sys::live::download_generation();
            let mut ended = Vec::new();
            if marked != at_mark {
                (marked, redo) = (at_mark, true);
                let next = glass_sys::live::download_marks();
                ended = progress::ended(&marks, &next);
                marks = next;
            }
            // (a stand-alone Dock leaves the apps' sound to the shell, which remembers the mutes)
            let listen = !blocked && preview::in_shell();
            if listen != ear.is_some() {
                let sound = glass_sys::app_sound::AppSound::shared;
                ear = listen.then(|| sound::Ear::new(sound(), preview::wake()));
            }
            if let Some(ear) = &mut ear {
                ear.show(sound_marks && scene.as_ref().is_some_and(|s| !s.away));
                redo |= ear.heard();
            }
            let marking = ear.as_ref().filter(|_| sound_marks);
            if calm
                && !blocked
                && std::mem::take(&mut redo)
                && let Some(s) = &mut scene
            {
                let mut slots = s.slots.clone();
                progress::set(&mut slots, &marks.running);
                sound::set(&mut slots, marking);
                let picked = melting.take().filter(|_| folder::sweeps(motion.colour));
                dress(&mut slots, &looks, picked);
                if same_slots(&s.slots, &slots) {
                    s.fill(&slots, motion.progress).map_err(at("bar"))?;
                } else {
                    let old = scene.take();
                    let next = Scene::present(&ui, old, slots, style, edge, motion, false)?;
                    if let Some(id) = picked {
                        next.melt(id, motion.colour).map_err(at("melt"))?;
                    }
                    scene = Some(next);
                }
            }
            if !blocked && let Some(s) = &mut scene {
                s.arrived(&ended, motion.progress);
            }
            let fresh = if calm {
                rx.try_recv()
            } else {
                Err(mpsc::TryRecvError::Empty)
            };
            match fresh {
                Ok(mut slots) if !blocked => {
                    progress::set(&mut slots, &marks.running);
                    sound::set(&mut slots, marking);
                    dress(&mut slots, &looks, None);
                    if scene.as_ref().is_some_and(|s| same_slots(&s.slots, &slots)) {
                        // Keep the current layers and their interrupted springs.
                    } else {
                        scene = if slots.is_empty() {
                            popups = popups::Popups::default();
                            actions = actions::Actions::default();
                            None
                        } else {
                            if scene.is_none() {
                                motion = fresh_motion(&prefs);
                            }
                            Some(Scene::present(
                                &ui,
                                scene.take(),
                                slots,
                                style,
                                edge,
                                motion,
                                false,
                            )?)
                        };
                    }
                }
                Err(mpsc::TryRecvError::Disconnected) => return Ok(true),
                _ => {}
            }
            let folders = scene.as_ref().map_or_else(Vec::new, |s| s.files.kept());
            for key in asked.take().into_iter().chain(folders) {
                let _ = edit.send(motion::Edit::Keep(key));
                let _ = req.try_send(false);
            }
            let unlocked = glass_sys::screen::unlocks();
            if unlocked != unlocks {
                unlocks = unlocked;
                rising = Some(std::time::Instant::now());
            }
            if let Some(since) = rising {
                let shown = scene.as_ref().filter(|_| !blocked).map(|s| s.away);
                if let Some(play) = rise_due(shown, glass_sys::screen::off(), since.elapsed()) {
                    rising = None;
                    if play && let Some(s) = &scene {
                        motion = fresh_motion(&prefs);
                        let power = glass_sys::status::power().ok();
                        let (ac, percent) = power.map_or((None, None), |p| (p.ac, p.percent));
                        if rise_allowed(motion.layout, ac, percent) {
                            s.rise_icons(edge, motion.layout).map_err(at("unlock"))?;
                        }
                    }
                }
            }
            // Let go of a dragged tile: the dock re-lays out at once (FLIP + settle) and the
            // worker saves the pins; its next snapshot matches, so nothing redraws twice.
            let dropped = match (&mut scene, event) {
                (Some(s), Some((0, Event::Release(id)))) => s.release_tile(id, motion.layout),
                (Some(s), Some((0, Event::Cancel))) => {
                    s.cancel_drag(motion.layout);
                    None
                }
                _ => None,
            };
            if let Some((slots, change)) = dropped
                && !slots.is_empty()
            {
                if let motion::Edit::Unpin(_) = change
                    && let Some(s) = &scene
                {
                    let [x, y] = s.input.position().map(|v| v * s.host.scale());
                    let at = [s.origin[0] + x as i32, s.origin[1] + y as i32];
                    let was = glass_sys::tint::draw_as(Some(glass_sys::tint::Surface::Menus));
                    popups.poof(&ui, at, motion.layout);
                    glass_sys::tint::draw_as(was);
                }
                let landed = change.kept().cloned();
                let _ = edit.send(change);
                let _ = req.try_send(false);
                let next = Scene::present(&ui, scene.take(), slots, style, edge, motion, false)?;
                if let Some(key) = landed {
                    next.land(&key, motion, edge).map_err(at("land"))?;
                }
                scene = Some(next);
            }
            let mut wait = if generation.is_none() && !blocked {
                Duration::from_millis(50)
            } else if seen.is_none() {
                Duration::from_millis(250)
            } else {
                Duration::from_secs(86400)
            };
            if !held.is_zero() {
                wait = wait.min(held);
            }
            let mut resting = false;
            if let Some(s) = &mut scene {
                let now = std::time::Instant::now();
                if cover_seen != Some(stamp) && now >= cover_at + away::RECHECK {
                    (cover_seen, cover_at) = (Some(stamp), now);
                    rim.moved = now;
                    covered = s.spot().is_some_and(glass_sys::desktop::dock::covered);
                    behind = behind.filter(|_| covered);
                }
                aw.hidden = s.away;
                s.files.on.set(look.file_drop);
                let busy = s.fx.hover.is_some()
                    || s.fx.pressed.is_some()
                    || popups.open()
                    || s.files.busy();
                let screen = [
                    0,
                    0,
                    preview::screen_width(),
                    preview::screen_height() as i32,
                ];
                let pointer = glass_sys::desktop::dock::cursor();
                // The app in front may ask the Dock away (its "Hidden" glass): only this and the
                // pointer's looks hear of it, no window lies behind the plate.
                let away = covered || glass_sys::tint::app_hidden();
                if let Some(spot) = s.spot()
                    && let Some(hide) = aw.step(now, away, pointer, [spot, screen], edge, busy)
                {
                    if hide {
                        // (nothing under the pointer once it's gone: no stale hover keeps it up)
                        popups.reset();
                        (s.fx.hover, s.fx.pressed) = (None, None);
                        behind = None;
                    }
                    let mut next = style.2;
                    if !hide && !s.host.visible() {
                        s.over_window(covered).map_err(at("rim"))?;
                        if covered && behind.is_none() {
                            behind = Some(glass_ui::tone_at(spot, s.host.scale()));
                        }
                        next = ground(behind, s.host.tone(), spot);
                    }
                    if style.2 == next {
                        s.slide(hide, edge, motion.layout).map_err(at("slide"))?;
                    } else {
                        // Still off the screen: the next pass redraws it, then it slides in.
                        (style.2, repaint) = (next, true);
                        wait = Duration::ZERO;
                    }
                }
                let level = (oled && !busy).then(glass_sys::rest::level);
                let since = s.came.elapsed();
                let rest = level.map_or(1., |l| rest_opacity(l, away, since));
                s.dim(rest, motion.layout).map_err(at("dim"))?;
                if s.leaving.as_ref().is_some_and(|d| d.finished()) {
                    s.leaving = None;
                    s.host.conceal();
                    s.over_window(covered).map_err(at("rim"))?;
                }
                let moved = pointed.replace(pointer) != Some(pointer);
                let look = pointer_poll(away, aw.waiting(now), moved, glass_sys::screen::off());
                resting = look == Some(away::REST);
                wait = wait.min(look.unwrap_or(wait));
                // Nothing else wakes a Dock over the bare desktop once it has landed.
                if !s.away && since < LANDED {
                    wait = wait.min(LANDED - since);
                }
                if cover_seen != Some(stamp) {
                    wait = wait.min((cover_at + away::RECHECK).saturating_duration_since(now));
                }
                if let Some(done) = &s.leaving {
                    wait = wait.min(done.left());
                }
                if calm && !s.away && s.leaving.is_none() {
                    match rim.look(now, covered) {
                        Ok(clear) if s.rim != Some(clear) => {
                            // Not read yet: the reader wakes this loop, which asks again.
                            s.rim = s.host.backing(clear).map_err(at("rim"))?.then_some(clear);
                            let spot = s.spot().unwrap_or_default();
                            let over =
                                covered.then(|| behind.unwrap_or_else(glass_ui::Tone::windows));
                            let next = ground(over, s.host.tone(), spot);
                            if s.rim.is_some() && style.2 != next {
                                (style.2, repaint) = (next, true);
                                wait = Duration::ZERO;
                            }
                        }
                        Ok(_) => {}
                        Err(rest) => wait = wait.min(rest),
                    }
                }
                let p = motion.progress;
                s.slide_bars(
                    p.live && !p.fade && !p.instant && !s.away && !glass_sys::screen::off(),
                )
                .map_err(at("bar"))?;
                for window in glass_sys::desktop::dock::take_flashed() {
                    if let Some(slot) = s.slots.iter().find(|x| {
                        x.item
                            .windows
                            .iter()
                            .any(|w| w.id == window && !w.foreground)
                    }) {
                        s.fx.attention(slot.id)
                    }
                }
                match event {
                    Some((2, Event::Activate(id @ 20..=25))) => {
                        let _ = toggle.send(glass_core::dock::FIXED[id - 20]);
                        let _ = req.try_send(true);
                    }
                    Some((0, Event::Hover(id))) => {
                        actions.hover(id, now);
                        s.fx.hover = id
                    }
                    Some((0, Event::Press(id))) => s.fx.pressed = Some(id),
                    Some((0, Event::Drag(id, dx, dy))) => s.drag(id, [dx, dy], edge),
                    Some((0, Event::Release(_) | Event::Cancel)) => s.fx.pressed = None,
                    Some((0, Event::Activate(id) | Event::Context(id))) => {
                        s.fx.pressed = None;
                        let menu = matches!(event, Some((_, Event::Context(_))));
                        if menu {
                            // Nothing of ours stays drawn over the menu (the tooltip did).
                            popups.quiet(motion.layout);
                            let was =
                                glass_sys::tint::draw_as(Some(glass_sys::tint::Surface::Menus));
                            let opened = if id >= draw::SPLIT {
                                popups.divider(&ui, s, id, edge, motion.layout)
                            } else {
                                actions.menu(s, id).map_or(Ok(()), |(mut ask, mut rows)| {
                                    if let Some(e) = &ear
                                        && let Some(slot) = s.slots.iter().find(|v| v.id == id)
                                    {
                                        e.offer(&slot.item, &mut ask, &mut rows);
                                    }
                                    popups.open_menu(&ui, s, (ask, rows), edge, motion.layout)
                                })
                            };
                            glass_sys::tint::draw_as(was);
                            opened.map_err(at("menu"))?;
                        } else {
                            let _ = actions.handle(s, id, &games);
                        }
                        let _ = req.try_send(false);
                    }
                    _ => {}
                }
                wait = wait
                    .min(s.tick(motion, magnify, edge).map_err(at("tick"))?)
                    .min(actions.tick(s));
                // Tooltips, previews and stacks draw at the menus' glass level.
                let was = glass_sys::tint::draw_as(Some(glass_sys::tint::Surface::Menus));
                wait = wait.min(actions.warm_due(s, now));
                let popped = popups.event(&ui, s, event, edge, by_date, motion.layout);
                glass_sys::tint::draw_as(was);
                wait = wait.min(popped.map_err(at("popups"))?);
                if let Some((id, look)) = popups.looked()
                    && let Some(slot) = s.slots.iter().find(|v| v.id == id)
                    && let Some(folder) = folder::identity(&slot.item.key)
                {
                    looks.set(&[folder], look);
                    // The next pass redraws the tile.
                    (melting, redo, wait) = (Some(id), true, Duration::ZERO);
                }
                let picked = popups.picked();
                if let Some((mut ask, menu::LOOK)) = picked {
                    if let Some(slot) = s.slots.iter().find(|v| v.id == ask.slot) {
                        ask.look = Some((slot.look, draw::symbol(&slot.item.key).0));
                        let was = glass_sys::tint::draw_as(Some(glass_sys::tint::Surface::Menus));
                        let opened = popups.open_menu(&ui, s, (ask, vec![]), edge, motion.layout);
                        glass_sys::tint::draw_as(was);
                        opened.map_err(at("looks"))?;
                    }
                    wait = Duration::ZERO;
                } else if let Some((ask, menu::MUTE)) = &picked {
                    if let Some(own) = &ask.sound {
                        own.toggle();
                    }
                } else if let Some((ask, row)) = picked {
                    let _ = actions.choose(s, ask, row, &games, &toggle, &edit);
                    let _ = req.try_send(false);
                }
            }
            if resting {
                mouse.arm();
            } else {
                mouse.disarm();
            }
            if preview::in_shell() {
                glass_sys::desktop::set_dock_plate(scene.as_ref().and_then(Scene::stands));
            }
            // Flight, preview and magnification share one display wait. Waiting
            // inside each update halves the cadence when two effects overlap.
            let follow = scene.as_ref().is_some_and(|s| s.fx.frame.is_some());
            if needs_frame(follow, actions.flying(), popups.fading, event) {
                let paced = match scene.as_ref() {
                    Some(s) => hover_clock.wait(&s.host, started),
                    _ => glass_ui::pacing::wait(),
                };
                if paced.is_err() {
                    Input::wait_events(
                        scene.as_ref().map(|s| &s.host),
                        &[watch.handle()],
                        wait.min(Duration::from_millis(16)),
                    )
                    .map_err(at("frame fallback"))?;
                }
            } else if event.is_none() {
                Input::wait_events(scene.as_ref().map(|s| &s.host), &[watch.handle()], wait)
                    .map_err(at("wait"))?;
            }
            Ok(false)
        })();
        match pass {
            Ok(false) => {}
            Ok(true) => return Err(at("worker")("dock worker")),
            // A failed pass (a DWM or composition hiccup, a lost device; logged by `at`): the
            // Dock is built again in place on this thread, the worker and hooks kept. Five in a
            // minute hand the error to the shell's back-off.
            Err(e) => {
                let now = std::time::Instant::now();
                failures.retain(|t| now.duration_since(*t) < Duration::from_secs(60));
                if failures.len() >= 5 {
                    return Err(e);
                }
                failures.push(now);
                popups = popups::Popups::default();
                actions = actions::Actions::default();
                scene = None;
                generation = None;
                let _ = ui.resume_device();
            }
        }
    }
    Ok(())
}
/// Capture only this synthetic host. The opaque pattern supplies its entire backdrop.
pub fn comparison(ui: &Ui, material: glass_ui::Material, bg: u32, state: &str) -> Result<Node> {
    let mut slots = Cache::default().slots(
        glass_core::dock::FIXED
            .into_iter()
            .map(|f| Item {
                key: Key::Fixed(f),
                pinned: true,
                windows: vec![],
            })
            .collect(),
        &HashMap::new(),
    );
    if state == "running" {
        slots[1]
            .item
            .windows
            .push(glass_sys::desktop::dock::AppWindow {
                id: 0,
                pid: 0,
                path: String::new(),
                aumid: None,
                minimized: true,
                foreground: false,
                tucked: false,
            });
    }
    if state == "magnified" {
        slots[3].downloading = true
    }
    Ok(draw::frame(ui, &slots, 42, Edge::Bottom, 900, material, bg)?.tree)
}
pub fn material_proof() -> Result<()> {
    use glass_ui::{Paint, diagnostics::Observer};
    let ui = Ui::new_proof()?;
    let slots = Cache::default().slots(
        glass_core::dock::FIXED
            .into_iter()
            .map(|k| Item {
                key: Key::Fixed(k),
                pinned: true,
                windows: vec![],
            })
            .collect(),
        &HashMap::new(),
    );
    let display = preview::display();
    for name in ["clear", "ocean", "rose", "frosted"] {
        if Fullscreen::default().active(&[])? {
            return Err("covered".into());
        }
        let style = glass_ui::Material {
            wash: glass_core::glass_color(name),
            frosted: name == "frosted",
            ..Default::default()
        };
        let dock = draw::frame(&ui, &slots, 42, Edge::Bottom, 900, style, 0xfdf4e6)?.tree;
        let (w, h) = dock.size();
        let h = h + 8;
        if h * display.percent > 25600 {
            return Err("scale".into());
        }
        let mut children = vec![];
        for x in (0..w).step_by(32) {
            let argb = [0xfffdf4e6, 0xffa4dafe, 0xfff8bdac, 0xfffcf5f5][x as usize / 32 % 4];
            children.push((
                x,
                0,
                Node::leaf(
                    32.min(w - x),
                    h,
                    Paint::Rect {
                        argb,
                        radius: 0.,
                        border: None,
                    },
                )?,
            ));
        }
        children.push((0, 0, dock));
        let tree = Node::leaf(w, h, Paint::Empty)?
            .transparent()
            .with_children(children)?;
        let mut host = ui.host(Kind::Bar, &tree, 0, false)?;
        host.place([0, display.preview_y(h)], 0., 0)?;
        host.show_inactive()?;
        let wait = |ms| -> Result<()> {
            let start = std::time::Instant::now();
            while start.elapsed() < Duration::from_millis(ms) {
                Input::pump(&mut [])?;
                Input::wait(&host, Duration::from_millis(10))?;
            }
            Ok(())
        };
        wait(300)?;
        let mut observer = Observer::new(&host)?;
        let path = format!("dock-{name}.png");
        let mut saved = false;
        for _ in 0..60 {
            wait(16)?;
            let mut valid = true;
            if observer.inspect_bar(Path::new(&path), |width, height, bytes| {
                if name == "ocean" {
                    for dip in [48, 80, 112, 144] {
                        let x = width as usize * dip / w as usize;
                        let y = height as usize * 59 / h as usize;
                        let offset = (y * width as usize + x) * 4;
                        let sample = u32::from_le_bytes(
                            bytes[offset..offset + 4].try_into().expect("pixel"),
                        );
                        let (angle, c) = glass_core::hue(sample);
                        let delta = (angle - glass_core::hue(style.wash).0).abs();
                        valid &= delta.min(360. - delta) <= 20. && c >= 24;
                    }
                }
            })? {
                if !valid {
                    return Err("ocean hue".into());
                }
                saved = true;
                break;
            }
        }
        if !saved {
            return Err("material capture".into());
        }
    }
    Ok(())
}
pub fn proof(visible: bool) -> Result<()> {
    use glass_core::dock::FIXED;
    use glass_sys::desktop::dock::AppWindow;
    let ui = if visible {
        Ui::new()?
    } else {
        Ui::new_proof()?
    };
    let mut cache = Cache::default();
    let mut slots = cache.slots(
        FIXED
            .into_iter()
            .map(|f| Item {
                key: Key::Fixed(f),
                pinned: true,
                windows: vec![],
            })
            .collect(),
        &HashMap::new(),
    );
    slots[1].item.windows.push(AppWindow {
        id: 0,
        pid: 0,
        path: String::new(),
        aumid: None,
        minimized: true,
        foreground: false,
        tucked: false,
    });
    slots[2].badge = 102;
    slots[3].downloading = true;
    if visible {
        let motion = Motion::resolve(
            Preset::Default,
            "layout",
            |_| None,
            glass_ui::windows_motion()?,
            false,
            false,
        );
        let mut scene = Scene::present(
            &ui,
            None,
            slots,
            (48, Default::default(), 0x182233),
            Edge::Bottom,
            motion,
            false,
        )?;
        // Only the fixture must be visible over a maximized app. Windows
        // rejects CreateForWindow on an unshown Dock (E_INVALIDARG).
        if scene.away {
            scene.away = false;
            scene.host.show_inactive()?;
        }
        popups::live_proof(&ui, &mut scene, motion)?;
        use glass_ui::diagnostics::{Observer, presentation_counts};
        let start = std::time::Instant::now();
        scene.fx.start(scene.keys[1]);
        let extent = scene.host.window_extent()?;
        let mut observer = Observer::new(&scene.host).map_err(|e| format!("observer: {e}"))?;
        let before = presentation_counts()?;
        let (first, last) = (scene.centers[0], scene.centers[scene.centers.len() - 1]);
        let (mut frames, mut ticks) = (vec![], vec![]);
        // The pointer sweeps along the dock and back, one sample per vblank, while
        // the second tile bounces: continuous magnify plus the launch hops.
        while start.elapsed() < Duration::from_millis(2400) {
            let t = start.elapsed().as_secs_f32();
            scene.fx.sweep = (t < 1.6).then(|| {
                let u = t / 0.8;
                first + (last - first) * if u > 1. { 2. - u } else { u }
            });
            let tick = std::time::Instant::now();
            scene
                .tick(motion, true, Edge::Bottom)
                .map_err(|e| format!("tick: {e}"))?;
            ticks.push(tick.elapsed().as_secs_f64() * 1000.);
            if scene.host.window_extent()? != extent {
                return Err("dock resized".into());
            }
            if let Some(Event::Close) = scene.input.poll(&mut scene.host, &scene.keys)? {
                break;
            }
            glass_ui::flush_frame()?;
            while let Some(t) = observer.time()? {
                frames.push(t)
            }
        }
        let after = presentation_counts()?;
        let mut gaps: Vec<f64> = frames
            .windows(2)
            .map(|w| (w[1] - w[0]) as f64 / 1e4)
            .collect();
        // Gaps over 100 ms are rests between hops (nothing changed), not late frames.
        gaps.retain(|g| *g < 100.);
        if gaps.is_empty() {
            return Err("no continuous Dock frame samples".into());
        }
        gaps.sort_by(f64::total_cmp);
        let late = gaps.iter().filter(|g| **g > 12.5).count();
        ticks.sort_by(f64::total_cmp);
        let pick = |v: &[f64], q: f64| {
            v.get(((v.len() as f64 * q) as usize).min(v.len().saturating_sub(1)))
                .copied()
                .unwrap_or(0.)
        };
        let report = format!(
            "frames={} avg_ms={:.3} p99_ms={:.3} worst_ms={:.3} late={late} missed={} dropped={} tick_p99_ms={:.3} tick_max_ms={:.3}",
            frames.len(),
            gaps.iter().sum::<f64>() / gaps.len().max(1) as f64,
            pick(&gaps, 0.99),
            pick(&gaps, 1.),
            after.0 - before.0,
            after.1 - before.1,
            pick(&ticks, 0.99),
            pick(&ticks, 1.),
        );
        println!("{report}");
        std::fs::write("dock-frames.txt", report)?;
        return Ok(());
    }
    popups::proof(&ui)?;
    let spring = Motion::resolve(Preset::Default, "layout", |_| None, true, false, false);
    let mut host = ui.host(
        Kind::Bar,
        &draw::frame(
            &ui,
            &slots,
            48,
            Edge::Bottom,
            900,
            Default::default(),
            0x182233,
        )?
        .tree,
        150,
        false,
    )?;
    for (live, fade, instant) in [
        (true, false, false),
        (false, true, false),
        (false, false, true),
    ] {
        host.download(
            slots[3].id + 7,
            Motion {
                live,
                fade,
                instant,
                ..spring
            },
        )?;
    }
    for mask in (0..64u32).chain((0..64).rev()) {
        let mut items = vec![Item {
            key: Key::Folder(String::new()),
            pinned: true,
            windows: vec![],
        }];
        items.extend(
            FIXED
                .into_iter()
                .enumerate()
                .filter(|(i, _)| mask & (1 << i) != 0)
                .map(|(_, k)| Item {
                    key: Key::Fixed(k),
                    pinned: true,
                    windows: vec![],
                }),
        );
        let subset = cache.slots(items, &HashMap::new());
        let frame = draw::frame(
            &ui,
            &subset,
            48,
            Edge::Bottom,
            900,
            Default::default(),
            0x182233,
        )?;
        if frame.areas.len() != mask.count_ones() as usize + 1 {
            return Err("switch".into());
        }
        host.animate_tree(frame.tree, spring)?;
        host.regions(&frame.areas)?;
    }
    for edge in [Edge::Bottom, Edge::Left, Edge::Right] {
        let frame = draw::frame(&ui, &slots, 48, edge, 900, Default::default(), 0x182233)?;
        for pct in [100, 150, 200] {
            let (w, h) = frame.tree.size();
            let pixels = ui.offscreen(&frame.tree, pct)?;
            if !pixels.as_chunks::<4>().0.iter().any(|p| p[3] > 245) {
                return Err("empty dock".into());
            }
            if edge == Edge::Bottom {
                glass_ui::diagnostics::png(
                    Path::new(&format!("dock-{pct}.png")),
                    w * pct / 100,
                    h * pct / 100,
                    pixels,
                )?;
            }
        }
    }
    Ok(())
}
/// Frame stats from WGC timestamps (100 ns). Count every gap in a continuous sweep.
#[cfg(test)]
fn stats(frames: &[i64], before: (u64, u64), continuous: bool) -> Result<String> {
    let after = glass_ui::diagnostics::presentation_counts()?;
    let (_, period, _) = glass_ui::diagnostics::refresh_grid()?;
    let late_ms = 1.5 * period as f64 / 1e4;
    let mut gaps: Vec<f64> = frames
        .windows(2)
        .map(|w| (w[1] - w[0]) as f64 / 1e4)
        .filter(|g| continuous || *g < 100.)
        .collect();
    if gaps.is_empty() {
        return Err("no captured intervals".into());
    }
    gaps.sort_by(f64::total_cmp);
    let pick = |q: f64| gaps[((gaps.len() as f64 * q) as usize).min(gaps.len().saturating_sub(1))];
    Ok(format!(
        "frames={} avg_ms={:.3} p99_ms={:.3} worst_ms={:.3} late={} missed={} dropped={}",
        frames.len(),
        gaps.iter().sum::<f64>() / gaps.len().max(1) as f64,
        pick(0.99),
        pick(1.),
        gaps.iter().filter(|g| **g > late_ms).count(),
        after.0.saturating_sub(before.0),
        after.1.saturating_sub(before.1),
    ))
}
/// On screen (V2's own test dock, ~6 s): magnify sweep + launch hops + a drag reorder with
/// drop, timed from WGC frames; then still shots. `DOCK_SHOTS` = folder for the PNGs.
#[test]
#[ignore = "on screen: shows a test dock; run by hand"]
fn on_screen_motion() -> Result<()> {
    use glass_ui::diagnostics::{Observer, presentation_counts};
    let out = PathBuf::from(std::env::var("DOCK_SHOTS")?);
    let ui = Ui::new()?;
    if Fullscreen::default().active(&[])? {
        return Err("a fullscreen app is up".into());
    }
    let app = |p: &str| Item {
        key: Key::App(Identity::Exe(p.into())),
        pinned: true,
        windows: vec![],
    };
    let mut items = vec![app(r"C:\Test\one.exe"), app(r"C:\Test\two.exe")];
    items.extend(glass_core::dock::FIXED.into_iter().map(|f| Item {
        key: Key::Fixed(f),
        pinned: true,
        windows: vec![],
    }));
    let slots = Cache::default().slots(items, &HashMap::new());
    let motion = Motion::resolve(
        Preset::Default,
        "layout",
        |_| None,
        glass_ui::windows_motion()?,
        false,
        false,
    );
    let style = (48, Default::default(), 0x182233);
    let mut scene = Scene::present(&ui, None, slots, style, Edge::Bottom, motion, false)?;
    let mut pop = popups::Popups::default();
    let settle = |scene: &mut Scene, ms: u64| -> Result<()> {
        let end = std::time::Instant::now() + Duration::from_millis(ms);
        while std::time::Instant::now() < end {
            scene.tick(motion, true, Edge::Bottom)?;
            Input::pump(&mut [])?;
            glass_ui::flush_frame()?;
        }
        Ok(())
    };
    settle(&mut scene, 400)?;
    // Timed pass.
    let mut observer = Observer::new(&scene.host)?;
    let before = presentation_counts()?;
    let (first, last) = (scene.centers[0], scene.centers[scene.centers.len() - 1]);
    let held = scene.keys[0];
    let mut frames = vec![];
    let mut dropped = false;
    scene.fx.start(scene.keys[3]);
    let start = std::time::Instant::now();
    while start.elapsed() < Duration::from_millis(3400) {
        let t = start.elapsed().as_secs_f32();
        if t < 1.6 {
            let u = t / 0.8;
            scene.fx.sweep = Some(first + (last - first) * if u > 1. { 2. - u } else { u });
        } else if t < 2.6 {
            // Pick up the first app and carry it past the next two tiles.
            let x = scene.centers[0] + (t - 1.6) * 2.2 * scene.pitch;
            scene.fx.sweep = Some(x);
            let dx = ((x - scene.centers[0]) * scene.host.scale()) as i32 + 20;
            scene.drag(held, [dx, 0], Edge::Bottom);
        } else if !dropped {
            dropped = true;
            if let Some((slots, _)) = scene.drop_tile(motion) {
                scene =
                    Scene::present(&ui, Some(scene), slots, style, Edge::Bottom, motion, false)?;
            }
        }
        scene.tick(motion, true, Edge::Bottom)?;
        Input::pump(&mut [])?;
        glass_ui::flush_frame()?;
        while let Some(t) = observer.time()? {
            frames.push(t)
        }
    }
    let report = stats(&frames, before, false)?;
    for w in frames.windows(2) {
        let g = (w[1] - w[0]) as f64 / 1e4;
        if g > 12.5 && g < 100. {
            println!(
                "late gap {g:.2} ms at {:.0} ms",
                (w[0] - frames[0]) as f64 / 1e4
            );
        }
    }
    println!(
        "dock {report} order={:?}",
        scene
            .slots
            .iter()
            .map(|s| s.name.clone())
            .collect::<Vec<_>>()
    );
    drop(observer);
    if scene.keys[0] == held {
        return Err("drop did not reorder".into());
    }
    // Still shots.
    let shot = |scene: &Scene, name: &str| -> Result<()> {
        let mut o = Observer::new(&scene.host)?;
        for _ in 0..30 {
            glass_ui::flush_frame()?;
            if o.save_bar(&out.join(name))? {
                return Ok(());
            }
        }
        Err(format!("shot {name}").into())
    };
    scene.fx.sweep = Some(scene.centers[2]);
    settle(&mut scene, 350)?;
    shot(&scene, "dock-magnify.png")?;
    scene.fx.sweep = None;
    scene.fx.hover = None;
    settle(&mut scene, 350)?;
    scene.fx.start(scene.keys[1]);
    settle(&mut scene, 210)?;
    shot(&scene, "dock-bounce-mid-hop.png")?;
    settle(&mut scene, 900)?;
    let held = scene.keys[1];
    scene.fx.sweep = Some(scene.centers[1] + 1.3 * scene.pitch);
    scene.drag(
        held,
        [(1.3 * scene.pitch * scene.host.scale()) as i32, 0],
        Edge::Bottom,
    );
    settle(&mut scene, 350)?;
    shot(&scene, "dock-reorder-mid-drag.png")?;
    if let Some((slots, _)) = scene.drop_tile(motion) {
        scene = Scene::present(&ui, Some(scene), slots, style, Edge::Bottom, motion, false)?;
    }
    scene.fx.sweep = None;
    settle(&mut scene, 400)?;
    let named = scene.keys[2];
    pop.event(
        &ui,
        &mut scene,
        Some((0, Event::Hover(Some(named)))),
        Edge::Bottom,
        true,
        motion,
    )?;
    settle(&mut scene, 300)?;
    let tip = pop.tip_host().ok_or("tooltip")?;
    let mut o = Observer::new(tip)?;
    let mut saved = false;
    for _ in 0..30 {
        glass_ui::flush_frame()?;
        if o.save_bar(&out.join("dock-tooltip.png"))? {
            saved = true;
            break;
        }
    }
    if !saved {
        return Err("tooltip shot".into());
    }
    std::fs::write(out.join("dock-frames.txt"), report)?;
    Ok(())
}
/// Hidden compositor proof (`--dock-proof`); its PNGs go to `DOCK_SHOTS`. Run alone.
#[test]
#[ignore = "changes the working directory; run by hand"]
fn hidden_proof() -> Result<()> {
    std::env::set_current_dir(std::env::var("DOCK_SHOTS")?)?;
    proof(false)
}
/// An open (unpinned) app dragged in among the pins is kept there (V1); pulled away
/// from the Dock it stays open and unpinned. Hidden host, nothing shown.
#[test]
fn each_dock_row_times_its_own_effect() -> Result<()> {
    let of = |off: &str| {
        Motions::of(|id| {
            let key = format!("anim_{off}");
            Motion::resolve(
                Preset::Default,
                id,
                |k| (k == key).then_some("0"),
                true,
                false,
                false,
            )
        })
    };
    let off = |m: Motions| {
        [
            m.layout, m.magnify, m.launch, m.minimize, m.bell, m.download, m.progress, m.trash,
            m.colour,
        ]
        .map(|m| m.instant)
    };
    for (i, id) in [
        "layout",
        "dock_magnify",
        "dock_launch",
        "minimize",
        "bell",
        "download",
        "dock_progress",
        "trash",
        "glass_colour",
    ]
    .into_iter()
    .enumerate()
    {
        assert_eq!(off(of(id)), std::array::from_fn(|n| n == i), "{id}");
    }
    let ui = Ui::new()?;
    let pin = |p: &str| Item {
        key: Key::App(Identity::Exe(p.into())),
        pinned: true,
        windows: vec![],
    };
    let trash = Item {
        key: Key::Fixed(glass_core::dock::Fixed::Trash),
        pinned: true,
        windows: vec![],
    };
    let slots = Cache::default().slots(vec![pin(r"c:\test\one.exe"), trash], &HashMap::new());
    let style = (48, Default::default(), 0x182233);
    for row in ["", "minimize", "dock_launch", "dock_magnify"] {
        let m = of(row);
        let mut s = Scene::present(&ui, None, slots.clone(), style, Edge::Bottom, m, true)?;
        // Minimise window off: the window minimises without the genie.
        assert_eq!(s.animate, row != "minimize", "{row}");
        s.fx.start(s.keys[0]);
        s.fx.sweep = Some(s.centers[0]);
        s.files.binned.set(true);
        s.tick(m, true, Edge::Bottom)?;
        // App launch off: no hop. Magnification off: it jumps to size, no easing.
        assert_eq!(s.fx.launching(), row != "dock_launch", "{row}");
        assert_eq!(s.fx.strength() == 1., row == "dock_magnify", "{row}");
        assert!(!s.files.binned.get());
        s.rise_icons(Edge::Bottom, m.layout)?;
    }
    Ok(())
}
#[test]
fn landing_squash_and_dive_follow_their_switches() -> Result<()> {
    let ui = Ui::new()?;
    let item = Item {
        key: Key::App(Identity::Exe(r"c:\test\one.exe".into())),
        pinned: true,
        windows: vec![],
    };
    let slots = Cache::default().slots(vec![item.clone()], &HashMap::new());
    let style = (48, Default::default(), 0x182233);
    for (key, value) in [
        ("", "0"),
        ("anim_dock_squash", "0"),
        ("anim_minimize_dive", "0"),
        ("reduce_motion", "1"),
    ] {
        let m = Motions::of(|id| {
            Motion::resolve(
                Preset::Default,
                id,
                |k| (k == key).then_some(value),
                true,
                false,
                false,
            )
        });
        let squashes = key != "anim_dock_squash" && key != "reduce_motion";
        let dives = key != "anim_minimize_dive" && key != "reduce_motion";
        // A left Dock: the squash pivots on the icon's left side, the hop on its bottom.
        let s = Scene::present(&ui, None, slots.clone(), style, Edge::Left, m, true)?;
        assert_eq!(s.dive, dives.then_some(-1), "{key}");
        let art = s.keys[0] + 4;
        // Its own pivot: half way down the left side (untouched layers have 0, 0).
        let pivoted = |s: &Scene| -> Result<bool> {
            let c = s.host.layer(art)?.CenterPoint()?;
            Ok(c.X == 0. && c.Y > 0.)
        };
        s.land(&item.key, m, Edge::Left)?;
        assert_eq!(pivoted(&s)?, squashes, "drop {key}");
        drop(s);
        let mut s = Scene::present(&ui, None, slots.clone(), style, Edge::Left, m, true)?;
        let art = s.keys[0] + 4;
        s.fx.start(s.keys[0]);
        s.tick(m, true, Edge::Left)?;
        let c = s.host.layer(art)?.CenterPoint()?;
        assert_eq!(c.X == 0. && c.Y > 0., squashes, "launch {key}");
        // A badge arriving mid-hop must not move the squash pivot to the icon's top.
        if squashes {
            let mut badged = slots.clone();
            badged[0].badge = 1;
            let s = Scene::present(&ui, Some(s), badged, style, Edge::Left, m, true)?;
            assert!(pivoted(&s)?, "bell {key}");
        }
    }
    Ok(())
}
#[test]
fn drag_open_app_into_pins() -> Result<()> {
    use glass_sys::desktop::dock::AppWindow;
    let ui = Ui::new_proof()?;
    let app = |p: &str, pinned: bool| Item {
        key: Key::App(Identity::Exe(p.into())),
        pinned,
        windows: if pinned {
            vec![]
        } else {
            vec![AppWindow {
                id: 1,
                pid: 1,
                path: p.into(),
                aumid: None,
                minimized: false,
                foreground: false,
                tucked: false,
            }]
        },
    };
    let fixed = |f| Item {
        key: Key::Fixed(f),
        pinned: true,
        windows: vec![],
    };
    use glass_core::dock::Fixed::{Apps, Trash};
    let items = vec![
        app(r"c:\test\one.exe", true),
        fixed(Apps),
        app(r"c:\test\open.exe", false),
        fixed(Trash),
    ];
    let slots = Cache::default().slots(items, &HashMap::new());
    let motion = Motion::resolve(Preset::Default, "layout", |_| None, true, false, false);
    let style = (48, Default::default(), 0x182233);
    let open = Key::App(Identity::Exe(r"c:\test\open.exe".into()));
    // The open app exits while the pointer is held. Its old index now
    // belongs to Trash, which must never be moved or pinned by this drag.
    let mut scene = Scene::present(&ui, None, slots.clone(), style, Edge::Bottom, motion, true)?;
    let id = scene.keys[2];
    scene.fx.sweep = Some(scene.centers[0]);
    scene.drag(id, [-300, 0], Edge::Bottom);
    let mut shortened = slots.clone();
    shortened.remove(2);
    let mut scene = Scene::present(
        &ui,
        Some(scene),
        shortened,
        style,
        Edge::Bottom,
        motion,
        true,
    )?;
    assert!(scene.release_tile(id, motion).is_none());
    for (off, pinned) in [(true, false), (false, true)] {
        let mut scene =
            Scene::present(&ui, None, slots.clone(), style, Edge::Bottom, motion, true)?;
        let id = scene.keys[2];
        // Carried left past the first pin's centre (and, the first time, far up off the Dock).
        scene.fx.sweep = Some(scene.centers[0] - 4.);
        let dx = ((scene.centers[0] - 4. - scene.centers[2]) * scene.host.scale()) as i32;
        let dy = if off { -400 } else { 0 };
        scene.drag(id, [dx, dy], Edge::Bottom);
        scene.tick(motion, true, Edge::Bottom)?;
        scene.cancel_drag(motion);
        assert!(scene.release_tile(id, motion).is_none());
        scene.drag(id, [dx, dy], Edge::Bottom);
        assert!(scene.release_tile(scene.keys[0], motion).is_none());
        scene.drag(id, [dx, dy], Edge::Bottom);
        let dropped = scene.release_tile(id, motion);
        match dropped {
            Some((slots, motion::Edit::Pin(key, after))) => {
                assert!(pinned && key == open && after.is_none());
                assert!(slots[0].item.key == open && slots[0].item.pinned);
                // The running dot moved across a divider with its app.
                scene = Scene::present(&ui, Some(scene), slots, style, Edge::Bottom, motion, true)?;
                scene.fx.sweep = Some(scene.centers[0]);
                scene.tick(motion, true, Edge::Bottom)?;
                assert!(scene.host.layer(draw::DOT + scene.keys[0]).is_ok());
            }
            None => assert!(!pinned),
            _ => return Err("unexpected pin change".into()),
        }
    }
    Ok(())
}

/// On screen (V2's own test dock, ~6 s; `DOCK_SHOTS`): slow and fast pointer sweeps past both
/// ends, checked on every captured frame: no icon pixel without plate above it or beside it
/// (an icon out of the plate), and how far the plate's width moves from one frame to the next.
#[test]
#[ignore = "on screen: shows a test dock; run by hand"]
fn magnify_frames_stay_inside() -> Result<()> {
    use glass_ui::diagnostics::Observer;
    let out = PathBuf::from(std::env::var("DOCK_SHOTS")?);
    let ui = Ui::new()?;
    if Fullscreen::default().active(&[])? {
        return Err("a fullscreen app is up".into());
    }
    let app = |p: &str| Item {
        key: Key::App(Identity::Exe(p.into())),
        pinned: true,
        windows: vec![],
    };
    let mut items = vec![app(r"C:\Test\one.exe"), app(r"C:\Test\two.exe")];
    items.extend(glass_core::dock::FIXED.into_iter().map(|f| Item {
        key: Key::Fixed(f),
        pinned: true,
        windows: vec![],
    }));
    let slots = Cache::default().slots(items, &HashMap::new());
    let motion = Motion::resolve(Preset::Default, "layout", |_| None, true, false, false);
    let style = (48, Default::default(), 0x182233);
    let mut scene = Scene::present(&ui, None, slots, style, Edge::Bottom, motion, false)?;
    if scene.away {
        scene.away = false;
        scene.host.show_inactive()?;
    }
    let (first, last) = (scene.centers[0], scene.centers[scene.centers.len() - 1]);
    let (from, to) = (first - scene.pitch * 0.6, last + scene.pitch * 0.6);
    // Optional video source frames from this synthetic HWND alone.
    let record = std::env::var_os("DOCK_RECORD").is_some();
    let scale = scene.host.scale();
    // Per frame: (icon pixels with no plate above, with no plate beside, plate width px).
    // Icons are opaque and coloured; the glass plate is translucent in a window capture.
    let check = |w: u32, h: u32, px: &[u8]| {
        let at = |x: u32, y: u32| {
            let i = ((y * w + x) * 4) as usize;
            let (b, g, r, a) = (px[i], px[i + 1], px[i + 2], px[i + 3]);
            let spread = r.max(g).max(b) - r.min(g).min(b);
            (a >= 120, a >= 250 && spread >= 30)
        };
        let plate = |x: u32, y: u32| {
            let (seen, icon) = at(x, y);
            seen && !icon
        };
        // Plate pixels above each pixel in its column and left of it in its row (prefix
        // counts); an icon pixel needs more than its own anti-aliased edge on each side.
        let (wu, hu) = (w as usize, h as usize);
        let mut above = vec![0u32; wu * hu];
        let mut left = vec![0u32; wu * hu];
        let mut rows = vec![0u32; hu];
        for y in 0..h {
            for x in 0..w {
                let (i, p) = ((y * w + x) as usize, u32::from(plate(x, y)));
                above[i] = if y > 0 {
                    above[i - wu] + u32::from(plate(x, y - 1))
                } else {
                    0
                };
                left[i] = if x > 0 {
                    left[i - 1] + u32::from(plate(x - 1, y))
                } else {
                    0
                };
                rows[y as usize] += p;
            }
        }
        let (mut top, mut side) = (0, 0);
        for y in 0..h {
            for x in 0..w {
                if !at(x, y).1 {
                    continue;
                }
                let i = (y * w + x) as usize;
                let right = rows[y as usize] - left[i] - u32::from(plate(x, y));
                if above[i] < 6 {
                    top += 1;
                }
                if left[i] < 6 || right < 6 {
                    side += 1;
                }
            }
        }
        // The plate's flat middle row: its width (icons included if they poke out).
        let row = h.saturating_sub((33. * scale) as u32);
        let seen: Vec<_> = (0..w).filter(|&x| at(x, row).0).collect();
        let span = seen.last().map_or(0, |r| r - seen[0]) as i32;
        (top, side, span)
    };
    let mut report = String::new();
    for (name, ms) in [("slow", 1600f32), ("fast", 350.)] {
        scene.fx.sweep = Some(from);
        let end = std::time::Instant::now() + Duration::from_millis(500);
        while std::time::Instant::now() < end {
            scene.tick(motion, true, Edge::Bottom)?;
            Input::pump(&mut [])?;
            glass_ui::flush_frame()?;
        }
        let mut observer = Observer::new(&scene.host)?;
        let mut frames = vec![];
        let start = std::time::Instant::now();
        while start.elapsed().as_secs_f32() * 1000. < ms * 2. + 400. {
            let u = (start.elapsed().as_secs_f32() * 1000. / ms).min(2.);
            scene.fx.sweep = Some(from + (to - from) * if u > 1. { 2. - u } else { u });
            scene.tick(motion, true, Edge::Bottom)?;
            Input::pump(&mut [])?;
            glass_ui::flush_frame()?;
            let mut seen = None;
            let frame =
                record.then(|| out.join(format!("{name}-{:08}.png", start.elapsed().as_millis())));
            observer.inspect_fixture(frame.as_deref(), |w, h, px| seen = Some(check(w, h, px)))?;
            frames.extend(seen);
        }
        let outside = frames.iter().filter(|f| f.0 + f.1 > 0).count();
        let worst = frames.iter().map(|f| f.0.max(f.1)).max().unwrap_or(0);
        let jump = frames
            .windows(2)
            .map(|p| (p[1].2 - p[0].2).abs())
            .max()
            .unwrap_or(0);
        let (lo, hi) = frames
            .iter()
            .fold((i32::MAX, 0), |(l, h), f| (l.min(f.2), h.max(f.2)));
        report += &format!(
            "{name}: frames={} frames_with_icon_outside={outside} worst_pixels={worst} \
             plate_px={lo}..{hi} biggest_width_step_px={jump}\n",
            frames.len()
        );
    }
    std::fs::write(out.join("dock-frame-check.txt"), &report)?;
    print!("{report}");
    Ok(())
}
/// The Dock part keeps running (shell restarts showed 0x8001010E). Shows a preview Dock ~12 s.
#[test]
#[ignore = "on screen: shows a preview dock; run by hand"]
fn preview_dock_keeps_running() {
    let t = std::thread::spawn(|| run().map_err(|e| format!("{e:?}")));
    std::thread::sleep(Duration::from_secs(12));
    let _ = preview::Watch::quit();
    let r = t.join().expect("dock thread");
    assert!(r.is_ok(), "{r:?}");
}

/// On screen (V2's own test dock, ~5 s; `DOCK_SHOTS`): the Dock at rest and magnified at its
/// left end, middle and right end (two running apps show their dots), then a timed sweep
/// along the whole Dock from WGC frames (`dock-magnify-frames.txt`).
#[test]
#[ignore = "on screen: shows a test dock; run by hand"]
fn plate_magnify_pictures() -> Result<()> {
    plate_sweep(true)
}

/// No capture session, pixel reads or file writes during the sweep. DWM counters
/// describe the whole desktop; tick gaps describe only this Dock's updates.
#[test]
#[ignore = "on screen: shows a test dock; run by hand"]
fn plate_compositor_cadence() -> Result<()> {
    plate_sweep(false)
}

#[cfg(test)]
fn plate_sweep(capture: bool) -> Result<()> {
    use glass_ui::diagnostics::{
        Observer, clock, composition_counts, presentation_counts, refresh_grid,
    };
    let out = PathBuf::from(std::env::var("DOCK_SHOTS")?);
    let ui = Ui::new()?;
    if Fullscreen::default().active(&[])? {
        return Err("a fullscreen app is up".into());
    }
    // Timing uses the actual Dock settings, Start artwork, pins and window groups.
    // Never capture a desktop or write the app list. Pictures retain the opt-in
    // deterministic example below, separate from this live measurement.
    let (slots, style, motion) = if !capture {
        let dir =
            PathBuf::from(std::env::var_os("LOCALAPPDATA").ok_or("profile")?).join(r"GlassV2\Dock");
        if !dir.join("glass-v2-settings.txt").is_file() {
            return Err("no existing Dock settings".into());
        }
        let settings = glass_core::Settings::open(&dir, None)?;
        let shared = glass_core::settings_dir().map(|d| d.join("glass-v2-settings.txt"));
        let mut model = Model::load(&settings, shared.as_deref().filter(|p| p.is_file()))?;
        if model.edge != Edge::Bottom || !model.magnify {
            return Err("requires a magnifying bottom dock".into());
        }
        let groups = Tracker::default().snapshot()?;
        if groups.is_empty() {
            return Err("no actual window groups".into());
        }
        let items = model.reconcile(groups);
        let slots = Cache::default().slots(items, &pilot_data::Badges::default().counts(true));
        let motion = Motion::current(Preset::Default, "layout", |k| {
            model.motion.get(k).map(String::as_str)
        });
        glass_sys::tint::load();
        glass_sys::tint::draw_as(Some(glass_sys::tint::Surface::Dock));
        let style = (
            model.size,
            glass_ui::Material {
                wash: model.wash,
                frosted: model.frosted,
                ..Default::default()
            },
            preview::glass_tone(),
        );
        (slots, style, motion)
    } else {
        let open = glass_sys::desktop::dock::AppWindow {
            id: 0,
            pid: 0,
            path: String::new(),
            aumid: None,
            minimized: false,
            foreground: false,
            tucked: false,
        };
        let app = |p: &str, running: bool| Item {
            key: Key::App(Identity::Exe(p.into())),
            pinned: true,
            windows: if running { vec![open.clone()] } else { vec![] },
        };
        let mut items = vec![
            app(r"C:\Test\one.exe", true),
            app(r"C:\Test\two.exe", false),
            app(r"C:\Test\three.exe", true),
        ];
        items.extend(glass_core::dock::FIXED.into_iter().map(|f| Item {
            key: Key::Fixed(f),
            pinned: true,
            windows: vec![],
        }));
        let slots = Cache::default().slots(items, &HashMap::new());
        let motion = Motion::resolve(Preset::Default, "layout", |_| None, true, false, false);
        glass_sys::tint::load();
        glass_sys::tint::draw_as(Some(glass_sys::tint::Surface::Dock));
        // `DOCK_TONE`: the wallpaper tone (hex RGB) the plate and dots are drawn for.
        let tone = std::env::var("DOCK_TONE")
            .ok()
            .and_then(|t| u32::from_str_radix(&t, 16).ok())
            .unwrap_or(0x182233);
        let style = (48, Default::default(), tone);
        (slots, style, motion)
    };
    if slots.len() < 2 {
        return Err("not enough dock items".into());
    }
    let mut scene = Scene::present(&ui, None, slots, style, Edge::Bottom, motion, false)?;
    // A maximised window of the owner's would keep the test dock away.
    if scene.away {
        scene.away = false;
        scene.host.show_inactive()?;
    }
    // A fresh capture per shot: a running one hands out older queued frames first.
    let shot = |scene: &mut Scene, sweep: Option<f32>, name: &str| -> Result<()> {
        scene.fx.sweep = sweep;
        let end = std::time::Instant::now() + Duration::from_millis(500);
        while std::time::Instant::now() < end {
            scene.tick(motion, true, Edge::Bottom)?;
            Input::pump(&mut [])?;
            glass_ui::flush_frame()?;
        }
        let mut observer = Observer::new(&scene.host)?;
        for _ in 0..30 {
            glass_ui::flush_frame()?;
            if observer.save_bar(&out.join(name))? {
                return Ok(());
            }
        }
        Err(format!("shot {name}").into())
    };
    let (first, last) = (scene.centers[0], scene.centers[scene.centers.len() - 1]);
    if capture {
        shot(&mut scene, None, "dock-rest.png")?;
        shot(&mut scene, Some(first), "dock-magnify-left.png")?;
        shot(
            &mut scene,
            Some((first + last) / 2.),
            "dock-magnify-middle.png",
        )?;
        shot(&mut scene, Some(last), "dock-magnify-right.png")?;
    } else {
        // Same settled right-hand starting pose as the last picture.
        scene.fx.sweep = Some(last);
        let start = std::time::Instant::now();
        while start.elapsed() < Duration::from_millis(500) {
            scene.tick(motion, true, Edge::Bottom)?;
            Input::pump(&mut [])?;
            glass_ui::flush_frame()?;
        }
    }
    if !scene.host.visible() {
        return Err("test dock is hidden".into());
    }
    // Timed: the pointer runs from one end to the other and back (1.2 s each way).
    // The live path: each icon under the pointer also swaps the tooltip's name.
    let mut pop = popups::Popups::default();
    let warm = std::time::Instant::now();
    pop.event(&ui, &mut scene, None, Edge::Bottom, false, motion)?;
    let warm_ms = warm.elapsed().as_secs_f64() * 1e3;
    glass_ui::flush_frame()?;
    let mut observer = capture.then(|| Observer::new(&scene.host)).transpose()?;
    let mut frames = Vec::with_capacity(400);
    let mut tips = Vec::with_capacity(scene.keys.len() * 2);
    let mut cpu = Vec::with_capacity(400);
    let mut counts = Vec::with_capacity(401);
    let (_, period, _) = refresh_grid()?;
    let before = presentation_counts()?;
    if !capture {
        counts.push(composition_counts()?);
        frames.push(clock()?);
    }
    let start = std::time::Instant::now();
    let mut hover_clock = HoverClock::default();
    while start.elapsed() < Duration::from_millis(2400) {
        let u = start.elapsed().as_secs_f32() / 1.2;
        let x = first + (last - first) * if u > 1. { 2. - u } else { u };
        scene.fx.sweep = Some(x);
        let i = ((x - first) / scene.pitch).round() as usize;
        let hover = scene.keys.get(i).copied();
        let changed = scene.fx.hover != hover;
        let event = if changed {
            Some((0, Event::Hover(hover)))
        } else {
            hover.map(|id| (0, Event::Move(id)))
        };
        scene.fx.hover = hover;
        let t0 = std::time::Instant::now();
        scene.tick(motion, true, Edge::Bottom)?;
        let tip_start = std::time::Instant::now();
        pop.event(&ui, &mut scene, event, Edge::Bottom, false, motion)?;
        if changed {
            tips.push(tip_start.elapsed().as_secs_f64() * 1e3);
        }
        Input::pump(&mut [])?;
        cpu.push(t0.elapsed().as_secs_f64() * 1e3);
        hover_clock.wait(&scene.host, t0)?;
        if let Some(observer) = &mut observer {
            while let Some(t) = observer.time()? {
                frames.push(t);
            }
        } else {
            frames.push(clock()?);
            counts.push(composition_counts()?);
        }
    }
    let report = stats(&frames, before, true)?;
    if !scene.host.visible() {
        return Err("test dock disappeared".into());
    }
    let source = if capture {
        "wgc".to_owned()
    } else {
        let (refresh, composed) = counts[0];
        let (r, c) = *counts.last().ok_or("missing DWM sample")?;
        if r <= refresh
            || c <= composed
            || counts
                .windows(2)
                .any(|p| p[1].0 < p[0].0 || p[1].1 < p[0].1)
        {
            return Err("DWM counters stalled or reset".into());
        }
        let (refreshes, composed) = (r - refresh, c - composed);
        let ticks = cpu.len();
        let skips: u64 = counts
            .windows(2)
            .map(|p| (p[1].0 - p[0].0).saturating_sub(1))
            .sum();
        let repeats = counts.windows(2).filter(|p| p[1].0 == p[0].0).count();
        let over = cpu.iter().filter(|ms| **ms > period as f64 / 1e4).count();
        format!(
            "ticks ticks={ticks} refreshes={refreshes} composed={composed} compose_deficit={} refresh_skips={skips} refresh_repeats={repeats} work_over_period={over}",
            refreshes.saturating_sub(composed)
        )
    };
    cpu.sort_by(f64::total_cmp);
    let cpu_max = cpu.last().ok_or("no sweep ticks")?;
    let cpu_p99 = cpu[cpu.len() * 99 / 100];
    let hz = 1e7 / period as f64;
    let tip = tips.iter().skip(1).fold(0f64, |a, b| a.max(*b));
    let line = format!(
        "source={source} refresh_hz={hz:.1} {report} cpu_p99_ms={cpu_p99:.3} cpu_max_ms={cpu_max:.3} tip_swaps={} warm_ms={warm_ms:.2} first_tip_ms={:.2} worst_swap_ms={tip:.2}\n",
        tips.len(),
        tips.first().copied().unwrap_or_default()
    );
    std::fs::write(
        out.join(if capture {
            "dock-magnify-frames.txt"
        } else {
            "dock-compositor.txt"
        }),
        &line,
    )?;
    print!("{line}");
    Ok(())
}

#[test]
#[ignore = "requires a running packaged desktop app and a live shell"]
fn live_package_icon_matches_shell() -> Result<()> {
    let _worker = status::Worker::new()?;
    let pid = std::env::var("GLASS_PROBE_PID")?.parse::<u32>()?;
    let groups = Tracker::default().snapshot()?;
    let real = groups
        .iter()
        .map(|group| Item {
            key: Key::App(group.identity.clone()),
            pinned: false,
            windows: group.windows.clone(),
        })
        .collect();
    let all = Cache::default().slots(real, &HashMap::new());
    eprintln!(
        "visible_groups={} missing_images={}",
        all.len(),
        all.iter().filter(|slot| slot.image.is_none()).count()
    );
    let group = groups
        .into_iter()
        .find(|g| g.windows.iter().any(|w| w.pid == pid))
        .ok_or("live window not grouped")?;
    let win = group
        .windows
        .iter()
        .find(|w| w.pid == pid)
        .ok_or("window gone")?;
    let package = glass_sys::app_names::app_id(pid).ok_or("no process app identity")?;
    let expected_name = glass_sys::app_names::of_app(&package).ok_or("missing Start label")?;
    if let Ok(label) = std::env::var("GLASS_PROBE_LABEL") {
        assert!(expected_name == label, "unexpected Start label");
    }
    let expected = if std::env::var_os("GLASS_PROBE_EXE_ART").is_some() {
        file_art(&win.path).ok_or("empty executable image")?
    } else {
        app_art(&package).ok_or("empty package image")?
    };
    let same = |img: &Image| {
        img.width == expected.width
            && img.height == expected.height
            && img.pixels == expected.pixels
    };
    let exe_match = file_art(&win.path).is_some_and(|i| same(&i));
    let folded_match = app_art(&package.to_lowercase()).is_some_and(|i| same(&i));
    eprintln!(
        "explicit={} exe_matches={exe_match} folded_matches={folded_match}",
        win.aumid.is_some()
    );
    let mut cache = Cache::default();
    let item = Item {
        key: Key::App(group.identity),
        pinned: false,
        windows: group.windows,
    };
    let mut pin = item.clone();
    pin.key = Key::App(Identity::Exe(pin.windows[0].path.to_lowercase()));
    pin.windows.clear();
    pin.pinned = true;
    cache.slots(vec![pin.clone()], &HashMap::new());
    let mut slots = cache.slots(vec![item], &HashMap::new());
    let slot = slots.pop().ok_or("missing slot")?;
    assert!(
        slot.image.as_ref().is_some_and(same),
        "dock image does not match the requested artwork"
    );
    assert!(slot.name == expected_name, "live label mismatch");
    let mut reopened = pin.clone();
    reopened.windows = slot.item.windows;
    for entry in [reopened, pin] {
        let slots = cache.slots(vec![entry], &HashMap::new());
        assert!(slots[0].image.as_ref().is_some_and(same));
        assert!(slots[0].name == expected_name, "pin label mismatch");
    }
    Ok(())
}
#[test]
fn the_oled_step_moves_the_dock_along_its_edge_only() -> Result<()> {
    assert_eq!(shifted([10, 20], Edge::Bottom, 2), [12, 20]);
    for side in [Edge::Left, Edge::Right] {
        assert_eq!(shifted([10, 20], side, -2), [10, 18]);
    }
    let ui = Ui::new_proof()?;
    let mut old: Option<Scene> = None;
    let mut home = [0; 2];
    for by in [0, 1, 2, 1, 0] {
        SHIFT.set(by);
        let s = rest_scene(&ui, old.take())?;
        if by == 0 {
            home = s.origin;
        }
        assert_eq!(s.origin, [home[0] + by, home[1]]);
        // What stands on the plate moves with it, and it is told only while the Dock is there.
        let plate = s.stands().ok_or("a plate")?;
        let (w, h) = (plate.rect[2] - plate.rect[0], plate.rect[3] - plate.rect[1]);
        assert!(plate.rect[0] >= s.origin[0] && w > 48 && h > 48 && !plate.pointer);
        old = Some(s);
    }
    let mut s = old.ok_or("a Dock")?;
    s.fx.hover = Some(s.slots[0].id);
    assert!(s.stands().is_some_and(|p| p.pointer));
    s.away = true;
    assert_eq!(s.stands(), None);
    Ok(())
}
#[cfg(test)]
fn rest_scene<'a>(ui: &'a Ui, old: Option<Scene<'a>>) -> Result<Scene<'a>> {
    let item = |f| Item {
        key: Key::Fixed(f),
        pinned: true,
        windows: vec![],
    };
    let items = glass_core::dock::FIXED.map(item).to_vec();
    let slots = Cache::default().slots(items, &HashMap::new());
    let style = (48, glass_ui::Material::default(), 0x182233);
    let motion = Motion::resolve(Preset::Default, "layout", |_| None, true, false, false);
    Scene::present(ui, old, slots, style, Edge::Bottom, motion, true)
}
#[test]
fn a_dock_called_out_is_at_full_strength() {
    use glass_sys::rest::Level::{Awake, Idle, Still};
    let ms = Duration::from_millis;
    for (level, called, since, to) in [
        (Idle, true, ms(0), 1.),
        (Idle, true, ms(10_000), 1.),
        (Still, true, ms(3_600_000), 1.),
        (Idle, true, ms(200_000), 0.55),
        (Idle, false, ms(300), 1.),
        (Idle, false, ms(2_000), 0.55),
        (Still, false, ms(2_000), 0.70),
        (Awake, false, ms(2_000), 1.),
    ] {
        let got = rest_opacity(level, called, since);
        assert_eq!(got, to, "{level:?} {called} {since:?}");
    }
    // The loop asks it (the needle is split: this file holds the test too).
    assert!(include_str!("lib.rs").contains(concat!("rest_", "opacity(l, away, since)")));
}
/// The composed Dock's brightness, read back from its frames.
#[test]
fn a_dimmed_dock_keeps_its_dim_and_slides_back_bright() -> Result<()> {
    let ui = Ui::new_proof()?;
    let motion = Motion::resolve(Preset::Default, "layout", |_| None, true, false, false);
    let mut s = rest_scene(&ui, None)?;
    let mut eye = glass_ui::diagnostics::Observer::proof(&s.host)?;
    // (a frame comes only when something changed: the last one still stands)
    let mut sum = 0.;
    let mut lit = |s: &Scene, ms: u64| -> Result<f32> {
        let start = std::time::Instant::now();
        while start.elapsed() < Duration::from_millis(ms) {
            Input::pump(&mut [])?;
            Input::wait(&s.host, Duration::from_millis(8))?;
            eye.inspect_fading(None, |_, _, px| {
                sum = px.as_chunks::<4>().0.iter().map(|p| f32::from(p[1])).sum();
            })?;
        }
        Ok(sum)
    };
    let full = lit(&s, 500)?;
    let idle = dimmed(glass_sys::rest::Level::Idle);
    s.dim(idle, motion)?;
    let dark = lit(&s, 1100)?;
    assert!(dark < full * 0.8, "{dark} of {full}");
    // A redraw while dimmed (the 1 px step too) keeps it.
    s = rest_scene(&ui, Some(s))?;
    let same = lit(&s, 300)?;
    assert!((same - dark).abs() < full * 0.03, "{same} {dark}");
    // Out and in again while dimmed: bright, then dim once it is asked again.
    s.slide(true, Edge::Bottom, motion)?;
    s.dim(idle, motion)?;
    assert!(s.dim == 1. && lit(&s, 350)? < full * 0.2);
    s.leaving = None;
    s.slide(false, Edge::Bottom, motion)?;
    s.dim(idle, motion)?;
    let back = lit(&s, 1200)?;
    assert!((back - dark).abs() < full * 0.05, "{back} {dark}");
    s.dim(1., motion)?;
    let awake = lit(&s, 400)?;
    assert!((awake - full).abs() < full * 0.03, "{awake} {full}");
    // Called out after a long idle time: the same pass asks for the rest dim, and it still
    // comes in whole.
    s.slide(true, Edge::Bottom, motion)?;
    lit(&s, 350)?;
    s.leaving = None;
    s.slide(false, Edge::Bottom, motion)?;
    let rest = rest_opacity(glass_sys::rest::Level::Idle, true, s.came.elapsed());
    s.dim(rest, motion)?;
    let called = lit(&s, 450)?;
    assert!((called - full).abs() < full * 0.05, "{called} {full}");
    Ok(())
}
