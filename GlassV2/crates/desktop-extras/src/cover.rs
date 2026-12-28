//! "Hide private parts": the picture in one glass window, drag to cover, "Save and copy".
//! `GlassV2.exe --cover <starter's process id>`, started by `glass_sys::file_tools::cover::open`.
//! Its own process, so all of the picture's memory goes when it closes.
//!
//! A cover on screen is a plain rectangle on the compositor, so drawing and Undo never touch the
//! picture. The boxes are painted into the pixels only when saving (`Shot::save`).
use crate::{BLUE, Look, MARGIN, Parts, Result, center, fx, rect, text};
use glass_sys::file_tools::{
    Why,
    cover::{self, Shot},
};
use glass_ui::{Appear, Event, Host, Input, Kind, Motion, Node, Paint, Preset, Role, Ui};
use std::{
    path::Path,
    sync::{Arc, mpsc},
    time::{Duration, Instant},
};
use windows::{
    UI::{Color, Composition::SpriteVisual},
    Win32::{
        Foundation::{HANDLE, WAIT_OBJECT_0},
        System::Threading::{OpenProcess, PROCESS_SYNCHRONIZE, WaitForSingleObject},
        UI::WindowsAndMessaging::{
            GetForegroundWindow, GetWindowThreadProcessId, SetWindowDisplayAffinity,
            WDA_EXCLUDEFROMCAPTURE,
        },
    },
};
use windows_numerics::{Vector2, Vector3};

const PAD: u32 = 16;
const ROW: u32 = 32;
const GAP: u32 = 8;
const RADIUS: f32 = 24.;
/// Wide enough for the line and the three buttons.
const MIN: u32 = 640;
const SAVE_W: u32 = 128;
const SMALL_W: u32 = 76;
const LINE_W: u32 = 300;

const PICTURE: usize = 10;
const CANVAS: usize = 11;
pub(crate) const LINE: usize = 12;
const UNDO: usize = 20;
pub(crate) const CANCEL: usize = 24;
const SAVE: usize = 28;
/// The first cover's key; every later one gets the next number, also after an Undo.
const COVER: usize = 1000;

/// The picture's size on screen in DIP: one picture pixel per screen pixel at most, whole, and
/// inside `room`.
/// shortcut: no zoom, so a very long screenshot is narrow here; add zoom if that is ever missed.
fn shown(full: (u32, u32), room: (u32, u32), scale: f32) -> (u32, u32) {
    let (w, h) = (full.0 as f32 / scale, full.1 as f32 / scale);
    let fit = (room.0 as f32 / w).min(room.1 as f32 / h).min(1.);
    let to = |v: f32| ((v * fit).round() as u32).max(1);
    (to(w), to(h))
}
/// The box between two points on the canvas (DIP), rounded outward and kept inside: its left,
/// top, right and bottom.
pub(crate) fn drawn(from: [f32; 2], to: [f32; 2], size: (u32, u32)) -> [u32; 4] {
    let side = |i: usize, max: u32| {
        let (a, b) = (from[i].min(to[i]), from[i].max(to[i]));
        let low = (a.floor().max(0.) as u32).min(max - 1);
        (low, (b.ceil().max(0.) as u32).clamp(low + 1, max))
    };
    let ((left, right), (top, bottom)) = (side(0, size.0), side(1, size.1));
    [left, top, right, bottom]
}

/// The box under the pointer: one sprite, moved and sized for each mouse move.
pub(crate) struct Ghost {
    pub(crate) from: [f32; 2],
    pub(crate) at: [u32; 4],
    pub(crate) sprite: SpriteVisual,
}
impl Drop for Ghost {
    fn drop(&mut self) {
        if let Ok(parent) = self.sprite.Parent()
            && let Ok(all) = parent.Children()
        {
            let _ = all.Remove(&self.sprite);
        }
    }
}

