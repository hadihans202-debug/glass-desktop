//! The battery log's graph: charge over real time on a 0 to 100 scale, the power mode in force as
//! a strip under it, and that strip's legend.
use super::*;
use crate::stats::{BatteryPoint, BatteryRun};
use crate::ui::look::Touch;
use glass_ui::{Appear, Curve, Node, Paint};
use std::sync::Arc;
use std::time::SystemTime;

const H: u32 = 176;
const PLOT_H: u32 = 84;
const STRIP_H: u32 = 6;
/// Room for "100" left of the plot.
pub(super) const GUTTER: u32 = 22;
const LEGEND: usize = 5;
/// A legend chip's dot and gap, and the space to the next chip.
const DOT_W: u32 = 9;
const CHIP_GAP: u32 = 10;
/// Runs the log can hold (`stats::RUNS_KEPT`): each has its own picture keys, so picking another
/// run cross-fades.
const RUNS: usize = 8;

/// The charge axis: seconds from the unplug to the last time it was seen on battery.
fn axis(r: &BatteryRun) -> Option<(SystemTime, f32)> {
    let (first, last) = (r.points.first()?.when, r.points.last()?.when);
    let range = r.seen.max(last).duration_since(first).unwrap_or_default();
    Some((first, range.as_secs_f32().max(1.)))
}
fn place(p: &BatteryPoint, (first, range): (SystemTime, f32)) -> f32 {
    p.when
        .duration_since(first)
        .map_or(0., |d| d.as_secs_f32() / range)
        .min(1.)
}

/// The modes over the run as (from, to, mode), 0 to 1 of the graph's time, end to end. A point
/// without a known mode (-1: read before G-Helper was) changes nothing.
// shortcut: after 288 points the oldest are dropped, so the first stretch may show the unplug
// mode too long; keep mode changes when dropping if that ever shows.
fn stretches(r: &BatteryRun) -> Vec<(f32, f32, i32)> {
    let Some(axis) = axis(r) else {
        return Vec::new();
    };
    let mut out: Vec<(f32, f32, i32)> = Vec::new();
    for p in r.points.iter().filter(|p| p.mode >= 0) {
        match out.last_mut() {
            Some(l) if l.2 == p.mode => {}
            Some(l) => {
                let at = place(p, axis);
                l.1 = at;
                out.push((at, 1., p.mode));
            }
            None => out.push((0., 1., p.mode)),
        }
    }
    out
}

/// The slot of each stretch in the legend, and the legend's names and colours, in first-seen
/// order. More modes than slots share the last one.
// shortcut: custom G-Helper modes share the fallback red, give them own colours if the owner adds one.
fn legend(m: &Model, t: &Theme, parts: &[(f32, f32, i32)]) -> (Vec<usize>, Vec<(String, u32)>) {
    let mut names: Vec<(String, u32)> = Vec::new();
    let mut slots = Vec::new();
    for p in parts {
        // Battery runs: named as on battery.
        let name = m.title_on(p.2, false);
        let i = names.iter().position(|n| n.0 == name).unwrap_or_else(|| {
            let accent = mode_look(&m.status.name(p.2)).0;
            names.push((name, shade(t, accent, names.len())));
            names.len() - 1
        });
        slots.push(i.min(LEGEND - 1));
    }
    if names.len() > LEGEND {
        let more = names.len() - LEGEND + 1;
        names.truncate(LEGEND);
        names[LEGEND - 1].0 = format!("{more} more");
    }
    (slots, names)
}
/// A mode's colour; with "Colourful icons" off, steps of the text colour by legend order.
fn shade(t: &Theme, accent: u32, i: usize) -> u32 {
    if t.hue(accent) == t.text {
        alpha(t.text, [0xff, 0xc0, 0x90, 0x68, 0x50][i.min(LEGEND - 1)])
    } else {
        t.ink(accent)
    }
}

/// The legend's names cut (all at the same length) until every chip fits in `room`, with each
/// chip's x.
fn chips(
    names: &[(String, u32)],
    room: u32,
    width: impl Fn(&str) -> Result<u32>,
) -> Result<Vec<(u32, String)>> {
    let longest = names.iter().map(|n| n.0.chars().count()).max().unwrap_or(0);
    let mut out = Vec::new();
    for n in (1..=longest).rev() {
        out.clear();
        let mut x = 0;
        for (name, _) in names {
            let name = fit(name, n);
            let w = width(&name)?;
            out.push((x, name));
            x += DOT_W + w + CHIP_GAP;
        }
        if x <= room + CHIP_GAP {
            break;
        }
    }
    Ok(out)
}

