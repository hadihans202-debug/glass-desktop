//! "Pin a piece of a window": the owner draws a box on a window and a glass card keeps a live
//! picture of that piece on top. The picture is Windows' own thumbnail of a source rectangle, so
//! Glass reads none of its pixels, and every card is left out of screen shots and shared screens.
//! One thread, made for the first card and ended with the last; no timer anywhere. Also the small
//! glass pieces the pill and the lens share.
use crate::Result;
use games_window::ui::Theme;
use glass_sys::{
    desktop::{self, Fullscreen, Thumbnail, WindowEvents, dock::AppWindow},
    mission, notifications, preview, search as shell, widget_data,
};
use glass_ui::{
    Appear, Curve, Event, Host, Input, Kind, Material, Motion, Node, Paint, Preset, Role, Ui,
};
use std::{
    sync::{
        Mutex,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};

// ---- shared with the pill and the lens ----

/// The theme for glass at `near` (screen pixels), as the colour picker makes it.
pub(crate) fn theme(near: [i32; 4], prefs: &str) -> Theme {
    let read = |k: &str| glass_sys::quick::value(prefs, k);
    let percent = preview::display().percent;
    let tone = glass_ui::tone_at(near, percent as f32 / 100.).ground();
    Theme::new(
        tone,
        bar::config::color(read("glass_colour").unwrap_or_default()),
        read("glass_material") == Some("frosted"),
    )
}
/// A plate of liquid glass.
pub(crate) fn plate(w: u32, h: u32, radius: f32, t: &Theme, frosted: bool) -> Result<Node> {
    Ok(Node::leaf(
        w,
        h,
        Paint::Rect {
            argb: t.tint(),
            radius,
            border: None,
        },
    )?
    .material(Material {
        active: true,
        wash: t.wash,
        squircle: false,
        frosted,
    }))
}
/// One line of words.
pub(crate) fn words(
    ui: &Ui,
    text: &str,
    size: f32,
    weight: i32,
    max: u32,
    ink: u32,
) -> Result<Node> {
    Ok(ui.label(text, size, weight, max.max(1), false, ink)?)
}
/// A game, a full-screen video, or a shared screen: nothing of these new windows may open.
pub(crate) fn shut(full: &mut Fullscreen) -> bool {
    covered(full) || notifications::sharing()
}
/// A game or a full-screen video holds the screen.
fn covered(full: &mut Fullscreen) -> bool {
    crate::keys::in_game() || full.active(&desktop::owner_games()).unwrap_or(true)
}

// ---- the pure parts ----

const RIM: u32 = 8;
const STRIP: u32 = 30;
const RADIUS: f32 = 18.;
/// The long side of the picture, in DIP: Small, Medium (first), Large.
const SIZES: [u32; 3] = [240, 360, 520];
/// Under this (DIP) the strip's name and buttons would not fit.
const NARROW: u32 = 160;
/// The smallest box that makes a pin, and the edge a card sits against (DIP).
const LEAST: f32 = 24.;
const SNAP: f32 = 12.;
const MOST: usize = 4;

/// The piece, kept against the window's nearest corner (frame pixels): a piece at the bottom
/// right stays at the bottom right when the app is resized.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Anchor {
    far: [bool; 2],
    off: [i32; 2],
    size: [i32; 2],
}
impl Anchor {
    fn of(frame: [i32; 2], [x, y, w, h]: [i32; 4]) -> Self {
        let (at, size) = ([x, y], [w, h]);
        let far = [0, 1].map(|i| 2 * at[i] + size[i] > frame[i]);
        let off = [0, 1].map(|i| {
            if far[i] {
                frame[i] - at[i] - size[i]
            } else {
                at[i]
            }
        });
        Self { far, off, size }
    }
    /// The piece in a window of this size: clipped to it, never empty.
    fn part(&self, frame: [i32; 2]) -> [i32; 4] {
        let size = [0, 1].map(|i| self.size[i].min(frame[i]).max(1));
        let at = [0, 1].map(|i| {
            let at = if self.far[i] {
                frame[i] - self.off[i] - self.size[i]
            } else {
                self.off[i]
            };
            at.min(frame[i] - size[i]).max(0)
        });
        [at[0], at[1], size[0], size[1]]
    }
}
/// The box from the press to the pointer, held inside `bounds` (all left, top, right, bottom).
fn clamp_box(a: [i32; 2], b: [i32; 2], bounds: [i32; 4]) -> [i32; 4] {
    let x = |v: i32| v.clamp(bounds[0], bounds[2]);
    let y = |v: i32| v.clamp(bounds[1], bounds[3]);
    [
        x(a[0].min(b[0])),
        y(a[1].min(b[1])),
        x(a[0].max(b[0])),
        y(a[1].max(b[1])),
    ]
}
fn big_enough([l, t, r, b]: [i32; 4], scale: f32) -> bool {
    let least = (LEAST * scale).round() as i32;
    r - l >= least && b - t >= least
}
/// The picture's box (DIP) for a piece of `size`, its long side `long`: the piece's shape, with
/// a short side the card can still show.
fn fit([w, h]: [i32; 2], long: u32) -> [u32; 2] {
    let most = w.max(h).max(1) as f32;
    [w, h].map(|v| ((v as f32 / most * long as f32).round() as u32).max(LEAST as u32))
}
fn card_size([w, h]: [u32; 2]) -> [u32; 2] {
    [w.max(NARROW) + 2 * RIM, RIM + STRIP + h + RIM]
}
/// Where the picture stands in its card (DIP): below the strip, never under a button.
fn picture_at(pic: [u32; 2]) -> [u32; 4] {
    let [w, _] = card_size(pic);
    [(w - pic[0]) / 2, RIM + STRIP, pic[0], pic[1]]
}
/// The card's origin held on the screen (left, top, width, height), and against an edge when it
/// is within `near` of it. All in pixels.
fn sit(at: [i32; 2], size: [i32; 2], screen: [i32; 4], near: i32) -> [i32; 2] {
    [0, 1].map(|i| {
        let (lo, hi) = (screen[i], screen[i] + screen[i + 2] - size[i]);
        let v = if at[i] - lo <= near {
            lo
        } else if hi - at[i] <= near {
            hi
        } else {
            at[i]
        };
        v.min(hi).max(lo)
    })
}

