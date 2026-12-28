//! Real rain and snow (`window_weather`): what falls is drawn by the wallpaper engine; what
//! lands on the top edges of windows and the Dock is here, on a thread that lives only while it
//! is wet. A game, a full screen app or Energy Saver takes all of it away.
use glass_core::Settings;
use glass_sys::{preview, widget_data};
use glass_ui::{Appear, Curve, Host, Input, Kind, Motion, Node, Paint, Preset, Ui};
use std::{
    collections::HashMap,
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicU8, Ordering},
        mpsc,
    },
    time::{Duration, Instant},
};
use windows::Win32::{
    Foundation::{HWND, LPARAM, RECT},
    Graphics::Dwm::{DWMWA_CLOAKED, DwmGetWindowAttribute},
    UI::WindowsAndMessaging::{
        EnumChildWindows, FindWindowExW, GetShellWindow, GetWindowThreadProcessId, IsWindowVisible,
    },
};

const TRY: &str = "weather-try";
/// "Try it": 20 s of snow, then 20 s of rain. False when the wallpaper part is not running.
pub fn try_weather() -> crate::Result<bool> {
    Ok(preview::ask(TRY)?)
}

/// What the sky (or "Try it") says is coming down: 0 nothing, 1 rain, 2 snow.
fn kind(tried: Option<Duration>, sky: u8) -> u8 {
    match tried.map(|t| t.as_secs()) {
        Some(0..20) => 2,
        Some(20..40) => 1,
        _ => sky,
    }
}
/// Falling on the wallpaper: on battery a gentle 45 s when it starts, "still" never.
fn falls(shower: Duration, ac: bool, policy: &str) -> bool {
    ac || policy == "normal" || (policy != "still" && shower < Duration::from_secs(45))
}

#[derive(Default)]
pub(crate) struct Weather {
    listener: Option<preview::Surface>,
    listened: bool,
    sky: (Option<Instant>, u8),
    /// Another program draws the desktop: nothing falls over its picture.
    foreign: bool,
    shower: Option<(u8, Instant)>,
    tried: Option<Instant>,
    edges: Option<Edges>,
}
impl Weather {
    /// Once a second. Returns what falls on the wallpaper now, and keeps the edges' thread.
    pub(crate) fn tick(
        &mut self,
        s: &Settings,
        power: Option<&glass_sys::status::Power>,
        pause: bool,
    ) -> u8 {
        let on = !matches!(s.get("window_weather"), Some("0" | "off" | "false"));
        if !self.listened {
            self.listened = true;
            self.listener = preview::listen(TRY).ok().flatten();
        }
        if self.listener.as_ref().is_some_and(|l| l.requested()) {
            self.tried = Some(Instant::now());
        }
        if self
            .sky
            .0
            .is_none_or(|at| at.elapsed() >= Duration::from_secs(10))
        {
            self.foreign = on && foreign_wallpaper();
            let code = on.then(widget_data::sky_now).flatten();
            self.sky = (
                Some(Instant::now()),
                code.map_or(0, |(code, _)| widget_data::wet(code)),
            );
        }
        let saver = power.is_none_or(|p| p.saver);
        let trying = self.tried.map(|t| t.elapsed());
        let wet = if on { kind(trying, self.sky.1) } else { 0 };
        // Nothing over a game, a full screen or a dark screen, and none under Energy Saver.
        if pause || glass_sys::screen::off() || saver {
            self.edges = None;
            self.shower = None;
            return 0;
        }
        match &self.edges {
            Some(edges) if edges.thread.is_finished() => self.edges = None,
            Some(edges) => edges.tell(wet),
            None if wet > 0 => self.edges = Edges::start(wet, s),
            None => {}
        }
        if wet == 0 {
            self.shower = None;
            return 0;
        }
        let since = match self.shower {
            Some((was, since)) if was == wet => since,
            _ => Instant::now(),
        };
        self.shower = Some((wet, since));
        let ac = power.is_some_and(|p| p.ac == Some(true));
        let still = crate::velvet::reduced(s);
        let policy = s.get("velvet_battery").unwrap_or("gentle");
        if !still && !self.foreign && falls(since.elapsed(), ac, policy) {
            wet
        } else {
            0
        }
    }
}