/// Coloured stretches in one bar with round outer ends, 1 DIP apart, as premultiplied BGRA at `ss`
/// pixels per DIP. `parts` are DIP inside `w`, end to end.
fn strip_image(w: u32, h: u32, parts: &[(f32, f32, u32)], ss: u32) -> (u32, u32, Vec<u8>) {
    let (pw, ph, s) = (w * ss, h * ss, ss as f32);
    let mut px = vec![0u8; (pw * ph * 4) as usize];
    let (Some(first), Some(last)) = (parts.first(), parts.last()) else {
        return (pw, ph, px);
    };
    let (left, right) = (first.0 * s, last.1 * s);
    let r = (ph as f32 / 2.).min((right - left) / 2.);
    for (i, &(from, to, argb)) in parts.iter().enumerate() {
        // The gap never eats a short stretch.
        let gap = if i + 1 < parts.len() {
            1f32.min((to - from) / 2.)
        } else {
            0.
        };
        let (from, to) = (from * s, (to - gap) * s);
        for x in from.max(0.) as u32..(to.ceil() as u32).min(pw) {
            let fx = x as f32;
            let across = (to.min(fx + 1.) - from.max(fx)).clamp(0., 1.);
            for y in 0..ph {
                let (cx, cy) = (fx + 0.5, y as f32 + 0.5);
                let dx = cx - cx.clamp(left + r, (right - r).max(left + r));
                let dy = cy - cy.clamp(r, (ph as f32 - r).max(r));
                let round = (r + 0.5 - (dx * dx + dy * dy).sqrt()).clamp(0., 1.);
                let a = (argb >> 24) as f32 / 255. * across * round;
                let at = ((y * pw + x) * 4) as usize;
                // Neighbours can share a pixel column: they add up.
                for (ch, shift) in [(0, 0), (1, 8), (2, 16)] {
                    let v = ((argb >> shift) & 255) as f32 * a;
                    px[at + ch] = px[at + ch].saturating_add(v.round() as u8);
                }
                px[at + 3] = px[at + 3].saturating_add((a * 255.).round() as u8);
            }
        }
    }
    (pw, ph, px)
}

/// The graphed run's words, a block of keys per run.
const WORDS: usize = 96_000;

/// A picture that cross-fades in place when its key changes.
fn picture(
    c: &mut Canvas,
    key: usize,
    [x, y, w, h]: [u32; 4],
    (width, height, bgra): (u32, u32, std::sync::Arc<[u8]>),
) -> Result<()> {
    let n = Node::leaf(
        w,
        h,
        Paint::Image {
            width,
            height,
            bgra,
        },
    )?
    .entering(Appear {
        scale: 1.,
        ..Appear::ENTER
    })
    .leaving(Appear {
        scale: 1.,
        ..Appear::EXIT
    });
    c.put(key, x, y, n);
    c.marks.fades.push(key);
    Ok(())
}

/// How far down a plot `h` high this many percent are.
pub(super) fn level(h: u32, percent: f32) -> f32 {
    1. + (h as f32 - 2.) * (100. - percent) / 100.
}
/// The lines at 100, 50 and 0 behind a plot, and their numbers in the gutter beside it.
pub(super) fn grid(c: &mut Canvas, [x, y, w, h]: [u32; 4]) -> Result<()> {
    let t = c.t;
    for percent in [100u8, 50, 0] {
        let ly = y + level(h, f32::from(percent)) as u32;
        c.rect(x, ly, w, 1, t.line, 0.)?;
        let says = percent.to_string();
        c.text_right(x - 5, ly - 8, GUTTER, 16, &says, TAG, t.muted)?;
    }
    Ok(())
}

