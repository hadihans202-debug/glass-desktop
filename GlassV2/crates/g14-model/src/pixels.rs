//! Polygons to pixels, for every picture of the laptop.
use crate::Rgb;

/// Fill convex shapes in order, later ones on top. Point samples, so neighbours that share an edge
/// leave no hairline between them. `n` samples per pixel along each axis: a power of two.
pub fn raster([w, h]: [usize; 2], shapes: &[(&[[f32; 2]], Rgb)], n: usize) -> Vec<u8> {
    let spans: Vec<[f32; 2]> = shapes
        .iter()
        .map(|(points, _)| {
            points
                .iter()
                .fold([f32::MAX, f32::MIN], |[t, b], p| [t.min(p[1]), b.max(p[1])])
        })
        .collect();
    let mut out = vec![0u8; w * h * 4];
    if w * h == 0 {
        return out;
    }
    // The big picture of the laptop apart is shared out over four cores, so it is ready well within a frame.
    let band = if h < 600 { h } else { h.div_ceil(4) };
    let mut bands = out.chunks_mut(band * w * 4).enumerate();
    let first = bands.next();
    std::thread::scope(|threads| {
        for (i, out) in bands {
            let spans = &spans;
            threads.spawn(move || rows(out, i * band, w, shapes, spans, n));
        }
        if let Some((_, out)) = first {
            rows(out, 0, w, shapes, &spans, n);
        }
    });
    out
}
/// The rows of `out`, the first of which is row `from` of the picture.
fn rows(
    out: &mut [u8],
    from: usize,
    w: usize,
    shapes: &[(&[[f32; 2]], Rgb)],
    spans: &[[f32; 2]],
    n: usize,
) {
    let fine = n as f32;
    let mut line = vec![0u32; w * n];
    // Two channels in each number, 16 bits apart: 4 x 4 samples of 255 fit.
    const PAIR: u32 = 0x00ff_00ff;
    let mut sum = vec![[0u32; 2]; w];
    debug_assert!(n.is_power_of_two() && n <= 16);
    let share = 2 * n.trailing_zeros();
    for (y, out) in out.chunks_exact_mut(w * 4).enumerate() {
        let (mut left, mut right) = (w, 0);
        for row in 0..n {
            let at = (from + y) as f32 + (row as f32 + 0.5) / fine;
            let (mut l, mut r) = (w * n, 0);
            for ((points, colour), [top, bottom]) in shapes.iter().zip(spans) {
                if at < *top || at >= *bottom {
                    continue;
                }
                let [a, b] = across(points, at)
                    .map(|x| (x * fine - 0.5).ceil().clamp(0., (w * n) as f32) as usize);
                if a < b {
                    let [red, green, blue] = *colour;
                    line[a..b].fill(u32::from_le_bytes([blue, green, red, 255]));
                    (l, r) = (l.min(a), r.max(b));
                }
            }
            if l < r {
                let (from, to) = (l / n, r.div_ceil(n));
                let samples = line[from * n..to * n].chunks_exact(n);
                for (sum, samples) in sum[from..to].iter_mut().zip(samples) {
                    for sample in samples {
                        sum[0] += sample & PAIR;
                        sum[1] += (sample >> 8) & PAIR;
                    }
                }
                line[l..r].fill(0);
                (left, right) = (left.min(from), right.max(to));
            }
        }
        if left < right {
            let row = &mut out[left * 4..right * 4];
            let sums = sum[left..right].iter_mut();
            for (to, sum) in row.as_chunks_mut::<4>().0.iter_mut().zip(sums) {
                let [even, odd] = std::mem::take(sum).map(|v| (v >> share) & PAIR);
                *to = (even | odd << 8).to_le_bytes();
            }
        }
    }
}
/// The left and right edge of a convex outline at height `y`.
fn across(points: &[[f32; 2]], y: f32) -> [f32; 2] {
    let mut span = [f32::MAX, f32::MIN];
    let mut from = points[points.len() - 1];
    for &to in points {
        // Always from the upper end, so both neighbours of an edge get the same number.
        let (a, b) = if from[1] <= to[1] {
            (from, to)
        } else {
            (to, from)
        };
        if a[1] <= y && y < b[1] {
            let x = a[0] + (y - a[1]) * (b[0] - a[0]) / (b[1] - a[1]);
            span = [span[0].min(x), span[1].max(x)];
        }
        from = to;
    }
    span
}
/// A soft round light over premultiplied pixels.
pub fn light(
    out: &mut [u8],
    [w, h]: [usize; 2],
    at: [f32; 2],
    radius: f32,
    colour: Rgb,
    alpha: f32,
) {
    let range = |c: f32, max: usize| {
        ((c - radius).max(0.) as usize).min(max)..((c + radius).ceil().max(0.) as usize).min(max)
    };
    let [red, green, blue] = colour;
    for y in range(at[1], h) {
        for x in range(at[0], w) {
            let away = (x as f32 + 0.5 - at[0]).hypot(y as f32 + 0.5 - at[1]) / radius;
            let a = alpha * (1. - away).max(0.).powi(2);
            let pixel = &mut out[(y * w + x) * 4..][..4];
            for (to, from) in pixel.iter_mut().zip([blue, green, red, 255]) {
                *to = (f32::from(from) * a + f32::from(*to) * (1. - a)).round() as u8;
            }
        }
    }
}

