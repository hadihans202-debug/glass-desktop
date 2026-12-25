//! The battery log's graph: charge over real time on a 0 to 100 scale, the power mode in force as
//! a strip under it, and that strip's legend.
use super::*;
use crate::stats::{BatteryPoint, BatteryRun};
use glass_ui::{Appear, Node, Paint};
use std::time::SystemTime;

const H: u32 = 176;
const PLOT_H: u32 = 84;
const STRIP_H: u32 = 6;
/// Room for "100" left of the plot.
const GUTTER: u32 = 22;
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

/// A picture that cross-fades in place when its key changes.
fn picture(
    c: &mut Canvas,
    key: usize,
    [x, y, w, h]: [u32; 4],
    (width, height, bgra): (u32, u32, Vec<u8>),
) -> Result<()> {
    let bgra = bgra.into();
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
    c.text_mid(
        left,
        y + 8,
        right - left,
        20,
        &format!(
            "{}% → {}%{DOT}{}{DOT}{}",
            first.percent,
            last.percent,
            run_time(r),
            run_end_text(r.end)
        ),
        MENU_BOLD,
        t.text,
    )?;
    let (gx, gy) = (left + GUTTER, y + 33);
    let gw = right - gx;
    let level = |percent: f32| 1. + (PLOT_H as f32 - 2.) * (100. - percent) / 100.;
    let across = |f: f32| 1. + (gw as f32 - 2.) * f;
    for percent in [100u8, 50, 0] {
        let ly = gy + level(f32::from(percent)) as u32;
        c.rect(gx, ly, gw, 1, t.line, 0.)?;
        c.text_right(
            gx - 5,
            ly - 8,
            GUTTER,
            16,
            &percent.to_string(),
            TAG,
            t.muted,
        )?;
    }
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
    let plot = line_image(gw, PLOT_H, &line, charge, alpha(charge, 0x30), &[], 3);
    picture(c, own, [gx, gy, gw, PLOT_H], plot)?;
    let parts = stretches(r);
    let (slots, names) = legend(m, &t, &parts);
    let strip: Vec<(f32, f32, u32)> = parts
        .iter()
        .zip(&slots)
        .map(|(p, &i)| (across(p.0), across(p.1), names[i].1))
        .collect();
    let sy = gy + PLOT_H + 4;
    let bar = strip_image(gw, STRIP_H, &strip, 3);
    picture(c, own + 1, [gx, sy, gw, STRIP_H], bar)?;
    let ty = sy + STRIP_H + 4;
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
    Ok(y + H)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::tests::model;
    use std::error::Error;
    use std::sync::Arc;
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
}