/// The graphed run. Returns its bottom. Always takes the same number of keys, whatever the run
/// holds, so the rows under it stay put.
pub(super) fn session_graph(c: &mut Canvas, m: &Model, y: u32) -> Result<u32> {
    let t = c.t;
    let Some((index, r)) = m.run() else {
        return Ok(y);
    };
    let (Some(first), Some(last), Some(axis)) = (r.points.first(), r.points.last(), axis(r)) else {
        return Ok(y);
    };
    let left = PAD + 14;
    let right = PAD + INNER - 14;
    c.rect(PAD, y, INNER, H, t.card, 14.)?;
    let (gx, gy) = (left + GUTTER, y + 33);
    let gw = right - gx;
    let level = |percent: f32| level(PLOT_H, percent);
    let across = |f: f32| 1. + (gw as f32 - 2.) * f;
    grid(c, [gx, gy, gw, PLOT_H])?;
    let pictures = c.key();
    for _ in 1..2 * RUNS {
        c.key();
    }
    let own = pictures + 2 * (index % RUNS);
    let mut line: Vec<(f32, f32)> = r
        .points
        .iter()
        .map(|p| (across(place(p, axis)), level(f32::from(p.percent))))
        .collect();
    // Flat to the last time it was seen on battery.
    if r.seen > last.when || line.len() == 1 {
        line.push((across(1.), level(f32::from(last.percent))));
    }
    let charge = t.ink(GREEN);
    let (pw, ph, plot) = line_image(gw, PLOT_H, &line, charge, alpha(charge, 0x30), &[], SS);
    let plot: Arc<[u8]> = plot.into();
    picture(c, own, [gx, gy, gw, PLOT_H], (pw, ph, plot.clone()))?;
    let touch = Touch {
        hit: TOUCH + 30,
        left: gx,
        size: [gw, PLOT_H],
        plot: (pw, plot),
    };
    let shown = match m.touch_at {
        Some(f) => Some(touched(c.ui, t, r, &touch, f)?),
        None => None,
    };
    let parts = stretches(r);
    let (slots, names) = legend(m, &t, &parts);
    let strip: Vec<(f32, f32, u32)> = parts
        .iter()
        .zip(&slots)
        .map(|(p, &i)| (across(p.0), across(p.1), names[i].1))
        .collect();
    let sy = gy + PLOT_H + 4;
    let (bw, bh, bar) = strip_image(gw, STRIP_H, &strip, SS);
    picture(c, own + 1, [gx, sy, gw, STRIP_H], (bw, bh, bar.into()))?;
    let ty = sy + STRIP_H + 4;
    // Its words leave as one and another run's come in as one.
    let words = WORDS + 64 * (index % RUNS);
    let next = c.keys_from(words);
    let line = format!(
        "{}% → {}%{DOT}{}{DOT}{}",
        first.percent,
        last.percent,
        run_time(r),
        run_end_text(r.end)
    );
    // Its place among the keys stays taken while the graph is read.
    let sum = c.key();
    match &shown {
        None => {
            let n = c.label(&line, MENU_BOLD, right - left, t.text)?;
            c.put(sum, left, y + 8 + 20u32.saturating_sub(n.size().1) / 2, n);
            c.word(sum);
        }
        Some(s) => {
            let n = s.says.clone();
            c.put(SAYS, left, y + 8 + 20u32.saturating_sub(n.size().1) / 2, n);
            c.word(SAYS);
            // Each mode's name fades in and out as itself, in the mode's own colour.
            if let Some(slot) = parts.iter().position(|p| Some(p.2) == s.mode) {
                let (name, ink) = &names[slots[slot]];
                let name = fit(name, 20);
                c.text_right(
                    right,
                    y + 8,
                    right - left - SAYS_W - 8,
                    20,
                    &name,
                    MENU_BOLD,
                    *ink,
                )?;
                c.word(MODE_NAME + slots[slot]);
            }
        }
    }
    c.text_mid(gx, ty, gw / 2, 16, &day_time(first.when), TAG, t.muted)?;
    let until = match r.end {
        None => "Now".into(),
        Some(_) => day_time(r.seen),
    };
    c.text_right(right, ty, gw / 2, 16, &until, TAG, t.muted)?;
    let ly = ty + 18;
    let laid = chips(&names, right - left, |s| Ok(c.measure(s, TAG)?.0))?;
    let mut laid = laid.iter().zip(&names);
    for _ in 0..LEGEND {
        let (x, name, colour) = laid
            .next()
            .map_or((0, "", 0), |((x, name), n)| (*x, name.as_str(), n.1));
        c.rect(left + x, ly + 5, 6, 6, colour, 3.)?;
        c.text_mid(left + x + DOT_W, ly, right - left, 16, name, TAG, t.muted)?;
    }
    c.group(words, [PAD, y, INNER, H])?;
    c.word(words);
    // The bead and its stem, in one box that is always there: they move inside it.
    let mut parts = Vec::new();
    if let Some(s) = shown {
        let still = Appear {
            ms: 150.,
            scale: 1.,
            curve: Curve::Out,
            ..Appear::ENTER
        };
        let gone = Appear {
            ms: 120.,
            scale: 1.,
            curve: Curve::Leave,
            ..Appear::EXIT
        };
        let part = |n: Node, key, scale| {
            n.keyed(key)
                .entering(Appear { scale, ..still })
                .leaving(gone)
        };
        parts.push((s.at[0] + BEAD_W / 2, BEAD_W / 2, part(s.stem, STEM, 1.)));
        parts.push((s.at[0], s.at[1], part(s.bead, BEAD, 0.6)));
    }
    let over = Node::leaf(gw + BEAD_W, PLOT_H + BEAD_W, Paint::Empty)?.with_children(parts)?;
    c.put(TOUCH, gx - BEAD_W / 2, gy - BEAD_W / 2, over);
    let area = [gx, gy, gw, PLOT_H + 4 + STRIP_H];
    c.hit(touch.hit, area, Act::GraphTouch, &line, Role::Button)?;
    c.marks.touch = Some(touch);
    c.keys_from(next);
    Ok(y + H)
}

