//! The halo is a separate, noninteractive sibling; it never changes the hit rectangle.
use super::*;
use crate::activities::{Item, Kind, Options};
/// A privacy dot at the island's edge (DIP).
const DOT: u32 = 6;
/// The room the island's privacy dots take after its words (lib.rs widens the island by it).
pub(crate) fn dots_room(dots: u8) -> u32 {
    dots.count_ones() * (DOT + 4) + u32::from(dots != 0) * 2
}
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
/// The glow of the pill that `key` draws: one layer at every width, so a changed word or digit
/// only swaps its picture and the glow stays lit.
pub(crate) fn halo_key(key: usize) -> usize {
    HALO + base(key)
}
pub(super) fn halo(
    scene: &mut Scene,
    r: Rect,
    item: &Item,
    options: &Options,
    key: usize,
) -> Result<()> {
    let reach = 8
        .min(r.x.saturating_sub(scene.bounds.x))
        .min(scene.bounds.end().saturating_sub(r.end()));
    let space = 8
        .min(r.y.saturating_sub(scene.bounds.y))
        .min((scene.bounds.y + scene.bounds.h).saturating_sub(r.y + r.h));
    if options.glow == 0 || space == 0 || reach == 0 {
        return Ok(());
    }
    let area = rect(r.x - reach, r.y - space, r.w + 2 * reach, r.h + 2 * space);
    // Sample an exterior-only capsule shadow at 2x. The native and proof renderers
    // consume the same premultiplied mask. Taper to zero inside tight bar margins.
    let width = 2 * area.w;
    let height = 2 * area.h;
    let glow = options.glow.min(28);
    let inputs = [
        1,
        item.color,
        area.w,
        area.h,
        r.w,
        r.h,
        glow | space << 8 | reach << 16,
    ];
    let bgra = cached(inputs, || {
        let mut bgra = Vec::with_capacity((width * height * 4) as usize);
        let strength = 0.46 * glow as f32 / 28.;
        for y in 0..height {
            let dy = (y as f32 + 0.5 - area.h as f32).abs() * 0.5;
            let taper = ((area.h as f32 * 0.5 - dy) / space as f32).clamp(0., 1.);
            for x in 0..width {
                let dx = ((x as f32 + 0.5 - area.w as f32).abs() * 0.5 - (r.w - r.h) as f32 * 0.5)
                    .max(0.);
                let distance = dx.hypot(dy) - r.h as f32 * 0.5;
                let alpha = if (0.0..8.).contains(&distance) {
                    (255. * strength * (-distance * distance / 16.).exp() * taper).round() as u32
                } else {
                    0
                };
                for shift in [0, 8, 16] {
                    bgra.push((((item.color >> shift) & 255) * alpha / 255) as u8);
                }
                bgra.push(alpha as u8);
            }
        }
        bgra
    });
    scene.place(
        area.x,
        area.y,
        Node::leaf(
            area.w,
            area.h,
            Paint::Image {
                width,
                height,
                bgra,
            },
        )?
        .keyed(halo_key(key)),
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
    let compact = mini
        || r.w < side + 36
        || (item.friday == Some(crate::friday::Phase::Down) && options.friday.down_dot);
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
        return c.steady(shell, id + INNER, PILL_INSET);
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
        Kind::Timer | Kind::Calendar | Kind::Download | Kind::Copy | Kind::Job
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
        let clock = matches!(item.kind, Kind::Timer | Kind::Calendar);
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
    // V1 NowBar.ShowPrivacy: the mic (orange) and camera (green) dots at the island's edge;
    // each pops in from 0.4 like the menu bar's own dots.
    // Only while the words still fit beside them (lib.rs widens the island by `dots_room`).
    let words = r.end().saturating_sub(icon.end() + 17);
    let room =
        if !compact && item.dots != 0 && measure_label(ui, item)? + dots_room(item.dots) <= words {
            dots_room(item.dots)
        } else {
            0
        };
    if room > 0 {
        let mut x = r.end() - 11;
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
        let x = icon.end() + 6;
        let area = rect(x, r.y, (r.end() - x - 11).saturating_sub(room), r.h);
        let text = word_label(ui, item, area.w, ink)?;
        c.centered(area, text.keyed(id + 3).leaving(WORDS_OUT))?;
    }
    c.steady(shell, id + INNER, PILL_INSET)
}
/// The island's words when their pill goes back to a smaller one: gone before its end reaches
/// them (the engine's own way out holds them for the pill to cut).
const WORDS_OUT: glass_ui::Appear = glass_ui::Appear {
    ms: 70.,
    curve: glass_ui::Curve::Out,
    ..glass_ui::Appear::EXIT
};
/// The island's words (a last-10-seconds countdown in large figures).
fn word_label(ui: &Ui, item: &Item, max: u32, ink: u32) -> Result<Node> {
    if matches!(item.countdown, Some(1..=10)) && !item.paused {
        Ok(ui.label(&item.label, 17., 600, max, true, ink)?)
    } else {
        label(ui, &item.label, true, max, ink)
    }
}
fn measure_label(ui: &Ui, item: &Item) -> Result<u32> {
    Ok(word_label(ui, item, 1000, 0xffffffff)?.size().0)
}
/// Her three turning rings (from the island's base), and their stroke (DIP).
pub(crate) const GYRO: [usize; 3] = [21, 25, 27];
pub(crate) const GYRO_W: f32 = 1.;
/// FRIDAY's parts. Ids from the island base: 1 ring (or [`GYRO`]), 2 mark, 3 words,
/// 5..=11 voice bars, 12 ripple, 13 orbit, 14 wash or amber dot, 15/16 Send,
/// 18/19 Keep local, 20 chevron. Loops start in animations.rs.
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
    if phase == Thinking && look.think_sweep && !compact {
        c.add(
            r,
            id + 14,
            (accent & 0xffffff) | 0x38000000,
            r.h as f32 / 2.,
        )?;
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
    if phase == Ask && !look.ask_card {
        // Keep local, then Send at the far end; Send is the one filled button.
        let h = r.h.saturating_sub(10).max(14);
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
fn wrap(ui: &Ui, text: &str, width: u32, lines: usize, ink: u32) -> Result<Vec<String>> {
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
    let b = rect(10, 10, CARD_W, y - 10);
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
    let bounds = rect(0, 0, CARD_W + 20, b.h + 20);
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
pub(crate) const SHELF_STEP: usize = 8;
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
        let end = if on { x.x - 28 } else { x.x };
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
            let more = rect(end, x.y, 24, 24);
            shelf_tools::more_button(ui, &mut g, &mut hits, (i, more), ink)?;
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
pub(super) fn pill(ui: &Ui, r: Rect, item: &Item, options: &Options, key: usize) -> Result<Node> {
    if r.w <= r.h {
        return bubble(ui, r, item, options, key);
    }
    paint(ui, r, item, options, key, false)
}
pub(super) fn bubble(ui: &Ui, r: Rect, item: &Item, options: &Options, key: usize) -> Result<Node> {
    paint(ui, r, item, options, key, true)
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

/// A digit more or less moves the pill's edge: the glow keeps its layer and stays lit.
#[test]
fn the_glow_keeps_its_layer_at_every_width() -> Result<()> {
    let options = Options::default();
    assert!(options.glow > 0);
    let item = Item {
        kind: crate::activities::Kind::Timer,
        label: String::new(),
        color: 0x00ff_8800,
        glyph: ' ',
        progress: None,
        paused: false,
        countdown: None,
        friday: None,
        dots: 0,
        socket: None,
    };
    let key = |width| -> Result<Option<usize>> {
        let mut scene = Scene::new(rect(0, 0, 400, 48));
        halo(&mut scene, rect(20, 8, width, 32), &item, &options, 139)?;
        Ok(scene.children.first().and_then(|c| c.2.key()))
    };
    assert_eq!(key(120)?, Some(halo_key(139)));
    assert_eq!(key(128)?, Some(halo_key(139)));
    Ok(())
}