/// What the line under the picture says.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Say {
    Kept,
    /// Esc with covers on the picture: once more to lose them.
    Sure,
    Saving,
    /// With whether the clipboard took it.
    Saved(bool),
    Failed(Why),
}
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Next {
    Stay,
    Draw,
    Save,
    Close,
}
struct Editor {
    /// Device pixels, BGRA.
    picture: Arc<[u8]>,
    pixels: (u32, u32),
    /// DIP.
    shown: (u32, u32),
    /// Lies in Windows' Screenshots folder.
    screenshots: bool,
    shrunk: bool,
    covers: Vec<(usize, [u32; 4])>,
    made: usize,
    ghost: Option<Ghost>,
    /// A ghost that was let go: stays until its cover is on the screen.
    landed: Option<Ghost>,
    say: Say,
}
impl Editor {
    fn line(&self) -> &'static str {
        match self.say {
            Say::Kept if self.covers.is_empty() => "Drag over what you want to hide",
            Say::Kept if self.shrunk => "The copy gets 12 megapixels. The original stays",
            Say::Kept if self.screenshots => "The uncovered picture stays in Screenshots",
            Say::Kept => "The uncovered picture stays in its folder",
            Say::Sure => "Press Esc again to lose your covers",
            Say::Saving => "Saving…",
            Say::Saved(true) => "Saved and copied",
            Say::Saved(false) => "Saved, but the clipboard was busy",
            Say::Failed(why) => why.line(),
        }
    }
    fn busy(&self) -> bool {
        matches!(self.say, Say::Saving | Say::Saved(_))
    }
    /// What can be clicked now, in Tab order.
    fn keys(&self) -> Vec<usize> {
        match (self.busy(), self.covers.is_empty()) {
            (true, _) => vec![],
            (_, true) => vec![CANVAS, CANCEL],
            _ => vec![CANVAS, UNDO, CANCEL, SAVE],
        }
    }
    fn tree(&self, ui: &Ui, look: Look) -> Result<Node> {
        let (w, h) = self.shown;
        let wide = (w + 2 * PAD).max(MIN);
        let picture = Node::leaf(
            w,
            h,
            Paint::Image {
                width: self.pixels.0,
                height: self.pixels.1,
                bgra: self.picture.clone(),
            },
        )?;
        let mut on = vec![(0, 0, picture.keyed(PICTURE))];
        for &(key, [left, top, right, bottom]) in &self.covers {
            // The drawn box is already there, so it does not come in a second time.
            let paint = Paint::Rect {
                argb: cover::COLOUR,
                radius: 0.,
                border: None,
            };
            let node = Node::leaf(right - left, bottom - top, paint)?;
            on.push((left, top, node.keyed(key).entering(Appear::NONE)));
        }
        // `List` also tells glass-ui that this is a surface and not a button to press.
        let canvas = rect(w, h, 0, 0.)?
            .continuous(false)
            .keyed(CANVAS)
            .accessible("Picture. Drag to cover a part", Role::List)
            .with_children(on)?;
        let y = PAD + h + 12;
        let line = text(ui, self.line(), 13., 500, LINE_W, look.ink())?;
        let mut parts: Parts = vec![((wide - w) / 2, PAD, canvas)];
        parts.push((
            PAD,
            y + (ROW - line.size().1.min(ROW)) / 2,
            line.keyed(LINE),
        ));
        let keys = self.keys();
        let mut x = wide - PAD;
        for (key, title, width) in [
            (SAVE, "Save and copy", SAVE_W),
            (CANCEL, "Cancel", SMALL_W),
            (UNDO, "Undo", SMALL_W),
        ] {
            x -= width;
            let on = keys.contains(&key);
            let (fill, ink) = match (key == SAVE, on) {
                (true, true) => (BLUE, 0xffffffff),
                (_, on) => (look.tile(), if on { look.ink() } else { look.muted() }),
            };
            let label = text(ui, title, 13., 500, width - 16, ink)?.keyed(key + 1);
            let button = rect(width, ROW, fill, ROW as f32 / 2.)?
                .keyed(key)
                .accessible(title, Role::Button)
                .with_children(vec![center(0, 0, width, ROW, label)])?;
            parts.push((x, y, button));
            x -= GAP;
        }
        look.sheet(wide, y + ROW + PAD, RADIUS, parts)
    }
    /// `at`: the pointer in the window's DIP. Moves only the ghost by itself.
    fn event(&mut self, host: &Host, event: Event, at: [f32; 2]) -> Result<Next> {
        if self.busy() {
            // Half a save is no save: it is over in a moment and closes by itself.
            return Ok(Next::Stay);
        }
        // Esc twice in a row; anything else in between takes the question back.
        let asked = self.say == Say::Sure && event != Event::Close;
        let quiet = matches!(event, Event::Hover(_) | Event::Move(_));
        if asked && !quiet {
            self.say = Say::Kept;
        }
        let next = match event {
            Event::Press(CANVAS) => {
                self.ghost = None;
                let from = self.on_canvas(at);
                let layer = host.layer(CANVAS)?;
                let c = layer.Compositor()?;
                let sprite = c.CreateSpriteVisual()?;
                let [b, g, r, a] = cover::COLOUR.to_le_bytes();
                sprite.SetBrush(&c.CreateColorBrushWithColor(Color {
                    A: a,
                    R: r,
                    G: g,
                    B: b,
                })?)?;
                layer.Children()?.InsertAtTop(&sprite)?;
                self.ghost = Some(Ghost {
                    from,
                    at: [0; 4],
                    sprite,
                });
                Next::Stay
            }
            Event::Drag(CANVAS, ..) => {
                let to = self.on_canvas(at);
                let size = self.shown;
                if let Some(ghost) = &mut self.ghost {
                    ghost.at = drawn(ghost.from, to, size);
                    let s = host.scale();
                    let [l, t, r, b] = ghost.at.map(|v| (v as f32 * s).round());
                    ghost.sprite.SetOffset(Vector3::new(l, t, 0.))?;
                    ghost.sprite.SetSize(Vector2::new(r - l, b - t))?;
                }
                Next::Stay
            }
            // Let go: the ghost becomes a cover. A click without a drag draws nothing.
            Event::Release(CANVAS) if self.ghost.as_ref().is_some_and(|g| g.at[2] > 0) => {
                self.landed = self.ghost.take();
                if let Some(ghost) = &self.landed {
                    self.covers.push((COVER + self.made, ghost.at));
                    self.made += 1;
                }
                Next::Draw
            }
            // Esc while drawing only drops that box.
            Event::Close if self.ghost.take().is_some() => Next::Stay,
            Event::Release(_) | Event::Cancel | Event::Activate(CANVAS) => {
                self.ghost = None;
                Next::Stay
            }
            // Ctrl+Z arrives as a letter.
            Event::Activate(UNDO) | Event::Character(26) if self.ghost.is_none() => {
                match self.covers.pop() {
                    Some(_) => Next::Draw,
                    None => Next::Stay,
                }
            }
            Event::Activate(SAVE) if !self.covers.is_empty() => {
                self.say = Say::Saving;
                Next::Save
            }
            Event::Activate(CANCEL) => Next::Close,
            Event::Close if self.covers.is_empty() || self.say == Say::Sure => Next::Close,
            Event::Close => {
                self.say = Say::Sure;
                Next::Draw
            }
            _ => Next::Stay,
        };
        Ok(match next {
            Next::Stay if asked && !quiet => Next::Draw,
            next => next,
        })
    }
    fn on_canvas(&self, at: [f32; 2]) -> [f32; 2] {
        let wide = (self.shown.0 + 2 * PAD).max(MIN);
        let left = MARGIN + (wide - self.shown.0) / 2;
        [at[0] - left as f32, at[1] - (MARGIN + PAD) as f32]
    }
    /// The covers in the full picture's pixels.
    fn areas(&self, full: (u32, u32)) -> Vec<cover::Area> {
        let area = |c: &(usize, [u32; 4])| cover::area(c.1, self.shown, full);
        self.covers.iter().map(area).collect()
    }
}

