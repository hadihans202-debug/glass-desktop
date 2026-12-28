//! The halo is a separate, noninteractive sibling; it never changes the hit rectangle.
use super::*;
use crate::activities::{Item, Kind, Options};
/// The newest screenshot in the shelf pill (it hops in).
pub(crate) const SHOT_PICTURE: usize = 5395;
// 5390..=5392 are the OLED care sheets: one key twice in a tree ends the bar.
const _: () = assert!(SHOT_PICTURE > super::REST + 2 && SHOT_PICTURE < super::ask_card::ALLOW);
/// The download card's tube (DIP).
const TUBE: [u32; 2] = [44, 120];
/// A privacy dot at the island's edge (DIP).
const DOT: u32 = 6;
/// The room the island's privacy dots take after its words (lib.rs widens the island by it).
pub(crate) fn dots_room(dots: u8) -> u32 {
    dots.count_ones() * (DOT + 4) + u32::from(dots != 0) * 2
}
/// The "headphones out" pill: its Resume button (from the island's base, its word is the next
/// key), and the room its bars and that button take beside the words.
pub(crate) const RESUME: usize = 15;
const RESUME_W: u32 = 56;
const FLAT_BARS: u32 = 24;
pub(crate) const UNPLUGGED_ROOM: u32 = FLAT_BARS + RESUME_W + 6;
/// Narrower, the pill is its symbol only.
pub(crate) const UNPLUGGED_MIN: u32 = UNPLUGGED_ROOM + 72;
/// Her pill with Send and Keep local beside the ring; narrower, she asks in her card.
pub(crate) const ASK_MIN: u32 = crate::friday::SEND + crate::friday::KEEP + 10 + 32;
/// Her thinking wash, from the island's base; there in every phase, so it takes each new width
/// with the plate, as the glow's parts do.
pub(crate) const WASH: usize = 31;
/// The camera chip at the end of the next meeting's pill, and the least pill that holds it.
const CHIP_W: u32 = 26;
pub(crate) const CHIP_ROOM: u32 = CHIP_W + 6;
pub(crate) const CHIP_MIN: u32 = CHIP_ROOM + 108;
pub(crate) fn base(key: usize) -> usize {
    1200 + match key {
        130..=136 => 32 * (key - 129),
        139 => 320,
        _ => 0,
    }
}

/// The frame round a pill's own parts ([`Scene::steady`]), from its base. Its inset clears the
/// round ends of both pill heights, so it costs no clip.
pub(crate) const INNER: usize = 30;
pub(super) const PILL_INSET: [u32; 4] = [8, 1, 8, 1];
/// "Moved to the Trash": the page over its bin, from the island's base.
pub(crate) const PAGE: usize = 26;
pub(crate) fn trashed(item: &Item) -> bool {
    item.kind == Kind::Undo && item.glyph == '\u{e74d}'
}

/// First key of the glows, over every other in the bar.
const HALO: usize = 2_000_000;
/// The glow of the pill that `key` draws, in parts that move and stretch as the pill's plate
/// does: two round ends that keep their size, and straight lines between them. The parts are
/// there while the pill is, also with no light in them, so a new glow never starts at the
/// width the pill only gets later.
pub(crate) fn halo_key(key: usize) -> usize {
    HALO + base(key)
}
/// The two round ends of the glow in `slot` ([`Glow`]).
pub(crate) fn halo_ends(key: usize, slot: usize) -> [usize; 2] {
    [1, 2].map(|end| halo_key(key) + 2 * slot + end)
}
const HALO_LINES: usize = 5;
/// How long the ends of a glow that went out keep their picture (ms): longer than its fade.
const GLOW_OUT: u64 = 400;
/// The colour of the island's glow. A picture cannot change its colour softly, so the ends have
/// two places: the new colour comes in the one while the last goes out in the other.
#[derive(Clone, Copy, Default, PartialEq, Debug)]
pub struct Glow {
    colours: [Option<u32>; 2],
    /// Where the light is now.
    lit: Option<usize>,
    /// The other one is out by then.
    out: u64,
}
impl Glow {
    pub(super) fn of(colour: u32) -> Self {
        Self::default().turned(Some(colour), 0)
    }
    fn colour(&self) -> Option<u32> {
        self.colours[self.lit?]
    }
    pub(crate) fn lit(&self, slot: usize) -> bool {
        self.lit == Some(slot)
    }
    pub(crate) fn leaving(&self, slot: usize) -> bool {
        !self.lit(slot) && self.colours[slot].is_some()
    }
    /// This glow once it has `colour` (None: no light) from `now` on.
    pub(super) fn turned(mut self, colour: Option<u32>, now: u64) -> Self {
        if now >= self.out {
            for slot in 0..2 {
                if !self.lit(slot) {
                    self.colours[slot] = None
                }
            }
        }
        if colour != self.colour() {
            self.out = now + GLOW_OUT;
            self.lit = colour.map(|c| {
                let place = |is: Option<u32>| self.colours.iter().position(|v| *v == is);
                (place(Some(c)).or_else(|| place(None)))
                    .unwrap_or_else(|| self.lit.map_or(0, |l| 1 - l))
            });
            if let Some(slot) = self.lit {
                self.colours[slot] = colour
            }
        }
        self
    }
}
pub(super) fn halo(
    scene: &mut Scene,
    r: Rect,
    shine: Glow,
    options: &Options,
    key: usize,
) -> Result<()> {
    let reach = 8
        .min(r.x.saturating_sub(scene.bounds.x))
        .min(scene.bounds.end().saturating_sub(r.end()));
    let space = 8
        .min(r.y.saturating_sub(scene.bounds.y))
        .min((scene.bounds.y + scene.bounds.h).saturating_sub(r.y + r.h));
    if options.glow == 0 || space == 0 || reach == 0 || r.w < r.h {
        return Ok(());
    }
    let area = rect(r.x - reach, r.y - space, r.w + 2 * reach, r.h + 2 * space);
    let glow = options.glow.min(28);
    let strength = 0.46 * glow as f32 / 28.;
    // `distance` from the pill's edge, `up` from the line through its middle. Taper to zero
    // inside tight bar margins.
    let light = |distance: f32, up: f32| {
        let taper = ((area.h as f32 * 0.5 - up) / space as f32).clamp(0., 1.);
        if (0.0..8.).contains(&distance) {
            (255. * strength * (-distance * distance / 16.).exp() * taper).round() as u32
        } else {
            0
        }
    };
    let mut parts = Scene::new(area);
    // (The line between the ends is never empty: at least the pill's middle.)
    let end = reach + (r.h - 1) / 2;
    let line = area.w - 2 * end;
    let tint = shine.colour().unwrap_or(0) & 0xffffff;
    for i in 0..space {
        let away = i as f32 + 0.5;
        let a = match shine.colour() {
            Some(_) => light(away, r.h as f32 * 0.5 + away),
            None => 0,
        };
        for (at, y) in [r.y - 1 - i, r.y + r.h + i].into_iter().enumerate() {
            let id = halo_key(key) + HALO_LINES + 2 * i as usize + at;
            parts.add(rect(area.x + end, y, line, 1), id, a << 24 | tint, 0.)?;
        }
    }
    // Sample an exterior-only capsule shadow at 2x. The native and proof renderers
    // consume the same premultiplied mask.
    let (width, height) = (2 * end, 2 * area.h);
    for (slot, colour) in shine.colours.into_iter().enumerate() {
        for (side, id) in halo_ends(key, slot).into_iter().enumerate() {
            let paint = match colour {
                Some(color) => {
                    let inputs = [
                        1 | (side as u32) << 8,
                        color,
                        end,
                        area.h,
                        r.h,
                        glow | space << 8 | reach << 16,
                        0,
                    ];
                    let bgra = cached(inputs, || {
                        let mut bgra = Vec::with_capacity((width * height * 4) as usize);
                        for y in 0..height {
                            let dy = (y as f32 + 0.5 - area.h as f32).abs() * 0.5;
                            for x in 0..width {
                                let x = if side == 0 { x } else { width - 1 - x };
                                let dx = reach as f32 + r.h as f32 * 0.5 - (x as f32 + 0.5) * 0.5;
                                let alpha = light(dx.max(0.).hypot(dy) - r.h as f32 * 0.5, dy);
                                for shift in [0, 8, 16] {
                                    bgra.push((((color >> shift) & 255) * alpha / 255) as u8);
                                }
                                bgra.push(alpha as u8);
                            }
                        }
                        bgra
                    });
                    Paint::Image {
                        width,
                        height,
                        bgra,
                    }
                }
                None => Paint::Empty,
            };
            let x = [area.x, area.x + end + line][side];
            parts.place(x, area.y, Node::leaf(end, area.h, paint)?.keyed(id))?;
        }
    }
    let mut node = Node::leaf(area.w, area.h, Paint::Empty)?.keyed(halo_key(key));
    if key == 139 {
        node = node.leaving(shrink_out(TOAST));
    }
    scene.place(area.x, area.y, parts.finish(node)?)
}