/// What the log knows somewhere along a run.
#[derive(Debug, PartialEq)]
struct Reading {
    when: SystemTime,
    /// Between two points as the line is drawn, so number and line agree.
    percent: f32,
    mode: Option<i32>,
}
fn reading_at(r: &BatteryRun, f: f32) -> Option<Reading> {
    let axis = axis(r)?;
    let f = f.clamp(0., 1.);
    let percent = |p: &BatteryPoint| f32::from(p.percent);
    let next = r.points.iter().position(|p| place(p, axis) >= f);
    let percent = match next {
        None => percent(r.points.last()?),
        Some(0) => percent(&r.points[0]),
        Some(i) => {
            let (a, b) = (&r.points[i - 1], &r.points[i]);
            let (from, to) = (place(a, axis), place(b, axis));
            let part = if to > from {
                (f - from) / (to - from)
            } else {
                1.
            };
            percent(a) + (percent(b) - percent(a)) * part
        }
    };
    Some(Reading {
        when: axis.0 + Duration::from_secs_f32(axis.1 * f),
        percent,
        mode: mode_at(r, f),
    })
}
/// The power mode in force there, as the strip shows it.
pub fn mode_at(r: &BatteryRun, f: f32) -> Option<i32> {
    Some(stretches(r).iter().rfind(|s| s.0 <= f)?.2)
}

/// The keys of what follows the pointer, past every page's: the box, its parts, the words, a
/// block for the modes' names, the target.
const TOUCH: usize = 99_300;
pub const STEM: usize = TOUCH + 1;
pub const BEAD: usize = TOUCH + 2;
/// (After the words' own block, so they ride in it.)
pub const SAYS: usize = TOUCH + 3;
const MODE_NAME: usize = TOUCH + 8;
pub const BEAD_W: u32 = 20;
const SAYS_W: u32 = 140;
/// Picture pixels per DIP.
const SS: u32 = 3;