// ---- the card ----

const ROOT: usize = 1;
const CARD: usize = 2;
const NAME: usize = 3;
const SIZE: usize = 4;
const CROSS: usize = 5;
const PICTURE: usize = 6;
const AWAY: usize = 7;
const GLYPH: usize = 8;
const TARGETS: [usize; 4] = [ROOT, PICTURE, SIZE, CROSS];
/// The card comes and goes like this.
const COMES: Appear = Appear {
    scale: 0.96,
    ..Appear::ENTER
};
const LEAVES: Appear = Appear {
    scale: 0.96,
    ..Appear::EXIT
};

fn button(ui: &Ui, t: &Theme, key: usize, glyph: char, name: &str) -> Result<Node> {
    let icon = ui.symbol(glyph, 11., t.ink)?;
    let (w, h) = icon.size();
    Ok(Node::leaf(
        24,
        24,
        Paint::Rect {
            argb: t.control,
            radius: 12.,
            border: None,
        },
    )?
    .keyed(key)
    .accessible(name, Role::Button)
    .with_children(vec![(
        24u32.saturating_sub(w) / 2,
        24u32.saturating_sub(h) / 2,
        icon.keyed(GLYPH + key * 16),
    )])?)
}
fn card(ui: &Ui, t: &Theme, name: &str, pic: [u32; 2], away: bool) -> Result<Node> {
    let [w, h] = card_size(pic);
    let [px, py, pw, ph] = picture_at(pic);
    let name = words(ui, name, 12., 600, w - 2 * RIM - 60, t.ink)?.keyed(NAME);
    let picture = Node::leaf(pw, ph, Paint::Empty)?
        .keyed(PICTURE)
        .accessible("Open this window", Role::Button);
    let mut inside = vec![
        (
            RIM + 4,
            RIM + (STRIP - 4).saturating_sub(name.size().1) / 2,
            name,
        ),
        (
            w - RIM - 52,
            RIM,
            button(ui, t, SIZE, '\u{e740}', "Change size")?,
        ),
        (
            w - RIM - 24,
            RIM,
            button(ui, t, CROSS, '\u{e711}', "Unpin")?,
        ),
        (px, py, picture),
    ];
    if away {
        // Across the card, which is never too narrow for the word (the picture's box can be).
        let note = words(ui, "Minimised", 13., 600, w - 2 * RIM, t.muted)?;
        let (nw, nh) = note.size();
        inside.push((
            w.saturating_sub(nw) / 2,
            py + ph.saturating_sub(nh) / 2,
            note.keyed(AWAY),
        ));
    }
    let glass = plate(w, h, RADIUS, t, t.frosted)?
        .keyed(CARD)
        .entering(Appear::NONE)
        .with_children(inside)?;
    Ok(Node::leaf(w, h, Paint::Empty)?
        .keyed(ROOT)
        .transparent()
        .with_children(vec![(0, 0, glass)])?)
}

/// What a click during a grow asks for.
#[derive(Debug, PartialEq)]
enum Next {
    Grow,
    Close,
    Wait,
}
fn during(event: Event) -> Next {
    match event {
        Event::Activate(SIZE) => Next::Grow,
        Event::Activate(CROSS) => Next::Close,
        _ => Next::Wait,
    }
}

