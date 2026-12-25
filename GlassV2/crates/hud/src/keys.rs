//! The little keyboard in the keyboard-light pill: a dark deck leaning back with three rows of
//! keys, and four pictures of only the lit keys, from the middle outward. The compositor fades
//! those four, so a new level costs one animation each and nothing per frame.
use glass_ui::{Appear, Host, Motion, Node, Paint};
use std::sync::LazyLock;
use windows::{Foundation::TimeSpan, core::Result, core::h};

pub const W: u32 = 118;
pub const H: u32 = 19;
/// The deck, then the lit keys of ring 0 (the middle) to 3 (the sides).
pub const KEYS: usize = 40;
pub const RINGS: usize = 4;
/// Pixels per DIP of the pictures: the owner's screen shows them one to one.
const PX: u32 = 2;
/// The deck's width at the back, as part of its width at the front (it leans back).
const BACK: f32 = 96. / 118.;
/// Top and height of each row (DIP), back to front, and its keys in tenths of the width.
type Row = (f32, f32, &'static [f32]);
const ROWS: [Row; 3] = [
    (1., 4., &[1.; 10]),
    (6., 5., &[1.4, 1., 1., 1., 1., 1., 1., 1., 1.6]),
    (12., 6., &[1., 1., 1.2, 3.6, 1.2, 1., 1.]),
];
const STEP_MS: f32 = 40.;
const GLOW_MS: f32 = 160.;
const FADE_MS: f32 = 150.;

/// How bright the lit keys are at Off, Low, Med and High (`value`: level / 3).
fn weight(value: f32) -> f32 {
    [0., 0.4, 0.7, 1.][(value * 3.).round().clamp(0., 3.) as usize]
}
/// Wait and length (ms) of one ring's glow; none = set at once.
fn timing(ring: usize, m: Motion) -> Option<(f32, f32)> {
    if m.instant || (!m.live && !m.fade) {
        None
    } else if m.fade {
        Some((0., FADE_MS))
    } else {
        Some((ring as f32 * STEP_MS / m.speed, GLOW_MS / m.speed))
    }
}
/// How much of the pixel at (x, y) DIP lies in a rounded box.
fn cover(x: f32, y: f32, [x0, y0, x1, y1]: [f32; 4], r: f32) -> f32 {
    let dx = (x0 + r - x).max(x - x1 + r).max(0.);
    let dy = (y0 + r - y).max(y - y1 + r).max(0.);
    ((r - dx.hypot(dy)) * PX as f32 + 0.5).clamp(0., 1.)
}
/// `ring: None` = the deck with every key dark, else only that ring's keys, white.
fn paint(ring: Option<usize>) -> Paint {
    let (w, h) = (W * PX, H * PX);
    let mut bgra = Vec::with_capacity((w * h * 4) as usize);
    for py in 0..h {
        let y = (py as f32 + 0.5) / PX as f32;
        let lean = BACK + (1. - BACK) * y / H as f32;
        let row = ROWS
            .iter()
            .find(|(top, tall, _)| (top - 0.5..top + tall + 0.5).contains(&y));
        for px in 0..w {
            // Straightened: every row is as wide as the deck's front edge.
            let mid = W as f32 / 2.;
            let x = ((px as f32 + 0.5) / PX as f32 - mid) / lean + mid;
            // Premultiplied grey-blue and alpha, over what is there.
            let mut out = [0f32; 4];
            let mut over = |rgb: [f32; 3], a: f32| {
                for (o, c) in out.iter_mut().zip([rgb[2], rgb[1], rgb[0], 255.]) {
                    *o = c * a + *o * (1. - a);
                }
            };
            if ring.is_none() {
                let lit = 1. - y / H as f32;
                over(
                    [20. + 14. * lit, 23. + 15. * lit, 30. + 18. * lit],
                    cover(x, y, [0., 0., W as f32, H as f32], 2.5),
                );
            }
            if let Some((top, tall, keys)) = row {
                let unit = (W as f32 - 4.) / 10.;
                let mut at = 0.;
                for wide in *keys {
                    let (x0, x1) = (2. + at * unit + 0.6, 2. + (at + wide) * unit - 0.6);
                    let off = (at + wide / 2. - 5.).abs() / 5.;
                    at += wide;
                    let own = ((off * RINGS as f32) as usize).min(RINGS - 1);
                    if ring.is_some_and(|r| r != own) {
                        continue;
                    }
                    // The key's front side below its top face: the drawn depth.
                    let side = cover(x, y, [x0, *top, x1, top + tall], 1.);
                    let face = cover(x, y, [x0, *top, x1, top + tall - 1.], 1.);
                    match ring {
                        None => {
                            over([10., 12., 16.], side);
                            over([62., 68., 80.], face);
                        }
                        Some(_) => {
                            over([255.; 3], side * 0.45);
                            over([255.; 3], face);
                        }
                    }
                }
            }
            bgra.extend(out.map(|c| c.round() as u8));
        }
    }
    Paint::Image {
        width: w,
        height: h,
        bgra: bgra.into(),
    }
}
/// The keyboard's five layers. `base` is added to every key inside the pill's row.
pub fn nodes(base: usize) -> Result<[Node; RINGS + 1]> {
    // Painted once: a held key would paint them 30 times a second.
    static PAINTS: LazyLock<[Paint; RINGS + 1]> =
        LazyLock::new(|| std::array::from_fn(|i| paint(i.checked_sub(1))));
    let layer = |i: usize| -> Result<Node> {
        Ok(Node::leaf(W, H, PAINTS[i].clone())?
            .keyed(KEYS + i + base)
            .entering(Appear::NONE))
    };
    Ok([layer(0)?, layer(1)?, layer(2)?, layer(3)?, layer(4)?])
}
/// The keys at `value` with no motion.
pub fn still(host: &Host, base: usize, value: f32) -> Result<()> {
    (1..=RINGS).try_for_each(|i| host.seed(KEYS + i + base, 1., weight(value)))
}
/// The keys go from the brightness on screen to `value`, the middle first.
pub fn glow(host: &Host, base: usize, value: f32, motion: Motion) -> Result<()> {
    for ring in 0..RINGS {
        let id = KEYS + 1 + ring + base;
        let Some((wait, ms)) = timing(ring, motion) else {
            host.seed(id, 1., weight(value))?;
            continue;
        };
        let layer = host.layer(id)?;
        let c = layer.Compositor()?;
        let a = c.CreateScalarKeyFrameAnimation()?;
        if wait > 0. {
            a.InsertExpressionKeyFrame(wait / (wait + ms), h!("this.StartingValue"))?;
        }
        a.InsertKeyFrame(1., weight(value))?;
        a.SetDuration(TimeSpan {
            Duration: ((wait + ms) * 1e4) as i64,
        })?;
        layer.StartAnimation(h!("Opacity"), &a)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        hud::{Hud, framed},
        logic::{Kind, Level},
        look::{Look, Settings},
    };
    use glass_ui::{Input, Preset, Ui, diagnostics::Observer};
    use std::time::{Duration, Instant};

    const LIVE: Motion = Motion {
        preset: Preset::Snappy,
        fade: false,
        live: true,
        instant: false,
        speed: 1.,
    };

    #[test]
    fn each_lit_key_belongs_to_one_ring_and_ring_0_is_the_middle() {
        let alpha = |ring| match paint(ring) {
            Paint::Image { bgra, .. } => bgra.iter().skip(3).step_by(4).copied().collect(),
            _ => vec![],
        };
        let rings: Vec<Vec<u8>> = (0..RINGS).map(|r| alpha(Some(r))).collect();
        for i in 0..(W * H * PX * PX) as usize {
            let lit = rings.iter().filter(|r| r[i] > 0).count();
            assert!(lit <= 1, "pixel {i} is in {lit} rings");
        }
        let far = |r: &Vec<u8>| {
            let row = (W * PX) as i32;
            let lit = r.iter().enumerate().filter(|(_, a)| **a > 200);
            let d: Vec<i32> = lit.map(|(i, _)| (i as i32 % row - row / 2).abs()).collect();
            d.iter().sum::<i32>() / d.len() as i32
        };
        assert!(rings.windows(2).all(|r| far(&r[0]) < far(&r[1])));
        let middle = (H * PX - 8) * W * PX + W * PX / 2;
        assert!(rings[0][middle as usize] == 255, "the space bar");
    }
    #[test]
    fn the_middle_goes_first_and_reduce_motion_still_fades() {
        assert_eq!([0., 1., 2., 3.].map(|l| weight(l / 3.)), [0., 0.4, 0.7, 1.]);
        let all = |m| [0, 1, 2, 3].map(|r| timing(r, m));
        assert_eq!(
            all(LIVE),
            [0., 40., 80., 120.].map(|wait| Some((wait, 160.)))
        );
        let reduced = Motion {
            fade: true,
            live: false,
            ..LIVE
        };
        assert_eq!(all(reduced), [Some((0., 150.)); 4]);
        let simple = Motion {
            live: false,
            ..LIVE
        };
        let off = Motion {
            instant: true,
            ..LIVE
        };
        assert_eq!([all(simple), all(off)], [[None; 4]; 2]);
    }

    /// The brightness of a middle key and of an outer one in the newest frame, for `ms`.
    fn watch(hud: &Hud, seen: &mut Observer, ms: u64) -> Result<Vec<[u8; 2]>> {
        let mut all = vec![];
        let start = Instant::now();
        while start.elapsed() < Duration::from_millis(ms) {
            Input::pump(&mut [])?;
            Input::wait(&hud.host, Duration::from_millis(4))?;
            seen.inspect_fixture(None, |w, h, px| {
                assert_eq!((w, h), (crate::hud::W, crate::hud::H));
                // The front row: the space bar, and an outer key.
                let at = |x: u32| px[((20 * w + 50 + x) * 4) as usize];
                all.push([at(59), at(7)]);
            })?;
        }
        Ok(all)
    }
    #[test]
    fn the_keys_light_from_the_middle_and_a_repeat_changes_nothing() -> Result<()> {
        let ui = Ui::new_proof()?;
        let look = Look::new(&Settings::default(), 0x182233);
        let mut hud = Hud::new(&ui, look)?;
        let level = |n: u32| Level {
            kind: Kind::Keyboard,
            value: n as f32 / 3.,
            flag: false,
        };
        // A hidden host in place of the real pill's window: only that one can be captured.
        let tree = framed(crate::hud::face(&ui, &look, level(0), None)?)?;
        hud.host = ui.host(glass_ui::Kind::Bar, &tree, 100, false)?;
        // first == false throughout: nothing is ever shown.
        hud.set(&ui, level(0), false, LIVE)?;
        let mut seen = Observer::proof(&hud.host)?;
        let dark = *watch(&hud, &mut seen, 400)?.last().expect("a frame");
        assert!(dark.iter().all(|&v| v < 110), "Off is dark keys: {dark:?}");
        hud.set(&ui, level(3), false, LIVE)?;
        let rise = watch(&hud, &mut seen, 600)?;
        assert!(
            rise.iter().any(|[m, s]| *m > s.saturating_add(40)),
            "{rise:?}"
        );
        assert!(
            rise.iter().all(|[m, s]| m.saturating_add(8) >= *s),
            "{rise:?}"
        );
        let full = *rise.last().expect("a frame");
        assert!(full.iter().all(|&v| v > 245), "High is all lit: {full:?}");
        hud.set(&ui, level(3), false, LIVE)?;
        for v in watch(&hud, &mut seen, 250)? {
            assert!(v.iter().all(|&v| v > 245), "a repeat dips: {v:?}");
        }
        // Switch off: no step in between.
        let off = Motion {
            instant: true,
            ..LIVE
        };
        hud.set(&ui, level(0), false, off)?;
        let end = *watch(&hud, &mut seen, 250)?.last().expect("a frame");
        assert_eq!(end, dark);
        Ok(())
    }
    /// Pictures and a fresh layer show the level itself, not every key lit.
    #[test]
    fn a_still_pill_shows_its_level() -> Result<()> {
        let ui = Ui::new_proof()?;
        let look = Look::new(&Settings::default(), 0x182233);
        for (n, lit) in [(0, 0.), (2, 0.7), (3, 1.)] {
            let level = Level {
                kind: Kind::Keyboard,
                value: n as f32 / 3.,
                flag: false,
            };
            let tree = crate::hud::face(&ui, &look, level, None)?;
            let host = ui.host(glass_ui::Kind::Bar, &tree, 100, false)?;
            crate::hud::Parts::new(&host, level)?;
            for i in 1..=RINGS {
                assert_eq!(host.layer(KEYS + i)?.Opacity()?, lit);
            }
        }
        Ok(())
    }
}