/// A picture that cannot be opened still gets a word.
pub(crate) fn refusal(ui: &Ui, look: Look, why: Why) -> Result<Node> {
    let line = text(ui, why.line(), 14., 500, 380, look.ink())?.keyed(LINE);
    let wide = line.size().0.max(200) + 2 * PAD + 16;
    let label = text(ui, "Close", 13., 500, 60, 0xffffffff)?.keyed(CANCEL + 1);
    let button = rect(SMALL_W, ROW, BLUE, ROW as f32 / 2.)?
        .keyed(CANCEL)
        .accessible("Close", Role::Button)
        .with_children(vec![center(0, 0, SMALL_W, ROW, label)])?;
    let parts = vec![
        center(0, PAD + 4, wide, 20, line),
        ((wide - SMALL_W) / 2, PAD + 40, button),
    ];
    look.sheet(wide, PAD + 40 + ROW + PAD, RADIUS, parts)
}

/// `depth_box`: the picture's version and the box in parts 0..1 of the screen's crop of it.
fn box_setting(version: u64, [l, t, r, b]: [u32; 4], (w, h): (u32, u32)) -> String {
    let part = |v: u32, of: u32| v as f32 / of as f32;
    format!(
        "{version}:{:.4},{:.4},{:.4},{:.4}",
        part(l, w),
        part(t, h),
        part(r - l, w),
        part(b - t, h)
    )
}
/// The picture's version, its size on the sheet (DIP), its pixels and their size.
type Wall = (u64, (u32, u32), Arc<[u8]>, (u32, u32));
/// The sheet of "Choose..." : the wallpaper with the box on it, or why there is none.
fn subject_tree(
    ui: &Ui,
    look: Look,
    picture: &Option<Wall>,
    area: Option<[u32; 4]>,
) -> Result<Node> {
    let (shown, line) = match picture {
        Some((_, shown, ..)) => (*shown, "Drag a box round the subject"),
        None => ((0, 0), "Set the wallpaper to Fill first"),
    };
    let wide = (shown.0 + 2 * PAD).max(MIN);
    let mut parts: Parts = Vec::new();
    let mut y = PAD;
    if let Some((_, _, bgra, pixels)) = picture {
        let paint = Paint::Image {
            width: pixels.0,
            height: pixels.1,
            bgra: bgra.clone(),
        };
        let mut on = vec![(0, 0, Node::leaf(shown.0, shown.1, paint)?.keyed(PICTURE))];
        if let Some([l, t, r, b]) = area {
            let paint = Paint::Rect {
                argb: 0x380a84ff,
                radius: 4.,
                border: Some(BLUE),
            };
            let node = Node::leaf(r - l, b - t, paint)?;
            on.push((l, t, node.keyed(COVER).entering(Appear::NONE)));
        }
        let canvas = rect(shown.0, shown.1, 0, 0.)?
            .continuous(false)
            .keyed(CANVAS)
            .accessible("Wallpaper. Drag a box round the subject", Role::List)
            .with_children(on)?;
        parts.push(((wide - shown.0) / 2, y, canvas));
        y += shown.1 + 12;
    }
    let line = text(ui, line, 13., 500, LINE_W, look.ink())?;
    parts.push((
        PAD,
        y + (ROW - line.size().1.min(ROW)) / 2,
        line.keyed(LINE),
    ));
    let mut x = wide - PAD;
    for (key, title, width) in [
        (SAVE, "Use", SMALL_W),
        (CANCEL, "Cancel", SMALL_W),
        (UNDO, "Automatic", SAVE_W),
    ] {
        x -= width;
        if picture.is_none() && key != CANCEL {
            continue;
        }
        let (fill, ink) = match (key == SAVE, area.is_some()) {
            (true, true) => (BLUE, 0xffffffff),
            (true, false) => (look.tile(), look.muted()),
            _ => (look.tile(), look.ink()),
        };
        let label = text(ui, title, 13., 500, width - 16, ink)?.keyed(key + 1);
        let button = rect(width, ROW, fill, ROW as f32 / 2.)?
            .keyed(key)
            .accessible(title, Role::Button)
            .with_children(vec![center(0, 0, width, ROW, label)])?;
        parts.push((x, y, button));
        x -= GAP;
    }
    look.sheet(wide, y + ROW + PAD, RADIUS, parts)
}
/// "Choose..." beside the depth wallpaper: draw a box round the subject of the Windows picture,
/// `GlassV2.exe --wall-subject`. The picture stays in memory; only the box is saved.
pub fn wall_subject_window() -> Result<()> {
    let Some(_one) = glass_sys::preview::single("WallSubject")? else {
        return Ok(());
    };
    let area = work();
    let display = glass_sys::preview::display();
    let scale = display.percent as f32 / 100.;
    let full = (
        glass_sys::preview::screen_width().max(1) as u32,
        glass_sys::preview::screen_height().max(1) as u32,
    );
    let room = (
        ((area[2] - area[0]).max(400) as f32 / scale * 0.7) as u32,
        ((area[3] - area[1]).max(400) as f32 / scale * 0.7) as u32,
    );
    let size = shown(full, room, scale);
    let device = |v: u32| (v as f32 * scale).round() as u32;
    let pixels = (device(size.0), device(size.1));
    let picture = {
        let _com = glass_sys::status::Worker::new()?;
        glass_sys::wallpaper::version()
            .zip(glass_sys::wallpaper::small([pixels.0, pixels.1]))
            .map(|(version, bgra)| (version, size, Arc::<[u8]>::from(bgra), pixels))
    };
    glass_sys::tint::load();
    glass_sys::tint::draw_as(Some(glass_sys::tint::Surface::Menus));
    let ui = Ui::new()?;
    let mut settings = glass_core::shared()?;
    let wall = glass_sys::preview::wallpaper_tone().unwrap_or(0x808890);
    let look = Look::new(|k| settings.get(k), wall);
    let first = subject_tree(&ui, look, &picture, None)?;
    let (w, h) = first.size();
    let mut host = ui.host(Kind::Popup, &first, 0, false)?;
    host.animate_close();
    let s = host.scale();
    let px = |v: u32| (v as f32 * s).round() as i32;
    let at = [
        (area[0] + area[2] - px(w)) / 2,
        (area[1] + area[3] - px(h)) / 2,
    ];
    host.place(at, 0., 0)?;
    let m = px(MARGIN);
    let plate = [at[0] + m, at[1] + m, px(w) - 2 * m, px(h) - 2 * m];
    let look = look.on(glass_ui::tone_at(plate, s));
    host.set_tree(subject_tree(&ui, look, &picture, None)?)?;
    fx::prepare(&host, fx::SHEET)?;
    let focus = host.show_menu()?;
    if !host.visible() {
        return Ok(());
    }
    let motion = Motion::current(Preset::Snappy, "menus", |k| settings.get(k));
    let mut opening = fx::open(&host, [0.5, 0.5], motion)?;
    let mut input = Input::default();
    let (mut chosen, mut ghost, mut landed) = (None, None::<Ghost>, None::<Ghost>);
    let wide = (size.0 + 2 * PAD).max(MIN);
    let left = MARGIN + (wide - size.0) / 2;
    let save = 'open: loop {
        Input::wait_events(Some(&host), &[], nap(None, glass_sys::screen::off()))?;
        if game_in_front() || !host.visible() {
            break None;
        }
        while let Some(event) = input.poll(&mut host, &[CANVAS, CANCEL, UNDO, SAVE])? {
            let at = input.position();
            let on = [at[0] - left as f32, at[1] - (MARGIN + PAD) as f32];
            match (event, &picture) {
                (Event::Press(CANVAS), Some(_)) => {
                    let layer = host.layer(CANVAS)?;
                    let c = layer.Compositor()?;
                    let sprite = c.CreateSpriteVisual()?;
                    sprite.SetBrush(&c.CreateColorBrushWithColor(Color {
                        A: 0x70,
                        R: 0x0a,
                        G: 0x84,
                        B: 0xff,
                    })?)?;
                    layer.Children()?.InsertAtTop(&sprite)?;
                    ghost = Some(Ghost {
                        from: on,
                        at: [0; 4],
                        sprite,
                    });
                }
                (Event::Drag(CANVAS, ..), _) => {
                    if let Some(ghost) = &mut ghost {
                        ghost.at = drawn(ghost.from, on, size);
                        let s = host.scale();
                        let [l, t, r, b] = ghost.at.map(|v| (v as f32 * s).round());
                        ghost.sprite.SetOffset(Vector3::new(l, t, 0.))?;
                        ghost.sprite.SetSize(Vector2::new(r - l, b - t))?;
                    }
                }
                (Event::Release(CANVAS), _) if ghost.as_ref().is_some_and(|g| g.at[2] > 0) => {
                    landed = ghost.take();
                    chosen = landed.as_ref().map(|g| g.at);
                    host.animate_tree(subject_tree(&ui, look, &picture, chosen)?, motion)?;
                    landed = None;
                    break;
                }
                (Event::Release(_) | Event::Cancel, _) => ghost = None,
                (Event::Activate(SAVE), Some((version, ..))) => {
                    if let Some(chosen) = chosen {
                        break 'open Some(box_setting(*version, chosen, size));
                    }
                }
                (Event::Activate(UNDO), _) => break 'open Some(String::new()),
                (Event::Activate(CANCEL) | Event::Close, _) => break 'open None,
                _ => {}
            }
        }
    };
    drop((ghost, landed));
    if let Some(value) = save {
        settings.set("depth_box", &value)?;
    }
    let end = host.batched(|h| fx::close(h, &mut opening, motion))?;
    crate::cli::settle(&mut host, &mut input, &end)?;
    drop(focus);
    Ok(())
}
#[test]
fn the_box_is_saved_in_parts_of_the_picture() {
    let saved = box_setting(7, [120, 50, 360, 250], (480, 300));
    assert_eq!(saved, "7:0.2500,0.1667,0.5000,0.6667");
    let back = crate::velvet::depth::parse_box(Some(&saved), 7).expect("read");
    assert!((back[0] - 0.25).abs() < 1e-3 && (back[3] - 0.6667).abs() < 1e-3);
}