/// What the owner drew: the window, its frame and the box, both in screen pixels.
struct Piece {
    app: AppWindow,
    name: String,
    frame: [i32; 4],
    rect: [i32; 4],
}
struct Card<'a> {
    // (dropped before its host)
    thumb: Option<Thumbnail>,
    _events: WindowEvents,
    host: Host<'a>,
    input: Input,
    app: AppWindow,
    name: String,
    anchor: Anchor,
    /// The window's frame size the picture was last placed for.
    frame: [i32; 2],
    scale: f32,
    step: usize,
    /// Read from the screen and the settings only when the card is made, grows or goes away.
    theme: Theme,
    motion: Motion,
    away: bool,
    parked: bool,
    /// Pointer and card origin at a press, and whether it became a drag.
    press: Option<([i32; 2], [i32; 2])>,
    dragged: bool,
    origin: [i32; 2],
}
/// The window's handle for calls that take one (this crate has no `windows` of its own).
macro_rules! handle {
    ($host:expr, $window:expr) => {{
        let mut handle = $host.hwnd();
        handle.0 = $window as _;
        handle
    }};
}
/// The frame of a window: left, top, right, bottom. None: gone or minimised.
macro_rules! frame_of {
    ($host:expr, $window:expr) => {
        desktop::frame_bounds(handle!($host, $window))
            .filter(|r| r.left > -30000)
            .map(|r| [r.left, r.top, r.right, r.bottom])
    };
}
macro_rules! rect {
    ($r:expr) => {{
        let [l, t, r, b]: [i32; 4] = $r;
        let mut out = desktop::work_area().unwrap_or_default();
        (out.left, out.top, out.right, out.bottom) = (l, t, r, b);
        out
    }};
}
/// Steps the picture's opacity once per frame (thumbnails cannot join a compositor fade).
fn fade(thumb: Option<&Thumbnail>, from: f32, to: f32, ms: f32) {
    let Some(thumb) = thumb else { return };
    let start = Instant::now();
    loop {
        let k = (start.elapsed().as_secs_f32() * 1000. / ms).min(1.);
        let at = from + (to - from) * Curve::Out.at(k);
        if thumb
            .set_opacity((at.clamp(0., 1.) * 255.).round() as u8)
            .is_err()
            || k >= 1.
            || glass_ui::flush_frame().is_err()
        {
            return;
        }
    }
}
fn motion(prefs: &str) -> Motion {
    Motion::current(Preset::Snappy, "pins", |k| {
        glass_sys::quick::value(prefs, k)
    })
}
fn smooth(m: Motion) -> Motion {
    Motion {
        preset: Preset::Smooth,
        ..m
    }
}
impl<'a> Card<'a> {
    /// None: the window is gone, or Windows refuses to leave the card out of captures.
    fn new(ui: &'a Ui, piece: Piece, prefs: &str) -> Result<Option<Self>> {
        let [fl, ft, fr, fb] = piece.frame;
        let [l, top, r, b] = piece.rect;
        let frame = [fr - fl, fb - ft];
        let anchor = Anchor::of(frame, [l - fl, top - ft, r - l, b - top]);
        let t = theme([l, top, r - l, b - top], prefs);
        let pic = fit(anchor.size, SIZES[1]);
        let mut host = ui.host(Kind::Bar, &card(ui, &t, &piece.name, pic, false)?, 0, false)?;
        host.place([l, top], RADIUS, 0)?;
        host.sync_dpi()?;
        // A protected window's picture must not be caught by a capture through the card.
        if !shell::keep_from_captures(host.hwnd(), true) {
            return Ok(None);
        }
        let scale = host.scale();
        let px = |v: u32| (v as f32 * scale).round() as i32;
        let [w, h] = card_size(pic);
        let screen = shell::pointer().map_or_else(shell::all_screens, |p| p.1);
        let origin = sit(
            [l - px(RIM), top - px(RIM + STRIP)],
            [px(w), px(h)],
            screen,
            px(SNAP as u32),
        );
        host.place(origin, RADIUS, 0)?;
        host.clip_thumbnail_plate(RADIUS)?;
        let events = WindowEvents::watch_app(piece.app.pid)?;
        let mut card = Self {
            thumb: None,
            _events: events,
            host,
            input: Input::default(),
            app: piece.app,
            name: piece.name,
            anchor,
            frame,
            scale,
            step: 1,
            theme: t,
            motion: motion(prefs),
            away: false,
            parked: false,
            press: None,
            dragged: false,
            origin,
        };
        card.input.report_moves(false);
        if !card.picture() {
            return Ok(None);
        }
        card.host.transition(CARD, COMES, false, motion(prefs))?;
        card.host.show_inactive()?;
        fade(card.thumb.as_ref(), 0., 1., 150.);
        Ok(Some(card))
    }
    fn pic(&self) -> [u32; 2] {
        fit(self.anchor.size, SIZES[self.step])
    }
    /// Where the picture goes in the window (pixels) and what of the source it shows.
    fn places(&self) -> ([i32; 4], [i32; 4]) {
        let s = self.host.scale();
        let [x, y, w, h] = picture_at(self.pic()).map(|v| (v as f32 * s).round() as i32);
        let [a, b, c, d] = self.anchor.part(self.frame);
        ([x, y, x + w, y + h], [a, b, a + c, b + d])
    }
    /// Makes the thumbnail (clear) or moves it. False: Windows gives none for this window.
    fn picture(&mut self) -> bool {
        let (place, part) = self.places();
        let source = handle!(&self.host, self.app.id);
        match &mut self.thumb {
            Some(t) => t.place(source, rect!(place), rect!(part)).is_ok(),
            None => {
                self.thumb =
                    Thumbnail::piece(self.host.hwnd(), source, rect!(place), rect!(part)).ok();
                self.thumb.is_some()
            }
        }
    }
    fn look_again(&mut self) {
        let prefs = glass_sys::settings_text();
        self.theme = theme([self.origin[0], self.origin[1], 200, 200], &prefs);
        self.motion = motion(&prefs);
    }
    /// Follows the source window. False: it is closed, so the card goes.
    fn refresh(&mut self, ui: &Ui) -> Result<bool> {
        let Ok(hidden) = self.app.hidden() else {
            return Ok(false);
        };
        let frame = frame_of!(&self.host, self.app.id).filter(|_| !hidden);
        if frame.is_none() != self.away {
            self.away = frame.is_none();
            self.look_again();
            let tree = card(ui, &self.theme, &self.name, self.pic(), self.away)?;
            self.host.animate_tree(tree, self.motion)?;
            if self.away {
                fade(self.thumb.as_ref(), 1., 0., 100.);
                self.thumb = None;
            }
        }
        let Some([l, top, r, b]) = frame else {
            return Ok(true);
        };
        let size = [r - l, b - top];
        let scaled = self.host.scale() != self.scale;
        if self.thumb.is_none() {
            self.frame = size;
            if self.picture() {
                fade(self.thumb.as_ref(), 0., 1., 150.);
            }
        } else if size != self.frame || scaled {
            self.frame = size;
            if scaled {
                self.scale = self.host.scale();
                self.host.clip_thumbnail_plate(RADIUS)?;
            }
            self.picture();
        }
        Ok(true)
    }
    /// Small, Medium, Large: the picture leaves, the plate grows, the picture comes back.
    /// Its two buttons stay live while it grows. False: unpinned meanwhile, close it.
    fn resize(&mut self, ui: &Ui) -> Result<bool> {
        self.look_again();
        let m = self.motion;
        fade(self.thumb.as_ref(), 1., 0., 100.);
        'grow: loop {
            self.step = (self.step + 1) % SIZES.len();
            let pic = self.pic();
            let [w, h] = card_size(pic).map(|v| (v as f32 * self.host.scale()).round() as i32);
            if let Some((_, screen)) = shell::pointer() {
                self.origin = sit(self.origin, [w, h], screen, 0);
                widget_data::move_to(self.host.hwnd().0 as isize, self.origin[0], self.origin[1]);
            }
            // The whole window while it grows, then the round plate again.
            self.host.hit_area(&[])?;
            let tree = card(ui, &self.theme, &self.name, pic, self.away)?;
            let done = self.host.batched(|h| h.animate_tree(tree, smooth(m)))?;
            loop {
                while let Some(event) = self.input.poll(&mut self.host, &[SIZE, CROSS])? {
                    match during(event) {
                        // The running spring takes the new target.
                        Next::Grow => continue 'grow,
                        Next::Close => {
                            // Clear and in its old place: `close` must not flash it back.
                            self.thumb = None;
                            return Ok(false);
                        }
                        Next::Wait => {}
                    }
                }
                if done.finished() {
                    break 'grow;
                }
                Input::wait(&self.host, done.left())?;
            }
        }
        self.host.clip_thumbnail_plate(RADIUS)?;
        if !self.away {
            self.picture();
            fade(self.thumb.as_ref(), 0., 1., 150.);
        }
        Ok(true)
    }
    fn close(mut self) -> Result<()> {
        let m = self.motion;
        let done = self.host.batched(|h| h.transition(CARD, LEAVES, true, m))?;
        fade(self.thumb.as_ref(), 1., 0., 120.);
        self.thumb = None;
        crate::settle(&mut self.host, &mut self.input, done)
    }
}