struct Edges {
    stop: Arc<AtomicBool>,
    kind: Arc<AtomicU8>,
    wake: Box<dyn Fn() + Send>,
    thread: std::thread::JoinHandle<()>,
}
impl Edges {
    fn start(wet: u8, s: &Settings) -> Option<Self> {
        let stop = Arc::new(AtomicBool::new(false));
        let kind = Arc::new(AtomicU8::new(wet));
        let calm = crate::velvet::reduced(s);
        let (tx, rx) = mpsc::channel();
        let (stopped, now) = (stop.clone(), kind.clone());
        let thread = std::thread::Builder::new()
            .name("weather".into())
            .spawn(move || {
                let _ = run(tx, &stopped, &now, calm);
            })
            .ok()?;
        let wake = rx.recv_timeout(Duration::from_secs(3)).ok()?;
        Some(Self {
            stop,
            kind,
            wake,
            thread,
        })
    }
    fn tell(&self, wet: u8) {
        if self.kind.swap(wet, Ordering::AcqRel) != wet {
            (self.wake)();
        }
    }
}
impl Drop for Edges {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
        (self.wake)();
    }
}

/// The room of one edge, DIP: snow lies in the top part, a drop falls through the rest.
const LIE: u32 = 14;
const FALL: u32 = 28;
/// The deepest snow, DIP.
const DEEP: f32 = 9.;
const STEPS: u8 = 6;
const GROW: Duration = Duration::from_secs(20);
const MELT: Duration = Duration::from_secs(3);
/// A window rests this long before snow or beads come (back).
const REST: Duration = Duration::from_secs(3);

/// Windows that get an edge, front first: at least 160 DIP wide, not against the menu bar and
/// not the full width. `windows`: handle and frame of what is visible and not minimised.
fn edged(
    windows: &[(isize, [i32; 4])],
    [left, top, right, bottom]: [i32; 4],
    scale: f32,
) -> Vec<(isize, [i32; 4])> {
    let px = |dip: f32| (dip * scale).round() as i32;
    windows
        .iter()
        .filter(|(_, [l, t, r, _])| {
            r - l >= px(160.)
                && *t > top + px(2.)
                && *t < bottom - px(20.)
                && *r > left
                && *l < right
                && r - l < right - left - px(2.)
        })
        .take(5)
        .copied()
        .collect()
}

fn hash(n: u32) -> f32 {
    let n = n.wrapping_mul(0x9E37_79B1) ^ (n >> 3);
    (n.wrapping_mul(0x85EB_CA6B) >> 8 & 0xffff) as f32 / 65535.
}
/// Smooth noise along the edge, 0..1, `n` in cells.
fn noise(n: f32, seed: u32) -> f32 {
    let (i, f) = (n.floor(), n - n.floor());
    let f = f * f * (3. - 2. * f);
    let at = |i: f32| hash(i as u32 ^ seed);
    at(i) + (at(i + 1.) - at(i)) * f
}