#[test]
fn neighbours_leave_no_hairline() {
    let (a, b) = (
        [[3.3, 1.7], [20.1, 9.2], [4.6, 30.3]],
        [[20.1, 9.2], [31.7, 28.8], [4.6, 30.3]],
    );
    let px = raster([36, 36], &[(&a, [200; 3]), (&b, [200; 3])], 4);
    // Along the shared edge every pixel is fully covered.
    for i in 1..40 {
        let t = i as f32 / 41.;
        let (x, y) = (20.1 + (4.6 - 20.1) * t, 9.2 + (30.3 - 9.2) * t);
        if (0.12..0.88).contains(&t) {
            assert_eq!(px[(y as usize * 36 + x as usize) * 4 + 3], 255, "{t}");
        }
    }
}

/// The big picture, drawn in four bands, is the same as in one: a small one cut out of it is equal.
#[test]
fn bands_meet_without_a_seam() {
    let shape = [[20.0, 3.0], [70.0, 300.5], [40.0, 797.0], [3.0, 410.0]];
    let half = shape.map(|[x, y]| [x, y - 100.0]);
    let whole = raster([80, 800], &[(&shape, [200, 90, 10])], 2);
    let part = raster([80, 400], &[(&half, [200, 90, 10])], 2);
    assert_eq!(whole[80 * 4 * 100..80 * 4 * 500], part);
    assert!(whole[80 * 4 * 600..].iter().any(|v| *v > 0));
}

