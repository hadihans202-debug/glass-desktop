//! Small pictures with drawn depth: the laptop's two fans, the glass battery cell and the
//! graphics chips on their board. Everything that stands still is a bitmap drawn once; what
//! moves is moved by the compositor, and only for a while.
use super::Model;
use super::look::{AMBER, Canvas, Frame, Result, TAG, Theme, mix};
use crate::core::{ECO, ULTIMATE, UNKNOWN};
use glass_ui::{Appear, Curve, Host, Motion, Node, Paint, Preset, Spin};
use std::cell::RefCell;
use std::sync::Arc;

/// Fan `i` in this frame: the disc's tilted holder, the disc and the glow under it.
#[derive(Clone, Copy, Debug)]
pub struct Fan {
    well: usize,
    rotor: usize,
    glow: usize,
    rpm: u32,
    motion: Motion,
}
/// The battery cell in this frame.
#[derive(Clone, Copy, Debug)]
pub struct Cell {
    liquid: usize,
    percent: u8,
    ac: bool,
    motion: Motion,
}

/// A picture's switch on the Animations page: off is the page as it was without it.
pub(super) fn on(m: &Model, key: &str) -> bool {
    m.more.settings.get(key) != Some("0")
}
/// How this picture may move now; nothing moves while a game runs.
fn motion(m: &Model, id: &str) -> Motion {
    let mut motion = Motion::resolve(
        Preset::Default,
        id,
        |k| m.more.settings.get(k),
        glass_ui::windows_motion().unwrap_or(true),
        !m.ac(),
        m.status.game,
    );
    motion.instant |= m.status.game;
    motion.live &= !motion.instant;
    motion
}

// ---- What is drawn ----

/// The fan deck and one disc (DIP), and how flat a disc lies.
const DECK: [u32; 2] = [392, 96];
const DISC: u32 = 76;
const TILT: f32 = 0.55;
/// The wells' middles in the deck (DIP).
const WELLS: [u32; 2] = [104, 288];
const WELL_Y: u32 = 49;

/// Returns the deck's bottom.
pub(super) fn fan_deck(c: &mut Canvas, m: &Model, x: u32, y: u32) -> Result<u32> {
    let motion = motion(m, "fans");
    let deck = c.key();
    let (mut glows, mut wells) = (Vec::new(), Vec::new());
    for (i, at) in WELLS.into_iter().enumerate() {
        let [well, rotor, glow] = [c.key(), c.key(), c.key()];
        let rpm = m.more.fans.as_ref().and_then(|f| f.rpm[i]).unwrap_or(0);
        glows.push((at - 56, WELL_Y + 3 - 32, image(Pic::Glow, glow)?));
        let disc = Node::leaf(DISC, DISC, Paint::Empty)?.with_children(vec![(
            0,
            0,
            image(Pic::Rotor(c.t.light), rotor)?,
        )])?;
        let disc = disc.keyed(well).entering(Appear::NONE);
        // A little below the rim: the disc sits inside its well.
        wells.push((at - DISC / 2, WELL_Y + 3 - DISC / 2, disc));
        c.marks.fans.push(Fan {
            well,
            rotor,
            glow,
            rpm,
            motion,
        });
    }
    let base = c.key();
    let mut parts = vec![(0, 0, image(Pic::Deck(c.t.light), base)?)];
    parts.extend(glows);
    parts.extend(wells);
    let node = Node::leaf(DECK[0], DECK[1], Paint::Empty)?.with_children(parts)?;
    c.put(deck, x, y, node);
    Ok(y + DECK[1])
}