/// The bead and the words for one place along the graph.
pub struct Touched {
    /// The bead's place in its box, whole DIP as layout has it.
    pub at: [u32; 2],
    pub stem: Node,
    pub bead: Node,
    pub says: Node,
    mode: Option<i32>,
}
impl Touch {
    /// How far along the graph a pointer at `x` (content coordinates) is.
    pub fn along(&self, x: f32) -> f32 {
        ((x - self.left as f32 - 1.) / (self.size[0] as f32 - 2.)).clamp(0., 1.)
    }
}
pub fn touched(ui: &Ui, t: Theme, r: &BatteryRun, touch: &Touch, f: f32) -> Result<Touched> {
    let Some(read) = reading_at(r, f) else {
        return Err("a run without points".into());
    };
    let [w, h] = touch.size;
    let x = (1. + (w as f32 - 2.) * f).round() as u32;
    let y = level(h, read.percent).round() as u32;
    let says = format!(
        "{}{DOT}{}%",
        crate::ui::clock_time(read.when),
        read.percent.round()
    );
    let image = |w: u32, h: u32, bgra: Vec<u8>| {
        Node::leaf(
            w,
            h,
            Paint::Image {
                width: w * SS,
                height: h * SS,
                bgra: bgra.into(),
            },
        )
    };
    Ok(Touched {
        at: [x, y],
        stem: image(1, h + 4, stem(h + 4, y + BEAD_W / 2, t.text))?,
        bead: image(BEAD_W, BEAD_W, bead(&touch.plot, [x, y]))?,
        says: ui
            .label(&says, MENU_BOLD.0, MENU_BOLD.1, SAYS_W, true, t.text)?
            .fixed_width(SAYS_W, glass_ui::Align::Start)?,
        mode: read.mode,
    })
}
/// The thin line from the bead's foot (`from`) down to the mode strip.
fn stem(h: u32, from: u32, ink: u32) -> Vec<u8> {
    let [b, g, r, _] = ink.to_le_bytes();
    let a = 0x70u32;
    let on = [b, g, r, 255].map(|c| (u32::from(c) * a / 255) as u8);
    let row = |y| if y >= from * SS { on } else { [0; 4] };
    (0..h * SS)
        .flat_map(|y| [row(y); SS as usize])
        .flatten()
        .collect()
}
/// A clear glass bead over the plot at `at`: the line behind it 1.5 times as big in the middle
/// and bent back to its own size at the edge, a bright rim, and light from above.
fn bead((pw, plot): &(u32, Arc<[u8]>), at: [u32; 2]) -> Vec<u8> {
    let side = BEAD_W * SS;
    let r = side as f32 / 2.;
    let plot = plot.as_chunks::<4>().0;
    let pixel = |x: i32, y: i32| -> [f32; 4] {
        let i =
            (x >= 0 && x < *pw as i32 && y >= 0).then(|| y as usize * *pw as usize + x as usize);
        i.and_then(|i| plot.get(i))
            .map_or([0.; 4], |p| p.map(f32::from))
    };
    let sample = |x: f32, y: f32| -> [f32; 4] {
        let (x, y) = (x - 0.5, y - 0.5);
        let (ix, iy) = (x.floor(), y.floor());
        let (fx, fy) = (x - ix, y - iy);
        let (ix, iy) = (ix as i32, iy as i32);
        let row = |y| {
            let (a, b) = (pixel(ix, y), pixel(ix + 1, y));
            std::array::from_fn::<f32, 4, _>(|c| a[c] + (b[c] - a[c]) * fx)
        };
        let (a, b) = (row(iy), row(iy + 1));
        std::array::from_fn(|c| a[c] + (b[c] - a[c]) * fy)
    };
    let mut out = Vec::with_capacity((side * side * 4) as usize);
    for py in 0..side {
        for px in 0..side {
            let (dx, dy) = (px as f32 + 0.5 - r, py as f32 + 0.5 - r);
            let far = dx.hypot(dy) / r;
            let inside = ((1. - far) * r + 0.5).clamp(0., 1.);
            let look = 1. - (1. - 1. / 1.5) * (1. - far.min(1.).powi(4));
            let [x, y] = [(at[0], dx), (at[1], dy)].map(|(at, d)| (at * SS) as f32 + d * look);
            let mut p = sample(x, y);
            // White light: the rim, brightest towards the top left, a glint above, a faint body.
            let rim = (1. - (1. - far).abs() * r / 2.5).clamp(0., 1.);
            let lit = 0.45 + 0.4 * (-(dx + dy) / (r * 1.5)).clamp(-1., 1.);
            let glint =
                (1. - (dx / (r * 0.62)).powi(2) - ((dy + r * 0.55) / (r * 0.28)).powi(2)).max(0.);
            let light = (0.10 + rim * lit + 0.35 * glint).min(1.);
            for c in &mut p {
                *c = (*c * (1. - light) + 255. * light) * inside;
            }
            out.extend(p.map(|c| c.round() as u8));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::tests::model;
    use std::error::Error;
    type R = std::result::Result<(), Box<dyn Error>>;

    /// A run with one point a minute in these modes, last seen a minute after the last one.
    fn run(modes: &[i32]) -> BatteryRun {
        let start = SystemTime::now() - Duration::from_secs(7200);
        let at = |i: usize| start + Duration::from_secs(60 * i as u64);
        BatteryRun {
            points: (0..modes.len())
                .map(|i| BatteryPoint {
                    when: at(i),
                    percent: 90 - i as u8,
                    mode: modes[i],
                })
                .collect(),
            seen: at(modes.len()),
            asleep: Duration::ZERO,
            end: Some(RunEnd::Plugged),
        }
    }

    #[test]
    fn battery_strip_follows_mode_changes() {
        assert_eq!(
            stretches(&run(&[2, 2, 0, 2])),
            [(0., 0.5, 2), (0.5, 0.75, 0), (0.75, 1., 2)]
        );
        // Just unplugged: one point, nothing after it yet, still a full strip.
        let mut one = run(&[2]);
        one.seen = one.points[0].when;
        assert_eq!(stretches(&one), [(0., 1., 2)]);
        // Points read before G-Helper was are no mode of their own.
        assert_eq!(stretches(&run(&[-1, 2, -1, 2])), [(0., 1., 2)]);
        assert!(stretches(&run(&[-1])).is_empty());
        assert!(stretches(&run(&[])).is_empty());
    }

    #[test]
    fn strip_paints_every_stretch() {
        let (a, b) = (0xffff0000, 0xff0000ff);
        let (w, h, px) = strip_image(20, 6, &[(1., 10., a), (10., 10.5, b), (10.5, 19., a)], 3);
        assert_eq!((w, h), (60, 18));
        let at = |x: u32, y: u32| px.as_chunks::<4>().0[(y * w + x) as usize];
        assert_eq!(at(15, 9), [0, 0, 255, 255]);
        assert_eq!(at(28, 9)[3], 0, "the gap");
        assert!(at(30, 9)[0] > 0, "a half DIP stretch still shows");
        assert_eq!(at(3, 0)[3], 0, "round outer end");
        assert_eq!(at(1, 9)[3], 0, "the line's inset");
        assert!(strip_image(20, 6, &[], 3).2.iter().all(|b| *b == 0));
    }

    /// Five long names fit in the card, and every colour in the strip has its chip.
    #[test]
    fn legend_fits_and_names_every_colour() -> R {
        let ui = Ui::new()?;
        let c = Canvas::new(&ui, Theme::new(false), None, 0);
        let long: Vec<(String, u32)> = (1..=5)
            .map(|i| (format!("{i} My very own silent studio mode"), i))
            .collect();
        let room = INNER - 28;
        let width = |s: &str| Ok(c.measure(s, TAG)?.0);
        let laid = chips(&long, room, width)?;
        assert_eq!(laid.len(), 5);
        for (x, name) in &laid {
            assert!(x + DOT_W + width(name)? <= room, "{name} at {x}");
            assert!(name.chars().count() > 4, "{name}: still readable");
        }
        let m = model(false);
        let parts: Vec<_> = [0, 1, 2, 11, 12, 13, 14, 2]
            .iter()
            .map(|&i| (0., 1., i))
            .collect();
        let (slots, names) = legend(&m, &c.t, &parts);
        assert!(names.len() <= LEGEND && slots.iter().all(|&i| i < names.len()));
        let names: Vec<String> = [
            "Silent",
            "Turbo",
            "Work",
            "Max Battery",
            "Gaming on battery",
        ]
        .map(String::from)
        .into();
        let known: Vec<(String, u32)> = names.iter().map(|n| (n.clone(), 0)).collect();
        for ((_, shown), name) in chips(&known, room, width)?.iter().zip(&names) {
            assert_eq!(shown, name, "the known names are never cut");
        }
        Ok(())
    }

    /// Whatever the run holds, the rows under the graph keep their keys, and nothing is cut.
    #[test]
    fn picking_a_run_keeps_the_rows() -> R {
        let ui = Ui::new()?;
        let mut m = model(false);
        m.view = View::Session;
        m.stats.runs = Arc::new(vec![run(&[2]), run(&[0, 1, 2, 0, 11, 12]), run(&[-1])]);
        let mut ids = Vec::new();
        for light in [false, true] {
            for pick in 0..3 {
                m.run_pick = Some(pick);
                let f = render(&ui, Theme::new(light), &m, None, 0)?;
                assert!(f.cut.is_empty(), "{:?}", f.cut);
                assert!(f.outside.is_empty(), "{:?}", f.outside);
                ids.push(f.find(&Act::PickRun(0)).ok_or("row")?.id);
            }
        }
        assert!(ids.iter().all(|i| *i == ids[0]), "{ids:?}");
        Ok(())
    }

    #[test]
    fn the_words_and_the_line_agree() {
        let mut r = run(&[2, 2, 0, -1, 2]);
        let at = |r: &BatteryRun, f| reading_at(r, f).expect("points");
        let start = r.points[0].when;
        assert_eq!(
            at(&r, 0.),
            Reading {
                when: start,
                percent: 90.,
                mode: Some(2)
            }
        );
        // Five minutes, a point each minute, the last one flat.
        let mid = at(&r, 0.5);
        assert_eq!(
            (mid.when, mid.percent, mid.mode),
            (start + Duration::from_secs(150), 87.5, Some(0))
        );
        assert_eq!(at(&r, 0.7).mode, Some(0), "an unknown mode changes nothing");
        assert_eq!(
            (at(&r, 0.8).mode, at(&r, 1.).percent, at(&r, 9.).percent),
            (Some(2), 86., 86.)
        );
        r.points.truncate(1);
        r.seen = start;
        assert_eq!(at(&r, 0.6).percent, 90.);
        assert_eq!(at(&run(&[-1]), 0.5).mode, None);
        assert_eq!(reading_at(&run(&[]), 0.5), None);
    }

    /// The bead lies on the line, its words change in place at one size, and reading the graph
    /// moves nothing else on the page.
    #[test]
    fn a_bead_follows_the_line_and_the_rows_stay() -> R {
        let ui = Ui::new_proof()?;
        let mut m = model(false);
        m.view = View::Session;
        m.stats.runs = Arc::new(vec![run(&[2, 2, 0, 0, 11])]);
        let rest = render(&ui, Theme::new(false), &m, None, 0)?;
        let touch = rest.marks.touch.clone().ok_or("no graph")?;
        assert!(find(&rest.tree, BEAD).is_none() && find(&rest.tree, SAYS).is_none());
        let [w, h] = touch.size;
        assert_eq!(touch.along(0.), 0.);
        assert_eq!(touch.along((touch.left + w) as f32), 1.);
        let r = &m.stats.runs[0].clone();
        let mut size = None;
        for f in [0., 0.3, 0.55, 1.] {
            let s = touched(&ui, Theme::new(false), r, &touch, f)?;
            // On the line: the plot is inked where the bead's middle is.
            let i = (s.at[1].min(h - 1) * SS * touch.plot.0 + s.at[0].min(w - 1) * SS) as usize;
            assert!(touch.plot.1[i * 4 + 3] > 200, "{f}: {:?}", s.at);
            assert_eq!(*size.get_or_insert(s.says.size()), s.says.size());
            m.touch_at = Some(f);
            let shown = render(&ui, Theme::new(false), &m, None, 0)?;
            assert!(find(&shown.tree, BEAD).is_some() && find(&shown.tree, STEM).is_some());
            assert!(
                shown.cut.is_empty() && shown.outside.is_empty(),
                "{:?}",
                shown.cut
            );
            let hits = |f: &Frame| -> Vec<_> { f.hits.iter().map(|h| (h.id, h.r)).collect() };
            assert_eq!(hits(&shown), hits(&rest));
        }
        // Moving along one mode is a paint of the parts; the host takes them at their size.
        let mut host = ui.host(
            glass_ui::Kind::Popup,
            &render(&ui, Theme::new(false), &m, None, 0)?.tree,
            100,
            true,
        )?;
        let s = touched(&ui, Theme::new(true), r, &touch, 0.4)?;
        host.replace(SAYS, s.says)?;
        host.replace(BEAD, s.bead)?;
        host.replace(STEM, s.stem)?;
        Ok(())
    }
    fn find(n: &Node, key: usize) -> Option<&Node> {
        if n.key() == Some(key) {
            return Some(n);
        }
        n.children().iter().find_map(|c| find(c, key))
    }
}