// ---- the box picker ----

const DIM: usize = 20;
/// Above, below, left and right of the box.
const DARK: usize = 21;
/// Its top, bottom, left and right edge.
const EDGE: usize = 25;
const HINT: usize = 30;
const HINT_WORDS: usize = 31;
/// Each leaf is this big and moved and stretched into place: no layout while drawing.
const LEAF: u32 = 100;

/// Where the four dark parts and the four edges stand (left, top, width, height in DIP) for a box
/// (left, top, right, bottom) on a screen of `size`; None: nothing drawn yet.
fn shades(size: [f32; 2], cut: Option<[f32; 4]>) -> [[f32; 4]; 8] {
    let [w, h] = size;
    let Some([l, t, r, b]) = cut else {
        let none = [0.; 4];
        return [[0., 0., w, h], none, none, none, none, none, none, none];
    };
    const LINE: f32 = 1.5;
    [
        [0., 0., w, t],
        [0., b, w, h - b],
        [0., t, l, b - t],
        [r, t, w - r, b - t],
        [l - LINE, t - LINE, r - l + 2. * LINE, LINE],
        [l - LINE, b, r - l + 2. * LINE, LINE],
        [l - LINE, t, LINE, b - t],
        [r, t, LINE, b - t],
    ]
}
fn picker(ui: &Ui, t: &Theme, size: [u32; 2], hint: &str, at: [u32; 2]) -> Result<Node> {
    let leaf = |key: usize, argb: u32| -> Result<(u32, u32, Node)> {
        let paint = Paint::Rect {
            argb,
            radius: 0.,
            border: None,
        };
        Ok((
            0,
            0,
            Node::leaf(LEAF, LEAF, paint)?
                .keyed(key)
                .entering(Appear::NONE),
        ))
    };
    let mut shade = vec![];
    for i in 0..4 {
        shade.push(leaf(DARK + i, 0x59000000)?);
    }
    for i in 0..4 {
        shade.push(leaf(EDGE + i, 0xffffffff)?);
    }
    let dim = Node::leaf(size[0], size[1], Paint::Empty)?
        .keyed(DIM)
        .entering(Appear::NONE)
        .with_children(shade)?;
    let text = words(ui, hint, 14., 600, 420, t.ink)?;
    let (tw, th) = text.size();
    let pill = plate(tw + 32, th + 18, (th + 18) as f32 / 2., t, t.frosted)?
        .keyed(HINT)
        .with_children(vec![(16, 9, text.keyed(HINT_WORDS))])?;
    let x = at[0].saturating_sub((tw + 32) / 2);
    Ok(Node::leaf(size[0], size[1], Paint::Empty)?
        .keyed(ROOT)
        .transparent()
        .with_children(vec![(0, 0, dim), (x, at[1], pill)])?)
}
/// Draws on the screen until a box stands or the owner leaves. `full`: no card can be added.
fn choose(ui: &Ui, full: bool, stop: &preview::Surface, prefs: &str) -> Result<Option<Piece>> {
    let mut screen_full = Fullscreen::default();
    if shut(&mut screen_full) {
        return Ok(None);
    }
    let Some((at, under)) = shell::pointer() else {
        return Ok(None);
    };
    // The open windows are read on a thread of their own (COM), while the box is drawn.
    let open = std::thread::spawn(|| {
        let _com = glass_sys::status::Worker::new().ok()?;
        mission::open_windows().ok()
    });
    let screen = shell::all_screens();
    let t = theme([at[0] - 200, at[1] - 200, 400, 400], prefs);
    let hint = if full {
        "Four pins are up. Close one first. Esc to leave"
    } else {
        "Draw a box on a window. Esc to leave"
    };
    let room = |s: f32| [screen[2], screen[3]].map(|v| (v as f32 / s).ceil() as u32);
    // Over the middle top of the screen the pointer is on.
    let hint_at = |s: f32| {
        [
            ((under[0] - screen[0]) as f32 + under[2] as f32 / 2.) / s,
            (under[1] - screen[1]) as f32 / s + 64.,
        ]
        .map(|v| v as u32)
    };
    let first = preview::display().percent as f32 / 100.;
    let tree = picker(ui, &t, room(first), hint, hint_at(first))?;
    let mut host = ui.host(Kind::Popup, &tree, 0, false)?;
    host.place([screen[0], screen[1]], 0., 0)?;
    host.sync_dpi()?;
    let scale = host.scale();
    let size = room(scale);
    host.set_tree(picker(ui, &t, size, hint, hint_at(scale))?)?;
    host.regions(&[(ROOT, [0, 0, size[0], size[1]])])?;
    let m = motion(prefs);
    let still = Motion { instant: true, ..m };
    let mut leaves = vec![];
    for i in 0..8 {
        let key = if i < 4 { DARK + i } else { EDGE + i - 4 };
        leaves.push(glass_ui::Transform::new(host.layer(key)?)?);
    }
    let whole = size.map(|v| v as f32);
    let mut draw = |cut: Option<[f32; 4]>| -> Result<()> {
        for (leaf, [x, y, w, h]) in leaves.iter_mut().zip(shades(whole, cut)) {
            let stretch = |v: f32| (v / LEAF as f32).max(0.0001);
            leaf.target([x * scale, y * scale], [stretch(w), stretch(h)], still)?;
        }
        Ok(())
    };
    draw(None)?;
    host.transition(
        DIM,
        Appear {
            scale: 1.,
            ..Appear::ENTER
        },
        false,
        m,
    )?;
    let mut input = Input::default();
    let focus = host.show_menu()?;
    // The screen pixel under a window position.
    let spot = |p: [f32; 2]| [0, 1].map(|i| screen[i] + (p[i] * scale).round() as i32);
    let mut open = Some(open);
    let mut windows: Vec<mission::Open> = vec![];
    let mut held: Option<([i32; 2], Piece)> = None;
    let mut chosen = None;
    loop {
        let event = input.poll(&mut host, &[ROOT])?;
        if stop.stopped() || focus.lost() || shut(&mut screen_full) {
            break;
        }
        match event {
            Some(Event::Close | Event::Context(_) | Event::Cancel) => break,
            Some(Event::Press(_)) if !full => {
                if let Some(list) = open.take() {
                    windows = list.join().ok().flatten().unwrap_or_default();
                }
                let p = spot(input.position());
                let (_, under) = desktop::stacked_at(rect!([p[0], p[1], p[0] + 1, p[1] + 1]), None);
                // The front-most real app window there: overlays and tool windows are passed.
                let found = under.iter().find_map(|(hwnd, _)| {
                    windows
                        .iter()
                        .find(|w| w.app.id == *hwnd && !w.app.minimized)
                });
                held = found.and_then(|w| {
                    let frame = frame_of!(&host, w.app.id)?;
                    Some((
                        p,
                        Piece {
                            app: w.app.clone(),
                            name: w.name.clone(),
                            frame,
                            rect: [p[0], p[1], p[0], p[1]],
                        },
                    ))
                });
                continue;
            }
            Some(Event::Drag(..)) => {
                if let Some((from, piece)) = &mut held {
                    let [l, top, r, b] = piece.frame;
                    let bounds = [
                        l.max(screen[0]),
                        top.max(screen[1]),
                        r.min(screen[0] + screen[2]),
                        b.min(screen[1] + screen[3]),
                    ];
                    piece.rect = clamp_box(*from, spot(input.position()), bounds);
                    let cut = piece.rect;
                    let dip = |v: i32, i: usize| (v - screen[i]) as f32 / scale;
                    draw(Some([
                        dip(cut[0], 0),
                        dip(cut[1], 1),
                        dip(cut[2], 0),
                        dip(cut[3], 1),
                    ]))?;
                }
                continue;
            }
            Some(Event::Release(_) | Event::Activate(_)) => {
                if let Some((_, piece)) = held.take() {
                    if big_enough(piece.rect, scale) {
                        chosen = Some(piece);
                        break;
                    }
                    draw(None)?;
                }
                continue;
            }
            Some(_) => continue,
            None => {}
        }
        Input::wait_events(Some(&host), &stop.signals(), Duration::MAX)?;
        // A second ask while it is up: it stays; a game's "look now" is read by `shut`.
        stop.requested();
    }
    drop(focus);
    let done = host.batched(|h| {
        h.transition(
            DIM,
            Appear {
                scale: 1.,
                ..Appear::EXIT
            },
            true,
            m,
        )?;
        h.transition(HINT, LEAVES, true, m)
    })?;
    crate::settle(&mut host, &mut input, done)?;
    Ok(chosen)
}