/// The glass cell in the ring's 42 DIP box, with `liquid` as the key of what fills it.
/// Returns the box for the plug sign and its ink.
pub(super) fn cell(
    c: &mut Canvas,
    m: &Model,
    [x, y]: [u32; 2],
    [holder, back, front]: [usize; 3],
    liquid: usize,
) -> Result<([u32; 4], u32)> {
    let percent = m.percent().unwrap_or(0).min(100);
    let fill = liquid_colour(&c.t, percent);
    let ink = c.t.text | 0xff00_0000;
    let node = Node::leaf(42, 42, Paint::Empty)?.with_children(vec![
        (0, 0, image(Pic::Cell(ink), back)?),
        (0, 0, image(Pic::Liquid(percent, fill), liquid)?),
        (0, 0, image(Pic::Glass(ink), front)?),
    ])?;
    c.put(holder, x, y, node);
    c.marks.cell = Some(Cell {
        liquid,
        percent,
        ac: m.ac(),
        motion: motion(m, "cell"),
    });
    // The front face.
    Ok(([x + 2, y + 9, 30, 31], ink))
}
/// Green, amber at 20 % or less, as deep (or pale) as the plug sign on it needs.
fn liquid_colour(t: &Theme, percent: u8) -> u32 {
    let hue = t.hue(if percent <= 20 { AMBER } else { 0xff65dfba }) | 0xff00_0000;
    let end = if t.light { 0xffff_ffff } else { 0xff00_0000 };
    (0..=10)
        .map(|part| mix(hue, end, part as f32 / 10.))
        .find(|&fill| contrast(fill, t.text) >= 4.6)
        .unwrap_or(end)
}
fn contrast(a: u32, b: u32) -> f64 {
    let (a, b) = (glass_core::luminance(a), glass_core::luminance(b));
    (a.max(b) + 0.05) / (a.min(b) + 0.05)
}

/// The board and its two chips (DIP). A chip stands `RISE` higher when its graphics mode uses it.
const BOARD: [u32; 2] = [392, 82];
const CHIP: [u32; 2] = [76, 32];
const CHIPS: [(u32, &str); 2] = [(112, "Radeon 780M"), (280, "RTX 4070")];
const RISE: u32 = 8;
/// The sockets' front edge in the board, and the strip of board in front that hides a sunk chip.
const SOCKET: u32 = 56;
const LIP: [u32; 4] = [72, SOCKET, 248, 12];

/// A chip for the mode: (raised, lit). Lit is the one that draws the screen; Standard may use
/// the RTX, which is asleep most of the time: raised, never lit.
fn chip_state(mode: i32, rtx: bool) -> (bool, bool) {
    match mode {
        UNKNOWN => (false, false),
        ECO => (!rtx, !rtx),
        ULTIMATE => (true, rtx),
        _ => (true, !rtx),
    }
}

/// The mode only, never the chip itself: this must not wake it. Returns the picture's bottom.
pub(super) fn chip_board(c: &mut Canvas, m: &Model, x: u32, y: u32) -> Result<u32> {
    let mode = m.more.board.unwrap_or(m.status.gpu());
    let [board, base, lip] = [c.key(), c.key(), c.key()];
    let mut parts = vec![(0, 0, image(Pic::Board(c.t.light), base)?)];
    let glow = c.t.hue(0xff65dfba) | 0xff00_0000;
    for (i, (at, _)) in CHIPS.into_iter().enumerate() {
        let [holder, chip, face, lit] = [c.key(), c.key(), c.key(), c.key()];
        let (raised, on) = chip_state(mode, i == 1);
        let mut layers = vec![(0, 0, image(Pic::Chip, chip)?)];
        for (show, pic, key) in [(raised, Pic::Face, face), (on, Pic::Lit(glow), lit)] {
            if show {
                let light = Appear {
                    ms: 260.,
                    scale: 1.,
                    ..Appear::ENTER
                };
                let node = image(pic, key)?.entering(light).leaving(Appear {
                    ms: 200.,
                    ..Appear::EXIT
                });
                layers.push((0, 0, node));
            }
        }
        let top = SOCKET - 23 - if raised { RISE } else { 0 };
        let node = Node::leaf(CHIP[0], CHIP[1], Paint::Empty)?.with_children(layers)?;
        parts.push((at - CHIP[0] / 2, top, node.keyed(holder)));
    }
    parts.push((LIP[0], LIP[1], image(Pic::Lip(c.t.light), lip)?));
    let node = Node::leaf(BOARD[0], BOARD[1], Paint::Empty)?.with_children(parts)?;
    c.put(board, x, y, node);
    for (at, name) in CHIPS {
        c.text_center([x + at - 70, y + BOARD[1], 140, 16], name, TAG, c.t.muted)?;
    }
    Ok(y + BOARD[1] + 16)
}

// ---- What moves ----

/// A speed change this large starts the disc again. The page reads every 2 s and a fan is never
/// quite steady: without this it would turn, and keep the screen busy, for as long as it is open.
const NEW_SPEED: u32 = 500;
/// The floor of the cell, from the top of its box.
const FLOOR: f32 = 80. / 84.;