/// The join of the island and its first bubble: how far it reaches into both, and its height.
const JOIN_IN: u32 = 5;
const JOIN_H: u32 = 16;
/// The neck is a film: this many small pictures, one for each gap from the first to the last of
/// `FILM_GAPS` (DIP). The compositor picks the picture from the real gap (`Host::film`).
pub(crate) const FRAMES: u32 = 20;
pub(crate) const FILM_GAPS: [f32; 2] = [-1., 5.];
/// Where the thread breaks.
const SNAP: f32 = 4.7;
/// How much of the neck covers the point `x` right of the pill's round end (radius `r`) and `y`
/// off the middle line, the drop `gap` away. The drop starts small and grows as it moves off.
/// Returns (cover of the fill, on its curved edge).
fn neck(gap: f32, r: f32, x: f32, y: f32) -> (f32, bool) {
    // At rest nothing is left.
    if gap >= 4.95 {
        return (0., false);
    }
    let drop = r * (1. - (5. - gap) / (0.7 * r)).clamp(0.35, 1.);
    let a = (x + r).hypot(y) - r;
    let b = (x - gap - drop).hypot(y) - drop;
    let k = 2. * SNAP * ((4.95 - gap) / (4.95 - SNAP)).clamp(0., 1.);
    let h = if k > 0. {
        (k - (a - b).abs()).max(0.) / k
    } else {
        0.
    };
    let d = a.min(b) - h * h * k / 4.;
    let cover = |v: f32| (2. * v + 0.5).clamp(0., 1.);
    // Never taller than the drop, and nothing over either pill.
    let part = cover(-d) * cover(a) * cover(b) * cover(drop - y.abs());
    (part, part > 0.2 && d.abs() < 0.3)
}
/// A soft neck of glass between the island's round end and its first bubble. Its layer is
/// there while the island is, so that it rides on the island's end; `fill` None: empty.
pub(super) fn join(scene: &mut Scene, r: Rect, gap: u32, fill: Option<u32>) -> Result<()> {
    let w = gap + 2 * JOIN_IN;
    let h = JOIN_H.min(r.h);
    let strip = match fill {
        None => Node::leaf(FRAMES * w, h, Paint::Empty)?,
        Some(argb) => {
            let inputs = [6, argb, gap, r.h, FRAMES, 0, 0];
            let bgra = cached(inputs, || {
                let round = r.h as f32 * 0.5;
                let (wide, high) = (2 * FRAMES * w, 2 * h);
                let mut bgra = vec![0; (4 * wide * high) as usize];
                for frame in 0..FRAMES {
                    let [from, to] = FILM_GAPS;
                    let apart = from + (to - from) * frame as f32 / (FRAMES - 1) as f32;
                    for py in 0..high {
                        let y = (py as f32 + 0.5 - h as f32) * 0.5;
                        for px in 0..2 * w {
                            let x = (px as f32 + 0.5) * 0.5 - JOIN_IN as f32;
                            let (part, edge) = neck(apart, round, x, y);
                            let mut a = part * (argb >> 24) as f32;
                            let mut rgb = [0, 8, 16].map(|s| ((argb >> s) & 255) as f32 * a / 255.);
                            if edge {
                                // A 1 px line of light on the two curved edges.
                                let light = 0x38 as f32 / 255.;
                                rgb = rgb.map(|c| c * (1. - light) + 255. * light);
                                a = a * (1. - light) + 255. * light;
                            }
                            let at = 4 * (py * wide + frame * 2 * w + px) as usize;
                            for (i, c) in rgb.into_iter().enumerate() {
                                bgra[at + i] = c.round() as u8;
                            }
                            bgra[at + 3] = a.round() as u8;
                        }
                    }
                }
                bgra
            });
            Node::leaf(
                FRAMES * w,
                h,
                Paint::Image {
                    width: 2 * FRAMES * w,
                    height: 2 * h,
                    bgra,
                },
            )?
        }
    };
    scene.place(
        r.end() - JOIN_IN,
        r.y + (r.h - h) / 2,
        (strip.keyed(JOIN + 1))
            .horizontal_viewport(w)?
            .keyed(JOIN)
            .entering(glass_ui::Appear::NONE)
            .leaving(glass_ui::Appear::NONE),
    )
}
pub(crate) fn ring(progress: f32, size: u32, color: u32) -> Result<Node> {
    track(progress, size, color, 0)
}
/// The ring as a picture: lit up to `progress`, faint after it; `dashes` > 0 cuts the
/// faint part into that many dashes (the download look). Cached per look.
fn track(progress: f32, size: u32, color: u32, dashes: u32) -> Result<Node> {
    let edge = 48;
    let key = [2, color, progress.to_bits(), dashes, size, 0, 0];
    // Same centre line and width as the compositor arc (`RING_W` inside `size`).
    let px = edge as f32 / size.max(1) as f32;
    let (radius, half) = (24. - RING_W / 2. * px, RING_W / 2. * px + 0.5);
    let bgra = super::cached(key, || {
        let mut bgra = Vec::with_capacity(edge * edge * 4);
        for y in 0..edge {
            for x in 0..edge {
                let dx = x as f32 - 23.5;
                let dy = y as f32 - 23.5;
                let phase = dx.atan2(-dy).rem_euclid(std::f32::consts::TAU) / std::f32::consts::TAU;
                let gap = dashes > 0 && (phase * dashes as f32).fract() > 0.6;
                let a = ((half - (dx.hypot(dy) - radius).abs()).clamp(0., 1.)
                    * if phase < progress {
                        255.
                    } else if gap {
                        0.
                    } else {
                        62.
                    }) as u32;
                for shift in [0, 8, 16] {
                    bgra.push((((color >> shift) & 255) * a / 255) as u8);
                }
                bgra.push(a as u8);
            }
        }
        bgra
    });
    Ok(Node::leaf(
        size,
        size,
        Paint::Image {
            width: edge as u32,
            height: edge as u32,
            bgra,
        },
    )?)
}
thread_local! {
    /// Rings painted by the last `render`: (key, progress, colour, clock-driven).
    static RINGS: std::cell::RefCell<Vec<Ring>> = const { std::cell::RefCell::new(Vec::new()) };
}
pub(crate) type Ring = (usize, f32, u32, bool);
/// Ring stroke width (DIP), shared by the picture track and the compositor arc.
pub(crate) const RING_W: f32 = 2.;
/// Take the rings the last render painted (animations.rs strokes them with `Host::ring`).
pub(crate) fn take_rings() -> Vec<Ring> {
    RINGS.take()
}
/// An empty layer that `Host::ring` strokes on the compositor: the arc glides between
/// samples and a new colour crossfades (H-B1-2), instead of a bitmap per tick.
fn ring_layer(c: &mut Scene, icon: Rect, side: u32, ring: Ring) -> Result<()> {
    RINGS.with_borrow_mut(|r| r.push((ring.0, ring.1, ring.2 | 0xff000000, ring.3)));
    c.centered(icon, Node::leaf(side, side, Paint::Empty)?.keyed(ring.0))
}
// Reserve label contrast for the solid plate of "Reduce transparency" (on glass the fill is
// faint and the words carry a halo). Keep the selected tint unless it crosses that bound.
fn plate(light: bool, color: u32, tint: u32) -> u32 {
    let surface = if light { 0xfff8f9ff } else { 0xff0b0b0e };
    let opposite = if light { 0xff000000 } else { 0xffffffff };
    let mut part = tint.min(45);
    loop {
        let fill = mix(surface, color, part);
        let y = crate::config::luminance(mix(fill, opposite, 26));
        if part == 0 || (if light { y >= 0.224 } else { y <= 0.18 }) {
            return fill;
        }
        part = part.saturating_sub(3);
    }
}
fn paint(ui: &Ui, r: Rect, item: &Item, options: &Options, key: usize, mini: bool) -> Result<Node> {
    let id = base(key);
    let mut c = Scene::new(r);
    let light = options.light;
    let ink = if light { 0xff16181d } else { 0xffffffff };
    let accent = if light {
        mix(item.color, 0xff000000, 20)
    } else {
        mix(item.color, 0xffffffff, 20)
    };
    let accent = legible(options.black, accent, ink);
    let fill = plate(light, item.color, options.tint);
    let mut shell = shape(
        r,
        fill,
        r.h as f32 / 2.,
        (options.glow > 0).then_some(item.color),
    )?
    .keyed(key)
    .accessible(&item.label, Role::Button);
    if options.tint > 0 {
        shell = shell.material(glass_ui::Material {
            wash: item.color & 0xffffff,
            ..Default::default()
        });
    }
    let side = if r.h >= 26 { 18 } else { 16 };
    // FRIDAY's dot-only state is a bubble: ring centred, no empty pill.
    let unplugged = item.kind == Kind::Unplugged;
    let compact = mini
        || r.w < side + 36
        || (unplugged && r.w < UNPLUGGED_MIN)
        || (item.friday == Some(crate::friday::Phase::Down) && options.friday.down_dot);
    // A bubble is narrower than the pill's padding: its parts all go in one inner frame, so an
    // old and a new icon share a parent and swap in place.
    let inset = if compact { [1, 1, 1, 1] } else { PILL_INSET };
    let icon = if compact {
        r
    } else {
        let wide = match item.kind {
            Kind::Port => glass_ui::LAPTOP_SIDE.0,
            _ => side,
        };
        rect(r.x + 10, r.y, wide, r.h)
    };
    // On clear glass: the tone opposite to the ink right behind a coloured mark.
    let clear = options.tint > 0 && r.h >= side + 2 && !glass_sys::tint::solid();
    if let Some(phase) = item.friday {
        friday(
            ui,
            &mut c,
            r,
            icon,
            item,
            options,
            phase,
            id,
            compact,
            [ink, accent, if clear { behind(ink) } else { 0 }],
        )?;
        return c.steady(shell, id + INNER, inset);
    }
    if item.call_meter() && !compact {
        if clear {
            let near = rect(icon.x - 2, icon.y + (icon.h - 16) / 2, 19, 16);
            c.add(near, id + 28, behind(ink), 4.)?;
        }
        for (i, bar) in call_bars(icon).into_iter().enumerate() {
            c.add(bar, id + 5 + i, accent, 1.5)?;
        }
    } else if item.kind == Kind::Port && !compact {
        // (Its glow has an entrance of its own.)
        c.centered(
            icon,
            glass_ui::laptop_side(item.socket, ink, accent, id + 5)?,
        )?;
    } else if matches!(
        item.kind,
        Kind::Timer
            | Kind::Calendar
            | Kind::Download
            | Kind::Copy
            | Kind::Job
            | Kind::Closing
            | Kind::Ai
    ) && let Some(f) = item.progress
    {
        // Faint track (dashed for transfers), then the arc on the compositor.
        let dashes = if matches!(item.kind, Kind::Download | Kind::Copy | Kind::Job) {
            12
        } else {
            0
        };
        if clear {
            let near = rect(
                icon.x + (icon.w - side) / 2 - 1,
                icon.y + (icon.h - side) / 2 - 1,
                side + 2,
                side + 2,
            );
            c.add(near, id + 28, behind(ink), side as f32 / 2. + 1.)?;
        }
        c.centered(icon, track(0., side, accent, dashes)?.keyed(id + 4))?;
        let clock = matches!(item.kind, Kind::Timer | Kind::Calendar | Kind::Closing);
        ring_layer(&mut c, icon, side, (id + 1, f.clamp(0., 1.), accent, clock))?;
        c.centered(icon, glyph(ui, item.glyph, 9., ink)?.keyed(id + 2))?;
    } else if matches!(item.kind, Kind::Battery | Kind::Charging) && !compact && r.w >= 88 {
        let amount = (item.progress.unwrap_or_default() * 100.).round() as u8;
        let battery = control_center::ui::battery(
            ui,
            id,
            amount.div_ceil(20),
            item.kind == Kind::Charging,
            accent,
        )?;
        let (w, h) = battery.size();
        if clear {
            let near = rect(r.x + 8, r.y + (r.h - h - 2) / 2, w + 4, h + 2);
            c.add(near, id + 28, behind(ink), 5.)?;
        }
        c.centered(rect(r.x + 10, r.y, w, r.h), battery)?;
        let x = r.x + 10 + w + 6;
        let text = label(ui, &item.label, true, r.end() - x - 11, ink)?
            .keyed(id + 17)
            .leaving(WORDS_OUT);
        c.centered(rect(x, r.y, r.end() - x - 11, r.h), text)?;
        return c.steady(shell, id + INNER, PILL_INSET);
    } else if let Some(picture) = &item.picture {
        let small = super::image(Some(picture), side, true, false)?;
        c.centered(icon, small.keyed(SHOT_PICTURE))?;
    } else {
        c.centered(icon, glyph(ui, item.glyph, 13., accent)?.keyed(id + 2))?;
        if trashed(item) && !compact {
            // The page that falls into the bin; animations.rs plays it once and hides it.
            let page = glyph(ui, '\u{e8a5}', 9., ink)?;
            let (w, h) = page.size();
            let y = (r.y + r.h / 2).saturating_sub(10 + h / 2).max(r.y + 1);
            let page = page.keyed(id + PAGE).entering(glass_ui::Appear::NONE);
            c.place(icon.x + icon.w.saturating_sub(w) / 2, y, page)?;
        }
    }
    // The music's bars, lying flat (`Moment::Flat` drops them there), and Resume at the far end.
    let (mut head, mut tail) = (0, 0);
    if unplugged && !compact {
        (head, tail) = (FLAT_BARS, RESUME_W + 6);
        for i in 0..4 {
            let bar = rect(icon.end() + 6 + 5 * i, r.y + r.h / 2 + 5, 3, 2);
            c.add(bar, id + 5 + i as usize, accent, 1.)?;
        }
        // (Its 11 px words are 15 high, also in the compact bar.)
        let h = r.h.saturating_sub(10).max(15);
        let chip = rect(r.end() - 5 - RESUME_W, r.y + (r.h - h) / 2, RESUME_W, h);
        c.place(
            chip.x,
            chip.y,
            shape(chip, item.color, h as f32 / 2., None)?
                .keyed(id + RESUME)
                .accessible("Resume", Role::Button),
        )?;
        let word = ui.label("Resume", 11., 600, RESUME_W, false, 0xffffffff)?;
        c.centered(chip, word.keyed(id + RESUME + 1))?;
    }
    if item.kind == Kind::Calendar && options.mirror_chip && !compact && r.w >= CHIP_MIN {
        tail = CHIP_ROOM;
        let h = r.h.saturating_sub(8).max(14);
        let chip = rect(r.end() - 5 - CHIP_W, r.y + (r.h - h) / 2, CHIP_W, h);
        c.place(
            chip.x,
            chip.y,
            shape(chip, ink & 0x00ffffff | 0x30000000, h as f32 / 2., None)?
                .keyed(id + RESUME)
                .accessible("Camera mirror", Role::Button),
        )?;
        c.centered(
            chip,
            glyph(ui, '\u{e714}', 11., ink)?.keyed(id + RESUME + 1),
        )?;
    }
    // V1 NowBar.ShowPrivacy: the mic (orange) and camera (green) dots at the island's edge;
    // each pops in from 0.4 like the menu bar's own dots.
    // Only while the words still fit beside them (lib.rs widens the island by `dots_room`).
    let words = r.end().saturating_sub(icon.end() + 17 + head + tail);
    let room = if !compact
        && item.dots != 0
        && measure_label(ui, item, r.h)? + dots_room(item.dots) <= words
    {
        dots_room(item.dots)
    } else {
        0
    };
    if room > 0 {
        let mut x = r.end() - 11 - tail;
        for (bit, color) in [(2, 0xff37d26b), (1, 0xffff9e34)] {
            if item.dots & bit != 0 {
                x -= DOT;
                let dot = rect(x, r.y + (r.h - DOT) / 2, DOT, DOT);
                c.place(
                    dot.x,
                    dot.y,
                    shape(dot, color, DOT as f32 / 2., None)?
                        .keyed(id + 22 + usize::from(bit))
                        .entering(glass_ui::Appear {
                            ms: 220.,
                            scale: 0.4,
                            ..glass_ui::Appear::ENTER
                        }),
                )?;
                x -= 4;
            }
        }
    }
    if !compact {
        let x = icon.end() + 6 + head;
        let area = rect(x, r.y, (r.end() - x - 11).saturating_sub(room + tail), r.h);
        let text = word_label(ui, item, [area.w, r.h], ink)?;
        c.centered(area, text.keyed(id + 3).leaving(WORDS_OUT))?;
    }
    c.steady(shell, id + INNER, inset)
}
#[test]
fn a_bubbles_icon_sits_in_the_inner_frame_whatever_it_shows() -> Result<()> {
    fn parent_of(n: &Node, key: usize) -> Option<Option<usize>> {
        if n.children().iter().any(|c| c.key() == Some(key)) {
            return Some(n.key());
        }
        n.children().iter().find_map(|c| parent_of(c, key))
    }
    let ui = Ui::new_proof()?;
    let s = crate::Settings::default();
    let r = rect(0, 0, 26, 26);
    for (kind, glyph, progress) in [
        (Kind::Music, '\u{e8d6}', None),
        (Kind::Ai, '\u{e99a}', Some(0.5)),
    ] {
        let item = Item {
            kind,
            label: "x".into(),
            color: 0x0a84ff,
            glyph,
            progress,
            paused: false,
            countdown: None,
            friday: None,
            dots: 0,
            socket: None,
            picture: None,
        };
        let n = bubble(&ui, r, &item, &s.live, 139)?;
        let id = base(139);
        assert_eq!(parent_of(&n, id + 2), Some(Some(id + INNER)), "{kind:?}");
    }
    Ok(())
}
/// The island's words when their pill goes back to a smaller one: gone before its end reaches
/// them (the engine's own way out holds them for the pill to cut).
const WORDS_OUT: glass_ui::Appear = glass_ui::Appear {
    ms: 70.,
    curve: glass_ui::Curve::Out,
    ..glass_ui::Appear::EXIT
};
/// The island's words (a last-10-seconds countdown in large figures).
fn word_label(ui: &Ui, item: &Item, [max, h]: [u32; 2], ink: u32) -> Result<Node> {
    if matches!(item.countdown, Some(1..=10)) && !item.paused {
        // A 17 px line is 23 high: over the compact bar's 22, and `centered` would refuse it.
        let size = if h < 23 { 16. } else { 17. };
        Ok(ui.label(&item.label, size, 600, max, true, ink)?)
    } else {
        label(ui, &item.label, true, max, ink)
    }
}
fn measure_label(ui: &Ui, item: &Item, h: u32) -> Result<u32> {
    Ok(word_label(ui, item, [1000, h], 0xffffffff)?.size().0)
}
/// Her three turning rings (from the island's base), and their stroke (DIP).
pub(crate) const GYRO: [usize; 3] = [21, 25, 27];
pub(crate) const GYRO_W: f32 = 1.;
/// FRIDAY's parts. Ids from the island base: 1 ring (or [`GYRO`]), 2 mark, 3 words,
/// 5..=11 voice bars, 12 ripple, 13 orbit, 14 amber dot, 15/16 Send,
/// 18/19 Keep local, 20 chevron, [`WASH`] thinking wash. Loops start in animations.rs.
#[allow(clippy::too_many_arguments)]
fn friday(
    ui: &Ui,
    c: &mut Scene,
    r: Rect,
    icon: Rect,
    item: &Item,
    options: &Options,
    phase: crate::friday::Phase,
    id: usize,
    compact: bool,
    [ink, accent, near]: [u32; 3],
) -> Result<()> {
    use crate::friday::{KEEP, Phase::*, SEND};
    let look = &options.friday;
    let grey = phase == Down && !look.down_dot;
    if look.think_sweep && !compact {
        let alpha = if phase == Thinking { 0x38000000 } else { 0 };
        c.add(r, id + WASH, (accent & 0xffffff) | alpha, r.h as f32 / 2.)?;
    }
    let side = icon.w.min(icon.h).min(18);
    if near != 0 && r.w >= side + 2 {
        let round = side + 2;
        let (x, y) = ((icon.w - side) / 2, (icon.h - side) / 2);
        let disc = rect(icon.x + x - 1, icon.y + y - 1, round, round);
        c.add(disc, id + 28, near, round as f32 / 2.)?;
    }
    let ring_color = if grey { 0xff8e8e93 } else { accent };
    // Stroked on the compositor, so a phase recolour crossfades instead of snapping.
    if look.rings && matches!(phase, Listening | Thinking | Speaking) {
        for ring in GYRO {
            ring_layer(c, icon, side, (id + ring, 1., ring_color, false))?;
        }
    } else {
        ring_layer(c, icon, side, (id + 1, 1., ring_color, false))?;
    }
    if phase == Listening {
        ring_layer(c, icon, side, (id + 12, 1., ring_color, false))?;
    }
    if phase == Thinking && look.think_orbit {
        c.centered(icon, orbit(side, ink)?.keyed(id + 13))?;
    }
    let mark = rect(icon.x + (icon.w - 6) / 2, icon.y + (icon.h - 6) / 2, 6, 6);
    c.add(mark, id + 2, ring_color, 3.)?;
    if phase == Down && look.down_dot {
        let dot = rect(
            icon.x + icon.w / 2 + side / 2 - 3,
            icon.y + (icon.h - side) / 2,
            6,
            6,
        );
        c.add(dot, id + 14, 0xffff9f0a, 3.)?;
    }
    if compact {
        return Ok(());
    }
    let mut x = icon.end() + 6;
    let bars: &[u32] = match phase {
        Listening if look.listen_bars => &[8, 13, 10, 14, 9],
        Speaking if look.speak_wave => &[6, 10, 13, 10, 6, 9, 12],
        Speaking => &[12, 10, 14, 11],
        _ => &[],
    };
    let thin = bars.len() == 7;
    let step = if thin { 4 } else { 5 };
    // A pill too narrow for the bars (a 40 DIP floor) goes without them.
    let bars = if x + bars.len() as u32 * step <= r.end() {
        bars
    } else {
        &[]
    };
    if let Some(tall) = bars.iter().max() {
        let wide = bars.len() as u32 * step - 2;
        c.edge(rect(x, r.y + (r.h - tall) / 2, wide, *tall), id + 29, near)?;
    }
    for (i, &h) in bars.iter().enumerate() {
        let w = if thin { 2 } else { 3 };
        c.add(
            rect(x + i as u32 * step, r.y + (r.h - h) / 2, w, h),
            id + 5 + i,
            accent,
            1.,
        )?;
    }
    if !bars.is_empty() {
        x += bars.len() as u32 * step + 4;
    }
    let mut end = r.end() - 11;
    // The 2nd pick asks in a card below the island instead (friday_card).
    if phase == Ask && !look.ask_card && r.w >= ASK_MIN {
        // Keep local, then Send at the far end; Send is the one filled button.
        // (Its 11 px words are 15 high, also in the compact bar.)
        let h = r.h.saturating_sub(10).max(15);
        let y = r.y + (r.h - h) / 2;
        let send = rect(end + 5 - SEND, y, SEND, h);
        let keep = rect(send.x - 4 - KEEP, y, KEEP, h);
        c.add(send, id + 15, accent, h as f32 / 2.)?;
        c.add(keep, id + 18, mix(accent, 0xff3a3a3c, 78), h as f32 / 2.)?;
        c.centered(
            send,
            ui.label("Send", 11., 600, SEND, false, 0xffffffff)?
                .keyed(id + 16),
        )?;
        c.centered(
            keep,
            ui.label("Keep local", 11., 400, KEEP, false, ink)?
                .keyed(id + 19),
        )?;
        end = keep.x - 6;
    }
    if phase == Answer {
        let chevron = rect(end - 10, r.y, 10, r.h);
        c.centered(chevron, glyph(ui, '\u{e76c}', 9., ink)?.keyed(id + 20))?;
        end = chevron.x - 4;
    }
    if item.label.is_empty() || end <= x {
        return Ok(());
    }
    let area = rect(x, r.y, end - x, r.h);
    c.centered(
        area,
        label(ui, &item.label, true, area.w, ink)?
            .keyed(id + 3)
            .leaving(WORDS_OUT),
    )
}
/// A dot riding the ring; rotating the whole layer makes it orbit.
fn orbit(size: u32, color: u32) -> Result<Node> {
    let edge = 48;
    let mut bgra = Vec::with_capacity(edge * edge * 4);
    for y in 0..edge {
        for x in 0..edge {
            let d = (x as f32 - 23.5).hypot(y as f32 - 3.5);
            let a = ((4.5 - d).clamp(0., 1.) * 255.) as u32;
            for shift in [0, 8, 16] {
                bgra.push((((color >> shift) & 255) * a / 255) as u8);
            }
            bgra.push(a as u8);
        }
    }
    Ok(Node::leaf(
        size,
        size,
        Paint::Image {
            width: edge as u32,
            height: edge as u32,
            bgra: bgra.into(),
        },
    )?)
}
/// FRIDAY's card, in its own popup host. Result rows are ROW + result index;
/// BUTTON + 0, 1, 2 are Send, Keep local and Edit.
pub(crate) const ROW: usize = 880;
pub(crate) const BUTTON: usize = 890;
pub(super) const CARD_W: u32 = 340;
/// A hit area: layer id and [x, y, w, h] in the card's frame.
pub(super) type Hit = (usize, [u32; 4]);
/// Greedy word wrap at 13 px into at most `lines` lines; the last one keeps
/// the rest, and its label ends in an ellipsis where it overflows.
pub(super) fn wrap(ui: &Ui, text: &str, width: u32, lines: usize, ink: u32) -> Result<Vec<String>> {
    type Wrapped = Option<((String, u32, usize, u32), Vec<String>)>;
    thread_local! {
        // The card redraws with the bar: measure its words again only when its text,
        // width or theme changed.
        static LAST: std::cell::RefCell<Wrapped> = const { std::cell::RefCell::new(None) };
    }
    let key = (text.to_owned(), width, lines, ink);
    if let Some(hit) = LAST.with_borrow(|l| l.as_ref().filter(|l| l.0 == key).map(|l| l.1.clone()))
    {
        return Ok(hit);
    }
    let out = wrap_words(ui, text, width, lines, ink)?;
    LAST.set(Some((key, out.clone())));
    Ok(out)
}
fn wrap_words(ui: &Ui, text: &str, width: u32, lines: usize, ink: u32) -> Result<Vec<String>> {
    let measure =
        |t: &str| -> Result<u32> { Ok(ui.label(t, 13., 400, 8192, false, ink)?.size().0) };
    let space = measure(" ")?;
    let (mut out, mut line, mut used) = (Vec::new(), String::new(), 0);
    let mut words = text.split_whitespace();
    while let Some(word) = words.next() {
        let w = measure(word)?;
        // Two pixels spare: summed word widths can differ from the whole line's.
        if !line.is_empty() && used + space + w + 2 > width {
            out.push(std::mem::take(&mut line));
            if out.len() + 1 >= lines {
                line = std::iter::once(word)
                    .chain(words)
                    .collect::<Vec<_>>()
                    .join(" ");
                break;
            }
            used = 0;
        }
        if !line.is_empty() {
            line.push(' ');
            used += space;
        }
        line.push_str(word);
        used += w;
    }
    if !line.is_empty() {
        out.push(line)
    }
    Ok(out)
}
/// The answer card (her reply and result rows) or, with `ask`, the Ask card
/// (kind, preview, optional decision preference and three actions). Returns the tree and its hit
/// areas, in the same frame as the other island cards (10 px shadow margin).
pub(crate) fn friday_card(
    ui: &Ui,
    s: &Settings,
    f: &crate::friday::Friday,
    ask: bool,
) -> Result<(Node, Vec<Hit>)> {
    let light = s.enabled(LIGHT);
    let violet = glass_sys::tint::hue(0xff7f77dd, 0xff8e8e93);
    // Opaque like the song card, so the island under a grown card never shows through.
    let (fill, ink, _) = album_plate(violet, light, true);
    let accent = mix(violet, if light { 0xff000000 } else { 0xffffffff }, 20);
    let soft = |a: u32| (ink & 0xffffff) | (a << 24);
    let (left, right) = (30, 10 + CARD_W - 20);
    let mut c = Scene::new(rect(10, 10, CARD_W, 1000));
    let mut hits = Vec::new();
    // Header: her ring, a title, and the island's words or the ask's kind.
    let head = rect(left, 30, 18, 20);
    c.centered(head, ring(1., 18, accent)?.keyed(920))?;
    c.add(rect(left + 6, 37, 6, 6), 921, accent, 3.)?;
    let mut end = right;
    if let Some((kind, _)) = f.ask.as_ref().filter(|a| ask && !a.0.is_empty()) {
        let text = ui.label(kind, 11., 600, 120, false, quiet(ink, 220))?;
        let chip = rect(right - text.size().0 - 16, 30, text.size().0 + 16, 20);
        c.add(chip, 922, (accent & 0xffffff) | 0x2e000000, 10.)?;
        c.centered(chip, text.keyed(923))?;
        end = chip.x - 8;
    } else if !ask && f.level.is_none() {
        let r = rect(right - 86, 26, 86, 28);
        let mut g = Scene::new(r);
        g.centered(
            r,
            ui.label("Open chat", 12., 600, 62, false, ink)?.keyed(923),
        )?;
        c.place(
            r.x,
            r.y,
            g.finish(
                shape(r, soft(30), 14., None)?
                    .keyed(BUTTON + 7)
                    .accessible("Open chat", Role::Button),
            )?,
        )?;
        hits.push((BUTTON + 7, [r.x, r.y, r.w, r.h]));
        end = r.x - 8;
    }
    let door = f.level.is_some();
    let title = match () {
        _ if ask && door => "Send this?",
        _ if ask => "Send to cloud?",
        _ if door => "Assistant",
        _ => "FRIDAY",
    };
    let x = head.end() + 8;
    let title = ui.label(title, 13., 600, end.saturating_sub(x).max(1), false, ink)?;
    c.centered(rect(x, 30, title.size().0, 20), title.keyed(924))?;
    let mut y = 62;
    // Body: her reply, or the ask's preview inside an inset plate.
    let (text, lines, inset) = if ask {
        (f.ask.as_ref().map_or("", |a| a.1.as_str()), 4, 12)
    } else {
        (f.reply.as_str(), 5, 0)
    };
    let text = if !ask && text.is_empty() && f.found.is_empty() {
        "Nothing more to show."
    } else {
        text
    };
    let wrapped = wrap(ui, text, right - left - 2 * inset, lines, ink)?;
    let remember = f.remember.filter(|_| ask);
    if !wrapped.is_empty() || remember.is_some() {
        let lh = ui.label("Ag", 13., 400, 64, false, ink)?.size().1.max(18);
        let box_h = wrapped.len() as u32 * lh
            + 2 * (inset * 2 / 3)
            + if remember.is_some() { 40 } else { 0 };
        if inset > 0 {
            c.add(rect(left, y, right - left, box_h), 925, soft(20), 12.)?;
            y += inset * 2 / 3;
        }
        for (i, line) in wrapped.iter().enumerate() {
            let color = if ask { quiet(ink, 210) } else { ink };
            let w = right - left - 2 * inset;
            let n = ui.label(line, 13., 400, w, false, color)?;
            c.centered(rect(left + inset, y, n.size().0, lh), n.keyed(930 + i))?;
            y += lh;
        }
        if let Some(checked) = remember {
            let width = right - left - 2 * inset;
            c.add(rect(left + inset, y + 5, width, 1), 926, soft(0x40), 0.)?;
            // The second hairline shows where the first one cannot.
            c.add(rect(left + inset, y + 6, width, 1), 919, behind(ink), 0.)?;
            let row = rect(left + inset, y + 10, width, 30);
            let mut choice = Scene::new(row);
            let mark = rect(row.x, row.y + 6, 18, 18);
            let (back, edge) = if checked {
                (violet, None)
            } else {
                (behind(ink), Some(quiet(ink, 0x99)))
            };
            choice.place(mark.x, mark.y, shape(mark, back, 5., edge)?.keyed(927))?;
            if checked {
                choice.centered(
                    mark,
                    ui.label("✓", 12., 600, 18, false, 0xffffffff)?.keyed(928),
                )?;
            }
            let label = "Remember for this kind of request";
            choice.place(
                row.x + 26,
                row.y + 6,
                ui.label(label, 12., 500, width - 26, false, ink)?
                    .keyed(929),
            )?;
            let id = BUTTON + 3;
            let state = if checked { "checked" } else { "unchecked" };
            let target = shape(row, 0, 6., None)?
                .keyed(id)
                .accessible(&format!("{label}, {state}"), Role::CheckBox);
            c.place(row.x, row.y, choice.finish(target)?)?;
            hits.push((id, [row.x, row.y, row.w, row.h]));
            y += 40;
        }
        y += if inset > 0 { inset * 2 / 3 } else { 0 } + 12;
    }
    if ask {
        // Edit on the left; Keep local, then Send (the one filled button) on the right.
        let send = rect(right - 76, y, 76, 30);
        let keep = rect(send.x - 8 - 96, y, 96, 30);
        let edit = rect(left, y, 64, 30);
        for (i, (r, text)) in [(send, "Send"), (keep, "Keep local"), (edit, "Edit")]
            .into_iter()
            .enumerate()
        {
            // Her plain violet keeps white text readable in dark mode too.
            let (back, color, weight) = if i == 0 {
                (if light { accent } else { violet }, 0xffffffff, 600)
            } else {
                (soft(26), ink, 500)
            };
            let mut g = Scene::new(r);
            g.centered(
                r,
                ui.label(text, 12., weight, r.w - 8, false, color)?
                    .keyed(BUTTON + 4 + i),
            )?;
            c.place(
                r.x,
                r.y,
                g.finish(
                    shape(r, back, 15., None)?
                        .keyed(BUTTON + i)
                        .accessible(text, Role::Button),
                )?,
            )?;
            hits.push((BUTTON + i, [r.x, r.y, r.w, r.h]));
        }
        y += 30 + 20;
    } else {
        // Result rows: title on the left, source on the right, inset 8 px.
        for (i, title, source) in &f.found {
            let r = rect(18, y, CARD_W - 16, 34);
            let mut g = Scene::new(r);
            let src = ui.label(source, 11., 400, 110, false, quiet(ink, 150))?;
            let sw = src.size().0;
            g.centered(rect(right - sw, y, sw, 34), src.keyed(910 + *i as usize))?;
            let tw = right - sw - 10 - left;
            let t = ui.label(title, 13., 500, tw, false, ink)?;
            g.centered(rect(left, y, t.size().0, 34), t.keyed(900 + *i as usize))?;
            let id = ROW + *i as usize;
            c.place(
                r.x,
                r.y,
                g.finish(
                    shape(r, soft(14), 10., None)?
                        .keyed(id)
                        .accessible(title, Role::Button),
                )?,
            )?;
            hits.push((id, [r.x, r.y, r.w, r.h]));
            y += 38;
        }
        y += if f.found.is_empty() { 8 } else { 16 };
    }
    // y is now the plate's bottom edge in the card frame, padding included.
    Ok((card_plate(s, c, y, fill, violet)?, hits))
}
/// An island card's glass plate (`wash` tinted) and soft shadow around `c`, whose bottom edge
/// (padding included) is `y`, in the card frame (10 px shadow margin).
pub(super) fn card_plate(s: &Settings, c: Scene, y: u32, fill: u32, wash: u32) -> Result<Node> {
    plate_of(s, c, (CARD_W, y), fill, wash)
}
/// [`card_plate`] `width` DIP wide.
pub(super) fn plate_of(
    s: &Settings,
    c: Scene,
    (width, y): (u32, u32),
    fill: u32,
    wash: u32,
) -> Result<Node> {
    let b = rect(10, 10, width, y - 10);
    let plate = Scene {
        bounds: b,
        children: c.children,
    };
    let radius = 24.;
    let shell = shape(b, fill, radius, Some(0x42ffffff))?
        .material(glass_ui::Material {
            wash: wash & 0xffffff,
            frosted: s.frosted,
            squircle: true,
            active: false,
        })
        .keyed(849);
    let bounds = rect(0, 0, width + 20, b.h + 20);
    let mut scene = Scene::new(bounds);
    shadow(&mut scene, b, radius, true)?;
    scene.place(b.x, b.y, plate.steady(shell, 845, [8, 14, 8, 12])?)?;
    scene.finish(
        Node::leaf(bounds.w, bounds.h, Paint::Empty)?
            .transparent()
            .keyed(800),
    )
}
/// The shelf card (V1 ShelfCard): a file's row is SHELF_ROW (drag it out), its x SHELF_X, each
/// plus SHELF_STEP times the file's own number, so a row that goes leaves the others theirs and
/// they glide up. And SHELF_CLEAR. At most SHELF_ROWS rows show.
pub(crate) const SHELF_ROW: usize = 100_000;
pub(crate) const SHELF_X: usize = SHELF_ROW + 1;
pub(crate) const SHELF_STEP: usize = 10;
/// The row's parts after its x and its "..." (`SHELF_MORE`): icon, name, the x's cross.
const SHELF_ICON: usize = SHELF_ROW + 3;
const SHELF_NAME: usize = SHELF_ROW + 4;
const SHELF_CROSS: usize = SHELF_ROW + 5;
pub(crate) const SHELF_CLEAR: usize = 1040;
pub(crate) const SHELF_ROWS: usize = 8;
/// Under the last row's own gap: the rows end above the glass's bent rim (28 DIP at its deepest).
const LIST_END: u32 = 25;
pub(crate) fn shelf_card(
    ui: &Ui,
    s: &Settings,
    files: &[(&std::path::Path, bool, usize)],
    job: Option<&glass_sys::file_tools::View>,
    tools: &ShelfTools,
) -> Result<(Node, Vec<Hit>)> {
    let light = s.enabled(LIGHT);
    let lilac = glass_sys::tint::hue(0xff7d7aff, 0xff8e8e93);
    let (fill, ink, _) = album_plate(lilac, light, true);
    let soft = |a: u32| (ink & 0xffffff) | (a << 24);
    let (left, right) = (30, 10 + CARD_W - 20);
    let mut c = Scene::new(rect(10, 10, CARD_W, 1000));
    let mut hits = Vec::new();
    // One job at a time: no other tool is offered while one works.
    let on = tools.on && job.is_none_or(|j| j.end.is_some());
    let page = tools.page.as_ref().filter(|_| on);
    let clear = rect(right - 60, 28, 60, 24);
    if files.is_empty() || page.is_some() {
        let title = ui.label("Shelf", 14., 600, right - left, false, ink)?;
        c.centered(rect(left, 30, title.size().0, 20), title.keyed(1042))?;
        let mut y = 58;
        if let Some(job) = job {
            y = shelf_tools::job_row(ui, &mut c, &mut hits, job, (y, ink, lilac))?;
        }
        if let Some(page) = page {
            y = shelf_tools::tools_page(ui, &mut c, &mut hits, page, (y, ink))?;
        }
        let end = if page.is_some() { LIST_END } else { 12 };
        return Ok((card_plate(s, c, y + end, fill, lilac)?, hits));
    }
    let mut g = Scene::new(clear);
    g.centered(
        clear,
        ui.label("Clear", 12., 500, 52, false, ink)?.keyed(1041),
    )?;
    c.place(
        clear.x,
        clear.y,
        g.finish(
            shape(clear, soft(26), 12., None)?
                .keyed(SHELF_CLEAR)
                .accessible("Clear", Role::Button),
        )?,
    )?;
    hits.push((SHELF_CLEAR, [clear.x, clear.y, clear.w, clear.h]));
    if on {
        let r = rect(clear.x - 86, 28, 80, 24);
        let button = (shelf_tools::SHELF_TOOLS, r, "File tools");
        shelf_tools::chip(ui, &mut c, &mut hits, button, ink)?;
    }
    let title = ui.label("Shelf", 14., 600, clear.x - left - 94, false, ink)?;
    c.centered(rect(left, 30, title.size().0, 20), title.keyed(1042))?;
    let mut y = 58;
    if let Some(job) = job {
        y = shelf_tools::job_row(ui, &mut c, &mut hits, job, (y, ink, lilac))?;
    }
    let hint = "Drag a file out to drop it anywhere. Nothing is moved until you do. \
                Files leave the shelf after a day.";
    for (i, line) in wrap(ui, hint, right - left, 3, quiet(ink, 160))?
        .iter()
        .enumerate()
    {
        let n = ui.label(line, 12., 400, right - left, false, quiet(ink, 160))?;
        c.centered(rect(left, y, n.size().0, 17), n.keyed(1043 + i))?;
        y += 17;
    }
    y += 8;
    for &(file, folder, number) in files.iter().take(SHELF_ROWS) {
        let i = SHELF_STEP * number;
        let row = rect(18, y, CARD_W - 16, 36);
        let color = ink;
        let mut g = Scene::new(row);
        let icon = glyph(ui, if folder { '\u{e8b7}' } else { '\u{e8a5}' }, 16., color)?;
        g.centered(rect(left, y, 20, 36), icon.keyed(SHELF_ICON + i))?;
        let name = file
            .file_name()
            .map_or_else(|| file.to_string_lossy(), |n| n.to_string_lossy());
        let x = rect(right - 24, y + 6, 24, 24);
        // Where the row's own click and drag area ends.
        let mut end = if on { x.x - 28 } else { x.x };
        let tools_at = end;
        // (A folder cannot be sent.)
        let phone = tools.phone && !folder;
        if phone {
            end -= 52;
        }
        let n = ui.label(&name, 13., 500, end - left - 36, false, color)?;
        g.centered(rect(left + 28, y, n.size().0, 36), n.keyed(SHELF_NAME + i))?;
        let mut b = Scene::new(x);
        b.centered(
            x,
            glyph(ui, '\u{e711}', 10., quiet(ink, 190))?.keyed(SHELF_CROSS + i),
        )?;
        g.place(
            x.x,
            x.y,
            b.finish(
                shape(x, soft(20), 12., None)?
                    .keyed(SHELF_X + i)
                    .accessible("Remove from Shelf", Role::Button),
            )?,
        )?;
        if on {
            let more = rect(tools_at, x.y, 24, 24);
            shelf_tools::more_button(ui, &mut g, &mut hits, (i, more), ink)?;
        }
        if phone {
            let r = rect(end, x.y, 48, 24);
            let button = (shelf_tools::SHELF_PHONE + i, r, "Phone");
            shelf_tools::chip(ui, &mut g, &mut hits, button, ink)?;
        }
        c.place(
            row.x,
            row.y,
            g.finish(
                shape(row, soft(14), 10., None)?
                    .keyed(SHELF_ROW + i)
                    .accessible(&name, Role::Button),
            )?,
        )?;
        // The row's drag area stops short of its x.
        hits.push((SHELF_X + i, [x.x, x.y, x.w, x.h]));
        hits.push((SHELF_ROW + i, [row.x, row.y, end - row.x - 4, row.h]));
        y += 40;
    }
    if files.len() > SHELF_ROWS {
        let more = format!("+{} more", files.len() - SHELF_ROWS);
        let n = ui.label(&more, 12., 400, right - left, false, quiet(ink, 150))?;
        c.centered(rect(left, y, n.size().0, 20), n.keyed(1090))?;
        y += 24;
    }
    Ok((card_plate(s, c, y + LIST_END, fill, lilac)?, hits))
}
/// The timer card's buttons are CLOCK_BUTTON + 0..4 (Pause, +1, +5, Stop); the stopwatch's
/// + 0..3 (Pause, Lap, Reset).
pub(crate) const CLOCK_BUTTON: usize = 1100;
/// V1 TimerCard / StopwatchCard: the time, its buttons, and the newest five laps.
pub(crate) fn clock_card(
    ui: &Ui,
    s: &Settings,
    deck: &crate::activities::Deck,
    kind: Kind,
    now: u64,
) -> Result<(Node, Vec<Hit>)> {
    if matches!(kind, Kind::Download | Kind::Copy) {
        return work_card(ui, s, deck, kind, now);
    }
    let light = s.enabled(LIGHT);
    let timer = kind == Kind::Timer;
    let recording = kind == Kind::Recording;
    let session = timer && deck.in_session();
    let tone = match () {
        _ if recording => 0xffff453a,
        _ if session => glass_sys::tint::hue(0xff5e5ce6, 0xff8e8e93),
        _ if timer => glass_sys::tint::hue(0xffff9f0a, 0xff8e8e93),
        _ => glass_sys::tint::hue(0xff64d2ff, 0xff8e8e93),
    };
    let (fill, ink, _) = album_plate(tone, light, true);
    let soft = |a: u32| (ink & 0xffffff) | (a << 24);
    let (left, right) = (30, 10 + CARD_W - 20);
    let (time, paused, share) = deck.clock_face(kind, now).ok_or("no clock to show")?;
    let mut c = Scene::new(rect(10, 10, CARD_W, 1000));
    let mut hits = Vec::new();
    let title = match () {
        _ if recording => "Screen recording",
        _ if session => "Focus",
        _ if timer => "Timer",
        _ => "Stopwatch",
    };
    let title = ui.label(title, 14., 600, right - left, false, ink)?;
    c.centered(rect(left, 30, title.size().0, 20), title.keyed(1110))?;
    let big = ui.label(&time, 40., 300, right - left, false, ink)?;
    let h = big.size().1;
    c.place(left, 54, big.keyed(1111))?;
    let mut y = 54 + h + 8;
    if let Some(share) = share {
        let width = right - left;
        c.place(left - 1, y - 1, rail(1112, width, 4, ink)?)?;
        let done = ((1. - share) * width as f32) as u32;
        c.add(rect(left, y, done.clamp(4, width), 4), 1113, tone, 2.)?;
        y += 16;
    }
    let pause = if paused { "Resume" } else { "Pause" };
    let names: &[&str] = if recording {
        &["Stop", "Open folder"]
    } else if timer {
        &[pause, "+1 min", "+5 min", "Stop"]
    } else {
        &[pause, "Lap", "Reset"]
    };
    let n = names.len() as u32;
    let each = (right - left - 8 * (n - 1)) / n;
    for (i, &text) in names.iter().enumerate() {
        let r = rect(left + i as u32 * (each + 8), y, each, 30);
        let mut g = Scene::new(r);
        g.centered(
            r,
            ui.label(text, 12., 500, each - 8, false, ink)?
                .keyed(1104 + i),
        )?;
        let id = CLOCK_BUTTON + i;
        c.place(
            r.x,
            r.y,
            g.finish(
                shape(r, soft(26), 15., None)?
                    .keyed(id)
                    .accessible(text, Role::Button),
            )?,
        )?;
        hits.push((id, [r.x, r.y, r.w, r.h]));
    }
    y += 30;
    if !timer && !recording {
        let laps = deck.laps();
        for (row, (i, ms)) in laps.iter().enumerate().rev().take(5).enumerate() {
            y += if row == 0 { 10 } else { 0 };
            let name = ui.label(
                &format!("Lap {}", i + 1),
                12.,
                400,
                150,
                false,
                quiet(ink, 160),
            )?;
            c.place(left, y, name.keyed(1120 + row))?;
            let secs = ms / 1000;
            let text = format!("{}:{:02}", secs / 60, secs % 60);
            let text = ui.label(&text, 12., 500, 100, false, ink)?;
            c.place(right - text.size().0, y, text.keyed(1130 + row))?;
            y += 18;
        }
    }
    y += 20;
    Ok((card_plate(s, c, y, fill, tone)?, hits))
}
/// A wide button of a card: glass, its words centred.
pub(super) fn wide_button(
    ui: &Ui,
    c: &mut Scene,
    r: Rect,
    id: usize,
    text: &str,
    ink: u32,
) -> Result<Hit> {
    let mut g = Scene::new(r);
    let words = ui.label(text, 14., 600, r.w - 16, false, ink)?;
    g.centered(r, words.keyed(id + 4))?;
    let shell = shape(r, (ink & 0xffffff) | (34 << 24), r.h as f32 / 2., None)?
        .keyed(id)
        .accessible(text, Role::Button);
    c.place(r.x, r.y, g.finish(shell)?)?;
    Ok((id, [r.x, r.y, r.w, r.h]))
}
/// The download card's top: an upright glass tube that fills with liquid, and beside it the big
/// percent, the name and the speed. Returns where the rows below begin.
fn tube(
    ui: &Ui,
    c: &mut Scene,
    face: &crate::activities::DownloadFace,
    (left, right): (u32, u32),
    ink: u32,
) -> Result<u32> {
    use super::charge_card as glass;
    let [w, h] = TUBE;
    let colour = if face.done { 0xff23d762 } else { 0xff0a84ff };
    // Size unknown: a low, still level under moving waves.
    let level = face.share.map_or(8, |s| (s * 100.).clamp(0., 100.) as u8);
    let (x, y, radius) = (left, 30, w as f32 / 2.);
    let cell = rect(x, y, w, h);
    let round = Paint::Rect {
        argb: 0,
        radius,
        border: None,
    };
    c.place(
        x,
        y,
        Node::leaf(w, h, round)?
            .keyed(glass::FRAME)
            .transparent()
            .continuous(true)
            .with_children(vec![(0, 0, glass::liquid(TUBE, level, colour)?)])?,
    )?;
    c.place(
        x,
        y,
        shape(cell, 0x10ffffff, radius, Some(quiet(ink, 0x8c)))?.keyed(glass::RIM),
    )?;
    c.add(
        rect(x + 8, y + 16, 4, h - 32),
        glass::STREAK,
        0x38ffffff,
        2.,
    )?;
    c.place(x, y, glass_ui::face_gleam(w, radius, glass::GLEAM)?)?;
    let at = x + w + 18;
    let room = right - at;
    let words = [
        (face.big.as_str(), 30., 600, ink, 1110),
        (face.name.as_str(), 13., 500, ink, 1111),
        (face.line.as_str(), 12., 400, quiet(ink, 200), 1115),
    ];
    let mut top = y + 22;
    for (text, size, weight, color, id) in words {
        if text.is_empty() {
            continue;
        }
        let n = ui.label(text, size, weight, room, true, color)?;
        let tall = n.size().1;
        c.place(at, top, n.keyed(id))?;
        top += tall + 4;
    }
    Ok(y + h + 14)
}
/// A running download's or copy's card: how far it is, "Shut down when done", and where it is.
/// CLOCK_BUTTON opens that place, the next one is the switch.
fn work_card(
    ui: &Ui,
    s: &Settings,
    deck: &crate::activities::Deck,
    kind: Kind,
    now: u64,
) -> Result<(Node, Vec<Hit>)> {
    use crate::Outside;
    let light = s.enabled(LIGHT);
    let tone = glass_sys::tint::hue(0xff0a84ff, 0xff8e8e93);
    let (fill, ink, _) = album_plate(tone, light, true);
    let (left, right) = (30, 10 + CARD_W - 20);
    let mut c = Scene::new(rect(10, 10, CARD_W, 1000));
    let rows_at = if kind == Kind::Copy {
        let (line, ..) = deck.clock_face(kind, now).ok_or("no work to show")?;
        let title = ui.label("Copying files", 14., 600, right - left, false, ink)?;
        c.centered(rect(left, 30, title.size().0, 20), title.keyed(1110))?;
        let line = ui.label(&line, 13., 400, right - left, false, quiet(ink, 200))?;
        c.centered(rect(left, 54, line.size().0, 20), line.keyed(1111))?;
        84
    } else {
        let face = deck.download_face().ok_or("no work to show")?;
        tube(ui, &mut c, &face, (left, right), ink)?
    };
    let on = deck.when_on();
    let row = rect(left - 10, rows_at, right - left + 20, 44);
    let mut g = Scene::new(row);
    let words = ui.label("Shut down when done", 13., 500, row.w - 80, false, ink)?;
    g.centered(
        rect(left + 2, row.y, words.size().0, row.h),
        words.keyed(1112),
    )?;
    let track = rect(row.end() - 12 - 40, row.y + 11, 40, 22);
    let green = glass_sys::tint::hue(0xff30d158, 0xff8e8e93);
    let base = if on {
        green
    } else {
        (ink & 0xffffff) | (70 << 24)
    };
    g.add(track, 1113, base, 11.)?;
    let x = if on { track.end() - 20 } else { track.x + 2 };
    g.add(rect(x, track.y + 2, 18, 18), 1114, 0xffffffff, 9.)?;
    let name = format!("Shut down when done, {}", if on { "on" } else { "off" });
    let shell = shape(row, (ink & 0xffffff) | (18 << 24), 14., None)?
        .keyed(CLOCK_BUTTON + 1)
        .accessible(&name, Role::CheckBox);
    c.place(row.x, row.y, g.finish(shell)?)?;
    let place = match deck.download_place() {
        _ if kind == Kind::Copy => "Show its window",
        Some(Outside::Steam) => "Open Steam",
        Some(Outside::Epic) => "Open Epic",
        _ => "Show in folder",
    };
    let r = rect(row.x, row.y + row.h + 8, row.w, 32);
    let open = wide_button(ui, &mut c, r, CLOCK_BUTTON, place, ink)?;
    let hits = vec![(CLOCK_BUTTON + 1, [row.x, row.y, row.w, row.h]), open];
    Ok((card_plate(s, c, r.y + r.h + 22, fill, tone)?, hits))
}
/// The countdown card's ring, its faint track and the power symbol inside.
const COUNT_TRACK: usize = 1140;
const COUNT_RING: usize = 1141;
const COUNT_POWER: usize = 1142;
/// "Shut down when done": the last minute with a big Cancel, or the line that nothing happened.
pub(crate) fn closing_card(
    ui: &Ui,
    s: &Settings,
    says: std::result::Result<u64, &str>,
    now: u64,
) -> Result<(Node, Vec<Hit>)> {
    let light = s.enabled(LIGHT);
    let tone = match says {
        Ok(_) => 0xffff453a,
        Err(_) => 0xffffd60a,
    };
    let (fill, ink, _) = album_plate(tone, light, true);
    let (left, right) = (30, 10 + CARD_W - 20);
    let mut c = Scene::new(rect(10, 10, CARD_W, 1000));
    let (y, button) = match says {
        Ok(end) => {
            let ring = rect(left, 32, 72, 72);
            for key in [COUNT_TRACK, COUNT_RING] {
                c.centered(ring, Node::leaf(72, 72, Paint::Empty)?.keyed(key))?;
            }
            c.centered(ring, glyph(ui, '\u{e7e8}', 26., ink)?.keyed(COUNT_POWER))?;
            let x = left + 72 + 20;
            let title = ui.label(
                "All done. Shutting down in",
                13.,
                500,
                right - x,
                false,
                ink,
            )?;
            c.place(x, 38, title.keyed(1110))?;
            let secs = end.saturating_sub(now).div_ceil(1000);
            let secs = secs.min(glass_sys::when_done::COUNT / 1000);
            let text = format!("{}:{:02}", secs / 60, secs % 60);
            let big = ui.label(&text, 40., 300, right - x, false, ink)?;
            c.place(x, 56, big.keyed(1111))?;
            (120, "Cancel")
        }
        Err(line) => {
            let mut y = 30;
            for (i, line) in wrap(ui, line, right - left, 2, ink)?.iter().enumerate() {
                let n = ui.label(line, 14., 600, right - left, false, ink)?;
                c.place(left, y, n.keyed(1110 + i))?;
                y += 20;
            }
            let why = if line == crate::activities::UNFINISHED {
                "A download or copy was paused, failed or was cancelled."
            } else {
                "Everything is finished. Shut down yourself when you are ready."
            };
            let soft = quiet(ink, 180);
            for (i, line) in wrap(ui, why, right - left, 3, soft)?.iter().enumerate() {
                let n = ui.label(line, 12., 400, right - left, false, soft)?;
                c.place(left, y + 2, n.keyed(1114 + i))?;
                y += 17;
            }
            (y + 14, "OK")
        }
    };
    let r = rect(left - 10, y, right - left + 20, 44);
    let hit = wide_button(ui, &mut c, r, CLOCK_BUTTON, button, ink)?;
    Ok((card_plate(s, c, r.y + r.h + 22, fill, tone)?, vec![hit]))
}
/// Its ring runs out by itself on the compositor until `left` ms from now, and the symbol
/// breathes while the island may be alive.
pub(crate) fn count_down(
    host: &glass_ui::Host,
    left: u64,
    (alive, fps): (bool, u32),
    motion: glass_ui::Motion,
) -> Result<()> {
    let ring = |progress, argb, ms| glass_ui::Ring {
        progress,
        argb,
        width: 5.,
        ms,
        curve: glass_ui::Curve::Linear,
    };
    let share = (left as f32 / glass_sys::when_done::COUNT as f32).min(1.);
    host.ring(COUNT_TRACK, ring(1., 0x3a8e8e93, 0.), motion)?;
    host.ring(COUNT_RING, ring(share, 0xffff453a, 0.), motion)?;
    host.ring(COUNT_RING, ring(0., 0xffff453a, left as f32), motion)?;
    Ok(host.repeat(COUNT_POWER, glass_ui::Loop::Pulse, 0., fps, alive)?)
}
pub(super) fn pill(ui: &Ui, r: Rect, item: &Item, options: &Options, key: usize) -> Result<Node> {
    if r.w <= r.h {
        return bubble(ui, r, item, options, key);
    }
    paint(ui, r, item, options, key, false)
}
pub(super) fn bubble(ui: &Ui, r: Rect, item: &Item, options: &Options, key: usize) -> Result<Node> {
    paint(ui, r, item, options, key, true)
}
#[cfg(test)]
fn her(name: &str) -> Item {
    Item {
        kind: Kind::Friday,
        label: "Ask: web search".into(),
        color: 0x0a84ff,
        glyph: ' ',
        progress: None,
        paused: false,
        countdown: None,
        friday: crate::friday::fixture(name).map(|f| f.phase),
        dots: 0,
        socket: None,
        picture: None,
    }
}
/// Her pill draws at every width it can be cut to; Send and Keep local only where they fit.
#[test]
fn her_pill_draws_at_every_width() -> Result<()> {
    let ui = Ui::new_proof()?;
    let options = crate::Settings::default().live;
    let phases = ["", "_think", "_speak", "_answer", "_ask", "_down"];
    for name in phases.map(|p| format!("friday{p}")) {
        let item = her(&name);
        assert!(item.friday.is_some(), "{name}");
        for (w, h) in (40..=200).flat_map(|w| [(w, 22), (w, 32)]) {
            let n = pill(&ui, rect(300, 0, w, h), &item, &options, 139)
                .map_err(|e| format!("{name} {w}x{h}: {e}"))?;
            if name == "friday_ask" {
                let send = n.rect_of(base(139) + 15).is_some();
                assert_eq!(send, w >= ASK_MIN, "{w}x{h}");
            }
        }
    }
    Ok(())
}
/// Her wash is there in every phase, as wide as the pill, so it takes each new width with it.
#[test]
fn her_wash_is_as_wide_as_the_pill_in_every_phase() -> Result<()> {
    let ui = Ui::new_proof()?;
    let options = crate::Settings::default().live;
    for (name, w) in [("friday", 200), ("friday_think", 170)] {
        let n = pill(&ui, rect(300, 0, w, 32), &her(name), &options, 139)?;
        let wash = n.rect_of(base(139) + WASH).map(|r| r[2]);
        assert_eq!(wash, Some(w), "{name}");
    }
    Ok(())
}
/// The download tube is fully round: its liquid is cut to it (B100).
#[test]
fn the_download_tube_cuts_its_liquid_round() -> Result<()> {
    let ui = Ui::new_proof()?;
    for share in [None, Some(1.)] {
        let face = crate::activities::DownloadFace {
            big: "1%".into(),
            share,
            name: "a file".into(),
            line: "now".into(),
            done: false,
            flows: true,
        };
        let mut c = Scene::new(rect(10, 10, CARD_W, 1000));
        tube(&ui, &mut c, &face, (30, 10 + CARD_W - 20), INK)?;
        let tree = c.finish(Node::leaf(CARD_W + 20, 200, Paint::Empty)?)?;
        let host = ui.host(glass_ui::Kind::Bar, &tree, 200, false)?;
        assert!(host.layer(super::charge_card::FRAME)?.Clip().is_ok());
    }
    Ok(())
}
#[test]
fn readable_activity_text_at_full_tint() {
    let y = crate::config::luminance;
    for color in [
        0xffd60a, 0xff453a, 0x30d158, 0x0a84ff, 0x5e5ce6, 0xffffff, 0x000000,
    ] {
        for (light, ink) in [(false, 0xffffffff), (true, 0xff16181d)] {
            let fill = plate(light, color, 45);
            for g in [0, 25, 50, 75, 100] {
                for window in [0, 0xffffff] {
                    let seen = super::glass_edge(ink, fill, g, false, window);
                    assert!(seen >= 4.5, "{color:06x} {g} {window:06x}: {seen:.2}");
                }
            }
            // Reduce transparency: the plate itself, nearly opaque.
            let (a, b) = (y(fill) + 0.05, y(ink) + 0.05);
            assert!(a.max(b) / a.min(b) >= 4.5);
        }
    }
}
#[test]
fn long_text_wraps_then_ends_in_an_ellipsis() -> Result<()> {
    let ui = Ui::new()?;
    let text = "Here is a much longer reply that keeps going well past what five lines of \
                the card can hold, so the last line must end in an ellipsis rather than \
                spill out of the card or push the result rows off the bottom of the screen, \
                and it also has one unbroken-very-long-word-that-cannot-wrap-anywhere-at-all.";
    let lines = wrap(&ui, text, 300, 5, INK)?;
    assert_eq!(lines.len(), 5);
    let width = |t: &str| ui.label(t, 13., 400, 8192, false, INK).map(|n| n.size().0);
    for line in &lines[..4] {
        assert!(width(line)? <= 300, "{line}");
    }
    // The rest goes on the last line; its label trims it to the card.
    assert!(width(&lines[4])? > 300);
    assert!(ui.label(&lines[4], 13., 400, 300, false, INK)?.size().0 <= 300);
    assert!(wrap(&ui, "", 300, 5, INK)?.is_empty());
    Ok(())
}

