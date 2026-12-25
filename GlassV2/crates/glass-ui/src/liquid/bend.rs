//! V1's rounded-box refraction. The input is a packed BGRA sample (GDI's unused fourth
//! byte is ignored). Output is the same plate, opaque, its rim bent: the whole of it is blurred
//! and drawn, so the rim and the middle are one picture.
/// The picture is bent at most this deep (DIPs) ...
const BAND: f32 = 28.;
/// ... on a plate whose short side is `short` DIPs: a label's or a card's words start some 10 to
/// 20 DIPs in, so a small plate's rim is narrow and only a big one gets the whole band.
/// A very small one (a name label) takes a quarter of its short side, or the rim is all there is
/// of it and reads as dirt.
pub(super) fn band(short: f32) -> f32 {
    (10. + 0.07 * short).min(0.25 * short).min(BAND)
}
/// ... and bends over this much of it: what is left is as good as flat.
pub(super) const REACH: f32 = 0.875;
/// The largest shift towards the inside, per reach. Times the profile's end slope (2.5) it stays
/// under 1, so nothing folds and a letter at the outline never becomes a needle.
pub(super) const NORMAL: f32 = 0.24;
/// The largest pull along an edge, per reach and in DIPs. It only shears, so it cannot fold, and
/// it is what bows a line that crosses the edge.
pub(super) const ALONG: (f32, f32) = (0.64, 11.);
/// ... and per length of that edge: at its middle the pull also magnifies, so a short edge (the
/// end of a pill) takes less.
pub(super) const ALONG_EDGE: f32 = 0.18;

/// The lens of one plate, in samples.
#[derive(Clone, Copy)]
struct Lens {
    w: f32,
    h: f32,
    /// The lens turns its corners no tighter than its own depth: one smooth depth, no axis to
    /// choose inside the bend, so no crease on a corner's diagonal.
    turn: f32,
    band: f32,
    reach: f32,
    normal: f32,
    /// Across the width (top and bottom edges), and across the height (sides).
    along: [f32; 2],
}
fn fourth(x: f32, y: f32) -> f32 {
    (x.powi(4) + y.powi(4)).sqrt().sqrt()
}
impl Lens {
    fn new(w: f32, h: f32, radius: f32, dip: f32) -> Self {
        let half = w.min(h) * 0.5;
        let radius = radius.clamp(0., half);
        let band = (band(w.min(h) / dip) * dip).min(half);
        let reach = band * REACH;
        Self {
            w,
            h,
            turn: radius.max(reach),
            band,
            reach,
            normal: NORMAL * reach,
            along: [w, h].map(|side| (ALONG.0 * reach).min(ALONG.1 * dip).min(ALONG_EDGE * side)),
        }
    }
    /// For a pixel `dx`, `dy` in from the nearest sides: how far inward along each axis it
    /// looks. `None`: it stays where it is.
    fn at(&self, dx: f32, dy: f32) -> Option<[f32; 2]> {
        let (qx, qy) = (self.turn - dx, self.turn - dy);
        // `flat`: 1 on a top or bottom edge, -1 on a side, 0 on a corner's diagonal.
        let (depth, flat) = if qx > 0. && qy > 0. {
            let (a, b) = (qx * qx * qx, qy * qy * qy);
            let (a, b) = (a * a, b * b);
            (self.turn - fourth(qx, qy), (b - a) / (b + a))
        } else {
            (dx.min(dy), if dx < dy { -1. } else { 1. })
        };
        if depth >= self.band {
            return None;
        }
        // The profile: flat at the inner end, ever steeper towards the outline, like the rounded
        // edge of a lens. Past the outline (a corner tighter than the lens) it goes on straight.
        let e = (1. - depth / self.reach).max(0.);
        let c = e.min(1.);
        let bend = c * c * (1. + c) * 0.5 + 2.5 * (e - c);
        // The full pull belongs to the axis that runs along the nearest edge.
        let (x, y) = (flat.max(0.), (-flat).max(0.));
        let dome = |t: f32| t * (3. - t * t) * 0.5;
        let u = dome(1. - 2. * dx / self.w) * (self.normal + (self.along[0] - self.normal) * x * x);
        let v = dome(1. - 2. * dy / self.h) * (self.normal + (self.along[1] - self.normal) * y * y);
        Some([u * bend, v * bend])
    }
}

