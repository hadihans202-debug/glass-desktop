//! The CPU, memory and GPU pages: the last five minutes as a graph that moves on with every
//! sample, and their busiest apps with a share bar each.
use super::*;
use crate::stats::{Apps, Hog, LOAD_KEPT, Load};
use crate::ui::look::Slide;
use glass_ui::{Curve, Node, Paint};
use std::cell::RefCell;
use std::sync::Arc;

const H: u32 = 132;
const PLOT_H: u32 = 76;
/// The graph's own keys, past every page's, a block for each page.
const KEYS: usize = 99_500;
const NUMBER_W: u32 = 80;
/// Between samples further apart than this nothing is known: the line breaks.
const GAP_S: f32 = 30.;

/// The page's big number: it counts up like the ones on Home (`App::count_frame`).
pub fn number(m: &Model) -> String {
    let gpu = m.stats.gpu_load.last();
    let value = match m.view {
        View::Cpu => m.stats.load.last().and_then(|l| l.percent[0]),
        View::Mem => m.stats.memory.map(|r| r.value.load_pct),
        _ => gpu.and_then(|l| l.percent[0].or(l.percent[1])),
    };
    value.map_or("—".into(), |v| format!("{v}%"))
}
pub fn number_label(ui: &Ui, t: Theme, s: &str) -> Result<Node> {
    Ok(ui
        .label(s, METRIC.0, METRIC.1, NUMBER_W, true, t.text)?
        .fixed_width(NUMBER_W, glass_ui::Align::Start)?)
}
/// What stands beside it.
fn words(m: &Model) -> String {
    let measuring = || "Measuring for a second".to_owned();
    match m.view {
        View::Cpu => match (m.stats.cpu_temp_c, m.stats.load.last()) {
            (_, None) => measuring(),
            (Some(t), _) => format!("{}°C", t.value),
            _ => "Last 5 minutes".into(),
        },
        View::Mem => m.stats.memory.map_or_else(measuring, |r| {
            let gb = |b: u64| b as f64 / 1_073_741_824.;
            let used = r.value.total_bytes.saturating_sub(r.value.avail_bytes);
            // (Windows keeps a little of what is built in.)
            format!(
                "{:.1} of {:.0} GB",
                gb(used),
                gb(r.value.total_bytes).ceil()
            )
        }),
        _ => {
            let Some(l) = m.stats.gpu_load.last() else {
                return measuring();
            };
            let apps = m.stats.apps.as_ref().and_then(|a| a.value.gpu.as_ref());
            let held: u64 = apps.map_or(0, |list| list.iter().map(|h| h.bytes).sum());
            match (l.percent, m.status.gpu()) {
                (_, core::ECO) => format!("Radeon{DOT}RTX off"),
                ([None, _], _) => format!("Radeon{DOT}RTX asleep"),
                ([Some(_), radeon], _) => {
                    let mut s = "RTX 4070".to_owned();
                    if held > 0 {
                        s.push_str(&format!("{DOT}{}", size(held)));
                    }
                    if let Some(r) = radeon {
                        s.push_str(&format!("{DOT}Radeon {r}%"));
                    }
                    s
                }
            }
        }
    }
}

/// One line of the graph, by real time: the newest sample at the right edge. A place that is no
/// number breaks the line (a pause, or a chip that was off).
fn line(samples: &[Load], which: usize, w: u32) -> Vec<(f32, f32)> {
    let Some(newest) = samples.last().map(|l| l.at) else {
        return Vec::new();
    };
    let per_second = (w as f32 - 2.) / LOAD_KEPT.as_secs_f32();
    let mut out: Vec<(f32, f32)> = Vec::new();
    let mut before = None;
    for l in samples {
        let Some(p) = l.percent[which] else {
            before = None;
            continue;
        };
        let x = 1. + (w as f32 - 2.) - newest.duration_since(l.at).as_secs_f32() * per_second;
        let y = battery_graph::level(PLOT_H, f32::from(p.min(100)));
        if before.is_none_or(|b| l.at.duration_since(b).as_secs_f32() > GAP_S) {
            out.push((f32::NAN, f32::NAN));
            // One sample alone is still a dot.
            out.push((x - 1.5, y));
        }
        out.push((x, y));
        before = Some(l.at);
    }
    out
}