struct Disc {
    rotor: usize,
    rpm: u32,
    live: bool,
    spin: Option<Spin>,
}
#[derive(Default)]
struct Shown {
    discs: Vec<Disc>,
    ac: Option<bool>,
}
type Kept = (Pic, bool, Arc<[u8]>);
thread_local! {
    static SHOWN: RefCell<Shown> = RefCell::default();
    /// The bitmaps on screen, and whether the last render used them.
    static PICTURES: RefCell<Vec<Kept>> = const { RefCell::new(Vec::new()) };
}

/// Turns per second for a speed. At most 1.5: seven blades still turn the right way at 120 Hz.
fn turns(rpm: u32) -> f32 {
    if rpm == 0 {
        0.
    } else {
        0.25 + 1.25 * share(rpm)
    }
}
fn share(rpm: u32) -> f32 {
    (rpm as f32 / 6000.).min(1.)
}

/// After every render on screen: discs turn for a while after a new speed, the liquid rises when
/// the charger arrives. A repeated frame changes nothing.
pub(super) fn apply(host: &Host, frame: &Frame) {
    PICTURES.with_borrow_mut(|all| all.retain_mut(|p| std::mem::take(&mut p.1)));
    SHOWN.with_borrow_mut(|s| {
        s.discs
            .retain(|d| frame.marks.fans.iter().any(|f| f.rotor == d.rotor));
        for f in &frame.marks.fans {
            let _ = turn(host, f, &mut s.discs);
        }
        if let (Some(false), Some(cell)) = (s.ac, frame.marks.cell)
            && cell.ac
        {
            let _ = host.squash_keys(cell.liquid, [0.5, FLOOR], &slosh(cell.percent), cell.motion);
        }
        s.ac = frame.marks.cell.map(|c| c.ac);
    });
}
fn turn(host: &Host, f: &Fan, discs: &mut Vec<Disc>) -> windows::core::Result<()> {
    host.lay_flat(f.well, TILT)?;
    // Its middle too: the screen's scale may have changed since it last turned.
    host.lay_flat(f.rotor, 1.)?;
    let i = match discs.iter().position(|d| d.rotor == f.rotor) {
        Some(i) => i,
        None => {
            host.layer(f.glow)?.SetOpacity(0.)?;
            discs.push(Disc {
                rotor: f.rotor,
                rpm: 0,
                live: f.motion.live,
                spin: None,
            });
            discs.len() - 1
        }
    };
    let d = &mut discs[i];
    let news = f.rpm.abs_diff(d.rpm) >= NEW_SPEED || (f.rpm == 0) != (d.rpm == 0);
    if news {
        d.rpm = f.rpm;
        let light = if f.rpm == 0 {
            0.
        } else {
            0.25 + 0.75 * share(f.rpm)
        };
        host.ease(f.glow, "Opacity", light, 400., Curve::Out, f.motion)?;
    }
    let woke = f.motion.live && !d.live;
    d.live = f.motion.live;
    if !f.motion.live {
        if let Some(last) = d.spin.take() {
            // Off the charger it runs down; Reduce motion and a game stop it at once.
            if f.motion.instant || f.motion.fade {
                host.stop_spin(f.rotor)?;
            } else {
                host.spin(f.rotor, 0., Some(last))?;
            }
        }
    } else if news || (woke && f.rpm > 0) {
        d.spin = Some(host.spin(f.rotor, turns(f.rpm), d.spin)?);
    }
    Ok(())
}
/// The liquid's heights (ms) as it rises, tops over and settles: never out of the cell's top.
fn slosh(percent: u8) -> [([f32; 2], f32); 4] {
    let peak = ((TALL + DEPTH) / (TALL * f32::from(percent) / 100. + DEPTH)).min(1.1);
    [
        ([1., 0.75], 120.),
        ([1., peak], 300.),
        ([1., 0.96], 450.),
        ([1., 1.], 600.),
    ]
}
/// The panel is gone: discs stand still, and nothing stays in memory for them.
pub(super) fn stop(host: &Host) {
    for d in SHOWN.take().discs {
        let _ = host.stop_spin(d.rotor);
    }
    PICTURES.take();
}

// ---- The bitmaps ----