#[test]
fn permission_choice_stays_inside_the_preview() -> Result<()> {
    use crate::friday::{Event, Friday};
    let ui = Ui::new_proof()?;
    let mut state = None;
    for e in [
        Event::Woke(1),
        Event::Preview(1, "Provider".into(), String::new()),
        Event::MayRemember(1),
        Event::Ask(1),
    ] {
        Friday::apply(&mut state, e);
    }
    let s = Settings::default();
    let mut deck = crate::activities::Deck::preview("friday_answer", 0);
    deck.friday_tap();
    let (answer, hits) = friday_card(&ui, &s, deck.friday_now().ok_or("answer missing")?, false)?;
    assert!(hits.iter().any(|(id, _)| *id == BUTTON + 7));
    let host = ui.host(glass_ui::Kind::Bar, &answer, 200, false)?;
    host.layer(BUTTON + 7)?;
    if let Some(dir) = std::env::var_os("GLASS_PICTURES") {
        glass_ui::diagnostics::png(
            &std::path::Path::new(&dir).join("answer-chat.png"),
            answer.size().0 * 2,
            answer.size().1 * 2,
            ui.offscreen(&answer, 200)?,
        )?;
    }
    deck.collapse_answer();
    assert!(!deck.friday_now().ok_or("handoff cleared session")?.open);
    let f = state.as_mut().expect("pending decision");
    for checked in [false, true] {
        f.remember = Some(checked);
        let (tree, hits) = friday_card(&ui, &s, f, true)?;
        let host = ui.host(glass_ui::Kind::Bar, &tree, 200, false)?;
        host.layer(BUTTON + 3)?;
        let (_, [x, y, w, h]) = hits.iter().find(|e| e.0 == BUTTON + 3).expect("choice");
        assert!(
            *x >= 22
                && x + w <= tree.size().0 - 22
                && y + h + 8 <= hits.iter().find(|e| e.0 == BUTTON).expect("decision").1[1]
        );
        if let Some(dir) = std::env::var_os("GLASS_PICTURES") {
            glass_ui::diagnostics::png(
                &std::path::Path::new(&dir).join(format!("permission-{checked}.png")),
                tree.size().0 * 2,
                tree.size().1 * 2,
                ui.offscreen(&tree, 200)?,
            )?;
        }
    }
    Ok(())
}