pub(super) fn bend(pixels: &mut [u8], width: usize, height: usize, radius: f32, dip: f32) {
    if width.checked_mul(height).and_then(|n| n.checked_mul(4)) != Some(pixels.len())
        || width < 2
        || height < 2
        || !radius.is_finite()
        || !dip.is_finite()
        || dip <= 0.
    {
        pixels.fill(0);
        return;
    }
    let lens = Lens::new(width as f32, height as f32, radius, dip);
    pixels.iter_mut().skip(3).step_by(4).for_each(|a| *a = 255);
    let (band, turn) = (lens.band, lens.turn);
    // Walk from the outside inward along both axes. Every bilinear tap
    // is either this pixel or still untouched. No second sample buffer.
    let mid_x = (width - 1) / 2;
    let mid_y = (height - 1) / 2;
    for j in 0..height {
        // Top and bottom in turn: the middle row of an odd height, which both read, is last.
        let y = if j % 2 == 0 {
            j / 2
        } else {
            height - 1 - j / 2
        };
        let dy = y.min(height - 1 - y) as f32 + 0.5;
        // Between the band and the corner tangent only the two corners can contribute.
        let margin = if dy < band {
            width.div_ceil(2)
        } else if dy < turn {
            turn.ceil() as usize
        } else {
            band.ceil() as usize
        };
        for i in 0..margin.min(width.div_ceil(2)) {
            for x in [i, width - 1 - i] {
                let dst = (y * width + x) * 4;
                let dx = i as f32 + 0.5;
                if let Some([u, v]) = lens.at(dx, dy) {
                    let sx = if x <= mid_x { 1isize } else { -1 };
                    let sy = if y <= mid_y { 1isize } else { -1 };
                    let u = u.min((mid_x - i) as f32);
                    let v = v.min((mid_y - y.min(height - 1 - y)) as f32);
                    let ax = x.saturating_add_signed(sx * u as isize);
                    let ay = y.saturating_add_signed(sy * v as isize);
                    let bx = ax.saturating_add_signed(sx * (u.fract() > 0.) as isize);
                    let by = ay.saturating_add_signed(sy * (v.fract() > 0.) as isize);
                    let lerp = |a: f32, b: f32, t: f32| a + (b - a) * t;
                    for c in 0..3 {
                        let tap = |a: usize, b: usize| pixels[(b * width + a) * 4 + c] as f32;
                        let top = lerp(tap(ax, ay), tap(bx, ay), u.fract());
                        let bottom = lerp(tap(ax, by), tap(bx, by), u.fract());
                        pixels[dst + c] = lerp(top, bottom, v.fract()).round() as u8;
                    }
                }
                if i == width - 1 - i {
                    break;
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{Lens, bend};

    /// Width, height, corner radius in DIPs, continuous corners. The last two: lips that meet.
    const PLATES: [(f32, f32, f32, bool); 9] = [
        (120., 32., 16., false),
        (240., 320., 18., true),
        (900., 600., 35., true),
        (340., 80., 20., true),
        (240., 320., 6., true),
        (240., 320., 0., false),
        (300., 40., 10., false),
        (60., 24., 8., true),
        (40., 40., 15., true),
    ];
    const DIPS: [f32; 3] = [1., 1.5, 2.];

    fn lenses() -> impl Iterator<Item = (Lens, f32, (f32, f32, f32, bool))> {
        DIPS.into_iter().flat_map(|dip| {
            PLATES.into_iter().map(move |p| {
                let (w, h, r, _) = p;
                (Lens::new(w * dip, h * dip, r * dip, dip), dip, p)
            })
        })
    }
    /// The shift anywhere in the top-left quarter.
    fn shift(lens: &Lens, x: f32, y: f32) -> [f32; 2] {
        lens.at(x, y).unwrap_or_default()
    }
    /// Where a vertical line that is really at `x0` is seen, `y` in from the top.
    fn seen(lens: &Lens, x0: f32, y: f32) -> f32 {
        let (mut lo, mut hi) = (0., x0);
        for _ in 0..30 {
            let m = (lo + hi) * 0.5;
            if m + shift(lens, m, y)[0] < x0 {
                lo = m;
            } else {
                hi = m;
            }
        }
        lo
    }

    #[test]
    fn a_line_across_the_rim_is_one_smooth_curve() {
        for (lens, dip, p) in lenses() {
            // Degrees per DIP at most: the profile's largest curvature, a fifth to spare.
            let limit = (1.2 * 4. * lens.along[0] * dip / (lens.reach * lens.reach)).to_degrees();
            // From well inside the plate to through the corner.
            for k in 2..=10 {
                let x0 = lens.w * 0.05 * k as f32;
                let n = (lens.h * 0.5 / dip) as i32;
                let xs: Vec<f32> = (0..n)
                    .map(|i| seen(&lens, x0, ((n - i) as f32 - 0.5) * dip))
                    .collect();
                // Only what is seen on the plate: a sharp line can leave by the corner's arc.
                let on_plate = |i: usize, x: f32| {
                    let y = ((n - i as i32) as f32 - 0.5) * dip;
                    y >= lens.band || x >= lens.band || lens.at(x, y).is_some()
                };
                let angle: Vec<f32> = xs
                    .iter()
                    .enumerate()
                    .take_while(|&(i, &x)| on_plate(i, x))
                    .map(|(_, &x)| x)
                    .collect::<Vec<_>>()
                    .windows(2)
                    .map(|a| ((a[0] - a[1]) / dip).atan().to_degrees())
                    .collect();
                // A line through the corner itself is bent from the side too.
                let corner = x0 < lens.turn;
                for a in angle.windows(2) {
                    let step = a[1] - a[0];
                    // Through a corner both edges turn it at once.
                    let limit = if corner { 1.25 * limit } else { limit };
                    assert!(
                        step.abs() < limit && (corner || step > -0.2),
                        "{p:?} x{dip} at {x0}: {angle:.1?}"
                    );
                }
            }
        }
    }

    #[test]
    fn no_jump_across_the_corner_diagonal() {
        for (lens, dip, p) in lenses() {
            let t = 0.001 * dip;
            for k in 1..(p.0.min(p.1)) as i32 {
                let d = k as f32 * 0.5 * dip;
                let (a, b) = (shift(&lens, d - t, d + t), shift(&lens, d + t, d - t));
                let jump = (a[0] - b[0]).hypot(a[1] - b[1]) / dip;
                assert!(jump < 0.02, "{p:?} x{dip} at {d}: {jump}");
            }
        }
    }

    #[test]
    fn nothing_folds_even_where_the_lips_meet() {
        for (lens, dip, p) in lenses() {
            let t = 0.01;
            let mut least = f32::MAX;
            let mut at = (0., 0.);
            for j in 0..(lens.h - 1.) as i32 {
                for i in 0..(lens.w - 1.) as i32 {
                    // Twice as fine as the samples, over the drawn part of the quarter.
                    let (x, y) = (i as f32 * 0.5 + 0.5, j as f32 * 0.5 + 0.5);
                    if x > lens.w * 0.5 - t || y > lens.h * 0.5 - t || lens.at(x, y).is_none() {
                        continue;
                    }
                    let (a, b, c) = (
                        shift(&lens, x, y),
                        shift(&lens, x + t, y),
                        shift(&lens, x, y + t),
                    );
                    let (xx, xy) = (1. + (b[0] - a[0]) / t, (c[0] - a[0]) / t);
                    let (yx, yy) = ((b[1] - a[1]) / t, 1. + (c[1] - a[1]) / t);
                    if xx * yy - xy * yx < least {
                        (least, at) = (xx * yy - xy * yx, (x / dip, y / dip));
                    }
                }
            }
            assert!(least > 0.1, "{p:?} x{dip}: {least} at {at:?}");
        }
    }

    #[test]
    fn a_name_label_keeps_a_clean_middle_and_a_panel_its_whole_band() {
        // A Dock name label, 30 DIP tall: under half of each half is rim, not nearly all.
        assert!(super::band(30.) <= 7.5);
        assert_eq!((super::band(60.), super::band(300.)), (14.2, super::BAND));
    }
    #[test]
    fn stripes_bow_at_the_rim() {
        for dip in DIPS {
            // A label's rim is narrow (its words are near), so it bows less than a panel's.
            for (w, h, r, c, x0, least) in [
                (120., 32., 16., false, 18., 3.),
                (240., 320., 18., true, 30., 7.),
                (900., 600., 35., true, 40., 7.),
            ] {
                let _ = c;
                let lens = Lens::new(w * dip, h * dip, r * dip, dip);
                let bow = (x0 * dip - seen(&lens, x0 * dip, 0.5 * dip)) / dip;
                assert!(bow >= least, "{w}x{h} x{dip}: {bow}");
            }
        }
    }

    #[test]
    fn pixels_bend_at_the_rim_only_and_never_mirror() {
        let (w, h) = (336usize, 204usize);
        let mut p: Vec<u8> = (0..w * h)
            .flat_map(|i| [(i % w).min(255) as u8, 0, 0, 0])
            .collect();
        bend(&mut p, w, h, 0., 1.);
        let at = |x: usize| p[(h / 2 * w + x) * 4];
        // 204 across: a band 24 deep. Inside it nothing moves; the outer ones look farther
        // inward, in order.
        assert!(at(20).abs_diff(20) <= 1 && at(30) == 30 && at(1) >= 4);
        assert!((1..30).all(|x| at(x) <= at(x + 1)));
        assert!(p.iter().skip(3).step_by(4).all(|a| *a == 255), "opaque");
    }

    /// A tap on a whole sample would draw stair steps along every bent line.
    #[test]
    fn every_pixel_is_read_from_between_the_samples() {
        let n = 80usize;
        let mut p: Vec<u8> = (0..n * n)
            .flat_map(|i| [(i % n * 3) as u8, (i / n * 3) as u8, 0, 255])
            .collect();
        bend(&mut p, n, n, 12., 1.25);
        let lens = Lens::new(n as f32, n as f32, 12., 1.25);
        for (y, x) in (0..n / 2).flat_map(|y| (0..n / 2).map(move |x| (y, x))) {
            if let Some([u, v]) = lens.at(x as f32 + 0.5, y as f32 + 0.5) {
                let i = (y * n + x) * 4;
                for (got, at) in [(p[i], x as f32 + u), (p[i + 1], y as f32 + v)] {
                    let want = at * 3.;
                    assert!((f32::from(got) - want).abs() < 1., "{x} {y}: {got} {want}");
                }
            }
        }
    }

    #[test]
    fn bend_is_symmetric_and_a_broken_input_clears_every_pixel() {
        for (w, h) in [(80, 60), (79, 63), (2, 5), (5, 2), (97, 81), (600, 80)] {
            for dip in DIPS {
                let mut p = vec![255; w * h * 4];
                bend(&mut p, w, h, 22., dip);
                assert!(
                    p.as_chunks::<4>()
                        .0
                        .iter()
                        .eq(p.as_chunks::<4>().0.iter().rev())
                );
                bend(&mut p, w, h, 22., 0.);
                assert!(p.iter().all(|v| *v == 0));
            }
        }
    }
}
