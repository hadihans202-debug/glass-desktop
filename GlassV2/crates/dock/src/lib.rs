#![forbid(unsafe_code)]
mod actions;
mod away;
pub mod budget;
mod draw;
mod motion;
mod popups;
use glass_core::dock::{Edge, Item, Key, Model};
use glass_sys::{
    desktop::{
        Fullscreen, WindowEvents,
        dock::{Identity, Tracker},
    },
    pilot_data::{self, Image},
    preview, status,
};
use glass_ui::{Event, Host, Input, Kind, Motion, Node, Preset, Ui};
pub use popups::quick_look;
use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::mpsc,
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
    downloading: bool,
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
// Some package icons are black stencil glyphs. Prefer the complete
// desktop artwork only when it has both dark ink and a light backing.
// A generic coloured EXE fallback must not replace real package art.
fn packaged_icon(id: &str, exe: &str) -> Option<Image> {
    let shell = draw::crop(pilot_data::app_icon(id).ok()?)?;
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
    if let Some(alt) = pilot_data::icon(exe).ok().and_then(draw::crop) {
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
                    self.next += 8;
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
                    let app = |id: &str| pilot_data::app_icon(id).ok().and_then(draw::crop);
                    let explicit = match &item.key {
                        Key::App(Identity::App(id)) => Some(id.as_str()),
                        _ => window.and_then(|w| w.aumid.as_deref()),
                    };
                    let img = profile()
                        .and_then(|(_, img)| img.clone())
                        .and_then(draw::crop)
                        .or_else(|| explicit.and_then(app))
                        .or_else(|| packaged_icon(package_id()?, &window?.path))
                        .or_else(|| {
                            let path = match &item.key {
                                Key::App(Identity::Exe(_)) => p,
                                _ => &window?.path,
                            };
                            pilot_data::icon(path).ok().and_then(draw::crop)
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
                    item,
                    image,
                    badge,
                    downloading: false,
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
                && a.name == b.name
                && a.badge == b.badge
                && a.downloading == b.downloading
                && match (&a.image, &b.image) {
                    (Some(x), Some(y)) => std::sync::Arc::ptr_eq(&x.pixels, &y.pixels),
                    (None, None) => true,
                    _ => false,
                }
        })
}
struct Scene<'a> {
    /// Files dropped on Trash (declared first: the window's hook goes before the window).
    drops: Option<glass_sys::desktop::dock::Drops>,
    /// The Trash tile on screen (physical [x, y, w, h]), for the drop hook.
    trash: std::rc::Rc<std::cell::Cell<Option<[i32; 4]>>>,
    /// Slid away (or sliding) because a window covers it; `leaving` hides it once out.
    away: bool,
    leaving: Option<glass_ui::Done>,
    host: Host<'a>,
    input: Input,
    keys: Vec<usize>,
    slots: Vec<Slot>,
    targets: HashMap<usize, [i32; 4]>,
    animate: bool,
    size: f32,
    areas: Vec<(usize, [u32; 4])>,
    span: u32,
    /// Unmagnified tile centres along the dock and the slot pitch, in DIP.
    centers: Vec<f32>,
    pitch: f32,
    /// Physical screen origin of the dock window.
    origin: [i32; 2],
    fx: motion::MotionState,
}
impl<'a> Scene<'a> {
    /// Where a window must be to cover the Dock (physical px).
    fn spot(&self) -> Option<[i32; 4]> {
        away::spot(
            self.targets.values().copied(),
            (12. * self.host.scale()) as i32,
        )
    }
    /// Slides out over its screen edge, then hides so nothing of it catches a click; slides
    /// back from where it is (V1 SlideOut 220 ms ease-in / SlideIn). Exit ~2/3 of the entry.
    fn slide(&mut self, away: bool, edge: Edge, motion: Motion) -> Result<()> {
        if self.away == away {
            return Ok(());
        }
        self.away = away;
        let depth = self.size + 42.;
        let offset = match edge {
            Edge::Bottom => [0., depth],
            Edge::Left => [-depth, 0.],
            Edge::Right => [depth, 0.],
        };
        let mut a = glass_ui::Appear {
            ms: 330.,
            offset,
            scale: 1.,
            curve: glass_ui::Curve::Enter,
            ..glass_ui::Appear::ENTER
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
            self.host.show_inactive()?;
            self.host.transition(draw::ROOT, a, false, motion)?;
        }
        Ok(())
    }
    fn present(
        ui: &'a Ui,
        old: Option<Self>,
        slots: Vec<Slot>,
        style: (u32, glass_ui::Material, u32),
        edge: Edge,
        motion: Motion,
        hidden: bool,
    ) -> Result<Self> {
        let d = preview::display();
        let scale = d.percent as f32 / 100.;
        let height = preview::screen_height() as i32;
        // V1's 8-DIP gap from the screen edge; a preview sits 120 DIP in, clear of V1's Dock.
        let gap = if preview::in_shell() { 8. } else { 120. };
        let bottom = height - (gap * scale) as i32;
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
        )
        .map_err(at("frame"))?;
        let (w, h) = frame.tree.size();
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
            Edge::Bottom => [(d.pixels - w) / 2, bottom - h],
            Edge::Left => [(gap * scale) as i32, (bottom - h) / 2],
            Edge::Right => [d.pixels - w - (gap * scale) as i32, (bottom - h) / 2],
        };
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
        let fresh = old.is_none();
        let kept = old
            .as_ref()
            .map(|s| (s.away, s.trash.clone()))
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
                let side = w.min(h).saturating_sub(10);
                let px = |n: u32| (n as f32 * host.scale()).round() as i32;
                (
                    *id,
                    [
                        origin[0] + px(x + (w - side) / 2),
                        origin[1] + px(y + (h - side) / 2),
                        px(side),
                        px(side),
                    ],
                )
            })
            .collect::<HashMap<_, _>>();
        let (mut away, trash) = kept;
        trash.set(
            slots
                .iter()
                .find(|s| s.item.key == Key::Fixed(glass_core::dock::Fixed::Trash))
                .and_then(|s| targets.get(&s.id).copied()),
        );
        // Files dropped on Trash go to the Recycle Bin (V1 DropFiles); elsewhere nothing.
        let drops = drops.or_else(|| {
            let tile = trash.clone();
            let inside = |[x, y]: [i32; 2], [l, t, w, h]: [i32; 4]| {
                x >= l && x < l + w && y >= t && y < t + h
            };
            (!hidden)
                .then(|| {
                    glass_sys::desktop::dock::Drops::accept(host.hwnd(), move |at, files| {
                        if tile.get().is_some_and(|r| inside(at, r)) {
                            glass_sys::desktop::dock::recycle(files)
                        }
                    })
                    .ok()
                })
                .flatten()
        });
        // Coming back (start, after a game) over a maximised window: it stays away, no flash.
        if fresh && !hidden {
            away = away::spot(targets.values().copied(), (12. * scale) as i32)
                .is_some_and(glass_sys::desktop::dock::covered);
        }
        fx.bind(&host, &slots, edge, (origin, pitch_dip))
            .map_err(at("bind"))?;
        for slot in slots
            .iter()
            .filter(|s| s.downloading && !continued.contains(&s.id))
        {
            host.download(slot.id + 7, motion).map_err(at("download"))?;
        }
        // A first notification swings the icon; the badge pops in as it swings.
        for slot in slots
            .iter()
            .filter(|s| s.badge > 0 && quiet.contains(&s.id))
        {
            host.bell(slot.id + 4, motion).map_err(at("bell"))?;
        }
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
        } else if !away {
            host.show_inactive().map_err(at("show"))?;
        }
        Ok(Self {
            drops,
            trash,
            away,
            leaving,
            host,
            input,
            targets,
            animate: !motion.fade && !motion.instant,
            size: (style.0 as f32).min(pitch - 4.),
            areas: frame.areas,
            span,
            centers,
            pitch,
            origin,
            fx,
            keys: slots.iter().map(|v| v.id).collect(),
            slots,
        })
    }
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
    let by_date = model.by_date;
    let magnify = model.magnify;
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
        preview::glass_tone(),
    );
    let edge = model.edge;
    let prefs = model.motion.clone();
    // Refresh on appearance and Windows preference/power events. The loop
    // already checks fullscreen, so re-entering a tile needs no second scan.
    let fresh_motion = || {
        Motion::current(Preset::Default, "layout", |k| {
            prefs.get(k).map(String::as_str)
        })
    };
    let mut motion = fresh_motion();
    let (req, requests) = mpsc::sync_channel::<bool>(1);
    let (tx, rx) = mpsc::sync_channel(1);
    let wake = preview::wake();
    let notice = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let flag = notice.clone();
    let signal = preview::wake();
    let folder_notice = notice.clone();
    let folder_wake = preview::wake();
    std::thread::spawn(move || {
        let Ok(_com) = status::Worker::new() else {
            wake();
            return;
        };
        let mut cache = Cache::default();
        let _badges = pilot_data::watch_badges(move || {
            flag.store(true, std::sync::atomic::Ordering::Release);
            signal();
        })
        .ok();
        let downloads = model
            .icon_color
            .then(|| glass_sys::desktop::dock::shell::downloads().ok())
            .flatten();
        let _watch = downloads.as_deref().and_then(|path| {
            preview::Changes::names(path, move || {
                folder_notice.store(true, std::sync::atomic::Ordering::Release);
                folder_wake();
            })
            .ok()
        });
        let mut tracker = Tracker::default();
        let mut previous = Vec::new();
        while let Ok(force) = requests.recv() {
            for fixed in changes.try_iter() {
                let enabled = !model.enabled(fixed);
                let _ = model.set_fixed(&mut settings, fixed, enabled);
            }
            for change in edits.try_iter() {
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
                };
            }
            let Ok(groups) = tracker.snapshot() else {
                continue;
            };
            let items = model.reconcile(groups);
            let badges = pilot_data::badge_counts().unwrap_or_default();
            let mut slots = cache.slots(items, &badges);
            if let Some(path) = downloads.as_deref()
                && let Some(slot) = slots
                    .iter_mut()
                    .find(|s| s.item.key == Key::Fixed(glass_core::dock::Fixed::Downloads))
            {
                slot.downloading = popups::active_download(path);
            }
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
    let mut recheck = None;
    let mut generation = None;
    let mut seen = None;
    let mut blocked = false;
    let mut scene: Option<Scene> = None;
    // Slide-away (away.rs): the last cover answer, the window state it was taken at, and when.
    let (mut aw, mut covered) = (away::Away::default(), false);
    let (mut cover_seen, mut cover_at) = (None, std::time::Instant::now());
    let mut failures: Vec<std::time::Instant> = Vec::new();
    let mut hover_clock = HoverClock::default();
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
                // A capture overlay (Win+Shift+S) freezes the screen: the Dock is not drawn over it.
                let capture = glass_sys::desktop::capture_overlay();
                blocked = fullscreen.active(&games).unwrap_or(blocked) || capture;
                // ShareX's picker never takes the front: looked at again while one is up.
                seen = (!capture).then_some(stamp);
            }
            if blocked {
                recheck = None;
                popups = popups::Popups::default();
                scene = None;
                actions = actions::Actions::default();
                generation = None;
            } else if recheck.is_some_and(|at| std::time::Instant::now() >= at) {
                recheck = Some(std::time::Instant::now() + Duration::from_secs(2));
                let _ = req.try_send(false);
            } else if generation != Some(current)
                || changed
                || notice.swap(false, std::sync::atomic::Ordering::AcqRel)
            {
                if req.try_send(scene.is_none()).is_ok() {
                    generation = Some(current);
                } else {
                    generation = None;
                }
            }
            if !blocked && epoch != glass_ui::preferences_epoch() {
                epoch = glass_ui::preferences_epoch();
                motion = fresh_motion();
                let next = preview::glass_tone();
                if style.2 != next {
                    style.2 = next;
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
            }
            // The slider moved (its WM_NULL woke this loop): the plate takes the new tint now.
            if !blocked && tint != glass_sys::tint::generation() {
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
            match rx.try_recv() {
                Ok(slots) if !blocked => {
                    recheck = slots
                        .iter()
                        .any(|s| s.downloading)
                        .then(|| std::time::Instant::now() + Duration::from_secs(2));
                    if scene.as_ref().is_some_and(|s| same_slots(&s.slots, &slots)) {
                        // Keep the current layers and their interrupted springs.
                    } else {
                        scene = if slots.is_empty() {
                            popups = popups::Popups::default();
                            actions = actions::Actions::default();
                            None
                        } else {
                            if scene.is_none() {
                                motion = fresh_motion();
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
            // Let go of a dragged tile: the dock re-lays out at once (FLIP + settle) and the
            // worker saves the pins; its next snapshot matches, so nothing redraws twice.
            let dropped = match (&mut scene, event) {
                (Some(s), Some((0, Event::Release(id)))) => s.release_tile(id, motion),
                (Some(s), Some((0, Event::Cancel))) => {
                    s.cancel_drag(motion);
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
                    popups.poof(&ui, at, motion);
                    glass_sys::tint::draw_as(was);
                }
                let _ = edit.send(change);
                let _ = req.try_send(false);
                scene = Some(Scene::present(
                    &ui,
                    scene.take(),
                    slots,
                    style,
                    edge,
                    motion,
                    false,
                )?);
            }
            let mut wait = if generation.is_none() && !blocked {
                Duration::from_millis(50)
            } else if seen.is_none() {
                Duration::from_millis(250)
            } else {
                Duration::from_secs(86400)
            };
            if let Some(s) = &mut scene {
                let now = std::time::Instant::now();
                if cover_seen != Some(stamp) && now >= cover_at + away::RECHECK {
                    (cover_seen, cover_at) = (Some(stamp), now);
                    covered = s.spot().is_some_and(glass_sys::desktop::dock::covered);
                }
                aw.hidden = s.away;
                let busy = s.fx.hover.is_some() || s.fx.pressed.is_some() || popups.open();
                let screen = [
                    0,
                    0,
                    preview::screen_width(),
                    preview::screen_height() as i32,
                ];
                let pointer = glass_sys::desktop::dock::cursor();
                if let Some(spot) = s.spot()
                    && let Some(hide) = aw.step(now, covered, pointer, [spot, screen], edge, busy)
                {
                    if hide {
                        // (nothing under the pointer once it's gone: no stale hover keeps it up)
                        popups = popups::Popups::default();
                        (s.fx.hover, s.fx.pressed) = (None, None);
                    }
                    s.slide(hide, edge, motion).map_err(at("slide"))?;
                }
                if s.leaving.as_ref().is_some_and(|d| d.finished()) {
                    s.leaving = None;
                    s.host.conceal();
                }
                if covered || aw.waiting(now) {
                    wait = wait.min(away::POLL);
                }
                if cover_seen != Some(stamp) {
                    wait = wait.min((cover_at + away::RECHECK).saturating_duration_since(now));
                }
                if let Some(done) = &s.leaving {
                    wait = wait.min(done.left());
                }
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
                            popups.quiet(motion);
                        }
                        let divider = menu && popups.divider(&ui, s, edge, motion).unwrap_or(false);
                        if !divider {
                            let _ = actions.handle(s, id, menu, &games, &toggle, &edit);
                        }
                        if menu {
                            // The modal menu held the pointer away from the Dock: a revealed Dock
                            // stays for the grace and hides only if the pointer is really gone.
                            aw.keep(std::time::Instant::now());
                            wait = wait.min(away::POLL);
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
                let popped = popups.event(&ui, s, event, edge, by_date, motion);
                glass_sys::tint::draw_as(was);
                wait = wait.min(popped.map_err(at("popups"))?);
            }
            if let Some(at) = recheck {
                wait = wait.min(at.saturating_duration_since(std::time::Instant::now()))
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
        let slots = Cache::default().slots(items, &pilot_data::badge_counts().unwrap_or_default());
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
        draw::crop(pilot_data::icon(&win.path)?).ok_or("empty executable image")?
    } else {
        draw::crop(pilot_data::app_icon(&package)?).ok_or("empty package image")?
    };
    let same = |img: &Image| {
        img.width == expected.width
            && img.height == expected.height
            && img.pixels == expected.pixels
    };
    let exe_match = pilot_data::icon(&win.path)
        .ok()
        .and_then(draw::crop)
        .is_some_and(|i| same(&i));
    let folded_match = pilot_data::app_icon(&package.to_lowercase())
        .ok()
        .and_then(draw::crop)
        .is_some_and(|i| same(&i));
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