/// One edge `width` px wide (premultiplied BGRA): soft uneven snow `step` of 6 deep, or beads
/// of rain. The window's top edge is `LIE` DIP down.
fn picture(wet: u8, step: u8, width: u32, scale: f32, seed: u32) -> (u32, Vec<u8>) {
    let height = ((LIE + FALL) as f32 * scale).round() as u32;
    let mut out = vec![0u8; (width * height * 4) as usize];
    let base = LIE as f32 * scale;
    let mut put = |x: u32, y: u32, rgb: [f32; 3], a: f32| {
        if a > 0. && x < width && y < height {
            let i = ((y * width + x) * 4) as usize;
            let a = a.min(1.);
            let px = [rgb[2], rgb[1], rgb[0], 1.].map(|c| (c * a * 255.).round() as u8);
            out[i..i + 4].copy_from_slice(&px);
        }
    };
    // Windows' corners are round: nothing lies out on them.
    let corner = |x: f32| {
        let t = (x.min(width as f32 - x) / (14. * scale)).clamp(0., 1.);
        t * t * (3. - 2. * t)
    };
    if wet == 2 {
        let deep = DEEP * scale * f32::from(step.min(STEPS)) / f32::from(STEPS);
        for x in 0..width {
            let at = x as f32 + 0.5;
            let lumps = 0.55
                + 0.3 * noise(at / (38. * scale), seed)
                + 0.15 * noise(at / (9. * scale), seed ^ 77);
            let h = deep * lumps * corner(at);
            if h < 0.5 {
                continue;
            }
            for y in (base - h - 2.) as u32..=(base + scale) as u32 {
                let above = base + scale - (y as f32 + 0.5);
                let top = ((h + scale - above) / (1.5 * scale)).clamp(0., 1.);
                let shade = (above / (h + scale)).clamp(0., 1.);
                put(
                    x,
                    y,
                    [0.86 + 0.13 * shade, 0.90 + 0.09 * shade, 0.98],
                    0.95 * top,
                );
            }
        }
    } else {
        let gap = 64. * scale;
        for i in 0..(width as f32 / gap) as u32 {
            let at = (i as f32 + 0.15 + 0.7 * hash(seed ^ (i * 7 + 1))) * gap;
            let r = (1.5 + hash(seed ^ (i * 7 + 3))) * scale;
            if corner(at) < 0.9 {
                continue;
            }
            bead(&mut put, at, base + scale - r, r);
        }
    }
    (height, out)
}
/// A drop of water: a faint body, a darker lower rim and one bright point.
fn bead(put: &mut impl FnMut(u32, u32, [f32; 3], f32), cx: f32, cy: f32, r: f32) {
    for y in (cy - r - 1.).max(0.) as u32..=(cy + r + 1.) as u32 {
        for x in (cx - r - 1.).max(0.) as u32..=(cx + r + 1.) as u32 {
            let (dx, dy) = (x as f32 + 0.5 - cx, y as f32 + 0.5 - cy);
            let d = (dx * dx + dy * dy).sqrt();
            let body = (r - d + 0.5).clamp(0., 1.);
            let shine = ((dx + 0.35 * r).hypot(dy + 0.35 * r) / (0.45 * r)).min(1.);
            let white = 1. - shine;
            let low = (dy / r).clamp(0., 1.);
            let rgb = [0.55, 0.68, 0.85].map(|c: f32| c * (1. - 0.35 * low) * (1. - white) + white);
            put(x, y, rgb, body * (0.45 + 0.4 * low + 0.5 * white));
        }
    }
}
/// The one drop that falls, on its own small node.
fn drop_picture(scale: f32) -> (u32, Vec<u8>) {
    let side = (7. * scale).round() as u32;
    let mut out = vec![0u8; (side * side * 4) as usize];
    bead(
        &mut |x, y, rgb, a| {
            if x < side && y < side {
                let i = ((y * side + x) * 4) as usize;
                let a = a.min(1.);
                let px = [rgb[2], rgb[1], rgb[0], 1.].map(|c| (c * a * 255.).round() as u8);
                out[i..i + 4].copy_from_slice(&px);
            }
        },
        side as f32 / 2.,
        side as f32 / 2.,
        2.6 * scale,
    );
    (side, out)
}

/// What one edge shows, and when that next changes by itself.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Cover {
    wet: u8,
    step: u8,
    next: Option<Instant>,
}
/// Snow grows a step every 20 s to six, then rests (no wake); dry, it melts in three. Rain's
/// beads stay, and go 2 s after it stops.
fn weathered(now: Instant, was: Cover, wet: u8, calm: bool) -> Cover {
    let due = was.next.is_some_and(|at| now >= at);
    match (wet, was.wet) {
        (2, _) => {
            let step = if calm {
                STEPS
            } else if was.wet != 2 {
                1
            } else if due {
                (was.step + 1).min(STEPS)
            } else {
                was.step.max(1)
            };
            let next = (step < STEPS).then(|| match was.next {
                Some(at) if was.wet == 2 && !due => at,
                _ => now + GROW,
            });
            Cover { wet: 2, step, next }
        }
        (1, _) => Cover {
            wet: 1,
            step: STEPS,
            next: None,
        },
        (_, 2) => {
            // The first call after it stopped only starts the clock.
            let melting = was.next.is_some_and(|at| at <= now + MELT);
            let step = if melting && due {
                was.step.saturating_sub(2)
            } else {
                was.step
            };
            let next = match was.next {
                Some(at) if melting && !due => at,
                _ => now + MELT,
            };
            Cover {
                wet: if step == 0 { 0 } else { 2 },
                step,
                next: (step > 0).then_some(next),
            }
        }
        (_, 1) => match was.next {
            Some(_) if due => Cover {
                wet: 0,
                step: 0,
                next: None,
            },
            Some(at) if at <= now + Duration::from_secs(2) => was,
            _ => Cover {
                next: Some(now + Duration::from_secs(2)),
                ..was
            },
        },
        _ => Cover {
            wet: 0,
            step: 0,
            next: None,
        },
    }
}