#[derive(Clone, Copy, Debug, PartialEq)]
enum Pic {
    Deck(bool),
    Rotor(bool),
    Glow,
    /// The cell's back and its glass, in the ink's colour.
    Cell(u32),
    Glass(u32),
    /// Percent and colour.
    Liquid(u8, u32),
    Board(bool),
    /// The front strip of the board again, over the chips.
    Lip(bool),
    Chip,
    Face,
    Lit(u32),
}
impl Pic {
    /// DIP; every bitmap but the glow has two pixels per DIP.
    fn size(self) -> [u32; 2] {
        match self {
            Self::Deck(_) => DECK,
            Self::Rotor(_) => [DISC, DISC],
            Self::Glow => [112, 64],
            Self::Cell(_) | Self::Glass(_) | Self::Liquid(..) => [42, 42],
            Self::Board(_) => BOARD,
            Self::Lip(_) => [LIP[2], LIP[3]],
            Self::Chip | Self::Face | Self::Lit(_) => CHIP,
        }
    }
    fn pixels(self) -> [u32; 2] {
        let k = if self == Self::Glow { 1 } else { 2 };
        self.size().map(|v| v * k)
    }
    fn draw(self) -> Vec<u8> {
        let [w, h] = self.pixels();
        let mut out = Vec::with_capacity((w * h * 4) as usize);
        for y in 0..h {
            for x in 0..w {
                let (x, y) = (x as f32 + 0.5, y as f32 + 0.5);
                let mut p = Dot::default();
                match self {
                    Self::Deck(light) => deck(&mut p, x, y, light),
                    Self::Rotor(light) => rotor(&mut p, x, y, light),
                    Self::Glow => {
                        let r = ((x - 56.) / 56.).hypot((y - 32.) / 32.);
                        p.lay(AMBER, (1. - r).max(0.).powf(0.8));
                    }
                    Self::Cell(ink) => block(&mut p, x, y, TALL, [(ink, 0.10); 3]),
                    Self::Glass(ink) => glass(&mut p, x, y, ink),
                    Self::Liquid(percent, fill) if percent > 0 => {
                        let (dark, pale) = (mix(fill, BLACK, 0.3), mix(fill, WHITE, 0.35));
                        let tall = TALL * f32::from(percent) / 100.;
                        block(&mut p, x, y, tall, [(fill, 1.), (dark, 1.), (pale, 1.)]);
                    }
                    Self::Liquid(..) => {}
                    Self::Board(light) => board(&mut p, x, y, light),
                    Self::Lip(light) => {
                        board(
                            &mut p,
                            x + 2. * LIP[0] as f32,
                            y + 2. * LIP[1] as f32,
                            light,
                        );
                    }
                    Self::Chip => chip(&mut p, x, y),
                    Self::Face => face(&mut p, x, y, WHITE, [0.16, 0.45, 0.10]),
                    Self::Lit(glow) => face(&mut p, x, y, glow, [0.22, 0.95, 0.95]),
                }
                out.extend(p.bgra());
            }
        }
        out
    }
}

/// The picture as a keyed leaf that comes and goes with its holder. One bitmap of a kind is
/// kept (a new charge replaces the old liquid) while the panel shows it.
fn image(pic: Pic, key: usize) -> Result<Node> {
    let bgra = PICTURES.with_borrow_mut(|all| {
        if let Some(p) = all.iter_mut().find(|p| p.0 == pic) {
            p.1 = true;
            return p.2.clone();
        }
        let kind = std::mem::discriminant(&pic);
        all.retain(|p| std::mem::discriminant(&p.0) != kind);
        let bgra: Arc<[u8]> = pic.draw().into();
        all.push((pic, true, bgra.clone()));
        bgra
    });
    let ([w, h], [width, height]) = (pic.size(), pic.pixels());
    let paint = Paint::Image {
        width,
        height,
        bgra,
    };
    Ok(Node::leaf(w, h, paint)?.keyed(key).entering(Appear::NONE))
}

const BLACK: u32 = 0xff00_0000;
const WHITE: u32 = 0xffff_ffff;