fn call_bars(icon: Rect) -> [Rect; 4] {
    // center_peak applies the same scale to every silent bar.
    std::array::from_fn(|i| rect(icon.x + i as u32 * 4, icon.y + (icon.h - 12) / 2, 3, 12))
}

#[test]
fn island_call_bars_rest_flat_at_double_scale() {
    let bars = call_bars(rect(0, 0, 16, 26));
    for bar in bars {
        assert_eq!((bar.y * 2, bar.h * 2), (14, 24));
    }
}

/// A digit more or less moves the pill's edge: the glow keeps its layers and pictures, and only
/// the lines between its ends change their length.
#[test]
fn the_glow_keeps_its_layers_at_every_width() -> Result<()> {
    let options = Options::default();
    assert!(options.glow > 0);
    let glow = |width| -> Result<Vec<(Option<usize>, u32)>> {
        let mut scene = Scene::new(rect(0, 0, 400, 48));
        halo(
            &mut scene,
            rect(20, 8, width, 32),
            Glow::of(0xff_8800),
            &options,
            139,
        )?;
        let parts = scene.children[0].2.children();
        Ok(parts.iter().map(|n| (n.key(), n.size().0)).collect())
    };
    let (small, wide) = (glow(120)?, glow(128)?);
    assert_eq!(small.len(), wide.len());
    for (a, b) in small.iter().zip(&wide) {
        assert_eq!(a.0, b.0);
        let line = a.0 >= Some(halo_key(139) + HALO_LINES);
        assert_eq!(b.1 - a.1, if line { 8 } else { 0 });
    }
    // The narrowest pill is a circle.
    for h in [25, 32] {
        let mut scene = Scene::new(rect(0, 0, 400, 48));
        halo(&mut scene, rect(20, 8, h, h), Glow::of(1), &options, 139)?;
        assert_eq!(scene.children.len(), 1);
    }
    Ok(())
}
/// The neck is round where it meets the pill and the bubble, narrow between them, and in the
/// colour it is given.
#[test]
fn the_join_is_a_film_that_thins_and_snaps() -> Result<()> {
    let pill = rect(20, 8, 60, 26);
    let mut scene = Scene::new(rect(0, 0, 400, 48));
    join(&mut scene, pill, crate::SIDE_GAP, Some(0xff20_4060))?;
    join(&mut scene, pill, crate::SIDE_GAP, None)?;
    let (_, _, frame) = &scene.children[0];
    assert_eq!(scene.children[1].2.size(), frame.size(), "it rides along");
    assert_eq!(
        frame.size(),
        (crate::SIDE_GAP + 2 * JOIN_IN, JOIN_H),
        "one picture wide"
    );
    let strip = &frame.children()[0];
    assert_eq!(strip.key(), Some(JOIN + 1));
    let Paint::Image { width, bgra, .. } = strip.paint() else {
        panic!("no picture");
    };
    let (w, one) = (*width as usize, *width as usize / FRAMES as usize);
    assert_eq!(one, 2 * frame.size().0 as usize);
    // Pixels of the middle column of the gap, one picture after the other.
    let tall = |picture: usize| {
        let gap =
            FILM_GAPS[0] + (FILM_GAPS[1] - FILM_GAPS[0]) * picture as f32 / (FRAMES - 1) as f32;
        let x = picture * one + (2. * (gap.max(0.) / 2. + JOIN_IN as f32)) as usize;
        (bgra.iter().skip(4 * x + 3).step_by(4 * w))
            .filter(|a| **a > 128)
            .count()
    };
    let heights: Vec<_> = (6..FRAMES as usize).map(tall).collect();
    assert!(
        heights.windows(2).all(|h| h[1] <= h[0]),
        "it only thins: {heights:?}"
    );
    assert!(tall(6) > 0, "joined: {heights:?}");
    assert_eq!(tall(19), 0);
    assert!(
        (bgra.as_chunks::<4>().0.iter().enumerate())
            .filter(|(i, _)| i % w / one == FRAMES as usize - 1)
            .all(|(_, p)| p[3] == 0),
        "the last picture is empty"
    );
    // Nothing inside the pill's round end, and never taller than the drop.
    assert_eq!(neck(0., 13., -2., 0.).0, 0.);
    assert_eq!(neck(-1., 13., 2., 12.).0, 0.);
    Ok(())
}
#[test]
fn a_new_glow_colour_comes_while_the_last_one_goes() {
    let blue = Glow::default().turned(Some(1), 0);
    assert!(blue.lit(0) && !blue.leaving(0) && !blue.leaving(1));
    assert_eq!(blue.turned(Some(1), 100), blue, "nothing changed");
    let amber = blue.turned(Some(2), 100);
    assert!(amber.lit(1) && amber.leaving(0));
    // Back at once: in its own place.
    assert!(amber.turned(Some(1), 150).lit(0));
    let gone = amber.turned(None, 200);
    assert!(gone.leaving(0) && gone.leaving(1) && gone.colour().is_none());
    // Faded out: no picture is kept.
    assert_eq!(gone.turned(None, 200 + GLOW_OUT).colours, [None; 2]);
}