// ---- the thread ----

/// Set by [`start`]; a wake without it is only a look at the world (the shell's game test).
static CHOOSE: AtomicBool = AtomicBool::new(false);
/// Held while the thread is made and while it ends, so neither misses the other.
static GATE: Mutex<()> = Mutex::new(());

/// Opens the box picker over the screen.
pub fn start() {
    let Ok(_gate) = GATE.lock() else { return };
    CHOOSE.store(true, Ordering::Release);
    // A second listener is refused and the running thread is signalled instead.
    if let Ok(Some(ask)) = preview::listen("pins") {
        ask.again();
        glass_sys::named("pins", move || {
            if let Err(e) = run(ask) {
                crate::log_error(&["--key-pin".into()], &*e);
            }
        });
    }
}
fn run(ask: preview::Surface) -> Result<()> {
    let ui = Ui::new()?;
    let mut cards: Vec<Card> = vec![];
    let mut full = Fullscreen::default();
    // A game or a full-screen video may come in any app, not only a pinned one.
    let _stacking = WindowEvents::watch_stacking()?;
    let mut front: Option<(isize, WindowEvents)> = None;
    loop {
        let event = {
            let mut hosts: Vec<(&mut Input, &mut Host, &[usize])> = cards
                .iter_mut()
                .map(|c| (&mut c.input, &mut c.host, &TARGETS[..]))
                .collect();
            Input::pump(&mut hosts)?
        };
        if ask.stopped() {
            return Ok(());
        }
        ask.requested();
        if CHOOSE.swap(false, Ordering::AcqRel) {
            let prefs = glass_sys::settings_text();
            ui.resume_device()?;
            if let Some(piece) = choose(&ui, cards.len() >= MOST, &ask, &prefs)? {
                match Card::new(&ui, piece, &prefs)? {
                    Some(card) => cards.push(card),
                    None => crate::pill::notice(
                        &ui,
                        "This window can't be pinned",
                        &prefs,
                        &mut |host, wait| {
                            Input::wait_events(host, &ask.signals(), wait)?;
                            ask.requested();
                            Ok(ask.stopped())
                        },
                    )?,
                }
            }
            // Asked again while the picker was up: that was this one.
            CHOOSE.store(false, Ordering::Release);
            ui.trim_idle();
        }
        if let Some((i, event)) = event {
            let card = &mut cards[i];
            match event {
                Event::Press(id) => {
                    card.dragged = false;
                    // Only the plate and the picture drag the card, not its buttons.
                    card.press = shell::pointer()
                        .filter(|_| id == ROOT || id == PICTURE)
                        .map(|p| (p.0, card.origin));
                }
                Event::Drag(..) => {
                    if let (Some((from, origin)), Some((now, screen))) =
                        (card.press, shell::pointer())
                    {
                        if !std::mem::replace(&mut card.dragged, true) {
                            card.host.clear_lens();
                        }
                        let s = card.host.scale();
                        let size = card_size(card.pic()).map(|v| (v as f32 * s).round() as i32);
                        card.origin = sit(
                            [0, 1].map(|i| origin[i] + now[i] - from[i]),
                            size,
                            screen,
                            (SNAP * s).round() as i32,
                        );
                        widget_data::move_to(
                            card.host.hwnd().0 as isize,
                            card.origin[0],
                            card.origin[1],
                        );
                    }
                }
                Event::Release(_) => card.press = None,
                Event::Activate(PICTURE) if !card.dragged => {
                    desktop::bring(card.app.id, card.app.pid);
                }
                Event::Activate(SIZE) => {
                    if !card.resize(&ui)? {
                        cards.remove(i).close()?;
                    }
                }
                Event::Activate(CROSS) => cards.remove(i).close()?,
                _ => {}
            }
            continue;
        }
        let hidden = covered(&mut full);
        let mut i = 0;
        while i < cards.len() {
            let card = &mut cards[i];
            if card.parked != hidden {
                card.parked = hidden;
                if hidden {
                    card.host.park();
                } else {
                    card.host.show_inactive()?;
                }
            }
            if card.refresh(&ui)? {
                i += 1;
            } else {
                cards.remove(i).close()?;
            }
        }
        if cards.is_empty() {
            let Ok(_gate) = GATE.lock() else {
                return Ok(());
            };
            if !CHOOSE.load(Ordering::Acquire) {
                drop(ask);
                return Ok(());
            }
            continue;
        }
        let now = desktop::front_window();
        if front.as_ref().is_none_or(|f| f.0 != now) {
            front = Some((now, WindowEvents::watch_windows(&[now])?));
        }
        // Events only: no time limit.
        Input::wait_events(
            cards.first().map(|c| &c.host),
            &ask.signals(),
            Duration::MAX,
        )?;
    }
}