/// One pixel, painted back to front (premultiplied, 0 to 1).
#[derive(Default)]
struct Dot([f32; 3], f32);
impl Dot {
    fn lay(&mut self, rgb: u32, a: f32) {
        let a = a.clamp(0., 1.);
        for (v, shift) in self.0.iter_mut().zip([0, 8, 16]) {
            *v = *v * (1. - a) + (rgb >> shift & 255) as f32 / 255. * a;
        }
        self.1 = self.1 * (1. - a) + a;
    }
    fn bgra(self) -> [u8; 4] {
        let [b, g, r] = self.0;
        [b, g, r, self.1].map(|v| (v * 255.).round() as u8)
    }
}
/// How much of a pixel lies inside an edge `d` pixels away (negative inside).
fn inside(d: f32) -> f32 {
    (0.5 - d).clamp(0., 1.)
}
/// The distance to a rounded plate seen from the front and above: it narrows from `half[1]` at
/// its near edge `y[1]` to `half[0]` at its far edge `y[0]`.
fn slab(x: f32, y: f32, cx: f32, ends: [f32; 2], half: [f32; 2], r: f32) -> f32 {
    let along = ((y - ends[0]) / (ends[1] - ends[0])).clamp(0., 1.);
    let wide = half[0] + (half[1] - half[0]) * along;
    let qx = (x - cx).abs() - wide + r;
    let qy = (y - (ends[0] + ends[1]) / 2.).abs() - (ends[1] - ends[0]) / 2. + r;
    qx.max(0.).hypot(qy.max(0.)) + qx.max(qy).min(0.) - r
}
fn oval(x: f32, y: f32, [cx, cy]: [f32; 2], [rx, ry]: [f32; 2]) -> f32 {
    (((x - cx) / rx).hypot((y - cy) / ry) - 1.) * ry
}

/// The inside of the laptop: a metal deck with a heat pipe and two wells.
fn deck(p: &mut Dot, x: f32, y: f32, light: bool) {
    let (far, near, edge, floor) = if light {
        (0xffb9bfca, 0xffdde1e8, 0xff8d94a1, 0xff4a505c)
    } else {
        (0xff20232b, 0xff3a3f4b, 0xff14161b, 0xff0a0b0f)
    };
    let cx = DECK[0] as f32;
    let top = |y| slab(x, y, cx, [6., 178.], [330., 390.], 14.);
    p.lay(edge, inside(top(y - 10.)));
    let d = top(y);
    p.lay(mix(far, near, y / 178.), inside(d));
    p.lay(WHITE, 0.22 * inside((d + 1.).abs() - 0.6));
    // The heat pipe and the plate over the chip in the middle.
    let pipe = slab(x, y, cx, [40., 54.], [262., 266.], 7.);
    let shine = 1. - ((y - 45.) / 9.).abs();
    p.lay(
        mix(0xff7a4a30, 0xffe0a27c, shine.clamp(0., 1.)),
        inside(pipe),
    );
    let plate = slab(x, y, cx, [30., 128.], [46., 54.], 8.);
    p.lay(mix(near, WHITE, 0.10), inside(plate));
    p.lay(edge, 0.6 * inside(plate.abs() - 0.6));
    for at in WELLS {
        let at = [2. * at as f32, 2. * WELL_Y as f32];
        let hole = oval(x, y, at, [84., 47.]);
        // The far wall, then the floor below it.
        p.lay(mix(edge, near, 0.35), inside(hole));
        let below = oval(x, y, [at[0], at[1] + 9.], [82., 46.]);
        p.lay(floor, inside(hole.max(below)));
        p.lay(WHITE, 0.25 * inside((hole - 1.).abs() - 0.7));
    }
}
/// A fan's wheel from above: the hub, seven swept blades and a thin ring.
fn rotor(p: &mut Dot, x: f32, y: f32, light: bool) {
    use std::f32::consts::TAU;
    let (blade, hub) = if light {
        (0xffd3d8e0, 0xff9aa1ad)
    } else {
        (0xff8b93a2, 0xff4b515d)
    };
    let half = DISC as f32;
    let (dx, dy) = (x - half, y - half);
    let r = dx.hypot(dy);
    let at = ((dy.atan2(dx) + r / half) * 7. / TAU).rem_euclid(1.);
    let across = at.min(0.62 - at) * TAU / 7. * r;
    let blades = inside(-across).min(inside(r - 71.)).min(inside(20. - r));
    p.lay(mix(blade, BLACK, 0.55 * at / 0.62), blades);
    p.lay(blade, 0.55 * inside((r - 72.).abs() - 1.5));
    p.lay(hub, inside(r - 23.));
    p.lay(WHITE, 0.25 * inside((r - 21.5).abs() - 0.7));
    p.lay(mix(hub, WHITE, 0.25), inside(r - 7.));
}