pub(crate) fn work() -> [i32; 4] {
    glass_sys::desktop::work_area().map_or(crate::corners::screen(), |r| {
        [r.left, r.top, r.right, r.bottom]
    })
}
/// Reads the picture and makes the screen's copy, off the window's thread.
fn read(path: &Path, room: (u32, u32), scale: f32) -> std::result::Result<(Shot, Editor), Why> {
    let _com = glass_sys::status::Worker::new().map_err(|_| Why::Broken)?;
    let shot = Shot::read(path)?;
    let size = shown(shot.size, room, scale);
    let device = |v: u32| (v as f32 * scale).round() as u32;
    let pixels = (device(size.0), device(size.1));
    let editor = Editor {
        picture: shot.preview(pixels.0, pixels.1).into(),
        pixels,
        shown: size,
        screenshots: path
            .parent()
            .and_then(Path::file_name)
            .is_some_and(|n| n.eq_ignore_ascii_case("Screenshots")),
        shrunk: shot.shrunk,
        covers: vec![],
        made: 0,
        ghost: None,
        landed: None,
        say: Say::Kept,
    };
    Ok((shot, editor))
}

/// Another program's game is in front. Not asked while this window is: the check looks at what
/// lies under a tool window, and a film there is no reason to lose the covers.
pub(crate) fn game_in_front() -> bool {
    let mut pid = 0;
    // SAFETY: borrowed foreground handle, writable process id.
    unsafe { GetWindowThreadProcessId(GetForegroundWindow(), Some(&mut pid)) };
    if pid == 0 || pid == std::process::id() {
        return false;
    }
    let manual = glass_sys::desktop::owner_games();
    glass_sys::desktop::game_foreground_with(&manual)
        || glass_sys::desktop::Fullscreen::default().kind(&manual)
            == glass_sys::desktop::FullscreenKind::Game
}
/// How long the editor sleeps: until its goodbye is over, else a second to look for a game. With
/// the screen off or locked no game can come in front; the screen's own wake ends that wait.
pub(crate) fn nap(leave: Option<Duration>, dark: bool) -> Duration {
    leave.unwrap_or(if dark {
        Duration::MAX
    } else {
        Duration::from_secs(1)
    })
}
/// The program that started this window. It ends with it, so an update never waits for a window.
pub(crate) struct Starter(pub(crate) HANDLE);
impl Starter {
    pub(crate) fn new(pid: u32) -> Option<Self> {
        // SAFETY: wait-only access; the handle is closed in Drop.
        unsafe { OpenProcess(PROCESS_SYNCHRONIZE, false, pid) }
            .ok()
            .map(Self)
    }
    pub(crate) fn gone(&self) -> bool {
        // SAFETY: our own open handle, no waiting.
        unsafe { WaitForSingleObject(self.0, 0) == WAIT_OBJECT_0 }
    }
}
impl Drop for Starter {
    fn drop(&mut self) {
        // SAFETY: opened in `new`, closed once.
        let _ = unsafe { windows::Win32::Foundation::CloseHandle(self.0) };
    }
}