/// Every button of the "Shut down when done" cards lies inside its glass and holds its words.
#[test]
fn the_shutdown_cards_fit() -> Result<()> {
    let ui = Ui::new_proof()?;
    let s = Settings::default();
    let mut deck = crate::activities::Deck::default();
    let copy = Some(glass_sys::live::Copying {
        jobs: 1,
        percent: Some(40),
    });
    let live = glass_sys::live::Snapshot {
        copy,
        ..Default::default()
    };
    deck.live(live, 0);
    let copying = |deck: &crate::activities::Deck| clock_card(&ui, &s, deck, Kind::Copy, 0);
    let off = copying(&deck)?;
    deck.when_toggle(0);
    let on = copying(&deck)?;
    let unfinished = Err(crate::activities::UNFINISHED);
    let refused = Err(crate::activities::REFUSED);
    for (name, (node, hits)) in [
        ("copy-off", off),
        ("copy-on", on),
        ("count", closing_card(&ui, &s, Ok(60_000), 18_000)?),
        ("unfinished", closing_card(&ui, &s, unfinished, 0)?),
        ("refused", closing_card(&ui, &s, refused, 0)?),
    ] {
        let (w, h) = node.size();
        for (id, [x, y, bw, bh]) in &hits {
            assert!(*x >= 18 && x + bw + 18 <= w, "{name} {id}");
            assert!(*y >= 28 && y + bh + 20 <= h, "{name} {id}");
        }
        if let Some(dir) = std::env::var_os("GLASS_PICTURES") {
            let path = std::path::Path::new(&dir).join(format!("card-{name}.png"));
            glass_ui::diagnostics::png(&path, w * 2, h * 2, ui.offscreen(&node, 200)?)?;
        }
    }
    Ok(())
}