/// The cell's front face: 58 wide and `TALL` high from the floor at 80, `DEPTH` deep.
const TALL: f32 = 60.;
const DEPTH: f32 = 14.;
/// The distances to the front, the right side and the top of a block that is `tall`.
fn faces(x: f32, y: f32, tall: f32) -> [f32; 3] {
    let top = 80. - tall;
    let front = (5. - x).max(x - 63.).max(top - y).max(y - 80.);
    let fallen = y + (x - 63.);
    let side = (63. - x).max(x - 77.).max(top - fallen).max(fallen - 80.);
    let slid = x - (top - y);
    let lid = (top - DEPTH - y)
        .max(y - top)
        .max(5. - slid)
        .max(slid - 63.);
    [front, side, lid]
}
fn block(p: &mut Dot, x: f32, y: f32, tall: f32, paint: [(u32, f32); 3]) {
    for (d, (rgb, a)) in faces(x, y, tall).into_iter().zip(paint) {
        p.lay(rgb, a * inside(d));
    }
}
/// The edges and a soft streak of light: what lies over the liquid.
fn glass(p: &mut Dot, x: f32, y: f32, ink: u32) {
    let streak = (x - 11.5).abs().max((y - 50.).abs() - 22.) - 2.;
    p.lay(WHITE, 0.30 * inside(streak));
    let near = faces(x, y, TALL)
        .into_iter()
        .map(|d| inside((d + 1.).abs() - 0.6))
        .fold(0., f32::max);
    p.lay(ink, 0.62 * near);
}

/// The circuit board with two sockets and the lines between them.
fn board(p: &mut Dot, x: f32, y: f32, light: bool) {
    let (far, near, edge, line) = if light {
        (0xffa9c4be, 0xffc9ddd8, 0xff7f9a94, 0xff8fb0a8)
    } else {
        (0xff14292a, 0xff204140, 0xff0b1718, 0xff356a66)
    };
    let cx = BOARD[0] as f32;
    let top = |y| slab(x, y, cx, [6., 152.], [320., 388.], 12.);
    p.lay(edge, inside(top(y - 9.)));
    let d = top(y);
    p.lay(mix(far, near, y / 152.), inside(d));
    p.lay(WHITE, 0.20 * inside((d + 1.).abs() - 0.6));
    for i in 0..5 {
        let at = 66. + 10. * i as f32;
        p.lay(
            line,
            inside(((x - cx).abs() - 100.).max((y - at).abs() - 1.2)),
        );
    }
    let front = 2. * SOCKET as f32;
    for (at, _) in CHIPS {
        let hole = slab(
            x,
            y,
            2. * at as f32,
            [front - 47., front + 2.],
            [67., 77.],
            5.,
        );
        p.lay(BLACK, 0.62 * inside(hole));
        p.lay(WHITE, 0.18 * inside((hole - 1.).abs() - 0.6));
    }
}
/// A chip's top, and the square in its middle.
fn chip_top(x: f32, y: f32) -> [f32; 2] {
    let cx = CHIP[0] as f32;
    [
        slab(x, y, cx, [2., 46.], [64., 74.], 4.),
        slab(x, y, cx, [11., 36.], [26., 30.], 2.),
    ]
}
fn chip(p: &mut Dot, x: f32, y: f32) {
    let wall = slab(x, y, CHIP[0] as f32, [24., 62.], [74., 74.], 4.);
    p.lay(0xff0e1014, inside(wall));
    let [top, middle] = chip_top(x, y);
    p.lay(mix(0xff1c1f26, 0xff2b2f38, y / 46.), inside(top));
    p.lay(0xff3a3f4a, inside(middle));
}
/// Light on a chip's top: its strength over the top, along the rim and in the middle.
fn face(p: &mut Dot, x: f32, y: f32, rgb: u32, [all, rim, square]: [f32; 3]) {
    let [top, middle] = chip_top(x, y);
    p.lay(rgb, all * inside(top));
    p.lay(rgb, rim * inside((top + 1.).abs() - 0.6));
    p.lay(rgb, square * inside(middle));
}

#[cfg(test)]
mod tests;