/// A drawn plot: its page, its newest sample, its size and colours, and the picture.
type Drawn = (
    (View, std::time::Instant, u32, [u32; 2]),
    (u32, u32, Arc<[u8]>),
);
thread_local! {
    /// A page draws again for a hover or a new row; the plot only for a new sample.
    static PLOT: RefCell<Option<Drawn>> = const { RefCell::new(None) };
}
fn plot(v: View, samples: &[Load], w: u32, inks: [u32; 2]) -> (u32, u32, Arc<[u8]>) {
    let draw = |which: usize| {
        let points = line(samples, which, w);
        line_image(
            w,
            PLOT_H,
            &points,
            inks[which],
            alpha(inks[which], 0x30),
            &[],
            3,
        )
    };
    let both = || {
        let (pw, ph, mut px) = draw(usize::from(v == View::Mem));
        if v == View::Gpu {
            // The built-in chip's line lies under the RTX's.
            let (_, _, mut under) = draw(1);
            for (a, b) in under
                .as_chunks_mut::<4>()
                .0
                .iter_mut()
                .zip(px.as_chunks::<4>().0)
            {
                let through = 255 - u32::from(b[3]);
                for (a, b) in a.iter_mut().zip(b) {
                    *a = (u32::from(*b) + (u32::from(*a) * through + 127) / 255).min(255) as u8;
                }
            }
            px = under;
        }
        (pw, ph, Arc::from(px))
    };
    let Some(newest) = samples.last().map(|l| l.at) else {
        return both();
    };
    let key = (v, newest, w, inks);
    PLOT.with_borrow_mut(|kept| match kept {
        Some((k, picture)) if *k == key => picture.clone(),
        _ => {
            let picture = both();
            *kept = Some((key, picture.clone()));
            picture
        }
    })
}

/// The card with the number and the graph. Returns its bottom.
pub(super) fn live_graph(c: &mut Canvas, m: &Model, y: u32) -> Result<u32> {
    let t = c.t;
    let (left, right) = (PAD + 14, PAD + INNER - 14);
    let page = match m.view {
        View::Cpu => 0,
        View::Mem => 1,
        _ => 2,
    };
    let keep = c.keys_from(KEYS + 40 * page);
    c.rect(PAD, y, INNER, H, t.card, 14.)?;
    let k = c.key();
    let now = number(m);
    let shown = match &m.more.count {
        Some((p, from)) => crate::extras::count_text(&from[0], &now, *p),
        None => now,
    };
    c.put(k, left, y + 5, number_label(c.ui, t, &shown)?);
    c.marks.counts.push(k);
    let room = right - left - NUMBER_W - 8;
    c.text_right(right, y + 8, room, 28, &words(m), ROW_DESC, t.muted)?;
    let (gx, gy) = (left + battery_graph::GUTTER, y + 44);
    let gw = right - gx;
    battery_graph::grid(c, [gx, gy, gw, PLOT_H])?;
    let samples = if m.view == View::Gpu {
        &m.stats.gpu_load
    } else {
        &m.stats.load
    };
    let inks = [
        t.ink(GREEN),
        if m.view == View::Gpu {
            alpha(t.text, 0x80)
        } else {
            t.ink(GREEN)
        },
    ];
    let (width, height, bgra) = plot(m.view, samples, gw, inks);
    let (clip, own) = (c.key(), c.key());
    let picture = Node::leaf(
        gw,
        PLOT_H,
        Paint::Image {
            width,
            height,
            bgra,
        },
    )?;
    // A round corner is what cuts the picture while it slides in.
    let cut = Node::leaf(
        gw,
        PLOT_H,
        Paint::Rect {
            argb: 0,
            radius: 3.,
            border: None,
        },
    )?
    .with_children(vec![(0, 0, picture.keyed(own))])?
    .continuous(true);
    c.put(clip, gx, gy, cut);
    c.marks.slide = samples.last().map(|l| Slide {
        key: own,
        newest: l.at,
        per_second: (gw as f32 - 2.) / LOAD_KEPT.as_secs_f32(),
        width: gw,
    });
    c.keys_from(keep);
    Ok(y + H)
}
/// A new sample: the graph comes in from the right by the time that went by, then rests.
pub(super) fn slide(
    host: &glass_ui::Host,
    old: &Frame,
    new: &Frame,
    motion: glass_ui::Motion,
) -> Result<()> {
    let (Some(was), Some(now)) = (&old.marks.slide, &new.marks.slide) else {
        return Ok(());
    };
    // (With reduce motion the line is just there: a fade of nearly the same picture blinks.)
    if was.key != now.key || was.newest >= now.newest || motion.fade || !motion.live {
        return Ok(());
    }
    let step = now.newest.duration_since(was.newest).as_secs_f32() * now.per_second;
    let from = (step.min(now.width as f32) * host.scale()).round();
    host.ease(now.key, "Offset.X", from, 0., Curve::Out, motion)?;
    host.ease(now.key, "Offset.X", 0., 350., Curve::Out, motion)?;
    Ok(())
}