#[cfg(test)]
/// The tree drawn off screen, saved when `GLASS_SHOTS` names a folder.
pub(crate) fn picture_file(ui: &Ui, tree: &Node, name: &str) -> Result<()> {
    let pixels = ui.offscreen(tree, 200)?;
    let (w, h) = tree.size();
    assert_eq!(pixels.len(), (w * h * 16) as usize);
    if let Some(dir) = std::env::var_os("GLASS_SHOTS") {
        let path = std::path::Path::new(&dir).join(format!("{name}.png"));
        glass_ui::diagnostics::png(&path, w * 2, h * 2, pixels)?;
    }
    Ok(())
}
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_box_stays_in_the_window_also_drawn_backwards() {
        let bounds = [100, 100, 900, 700];
        assert_eq!(
            clamp_box([500, 400], [50, 900], bounds),
            [100, 400, 500, 700]
        );
        assert_eq!(
            clamp_box([200, 200], [300, 260], bounds),
            [200, 200, 300, 260]
        );
        assert!(big_enough([0, 0, 48, 48], 2.));
        assert!(!big_enough([0, 0, 47, 200], 2.), "under 24 DIP");
    }
    #[test]
    fn a_grown_shrunk_and_moved_window_keeps_the_piece() {
        // Near the bottom right of an 800 x 600 window.
        let a = Anchor::of([800, 600], [600, 500, 150, 80]);
        assert_eq!(a.part([800, 600]), [600, 500, 150, 80]);
        assert_eq!(a.part([1000, 900]), [800, 800, 150, 80]);
        assert_eq!(a.part([500, 300]), [300, 200, 150, 80]);
        // Top left stays at the top left.
        let a = Anchor::of([800, 600], [10, 20, 100, 50]);
        assert_eq!(a.part([1000, 900]), [10, 20, 100, 50]);
        // Smaller than the piece: clipped, never empty.
        for frame in [[60, 30], [1, 1], [0, 0]] {
            let [x, y, w, h] = a.part(frame);
            assert!(w >= 1 && h >= 1 && x >= 0 && y >= 0, "{frame:?}");
            assert!(w <= frame[0].max(1) && h <= frame[1].max(1), "{frame:?}");
        }
    }
    #[test]
    fn the_picture_keeps_its_shape_and_the_card_sits_on_the_screen() {
        assert_eq!(fit([800, 400], 360), [360, 180]);
        assert_eq!(fit([400, 800], 520), [260, 520]);
        assert_eq!(fit([2000, 48], 360), [360, 24], "very wide");
        assert_eq!(fit([48, 2000], 360), [24, 360], "very tall");
        assert_eq!(card_size(fit([48, 2000], 360))[0], NARROW + 16);
        assert_eq!(picture_at([24, 360]), [76, 38, 24, 360]);
        let screen = [0, 0, 2880, 1800];
        assert_eq!(sit([20, 700], [752, 600], screen, 24), [0, 700]);
        assert_eq!(sit([2000, 1190], [752, 600], screen, 24), [2000, 1200]);
        assert_eq!(sit([2500, -90], [752, 600], screen, 24), [2128, 0]);
        assert_eq!(sit([900, 700], [752, 600], screen, 24), [900, 700]);
        // A screen to the left of the first one.
        assert_eq!(
            sit([-2000, 50], [700, 400], [-1920, 0, 1920, 1080], 24),
            [-1920, 50]
        );
    }
    #[test]
    fn the_dark_leaves_the_box_clear() {
        let size = [1440., 900.];
        let cut = [200., 100., 600., 500.];
        let parts = shades(size, Some(cut));
        let area: f32 = parts[..4].iter().map(|p| p[2] * p[3]).sum();
        assert_eq!(area, 1440. * 900. - 400. * 400.);
        assert_eq!(shades(size, None)[0], [0., 0., 1440., 900.]);
    }
    /// No window: the picture box is under no button and inside the round plate.
    #[test]
    fn the_cards_picture_is_under_no_button() -> Result<()> {
        let ui = Ui::new_proof()?;
        for (name, tone) in [("dark", 0x182233), ("light", 0xf0f0f0)] {
            let t = Theme::new(tone, 0, false);
            for piece in [[800, 400], [48, 2000], [2000, 48]] {
                let pic = fit(piece, SIZES[0]);
                let tree = card(&ui, &t, "Notepad", pic, piece[0] == 48)?;
                let [px, py, pw, ph] = tree.rect_of(PICTURE).expect("picture");
                let [w, h] = card_size(pic);
                assert!(px >= RIM && px + pw <= w - RIM && py + ph <= h - RIM);
                for key in [SIZE, CROSS, NAME] {
                    let [_, y, _, kh] = tree.rect_of(key).expect("part");
                    assert!(y + kh <= py, "{key} over the picture");
                }
                picture_file(&ui, &tree, &format!("pin-card-{name}-{}", piece[0]))?;
                // The engine presses and tints the two buttons.
                let host = ui.host(Kind::Bar, &tree, 0, false)?;
                for key in [SIZE, CROSS] {
                    assert_eq!(host.feedback(key), glass_ui::Feedback::Engine(0.94));
                }
            }
            let tree = picker(
                &ui,
                &t,
                [640, 400],
                "Draw a box on a window. Esc to leave",
                [320, 40],
            )?;
            picture_file(&ui, &tree, &format!("pin-picker-{name}"))?;
        }
        Ok(())
    }
    #[test]
    fn a_click_during_a_grow_is_not_lost() {
        for (event, next) in [
            (Event::Activate(SIZE), Next::Grow),
            (Event::Activate(CROSS), Next::Close),
            (Event::Activate(PICTURE), Next::Wait),
            (Event::Press(SIZE), Next::Wait),
            (Event::Release(SIZE), Next::Wait),
            (Event::Hover(Some(CROSS)), Next::Wait),
            (Event::Cancel, Next::Wait),
        ] {
            assert_eq!(during(event), next);
        }
        // The grow waits with its own targets, not the shared wait that has none.
        let source = include_str!("pin.rs");
        let from = &source[source.find("fn resize(").expect("resize")..];
        let body = &from[..from.find("fn close(").expect("close")];
        assert!(body.contains("&[SIZE, CROSS]") && !body.contains("crate::settle("));
    }
    #[test]
    fn the_game_stop_comes_before_every_show_and_the_wait_has_no_time() {
        let source = include_str!("pin.rs");
        let body = &source[..source.find("#[cfg(test)]").expect("tests")];
        // The picker: looked at before its window is made.
        let choose = &body[body.find("fn choose(").expect("choose")..];
        assert!(choose.find("shut(&mut").expect("stop") < choose.find("ui.host(").expect("host"));
        // The cards: parked while covered; `show_inactive` itself refuses over a game.
        let run = &body[body.find("fn run(ask").expect("run")..];
        assert!(run.find("covered(&mut").expect("stop") < run.find("show_inactive").expect("show"));
        assert!(run.contains("Events only: no time limit"));
        assert!(!body.contains("sleep("));
    }
}