/// The editor, until it is closed. Quietly nothing when it was started any other way, as
/// administrator, or while another one is open.
pub fn cover_window(starter: u32) -> Result<()> {
    let Some(path) = cover::asked() else {
        return Ok(());
    };
    let (Some(starter), Some(_one)) = (Starter::new(starter), glass_sys::preview::single("Cover")?)
    else {
        return Ok(());
    };
    let area = work();
    let scale = glass_sys::preview::display().percent as f32 / 100.;
    // At most 85 % of the free screen: it stays on top, so the rest must stay reachable.
    let most = |px: i32, chrome: u32| (px as f32 / scale * 0.85) as u32 - chrome;
    let room = (
        most((area[2] - area[0]).max(400), 2 * PAD),
        most((area[3] - area[1]).max(400), 2 * PAD + 12 + ROW),
    );
    let reader = std::thread::spawn(move || read(&path, room, scale));
    // Its own process: the glass comes from the saved settings and follows them.
    glass_sys::tint::load();
    glass_sys::tint::draw_as(Some(glass_sys::tint::Surface::Menus));
    let ui = Ui::new()?;
    let _glass = glass_core::settings_dir()
        .and_then(|d| glass_sys::preview::Changes::new(&d, glass_sys::tint::load).ok());
    let settings = glass_core::shared()?;
    let motion = || Motion::current(Preset::Snappy, "menus", |k| settings.get(k));
    let wall = glass_sys::preview::wallpaper_tone().unwrap_or(0x808890);
    let look = Look::new(|k| settings.get(k), wall);
    let (shot, mut editor) = match reader.join().unwrap_or(Err(Why::Broken)) {
        Ok((shot, editor)) => (Some(Arc::new(shot)), Ok(editor)),
        Err(why) => (None, Err(why)),
    };
    let render = |editor: &std::result::Result<Editor, Why>, look| match editor {
        Ok(e) => e.tree(&ui, look),
        Err(why) => refusal(&ui, look, *why),
    };
    let first = render(&editor, look)?;
    let (w, h) = first.size();
    let mut host = ui.host(Kind::Popup, &first, 0, false)?;
    host.animate_close();
    let s = host.scale();
    let px = |v: u32| (v as f32 * s).round() as i32;
    let at = [
        (area[0] + area[2] - px(w)) / 2,
        (area[1] + area[3] - px(h)) / 2,
    ];
    host.place(at, 0., 0)?;
    // Dark or light from what is behind it, before the first frame; it stays while open.
    let m = px(MARGIN);
    let plate = [at[0] + m, at[1] + m, px(w) - 2 * m, px(h) - 2 * m];
    let look = look.on(glass_ui::tone_at(plate, s));
    host.set_tree(render(&editor, look)?)?;
    // A shared screen or a recording does not get the uncovered picture.
    // SAFETY: our own window on this thread. An old Windows refuses; then it is a normal window.
    let _ = unsafe { SetWindowDisplayAffinity(host.hwnd(), WDA_EXCLUDEFROMCAPTURE) };
    fx::prepare(&host, fx::SHEET)?;
    let focus = host.show_menu()?;
    // Refused over a game: there is no window, so nobody could close it.
    if !host.visible() {
        return Ok(());
    }
    let mut opening = fx::open(&host, [0.5, 0.5], motion())?;
    let mut input = Input::default();
    let mut glass = glass_sys::tint::generation();
    let (done, saved) = mpsc::channel();
    let mut saving = None;
    let mut leave: Option<Instant> = None;
    let _screen = glass_sys::screen::subscribe(glass_sys::preview::wake());
    'open: loop {
        let left = leave.map(|t| t.saturating_duration_since(Instant::now()));
        let wait = nap(left, glass_sys::screen::off());
        // Losing the front is no reason to lose the covers: only its buttons, Esc, a game or the
        // end of Glass close it.
        Input::wait_events(Some(&host), &[starter.0], wait)?;
        let over = leave.is_some_and(|t| Instant::now() >= t);
        if over || starter.gone() || game_in_front() || !host.visible() {
            break;
        }
        let mut again = glass != glass_sys::tint::generation();
        glass = glass_sys::tint::generation();
        if let (Ok(result), Ok(e)) = (saved.try_recv(), &mut editor) {
            e.say = match result {
                Ok(copied) => {
                    // Long enough to read, then it goes by itself.
                    leave = Some(Instant::now() + Duration::from_millis(1200));
                    Say::Saved(copied)
                }
                Err(why) => Say::Failed(why),
            };
            again = true;
        }
        let keys = editor.as_ref().map_or(vec![CANCEL], Editor::keys);
        while let Some(event) = input.poll(&mut host, &keys)? {
            let next = match &mut editor {
                Ok(e) => e.event(&host, event, input.position())?,
                Err(_) if matches!(event, Event::Activate(CANCEL) | Event::Close) => Next::Close,
                Err(_) => Next::Stay,
            };
            match next {
                Next::Stay => continue,
                Next::Close => break 'open,
                Next::Draw => {}
                Next::Save => {
                    if let (Some(shot), Ok(e)) = (shot.clone(), &editor) {
                        let (areas, done) = (e.areas(shot.size), done.clone());
                        let wake = glass_sys::preview::wake();
                        saving = Some(std::thread::spawn(move || {
                            let result = glass_sys::status::Worker::new()
                                .map_err(|_| Why::Broken)
                                .and_then(|_com| shot.save(&areas))
                                .map(|(_, copied)| copied);
                            let _ = done.send(result);
                            wake();
                        }));
                    }
                }
            }
            again = true;
            // The targets may have changed.
            break;
        }
        if again {
            host.animate_tree(render(&editor, look)?, motion())?;
            if let Ok(e) = &mut editor {
                e.landed = None;
            }
        }
    }
    let end = host.batched(|h| fx::close(h, &mut opening, motion()))?;
    crate::cli::settle(&mut host, &mut input, &end)?;
    drop(focus);
    drop((opening, input, host));
    // The process ends here: a save still running would be lost.
    if let Some(save) = saving {
        let _ = save.join();
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn editor() -> Editor {
        let (w, h) = (300, 200);
        Editor {
            picture: vec![255; w * h * 4].into(),
            pixels: (w as u32, h as u32),
            shown: (w as u32, h as u32),
            screenshots: true,
            shrunk: false,
            covers: vec![],
            made: 0,
            ghost: None,
            landed: None,
            say: Say::Kept,
        }
    }
    /// The canvas starts here in the window.
    fn origin(tree: &Node) -> [f32; 2] {
        let [x, y, ..] = tree.rect_of(CANVAS).expect("canvas");
        [x as f32, y as f32]
    }
    fn drag(e: &mut Editor, host: &Host, from: [f32; 2], to: [f32; 2]) -> Result<Next> {
        e.event(host, Event::Press(CANVAS), from)?;
        e.event(host, Event::Drag(CANVAS, 9, 9), to)?;
        e.event(host, Event::Release(CANVAS), to)
    }
    #[test]
    fn nothing_ticks_while_the_screen_is_off() {
        let (second, bye) = (Duration::from_secs(1), Duration::from_millis(700));
        assert_eq!(nap(None, false), second);
        assert_eq!(nap(None, true), Duration::MAX);
        assert_eq!((nap(Some(bye), false), nap(Some(bye), true)), (bye, bye));
    }
    #[test]
    fn a_box_is_rounded_outward_and_stays_on_the_picture() {
        let size = (100, 50);
        assert_eq!(drawn([10.6, 20.2], [30.1, 5.9], size), [10, 5, 31, 21]);
        assert_eq!(drawn([-9., -9.], [500., 500.], size), [0, 0, 100, 50]);
        assert_eq!(drawn([100., 50.], [140., 60.], size), [99, 49, 100, 50]);
        assert_eq!(drawn([7., 7.], [7., 7.], size), [7, 7, 8, 8]);
    }
    #[test]
    fn the_picture_fits_the_room_and_never_grows() {
        assert_eq!(shown((2880, 1800), (1200, 600), 2.), (960, 600));
        assert_eq!(shown((300, 200), (1200, 600), 2.), (150, 100));
        assert_eq!(shown((1000, 12_000), (1200, 600), 1.), (50, 600));
        assert_eq!(shown((1, 9000), (1200, 600), 1.), (1, 600));
    }
    #[test]
    fn drawing_undo_and_esc() -> Result<()> {
        let ui = Ui::new_proof()?;
        let look = Look::new(|_| None, 0x161a3a);
        let mut e = editor();
        let tree = e.tree(&ui, look)?;
        let [x, y] = origin(&tree);
        assert_eq!(
            e.on_canvas([x, y]),
            [0., 0.],
            "the pointer meets the picture"
        );
        assert!(!e.keys().contains(&SAVE) && !e.keys().contains(&UNDO));
        let mut host = ui.host(Kind::Popup, &tree, 200, false)?;
        // Only the sprite follows the pointer.
        e.event(&host, Event::Press(CANVAS), [x + 10., y + 20.])?;
        e.event(&host, Event::Drag(CANVAS, 9, 9), [x + 40.5, y + 30.])?;
        let sprite = e.ghost.as_ref().ok_or("ghost")?.sprite.clone();
        assert_eq!(sprite.Size()?, Vector2::new(62., 20.), "at 200 %");
        assert_eq!(sprite.Offset()?, Vector3::new(20., 40., 0.));
        // Esc drops only the box being drawn.
        assert_eq!(e.event(&host, Event::Close, [0.; 2])?, Next::Stay);
        assert!(sprite.Parent().is_err() && e.covers.is_empty());
        assert_eq!(e.event(&host, Event::Release(CANVAS), [0.; 2])?, Next::Stay);
        // Two boxes, the second one backwards and over the edge.
        let next = drag(&mut e, &host, [x + 10., y + 20.], [x + 40., y + 30.])?;
        assert_eq!(next, Next::Draw);
        assert!(e.landed.is_some(), "still there while the cover comes");
        drag(&mut e, &host, [x + 90., y + 90.], [x - 50., y + 80.])?;
        let boxes: Vec<_> = e.covers.iter().map(|c| c.1).collect();
        assert_eq!(boxes, [[10, 20, 40, 30], [0, 80, 90, 90]]);
        assert_eq!(e.areas((600, 400))[0], [19, 39, 81, 61]);
        // A click is not a box.
        e.event(&host, Event::Press(CANVAS), [x + 5., y + 5.])?;
        assert_eq!(
            e.event(&host, Event::Activate(CANVAS), [0.; 2])?,
            Next::Stay
        );
        assert!(e.ghost.is_none() && e.covers.len() == 2);
        host.set_tree(e.tree(&ui, look)?)?;
        host.layer(COVER + 1)?;
        // Undo by key, and a later box gets a new key: never the leaving one's.
        assert_eq!(e.event(&host, Event::Character(26), [0.; 2])?, Next::Draw);
        assert_eq!(e.covers.len(), 1);
        drag(&mut e, &host, [x, y], [x + 50., y + 50.])?;
        assert_eq!(e.covers[1].0, COVER + 2);
        // Esc asks once; the pointer passing by keeps the question, anything else takes it back.
        assert_eq!(e.event(&host, Event::Close, [0.; 2])?, Next::Draw);
        assert_eq!((e.say, e.covers.len()), (Say::Sure, 2));
        assert_eq!(e.event(&host, Event::Hover(None), [0.; 2])?, Next::Stay);
        assert_eq!(e.event(&host, Event::Press(SAVE), [0.; 2])?, Next::Draw);
        assert_eq!(e.say, Say::Kept);
        e.event(&host, Event::Close, [0.; 2])?;
        assert_eq!(e.event(&host, Event::Close, [0.; 2])?, Next::Close);
        // Without covers it just closes.
        assert_eq!(editor().event(&host, Event::Close, [0.; 2])?, Next::Close);
        Ok(())
    }
    #[test]
    fn nothing_can_be_changed_while_it_saves() -> Result<()> {
        let ui = Ui::new_proof()?;
        let look = Look::new(|_| None, 0x161a3a);
        let mut e = editor();
        let host = ui.host(Kind::Popup, &e.tree(&ui, look)?, 100, false)?;
        assert_eq!(e.event(&host, Event::Activate(SAVE), [0.; 2])?, Next::Stay);
        drag(&mut e, &host, [200., 60.], [250., 90.])?;
        assert_eq!(e.event(&host, Event::Activate(SAVE), [0.; 2])?, Next::Save);
        assert!(e.busy() && e.keys().is_empty());
        for event in [Event::Close, Event::Character(26), Event::Activate(SAVE)] {
            assert_eq!(e.event(&host, event, [0.; 2])?, Next::Stay);
        }
        // A failed save keeps the covers and can be tried again.
        e.say = Say::Failed(Why::DiskFull);
        assert_eq!((e.line(), e.covers.len()), ("The disk is full", 1));
        assert_eq!(e.event(&host, Event::Activate(SAVE), [0.; 2])?, Next::Save);
        Ok(())
    }
    #[test]
    fn every_line_fits_beside_the_buttons_and_a_cover_is_solid() -> Result<()> {
        let ui = Ui::new_proof()?;
        let mut e = editor();
        for tone in [0x161a3a, 0xf2ead8] {
            let look = Look::new(|_| None, tone);
            for (covered, screenshots, shrunk) in [
                (false, true, false),
                (true, true, false),
                (true, false, false),
                (true, true, true),
            ] {
                (e.screenshots, e.shrunk) = (screenshots, shrunk);
                e.covers = vec![(COVER, [10, 20, 40, 30])];
                e.covers.truncate(covered.into());
                for say in [
                    Say::Kept,
                    Say::Sure,
                    Say::Saving,
                    Say::Saved(true),
                    Say::Saved(false),
                ] {
                    e.say = say;
                    let whole = text(&ui, e.line(), 13., 500, 2000, 0xff000000)?.size().0;
                    assert!(whole <= LINE_W, "{}: {whole}", e.line());
                    let tree = e.tree(&ui, look)?;
                    let line = tree.rect_of(LINE).ok_or("line")?;
                    let undo = tree.rect_of(UNDO).ok_or("undo")?;
                    assert!(line[0] + line[2] <= undo[0]);
                }
            }
            e.say = Say::Kept;
            let tree = e.tree(&ui, look)?;
            let [x, y] = origin(&tree).map(|v| v as usize);
            let wide = tree.size().0 as usize;
            let px = ui.offscreen(&tree, 100)?;
            let dot = |dx: usize, dy: usize| &px[((y + dy) * wide + x + dx) * 4..][..4];
            let dark = cover::COLOUR.to_le_bytes();
            for (dx, dy, on) in [
                (10, 20, true),
                (39, 29, true),
                (9, 20, false),
                (40, 29, false),
            ] {
                assert_eq!(dot(dx, dy) == dark, on, "{dx} {dy}: a hard edge");
            }
        }
        Ok(())
    }
    #[test]
    fn a_picture_that_cannot_be_opened_says_why() -> Result<()> {
        let ui = Ui::new_proof()?;
        for why in [Why::Online, Why::SeveralPages, Why::NeedsHeif] {
            let tree = refusal(&ui, Look::new(|_| None, 0x161a3a), why)?;
            assert!(tree.rect_of(CANCEL).is_some() && tree.rect_of(LINE).is_some());
        }
        let read = read(Path::new(r"C:\no such folder\x.png"), (400, 400), 1.);
        assert_eq!(read.err(), Some(Why::Gone));
        Ok(())
    }
    /// It follows the glass, never shows on a shared screen, and closes when it cannot be seen.
    #[test]
    fn the_window_keeps_its_promises() {
        let source = include_str!("cover.rs");
        let body = &source[source.find("\npub fn cover_window(").expect("fn")..];
        let body = body.split("#[cfg(test)]").next().expect("the fn alone");
        let at = |s: &str| body.find(s).expect("in cover_window");
        assert!(at("draw_as(") < at("Ui::new()"));
        assert!(at("tone_at(") < at("show_menu()"));
        assert!(at("WDA_EXCLUDEFROMCAPTURE") < at("show_menu()"));
        assert!(at("show_menu()") < at("!host.visible()"));
        assert!(at("single(\"Cover\")") < at("thread::spawn"));
        // The end of Glass or a game closes it in the middle of a save: the picture is still written.
        let join = at("save.join()");
        assert!(
            at("'open: loop") < join
                && at("settle(") < join
                && at("drop((opening, input, host))") < join
        );
    }
}