/// The apps a page lists (its rows, and whose icons are read). While its order is `held` only the
/// numbers change: an app that is gone stays, with none, and a new one comes last.
pub fn listed(apps: &Apps, v: View, held: &[Hog]) -> Vec<Hog> {
    let on_rtx = || apps.gpu.iter().flatten();
    // (All the page knows of, and what it lists of that.)
    let (known, now): (Vec<&Hog>, Vec<&Hog>) = match v {
        View::Cpu | View::Mem => {
            let all = if v == View::Cpu {
                &apps.cpu
            } else {
                &apps.memory
            };
            let known: Vec<_> = all.iter().filter(|h| h.endable()).collect();
            (known.clone(), known.into_iter().take(8).collect())
        }
        View::Gpu => {
            let mut list: Vec<&Hog> = apps.gpu_busy.iter().take(8).collect();
            let more = on_rtx().filter(|h| !apps.gpu_busy.iter().any(|b| b.name == h.name));
            list.extend(more.take(4));
            (apps.gpu_busy.iter().chain(on_rtx()).collect(), list)
        }
        _ => return Vec::new(),
    };
    let kept = held.iter().map(|h| {
        let seen = known.iter().find(|k| k.name == h.name);
        seen.map_or_else(
            || Hog {
                cpu: 0.,
                bytes: 0,
                ..h.clone()
            },
            |k| (*k).clone(),
        )
    });
    let new = now.iter().filter(|n| held.iter().all(|h| h.name != n.name));
    let cap = if v == View::Gpu { 12 } else { 8 };
    kept.chain(new.map(|n| (*n).clone())).take(cap).collect()
}
/// Their rows: the same app keeps its row, wherever it stands in the list now.
pub(super) fn app_rows(m: &Model, apps: &Apps, v: View) -> Vec<Row> {
    let total = m.stats.memory.map_or(0, |r| r.value.total_bytes);
    let row = |h: &Hog| {
        let rtx = apps.gpu.iter().flatten().find(|g| g.name == h.name);
        let (says, share) = match v {
            View::Cpu => (
                format!("{}% of the CPU", h.cpu.round().max(1.)),
                h.cpu as f32 / 100.,
            ),
            View::Mem => (
                format!("{} of memory", size(h.bytes)),
                h.bytes as f32 / total.max(1) as f32,
            ),
            _ => {
                let busy = apps.gpu_busy.iter().find(|b| b.name == h.name);
                let load = busy.map_or(0., |b| b.cpu.round());
                let load_says = busy.map(|_| format!("{}% of the GPU", load.max(1.)));
                let keeps = rtx.map(|g| {
                    // (With the load before it, the long words take a second line.)
                    let used = match busy {
                        Some(_) => size(g.bytes),
                        None => format!("uses {} of its memory", size(g.bytes)),
                    };
                    format!("Keeps the RTX awake{DOT}{used}")
                });
                let says: Vec<_> = load_says.into_iter().chain(keeps).collect();
                (says.join(DOT), load as f32 / 100.)
            }
        };
        let gone = match v {
            View::Cpu => h.cpu == 0.,
            View::Mem => h.bytes == 0,
            _ => says.is_empty(),
        };
        // V1: a click ends it (after asking).
        let ends = !gone && (v != View::Gpu || (h.endable() && rtx.is_none()));
        let says = if gone {
            "Quiet now".into()
        } else if ends {
            format!("{says}{DOT}click to end it")
        } else {
            says
        };
        let mut r = super::row(APP, h.label.clone(), says);
        r.act = ends.then(|| Act::EndAsk(h.name.clone()));
        r.key = Some(crate::ui::pages2::app_key(&m.more.v2, &h.name));
        r.icon = m.more.v2.app_icons.get(&h.name.to_lowercase()).cloned();
        r.share = Some(share.clamp(0., 1.));
        r
    };
    let list = listed(apps, v, &m.more.v2.held_live);
    list.iter().map(row).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::tests::model;
    use std::error::Error;
    use std::time::{Duration, Instant};
    type R = std::result::Result<(), Box<dyn Error>>;

    fn loads(at: &[(u64, Option<u8>)]) -> Vec<Load> {
        let start = Instant::now();
        at.iter()
            .map(|(s, p)| Load {
                at: start + Duration::from_secs(*s),
                percent: [*p, Some(10)],
            })
            .collect()
    }

    #[test]
    fn the_line_goes_by_real_time_and_breaks_where_nothing_is_known() {
        assert!(line(&[], 0, 302).is_empty());
        let one = line(&loads(&[(0, Some(50))]), 0, 302);
        assert_eq!(one.len(), 3, "a dot: {one:?}");
        assert_eq!(one[2], (301., 38.));
        // One DIP a second here; 40 s without a sample, and the chip off for one.
        let l = line(
            &loads(&[
                (0, Some(0)),
                (2, Some(100)),
                (42, Some(0)),
                (44, None),
                (46, Some(0)),
            ]),
            0,
            302,
        );
        let x: Vec<_> = l.iter().map(|p| p.0).collect();
        assert_eq!(l.iter().filter(|p| p.0.is_nan()).count(), 3);
        assert_eq!((x[2], x[3], x[6], x[9]), (255., 257., 297., 301.));
        assert_eq!((l[2].1, l[3].1), (75., 1.));
        // Nothing is painted in the gap.
        let ink = 0xffff_ffff;
        let (pw, _, px) = line_image(302, PLOT_H, &l, ink, ink, &[], 1);
        let inked = |x: u32| (0..PLOT_H).any(|y| px[((y * pw + x) * 4 + 3) as usize] > 0);
        assert!(inked(256) && inked(301) && !inked(275), "gap");
    }

    fn page_model(v: View) -> Model {
        let mut m = model(false);
        m.view = v;
        let hog = |name: &str, cpu, mb: u64| Hog {
            name: name.into(),
            label: name.into(),
            cpu,
            bytes: mb << 20,
            closable: true,
            ..m.stats.apps.as_ref().expect("apps").value.cpu[0].clone()
        };
        let apps = Apps {
            cpu: vec![
                hog("chrome", 31., 900),
                hog("Code", 7., 700),
                hog("Discord", 2., 300),
            ],
            memory: vec![hog("chrome", 31., 6000), hog("Code", 7., 700)],
            gpu: Some(vec![hog("Code", 0., 420)]),
            gpu_busy: vec![hog("chrome", 44., 0), hog("Code", 12., 420)],
            ..Default::default()
        };
        m.stats.apps.as_mut().expect("apps").value = Arc::new(apps);
        let wave = |i: u64| (40. + 30. * (i as f32 / 7.).sin()) as u8;
        let all: Vec<_> = (0..120)
            .map(|i| (i * 2, (i % 50 > 3).then(|| wave(i))))
            .collect();
        m.stats.load = Arc::new(loads(&all));
        m.stats.gpu_load = m.stats.load.clone();
        m
    }

    /// The same app keeps its row and its bar when the order changes, and everything fits.
    #[test]
    fn rows_stay_with_their_app() -> R {
        let ui = Ui::new_proof()?;
        for v in [View::Cpu, View::Mem, View::Gpu] {
            let mut m = page_model(v);
            let draw = |m: &Model| render(&ui, Theme::new(false), m, None, 0);
            let a = draw(&m)?;
            assert!(
                a.cut.is_empty() && a.outside.is_empty(),
                "{v:?} {:?} {:?}",
                a.cut,
                a.outside
            );
            assert!(a.marks.slide.is_some() && a.marks.counts.len() == 1);
            let at =
                |f: &Frame, name: &str| f.find(&Act::EndAsk(name.into())).map(|h| (h.id, h.r[1]));
            let before = at(&a, "chrome").ok_or("chrome")?;
            let mut apps = (*m.stats.apps.as_ref().ok_or("apps")?.value).clone();
            apps.cpu.reverse();
            apps.memory.reverse();
            apps.gpu_busy.reverse();
            m.stats.apps.as_mut().ok_or("apps")?.value = Arc::new(apps);
            let b = draw(&m)?;
            let after = at(&b, "chrome").ok_or("chrome")?;
            assert!(after.0 == before.0 && after.1 > before.1, "{v:?}");
            let bars = |f: &Frame| {
                let mut k: Vec<_> = f.marks.glides.iter().map(|g| g.0).collect();
                k.sort_unstable();
                k
            };
            assert_eq!(bars(&a), bars(&b));
            // Before the first sample, and with nothing measured yet.
            m.stats.load = Default::default();
            m.stats.gpu_load = Default::default();
            m.stats.apps = None;
            m.stats.memory = None;
            let none = draw(&m)?;
            assert!(none.marks.slide.is_none() && none.cut.is_empty());
            assert_eq!(
                (number(&m).as_str(), words(&m).as_str()),
                ("—", "Measuring for a second")
            );
        }
        Ok(())
    }

    /// Live, a new sample put another app under a pointer at rest, and the click asked about it.
    #[test]
    fn the_busiest_apps_keep_their_place_under_the_pointer() -> R {
        let ui = Ui::new_proof()?;
        for v in [View::Cpu, View::Mem, View::Gpu] {
            let mut m = page_model(v);
            m.max_h = 870;
            let draw = |m: &Model| render(&ui, Theme::new(false), m, None, m.max_h);
            let mut apps = (*m.stats.apps.as_ref().ok_or("apps")?.value).clone();
            // One that ends, on every page.
            let ends = Hog {
                name: "ends".into(),
                label: "Ends".into(),
                cpu: 1.,
                bytes: 90 << 20,
                ..apps.cpu[0].clone()
            };
            for l in [&mut apps.cpu, &mut apps.memory, &mut apps.gpu_busy] {
                l.push(ends.clone());
            }
            m.stats.apps.as_mut().ok_or("apps")?.value = Arc::new(apps.clone());
            let held = listed(&apps, v, &[]);
            m.more.v2.held_live = held.clone();
            let a = draw(&m)?;
            for l in [&mut apps.cpu, &mut apps.memory, &mut apps.gpu_busy] {
                l.retain(|h| h.name != "ends");
                l.reverse();
                l.iter_mut().for_each(|h| h.cpu += 2.);
                let newer = Hog {
                    name: "newer".into(),
                    label: "Newer".into(),
                    cpu: 80.,
                    bytes: 9000 << 20,
                    ..l[0].clone()
                };
                l.insert(0, newer);
            }
            m.stats.apps.as_mut().ok_or("apps")?.value = Arc::new(apps.clone());
            let b = draw(&m)?;
            assert!(
                b.cut.is_empty() && b.outside.is_empty(),
                "{v:?} {:?}",
                b.cut
            );
            let key = |name: &str| crate::ui::pages2::app_key(&m.more.v2, name);
            let at = |f: &Frame, name: &str| {
                let own = key(name)..key(name) + 64;
                let row = f.marks.rows.iter().filter(|r| own.contains(&r.0)).min();
                row.map(|r| (r.0, r.1 + f.card[1]))
            };
            let rows = app_rows(&m, &apps, v);
            assert_eq!(rows.len(), held.len() + 1, "{v:?}");
            for (h, r) in held.iter().zip(&rows) {
                assert!(at(&a, &h.name).is_some(), "{v:?} {}", h.name);
                assert_eq!(r.title, h.label, "{v:?}");
                let gone = h.name == "ends";
                assert_eq!(r.desc == "Quiet now", gone, "{v:?} {}", r.desc);
                assert!(!gone || r.act.is_none(), "nothing to end");
                assert_eq!(at(&a, &h.name), at(&b, &h.name), "{v:?} {}", h.name);
                if v == View::Cpu && !gone {
                    let now = format!("{:.0}% of", h.cpu + 2.);
                    assert!(r.desc.starts_with(&now), "its new number: {}", r.desc);
                }
            }
            assert!(b.find(&Act::EndAsk("ends".into())).is_none());
            assert_eq!(rows[held.len()].title, "Newer", "a new one comes last");
            // The pointer is gone: the busiest first again.
            m.more.v2.held_live.clear();
            assert_eq!(app_rows(&m, &apps, v)[0].title, "Newer");
        }
        Ok(())
    }

    /// Live, the header, the back arrow and the X moved with every app that came or went.
    #[test]
    fn the_card_keeps_its_height_whatever_runs() -> R {
        let ui = Ui::new_proof()?;
        for v in [View::Cpu, View::Mem, View::Gpu] {
            let mut m = page_model(v);
            m.max_h = 870;
            let app = m.stats.apps.as_ref().ok_or("apps")?.value.cpu[0].clone();
            let measured = m.stats.apps.clone();
            let mut see = |n: usize| {
                let list = |from: usize, n: usize| -> Vec<Hog> {
                    let named = (from..from + n).map(|i| Hog {
                        name: format!("app{i}"),
                        label: format!("App {i}"),
                        ..app.clone()
                    });
                    named.collect()
                };
                m.stats.apps = measured.clone().filter(|_| n > 0);
                if let Some(a) = &mut m.stats.apps {
                    a.value = Arc::new(Apps {
                        cpu: list(0, n),
                        memory: list(0, n),
                        gpu: Some(list(8, n.saturating_sub(8))),
                        gpu_busy: list(0, n.min(8)),
                        ..Default::default()
                    });
                }
                render(&ui, Theme::new(false), &m, None, m.max_h)
            };
            let first = see(0)?;
            let back = |f: &Frame| f.find(&Act::Back).map(|h| h.r);
            assert!(back(&first).is_some());
            for n in [1, 3, 8, 12] {
                let f = see(n)?;
                assert_eq!((f.card, back(&f)), (first.card, back(&first)), "{v:?} {n}");
                assert!(f.cut.is_empty(), "{v:?} {n}: {:?}", f.cut);
            }
            if v == View::Gpu {
                let f = see(12)?;
                let (_, vp, rows) = f.scroll.ok_or("a band")?;
                let [vp, rows] = [vp, rows].map(|k| f.tree.rect_of(k).map_or(0, |r| r[3]));
                assert!(rows > vp, "the rest scrolls: {rows} in {vp}");
            }
        }
        Ok(())
    }

    #[test]
    fn the_gpu_page_says_which_chip_the_number_is_of() {
        let mut m = page_model(View::Gpu);
        let mut say = |rtx, gpu: i32| {
            m.status.reading.as_mut().expect("reading").gpu = gpu;
            let mut l = loads(&[(0, rtx)]);
            l[0].percent[1] = Some(9);
            m.stats.gpu_load = Arc::new(l);
            (number(&m), words(&m))
        };
        let is = |a: &str, b: &str| (a.to_owned(), b.to_owned());
        assert_eq!(say(None, core::ECO), is("9%", "Radeon · RTX off"));
        assert_eq!(say(None, core::STANDARD), is("9%", "Radeon · RTX asleep"));
        let awake = "RTX 4070 · 420 MB · Radeon 9%";
        assert_eq!(say(Some(61), core::STANDARD), is("61%", awake));
    }

    /// Writes the three pages to `target/modepicker-live/` to look at, at 100 and 200 %.
    #[test]
    fn pictures_of_the_three_pages() -> R {
        let ui = Ui::new()?;
        let dir =
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/modepicker-live");
        std::fs::create_dir_all(&dir)?;
        for (v, name) in [(View::Cpu, "cpu"), (View::Mem, "mem"), (View::Gpu, "gpu")] {
            for light in [false, true] {
                let m = page_model(v);
                let f = render(&ui, Theme::new(light), &m, None, 0)?;
                let mode = if light { "light" } else { "dark" };
                crate::ui::tests::shoot_screen(&ui, &dir, &format!("{name}-{mode}"), &f, light)?;
            }
        }
        // The battery log with the bead on its line.
        let mut m = model(false);
        m.view = View::Session;
        m.touch_at = Some(0.55);
        for light in [false, true] {
            let f = render(&ui, Theme::new(light), &m, None, 0)?;
            let mode = if light { "light" } else { "dark" };
            crate::ui::tests::shoot_screen(&ui, &dir, &format!("bead-{mode}"), &f, light)?;
        }
        // The lid light's page while the strip fills up.
        m.view = View::Lid;
        m.more.lid.host = Some(crate::lid::Host {
            present: true,
            base: Some(crate::lid::Look::new(12)),
            ..Default::default()
        });
        (m.more.lid.now, m.more.lid.level) = (Some(crate::lid::Moment::Timing as usize), Some(18));
        let f = render(&ui, Theme::new(false), &m, None, 0)?;
        crate::ui::tests::shoot_screen(&ui, &dir, "lid-dark", &f, false)
    }
}