/// A visible window of another program (not Explorer's, not ours) under the icons: a live
/// wallpaper such as Wallpaper Engine.
fn foreign_wallpaper() -> bool {
    unsafe extern "system" fn child(hwnd: HWND, found: LPARAM) -> windows::core::BOOL {
        // SAFETY: `found` points at the pids and the flag below, alive for the whole enumeration.
        unsafe {
            let found = &mut *(found.0 as *mut ([u32; 2], bool));
            let mut pid = 0;
            GetWindowThreadProcessId(hwnd, Some(&mut pid));
            found.1 |= pid != 0 && !found.0.contains(&pid) && IsWindowVisible(hwnd).as_bool();
            (!found.1).into()
        }
    }
    // SAFETY: borrowed handles of top-level windows and read-only queries.
    unsafe {
        let desktop = GetShellWindow();
        let mut explorer = 0;
        GetWindowThreadProcessId(desktop, Some(&mut explorer));
        let mut found = ([explorer, std::process::id()], false);
        let data = LPARAM((&raw mut found) as isize);
        let _ = EnumChildWindows(Some(desktop), Some(child), data);
        let mut worker = None;
        while let Ok(next) = FindWindowExW(None, worker, windows::core::w!("WorkerW"), None) {
            let _ = EnumChildWindows(Some(next), Some(child), data);
            worker = Some(next);
        }
        found.1
    }
}

/// The window frames to lie on: visible, not minimised, not cloaked, not the desktop.
fn frames() -> Vec<(isize, [i32; 4])> {
    // SAFETY: a borrowed handle.
    let desktop = unsafe { GetShellWindow() };
    glass_sys::desktop::windows()
        .unwrap_or_default()
        .into_iter()
        .filter(|w| !w.minimized && w.hwnd != desktop && w.pid != std::process::id())
        .filter_map(|w| {
            let mut cloaked = 0u32;
            // SAFETY: a sized output.
            let asked = unsafe {
                DwmGetWindowAttribute(w.hwnd, DWMWA_CLOAKED, (&raw mut cloaked).cast(), 4)
            };
            if asked.is_ok() && cloaked != 0 {
                return None;
            }
            let RECT {
                left,
                top,
                right,
                bottom,
            } = glass_sys::desktop::frame_bounds(w.hwnd)?;
            Some((w.hwnd.0 as isize, [left, top, right, bottom]))
        })
        .collect()
}

const PICTURE: usize = 100;
const DROP: usize = 90;
struct Strip<'ui> {
    host: Host<'ui>,
    frame: [i32; 4],
    cover: Cover,
    /// The keyed picture now on it.
    shown: usize,
    /// Sliding off: gone at this time.
    leaving: Option<Instant>,
}
/// Width of an edge in DIP, from its frame.
fn across(frame: [i32; 4], scale: f32) -> u32 {
    (((frame[2] - frame[0]) as f32 / scale).floor() as u32).clamp(1, 4000)
}
/// The see-through room of one edge: without `transparent` a frosted sheet covers the title bar.
fn room(wide: u32) -> crate::Result<Node> {
    Ok(Node::leaf(wide, LIE + FALL, Paint::Empty)?.transparent())
}
fn tree(
    cover: Cover,
    wide: u32,
    scale: f32,
    seed: u32,
    key: usize,
    drop: Option<u32>,
) -> crate::Result<Node> {
    let width = (wide as f32 * scale).round() as u32;
    let (height, bgra) = picture(cover.wet, cover.step, width, scale, seed);
    let art = Node::leaf(
        wide,
        LIE + FALL,
        Paint::Image {
            width,
            height,
            bgra: bgra.into(),
        },
    )?
    .keyed(key)
    .entering(Appear {
        ms: 600.,
        delay: 0.,
        offset: [0., 0.],
        scale: 1.,
        curve: Curve::Enter,
    });
    let mut on = vec![(0, 0, art)];
    if let Some(x) = drop {
        let (side, bgra) = drop_picture(scale);
        let bead = Node::leaf(
            7,
            7,
            Paint::Image {
                width: side,
                height: side,
                bgra: bgra.into(),
            },
        )?
        .keyed(DROP)
        .entering(Appear {
            ms: 200.,
            delay: 0.,
            offset: [0., 0.],
            scale: 0.5,
            curve: Curve::Enter,
        });
        on.push((x.min(wide.saturating_sub(7)), LIE - 6, bead));
    }
    Ok(room(wide)?.with_children(on)?)
}