/// Lays `picture` (BGRA, `[pw, ph]`) on a flat plate seen at an angle: `corners` are where its
/// top left, top right, bottom right and bottom left land, `outline` is the plate (its soft edge
/// and round corners stay). `share` 0..1 of the picture over what is there.
pub fn paste(
    out: &mut [u8],
    [w, h]: [usize; 2],
    outline: &[[f32; 2]],
    corners: [[f32; 2]; 4],
    (picture, [pw, ph]): (&[u8], [usize; 2]),
    share: f32,
) {
    if outline.len() < 3 || picture.len() != pw * ph * 4 || pw < 2 || ph < 2 {
        return;
    }
    // The unit square to the four corners (a homography), and back again.
    let [a, b, c, d] = corners;
    let (dx1, dx2, dx3) = (b[0] - c[0], d[0] - c[0], a[0] - b[0] + c[0] - d[0]);
    let (dy1, dy2, dy3) = (b[1] - c[1], d[1] - c[1], a[1] - b[1] + c[1] - d[1]);
    let below = dx1 * dy2 - dx2 * dy1;
    if below.abs() < 1e-3 {
        return;
    }
    let g = (dx3 * dy2 - dx2 * dy3) / below;
    let k = (dx1 * dy3 - dx3 * dy1) / below;
    let m = [
        [b[0] - a[0] + g * b[0], d[0] - a[0] + k * d[0], a[0]],
        [b[1] - a[1] + g * b[1], d[1] - a[1] + k * d[1], a[1]],
        [g, k, 1.],
    ];
    let cross = |i: usize, j: usize| {
        let (r1, r2) = ((j + 1) % 3, (j + 2) % 3);
        let (c1, c2) = ((i + 1) % 3, (i + 2) % 3);
        m[r1][c1] * m[r2][c2] - m[r1][c2] * m[r2][c1]
    };
    let back: [[f32; 3]; 3] = std::array::from_fn(|i| std::array::from_fn(|j| cross(i, j)));
    let mask = raster([w, h], &[(outline, [255; 3])], 4);
    for (i, (to, cover)) in out
        .as_chunks_mut::<4>()
        .0
        .iter_mut()
        .zip(mask.as_chunks::<4>().0)
        .enumerate()
    {
        if cover[3] == 0 {
            continue;
        }
        let p = [(i % w) as f32 + 0.5, (i / w) as f32 + 0.5, 1.];
        let [u, v, q] = back.map(|row| row[0] * p[0] + row[1] * p[1] + row[2] * p[2]);
        let (u, v) = ((u / q).clamp(0., 1.), (v / q).clamp(0., 1.));
        let (x, y) = (u * (pw - 1) as f32, v * (ph - 1) as f32);
        let (left, top) = ((x as usize).min(pw - 2), (y as usize).min(ph - 2));
        let (fx, fy) = (x - left as f32, y - top as f32);
        // A faint light from the upper left, as glass gives.
        let gloss = 16. * (1. - (u + v)).max(0.);
        let alpha = share.clamp(0., 1.) * f32::from(cover[3]) / 255.;
        for (c, to) in to.iter_mut().take(3).enumerate() {
            let at =
                |dx: usize, dy: usize| f32::from(picture[((top + dy) * pw + left + dx) * 4 + c]);
            let shown = (at(0, 0) * (1. - fx) + at(1, 0) * fx) * (1. - fy)
                + (at(0, 1) * (1. - fx) + at(1, 1) * fx) * fy
                + gloss;
            // Premultiplied: the plate's own cover bounds the colour.
            let shown = shown.min(255.) * f32::from(cover[3]) / 255.;
            *to = (f32::from(*to) * (1. - alpha) + shown * alpha)
                .round()
                .clamp(0., 255.) as u8;
        }
    }
}

/// Four coloured quarters land in the four corners of a plate seen at an angle.
#[test]
fn a_picture_on_a_tilted_plate_keeps_its_corners() {
    let colours = [[255u8, 0, 0], [0, 255, 0], [0, 0, 255], [255, 255, 255]];
    let picture: Vec<u8> = (0..16 * 16)
        .flat_map(|i| {
            let [b, g, r] = colours[usize::from(i % 16 >= 8) + 2 * usize::from(i / 16 >= 8)];
            [b, g, r, 255]
        })
        .collect();
    let plate = [[20., 10.], [80., 22.], [72., 70.], [28., 88.]];
    let mut out = raster([100, 100], &[(&plate, [9; 3])], 4);
    let plain = out.clone();
    paste(
        &mut out,
        [100, 100],
        &plate,
        plate,
        (&picture, [16, 16]),
        1.,
    );
    let at = |x: usize, y: usize| &out[(y * 100 + x) * 4..][..3];
    for (i, (x, y)) in [(28, 18), (72, 27), (34, 74), (66, 63)]
        .into_iter()
        .enumerate()
    {
        let want = colours[i];
        assert!(
            at(x, y)
                .iter()
                .zip(want)
                .all(|(got, w)| got.abs_diff(w) < 40),
            "{i}: {:?}",
            at(x, y)
        );
    }
    // Outside the plate and with no share nothing changes.
    assert_eq!(at(5, 5), [0; 3]);
    let mut none = plain.clone();
    paste(
        &mut none,
        [100, 100],
        &plate,
        plate,
        (&picture, [16, 16]),
        0.,
    );
    assert_eq!(none, plain);
}