fn run(
    tx: mpsc::Sender<Box<dyn Fn() + Send>>,
    stop: &AtomicBool,
    kind: &AtomicU8,
    calm_setting: bool,
) -> crate::Result<()> {
    use glass_sys::desktop::{
        WindowEvents, dock_plate, game_holds_screen, watch_dock_plate, work_area,
    };
    let _com = glass_sys::status::Worker::new()?;
    let ui = Ui::new()?;
    tx.send(Box::new(preview::wake()))?;
    let stacking = WindowEvents::watch_stacking()?;
    let _plate = watch_dock_plate(preview::wake());
    let mut moves: Option<(Vec<isize>, WindowEvents)> = None;
    let mut strips: HashMap<isize, Strip> = HashMap::new();
    let mut settled: HashMap<isize, ([i32; 4], Instant)> = HashMap::new();
    let mut shook: Option<Instant> = None;
    let mut seen = None;
    let mut bead_at = Instant::now() + Duration::from_secs(4);
    let mut falling: Option<(isize, Instant)> = None;
    let motion = Motion::current(Preset::Gentle, "wallpaper", |_| None);
    let calm = calm_setting || motion.instant || motion.fade;
    let mut first = true;
    while !stop.load(Ordering::Acquire) && !game_holds_screen() {
        let now = Instant::now();
        let wet = kind.load(Ordering::Acquire);
        // What should have an edge now, and where.
        let area = work_area()
            .map(|r| [r.left, r.top, r.right, r.bottom])
            .unwrap_or([0, 0, 1 << 14, 1 << 14]);
        let scale = preview::display().percent.clamp(100, 400) as f32 / 100.;
        let mut wanted = edged(&frames(), area, scale);
        match dock_plate() {
            Some(plate) if plate.pointer => shook = Some(now),
            Some(plate) if shook.is_none_or(|at| now >= at + REST) => wanted.push((0, plate.rect)),
            _ => {}
        }
        settled.retain(|id, _| wanted.iter().any(|w| w.0 == *id));
        for &(id, frame) in &wanted {
            let entry = settled.entry(id).or_insert((frame, now));
            if entry.0 != frame {
                *entry = (frame, now);
            }
        }
        // Moved, closed or gone: the edge slides off.
        for (id, strip) in &mut strips {
            let stays = wanted.iter().any(|w| w.0 == *id && w.1 == strip.frame);
            if !stays && strip.leaving.is_none() {
                let away = Appear {
                    ms: 250.,
                    delay: 0.,
                    offset: [0., if calm { 0. } else { 24. }],
                    scale: 1.,
                    curve: Curve::Leave,
                };
                let _ = strip.host.transition(strip.shown, away, true, motion);
                strip.leaving = Some(now + Duration::from_millis(260));
            }
        }
        strips.retain(|_, s| s.leaving.is_none_or(|at| now < at));
        for &(id, frame) in &wanted {
            let rested = settled
                .get(&id)
                .is_some_and(|(_, since)| first || now >= *since + REST);
            if wet == 0 || strips.contains_key(&id) || !rested {
                continue;
            }
            let cover = weathered(
                now,
                Cover {
                    wet: 0,
                    step: 0,
                    next: None,
                },
                wet,
                calm,
            );
            let wide = across(frame, scale);
            let node = tree(cover, wide, scale, id as u32, PICTURE, None)?;
            let mut host = ui.host(Kind::Overlay, &room(wide)?, 0, false)?;
            host.out_of_reads(false);
            let at = [frame[0], frame[1] - (LIE as f32 * scale).round() as i32];
            host.place(at, 0., 0)?;
            if id == 0 {
                host.show_inactive()?;
            } else if host.above(HWND(id as _), at).is_err() {
                continue;
            }
            host.animate_tree(node, motion)?;
            strips.insert(
                id,
                Strip {
                    host,
                    frame,
                    cover,
                    shown: PICTURE,
                    leaving: None,
                },
            );
        }
        first = false;
        // Grow, melt, and let one drop swell and slide off.
        let restack = seen.map(|s: (u64, u64)| s.0) != Some(stacking.stacking());
        for (id, strip) in &mut strips {
            if strip.leaving.is_some() {
                continue;
            }
            let cover = weathered(now, strip.cover, wet, calm);
            let grown = (cover.wet, cover.step) != (strip.cover.wet, strip.cover.step);
            strip.cover = cover;
            // Melted or dried: it fades, then goes.
            if cover.wet == 0 && cover.next.is_none() {
                let gone = Appear {
                    ms: 250.,
                    delay: 0.,
                    offset: [0., 0.],
                    scale: 1.,
                    curve: Curve::Leave,
                };
                strip.host.transition(strip.shown, gone, true, motion)?;
                strip.leaving = Some(now + Duration::from_millis(260));
                continue;
            }
            if grown && cover.wet > 0 {
                let key = PICTURE + usize::from(cover.step) + 10 * usize::from(cover.wet);
                let wide = across(strip.frame, scale);
                strip
                    .host
                    .animate_tree(tree(cover, wide, scale, *id as u32, key, None)?, motion)?;
                strip.shown = key;
            }
            if restack && *id != 0 {
                let at = [
                    strip.frame[0],
                    strip.frame[1] - (LIE as f32 * scale).round() as i32,
                ];
                let _ = strip.host.above(HWND(*id as _), at);
            }
        }
        if let Some((id, at)) = falling
            && now >= at
        {
            falling = None;
            if let Some(strip) = strips.get_mut(&id)
                && strip.leaving.is_none()
                && strip.cover.wet == 1
            {
                let wide = across(strip.frame, scale);
                strip.host.animate_tree(
                    tree(strip.cover, wide, scale, id as u32, strip.shown, None)?,
                    motion,
                )?;
            }
        }
        let beads = wet == 1 && !calm && !strips.is_empty();
        if beads && now >= bead_at {
            bead_at = now + Duration::from_secs(4);
            let turn = now.elapsed().subsec_nanos() ^ std::process::id() ^ strips.len() as u32;
            let turn = turn.wrapping_add(seen.map_or(0, |s| s.1 as u32));
            let pick = (hash(turn) * strips.len() as f32) as usize % strips.len();
            if let Some((id, strip)) = strips.iter_mut().nth(pick)
                && strip.leaving.is_none()
                && strip.cover.wet == 1
            {
                let wide = across(strip.frame, scale);
                let x = 16 + (hash(turn ^ 5) * wide.saturating_sub(40) as f32) as u32;
                strip.host.animate_tree(
                    tree(strip.cover, wide, scale, *id as u32, strip.shown, Some(x))?,
                    motion,
                )?;
                // It swells, then lets go.
                strip.host.widget_path(
                    DROP,
                    &[
                        (0., [0., 0.], Curve::Linear),
                        (0.35, [0., 1.], Curve::Out),
                        (0.63, [0., FALL as f32], Curve::Exit),
                    ],
                )?;
                falling = Some((*id, now + Duration::from_millis(640)));
            }
        }
        if wet == 0 && strips.is_empty() {
            break;
        }
        // Hear the edged windows move and close; nothing is polled.
        let mut ids: Vec<isize> = strips.keys().copied().filter(|id| *id != 0).collect();
        ids.sort_unstable();
        if moves.as_ref().is_none_or(|m| m.0 != ids) {
            moves = if ids.is_empty() {
                None
            } else {
                Some((ids.clone(), WindowEvents::watch_windows(&ids)?))
            };
        }
        seen = Some((stacking.stacking(), stacking.generation()));
        let next = strips
            .values()
            .flat_map(|s| [s.cover.next, s.leaving])
            .flatten()
            .chain(falling.map(|f| f.1))
            .chain(beads.then_some(bead_at))
            .chain(
                settled
                    .iter()
                    .filter(|(id, _)| wet > 0 && !strips.contains_key(id))
                    .map(|(_, (_, since))| *since + REST),
            )
            .chain(shook.map(|at| at + REST).filter(|at| *at > now))
            .min();
        let wait = next.map_or(Duration::from_secs(600), |at| {
            at.saturating_duration_since(Instant::now())
        });
        Input::wait_events(None, &[], wait.max(Duration::from_millis(30)))?;
        Input::pump(&mut [])?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_falls_and_when() {
        let s = |n| Some(Duration::from_secs(n));
        assert_eq!(
            [s(0), s(19), s(20), s(39), s(40), None].map(|t| kind(t, 1)),
            [2, 2, 1, 1, 1, 1]
        );
        assert_eq!(kind(None, 0), 0);
        let early = Duration::from_secs(44);
        let late = Duration::from_secs(46);
        assert!(falls(late, true, "gentle") && falls(late, false, "normal"));
        assert!(falls(early, false, "gentle") && !falls(late, false, "gentle"));
        assert!(!falls(early, false, "still"));
    }

    #[test]
    fn which_windows_get_an_edge() {
        let work = [0, 60, 2880, 1800];
        let all = [
            (1, [0, 60, 1400, 900]),
            (2, [0, 300, 2880, 1800]),
            (3, [100, 300, 400, 500]),
            (4, [100, 300, 900, 900]),
            (5, [200, 400, 1000, 900]),
            (6, [300, 500, 1100, 900]),
            (7, [400, 600, 1200, 900]),
            (8, [500, 700, 1300, 900]),
            (9, [600, 800, 1400, 900]),
        ];
        let got: Vec<isize> = edged(&all, work, 2.).iter().map(|w| w.0).collect();
        assert_eq!(
            got,
            [4, 5, 6, 7, 8],
            "against the bar, full width, narrow, and five at most"
        );
    }

    #[test]
    fn snow_grows_in_six_steps_then_rests_and_melts() {
        let t = Instant::now();
        let none = Cover {
            wet: 0,
            step: 0,
            next: None,
        };
        let mut c = weathered(t, none, 2, false);
        let mut now = t;
        let mut steps = vec![c.step];
        while let Some(at) = c.next {
            assert_eq!(
                weathered(now + Duration::from_secs(1), c, 2, false),
                c,
                "nothing between"
            );
            now = at;
            c = weathered(now, c, 2, false);
            steps.push(c.step);
        }
        assert_eq!(steps, [1, 2, 3, 4, 5, 6]);
        assert!(c.next.is_none(), "a full edge wakes nothing");
        let mut melt = vec![];
        c = weathered(now, c, 0, false);
        while let Some(at) = c.next {
            now = at;
            c = weathered(now, c, 0, false);
            melt.push(c.step);
        }
        assert_eq!(melt, [4, 2, 0]);
        let beads = weathered(t, none, 1, false);
        assert!(beads.next.is_none());
        let drying = weathered(t, beads, 0, false);
        assert_eq!(
            weathered(t + Duration::from_secs(1), drying, 0, false),
            drying
        );
        assert_eq!(
            weathered(t + Duration::from_secs(2), drying, 0, false),
            none
        );
        assert_eq!(
            weathered(t, none, 2, true).step,
            STEPS,
            "reduce motion: at once"
        );
    }

    #[test]
    fn the_edges_are_soft_and_leave_the_corners_empty() -> crate::Result<()> {
        let (w, scale) = (800u32, 2.);
        for wet in [1, 2] {
            let (h, px) = picture(wet, STEPS, w, scale, 9);
            assert_eq!(h, 84);
            let alpha = |x: u32, y: u32| px[((y * w + x) * 4 + 3) as usize];
            let rows: Vec<u32> = (0..h)
                .filter(|&y| (0..w).any(|x| alpha(x, y) > 0))
                .collect();
            let edge = LIE * 2;
            assert!(*rows.first().expect("something") as f32 >= edge as f32 - DEEP * scale - 3.);
            assert!(*rows.last().expect("something") <= edge + 3);
            for x in [0, 1, w - 2, w - 1] {
                assert!((0..h).all(|y| alpha(x, y) == 0), "{wet}: corner {x}");
            }
            assert!(
                px.iter().skip(3).step_by(4).any(|a| (1..200).contains(a)),
                "soft"
            );
            for p in px.as_chunks::<4>().0 {
                assert!(
                    p[0] <= p[3] && p[1] <= p[3] && p[2] <= p[3],
                    "premultiplied"
                );
            }
            if let Some(dir) = std::env::var_os("GLASS_V6_PROOF") {
                // Over a dark window, to be looked at.
                let mut shown = px.clone();
                for p in shown.as_chunks_mut::<4>().0 {
                    let under = 255 - u32::from(p[3]);
                    for (i, back) in [60u32, 45, 40].iter().enumerate() {
                        p[i] = (u32::from(p[i]) + back * under / 255).min(255) as u8;
                    }
                    p[3] = 255;
                }
                let name = if wet == 2 {
                    "edge-snow.png"
                } else {
                    "edge-rain.png"
                };
                glass_ui::diagnostics::png(&std::path::PathBuf::from(dir).join(name), w, h, shown)?;
            }
        }
        Ok(())
    }

    /// The room as `run` makes it, then snow or rain on it: only what lies there is drawn. A
    /// sheet round it was a dark slab over the title bar (B57).
    #[test]
    fn the_room_round_an_edge_is_see_through() -> crate::Result<()> {
        // The capture skips a frame with nothing opaque in it: a white speck between the rows
        // looked at.
        let marked = |node: Node| -> crate::Result<Node> {
            let mut on: Vec<_> = node.children().iter().map(|c| (0, 0, c.clone())).collect();
            on.push((0, 18, crate::rect(2, 2, u32::MAX, 0.)?.keyed(1)));
            Ok(node.with_children(on)?)
        };
        let motion = Motion {
            preset: Preset::Gentle,
            fade: false,
            live: true,
            instant: false,
            speed: 1.,
        };
        for wet in [1, 2] {
            let ui = Ui::new_proof()?;
            let mut host = ui.host(Kind::Overlay, &marked(room(300)?)?, 200, false)?;
            let scale = host.scale();
            let mut o = glass_ui::diagnostics::Observer::proof(&host)?;
            // The highest alpha in the rows from..to (DIP).
            let mut watch = |from: Instant| -> crate::Result<Option<[u8; 3]>> {
                let mut last = None;
                while from.elapsed() < Duration::from_millis(900) {
                    Input::pump(&mut [])?;
                    glass_ui::flush_frame()?;
                    o.inspect_fixture(None, |w, _, px| {
                        let most = |from: f32, to: f32| {
                            let [a, b] = [from, to].map(|y| (y * scale) as usize * w as usize * 4);
                            px[a..b].iter().skip(3).step_by(4).copied().max()
                        };
                        let edge = LIE as f32;
                        last = Some(
                            [(0., 1.), (edge - 3., edge + 1.), (22., 42.)]
                                .map(|(a, b)| most(a, b).expect("rows")),
                        );
                    })?;
                }
                Ok(last)
            };
            assert_eq!(watch(Instant::now())?, Some([0; 3]), "{wet}: empty room");
            let cover = Cover {
                wet,
                step: STEPS,
                next: None,
            };
            host.animate_tree(marked(tree(cover, 300, scale, 9, PICTURE, None)?)?, motion)?;
            let [top, edge, bar] = watch(Instant::now())?.ok_or("no frame")?;
            assert!(edge > 0, "{wet}: something lies on the edge");
            assert_eq!([top, bar], [0, 0], "{wet}: and nothing round it");
        }
        Ok(())
    }

    #[test]
    fn nothing_here_polls_or_takes_the_front() {
        let source = include_str!("weather.rs");
        let code = source.split("#[cfg(test)]").next().expect("code");
        // Every root is `room`, which is see-through.
        assert_eq!(code.matches("LIE + FALL, Paint::Empty").count(), 1);
        assert!(code.contains("LIE + FALL, Paint::Empty)?.transparent()"));
        assert!(!code.contains("thread::sleep"));
        assert!(!code.contains(".show()") && !code.contains("show_menu"));
        assert!(code.contains("out_of_reads(false)"));
    }
}
