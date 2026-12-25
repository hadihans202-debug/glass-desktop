//! Generated pictures for fixtures: cover art for made-up games and two wallpapers. No real data.

/// Premultiplied BGRA at the size the host draws it.
#[derive(Clone)]
pub struct Bitmap {
    pub width: u32,
    pub height: u32,
    pub bgra: std::sync::Arc<[u8]>,
}
/// The colour a cover gives the library behind it, or none when it is grey or mixes to mud.
/// The numbers are first guesses for the live look.
pub fn wash(b: &Bitmap) -> Option<u32> {
    let (mut n, mut sum, mut weight) = (0f32, [0f32; 3], 0f32);
    for y in (0..b.height).step_by(4) {
        for x in (0..b.width).step_by(4) {
            let i = ((y * b.width + x) * 4) as usize;
            // Only opaque: the round corners are premultiplied.
            let Some(&[blue, green, red, 255]) = b.bgra.get(i..i + 4) else {
                continue;
            };
            let c = [red, green, blue];
            // Grey counts for nothing.
            let spread = f32::from(red.max(green).max(blue) - red.min(green).min(blue));
            for (s, v) in sum.iter_mut().zip(c) {
                *s += f32::from(v) * spread;
            }
            weight += spread;
            n += 1.;
        }
    }
    if n == 0. || weight / n < 24. {
        return None;
    }
    let c = sum.map(|v| v / weight);
    let most = c[0].max(c[1]).max(c[2]);
    if most - c[0].min(c[1]).min(c[2]) < 40. {
        return None;
    }
    let [r, g, b] = c.map(|v| (v / most * 200.).round() as u32);
    Some(0x2600_0000 | r << 16 | g << 8 | b)
}
#[test]
fn only_a_colourful_cover_gives_a_wash() {
    let flat = |a: [u8; 4], b: [u8; 4]| Bitmap {
        width: 16,
        height: 16,
        bgra: [a.repeat(128), b.repeat(128)].concat().into(),
    };
    let (red, green, grey) = ([20, 20, 220, 255], [20, 220, 20, 255], [90, 90, 90, 255]);
    assert_eq!(wash(&flat(red, red)), Some(0x26c8_1212));
    // Grey beside it does not dull it.
    assert_eq!(wash(&flat(red, grey)), Some(0x26c8_1212));
    assert_eq!(wash(&flat(grey, grey)), None);
    assert_eq!(wash(&flat([0, 0, 0, 255], [255; 4])), None);
    // Opposite colours mix to mud.
    assert_eq!(wash(&flat([220, 220, 20, 255], [20, 20, 220, 255])), None);
    assert!(wash(&flat(red, green)).is_none_or(|c| c >> 24 == 0x26));
    // Round corners are left out.
    assert_eq!(wash(&flat([0, 0, 90, 90], [0, 0, 90, 90])), None);
}
fn mix(a: [f32; 3], b: [f32; 3], t: f32) -> [f32; 3] {
    [0, 1, 2].map(|i| a[i] + (b[i] - a[i]) * t.clamp(0., 1.))
}
fn rgb(c: u32) -> [f32; 3] {
    [(c >> 16) & 255, (c >> 8) & 255, c & 255].map(|v| v as f32)
}
const PALETTES: [(u32, u32, u32); 8] = [
    (0x1d2b64, 0xf8cdda, 0xffd27a),
    (0x0f3443, 0x34e89e, 0xe8fff4),
    (0x42275a, 0xff7e5f, 0xffe29a),
    (0x141e30, 0x5b86e5, 0xc9e4ff),
    (0x3a1c71, 0xd76d77, 0xffaf7b),
    (0x0b486b, 0xf56217, 0xfff1c1),
    (0x16222a, 0x3a6073, 0xa8e6cf),
    (0x2c3e50, 0xfd746c, 0xffd3b6),
];
/// A poster-like portrait cover. `seed` picks the palette and the landscape.
pub fn cover(seed: usize, width: u32, height: u32, radius: f32) -> Bitmap {
    let (top, bottom, sun) = PALETTES[seed % PALETTES.len()];
    let (top, bottom, sun) = (rgb(top), rgb(bottom), rgb(sun));
    let s = seed as f32 * 1.7 + 0.3;
    let (w, h) = (width as f32, height as f32);
    let (sx, sy, sr) = (w * (0.3 + 0.4 * (s * 0.9).sin().abs()), h * 0.42, w * 0.2);
    let mut bgra = Vec::with_capacity((width * height * 4) as usize);
    for y in 0..height {
        for x in 0..width {
            let (fx, fy) = (x as f32 / w, y as f32 / h);
            let mut c = mix(top, bottom, fy * 1.15);
            let d = ((x as f32 - sx).powi(2) + (y as f32 - sy).powi(2)).sqrt();
            c = mix(
                c,
                sun,
                (1. - (d - sr) / (w * 0.35)).clamp(0., 1.).powi(2) * 0.45,
            );
            if d < sr {
                c = mix(c, sun, (sr - d).min(1.5) / 1.5);
            }
            for layer in 0..3 {
                let l = layer as f32;
                let ridge = 0.55
                    + l * 0.12
                    + 0.06 * (fx * (5. + l * 3.) + s * (l + 1.)).sin()
                    + 0.03 * (fx * (13. + l * 5.) + s).sin();
                if fy > ridge {
                    let shade = mix(top, [8., 10., 18.], 0.35 + l * 0.22);
                    c = mix(c, shade, 0.75 + l * 0.08);
                }
            }
            // Fine grain so flat areas don't band when scaled.
            let n = (grain(x, y, seed as u32) - 7.5) * 0.5;
            let [r, g, b] = c.map(|v| (v + n).clamp(0., 255.));
            let a = corner(x, y, width, height, radius);
            bgra.extend([b * a, g * a, r * a, 255. * a].map(|v| v.round() as u8));
        }
    }
    Bitmap {
        width,
        height,
        bgra: bgra.into(),
    }
}
/// Hashed per-pixel grain, 0..16, with no visible pattern.
fn grain(x: u32, y: u32, seed: u32) -> f32 {
    let v =
        (x.wrapping_mul(73_856_093) ^ y.wrapping_mul(19_349_663) ^ seed.wrapping_mul(83_492_791))
            .wrapping_mul(0x9e37_79b1);
    (v >> 28) as f32
}
/// Coverage of a continuous-corner rectangle (exponent 4 at 1.25 x radius, the same contour
/// glass-ui draws for `continuous` plates), 1 px antialiasing.
pub fn corner(x: u32, y: u32, w: u32, h: u32, r: f32) -> f32 {
    let r = r * 1.25;
    let (px, py) = (x as f32 + 0.5, y as f32 + 0.5);
    let (dx, dy) = (
        (r - px).max(px - (w as f32 - r)).max(0.),
        (r - py).max(py - (h as f32 - r)).max(0.),
    );
    if dx == 0. || dy == 0. {
        return 1.;
    }
    (r - (dx.powi(4) + dy.powi(4)).sqrt().sqrt() + 0.5).clamp(0., 1.)
}
/// A small picture smoothly stretched to `width` x `height`.
pub fn enlarge(b: &Bitmap, width: u32, height: u32) -> Bitmap {
    // The two source pixels round a place, and how far it is from the first.
    let at = |i: u32, to: u32, from: u32| {
        let p = ((i as f32 + 0.5) * from as f32 / to as f32 - 0.5).clamp(0., (from - 1) as f32);
        let first = p as u32;
        (first, (first + 1).min(from - 1), p.fract())
    };
    let columns: Vec<_> = (0..width).map(|x| at(x, width, b.width)).collect();
    let mut bgra = Vec::with_capacity((width * height * 4) as usize);
    for y in 0..height {
        let (y0, y1, fy) = at(y, height, b.height);
        for &(x0, x1, fx) in &columns {
            for c in 0..4 {
                let v = |x: u32, y: u32| f32::from(b.bgra[((y * b.width + x) * 4) as usize + c]);
                let row = |y| v(x0, y) + (v(x1, y) - v(x0, y)) * fx;
                bgra.push((row(y0) + (row(y1) - row(y0)) * fy).round() as u8);
            }
        }
    }
    Bitmap {
        width,
        height,
        bgra: bgra.into(),
    }
}
/// Round the corners of decoded artwork in place (premultiplied BGRA).
pub fn round(b: &mut Bitmap, radius: f32) {
    let (w, h) = (b.width, b.height);
    let mut px = b.bgra.to_vec();
    for y in 0..h {
        for x in 0..w {
            let a = corner(x, y, w, h, radius);
            if a < 1. {
                let i = ((y * w + x) * 4) as usize;
                for v in &mut px[i..i + 4] {
                    *v = (*v as f32 * a).round() as u8;
                }
            }
        }
    }
    b.bgra = px.into();
}
/// Synthetic wallpaper: `bright` is a pale sky with soft shapes, otherwise a deep navy dusk.
pub fn wallpaper(bright: bool, width: u32, height: u32) -> Bitmap {
    let (a, b, blobs) = if bright {
        (0xf4ead2, 0xbcd9f2, [0xffc9a8, 0x9fd3c7, 0xf7a1c4, 0xfff3b0])
    } else {
        (0x0e1430, 0x2a1846, [0x3554a8, 0x7a2f6e, 0x1d6b74, 0x5e3ca0])
    };
    let (a, b) = (rgb(a), rgb(b));
    let (w, h) = (width as f32, height as f32);
    let centres = [
        (0.18, 0.25, 0.32),
        (0.78, 0.2, 0.28),
        (0.62, 0.82, 0.36),
        (0.3, 0.75, 0.22),
    ];
    let mut bgra = Vec::with_capacity((width * height * 4) as usize);
    for y in 0..height {
        for x in 0..width {
            let (fx, fy) = (x as f32 / w, y as f32 / h);
            let mut c = mix(a, b, (fx * 0.4 + fy * 0.8).min(1.));
            for (i, (cx, cy, r)) in centres.iter().enumerate() {
                let d = ((fx - cx) * w / h).hypot(fy - cy) / r;
                c = mix(c, rgb(blobs[i]), (1. - d).clamp(0., 1.).powf(1.6) * 0.85);
            }
            let n = (grain(x, y, 7) - 7.5) * 0.35;
            let [r, g, bl] = c.map(|v| (v + n).clamp(0., 255.).round() as u8);
            bgra.extend([bl, g, r, 255]);
        }
    }
    Bitmap {
        width,
        height,
        bgra: bgra.into(),
    }
}
/// The wallpaper's average colour, for the bright/dark glass rule.
pub fn tone(b: &Bitmap) -> u32 {
    let mut sum = [0u64; 3];
    for p in b.bgra.as_chunks::<4>().0 {
        for i in 0..3 {
            sum[i] += u64::from(p[2 - i]);
        }
    }
    let n = (b.bgra.len() / 4).max(1) as u64;
    sum.iter().fold(0, |acc, v| acc << 8 | (v / n) as u32)
}
#[test]
fn corners_and_tone() {
    assert_eq!(corner(10, 10, 20, 30, 4.), 1.);
    assert!(corner(0, 0, 40, 60, 12.) < 0.05);
    let c = cover(3, 30, 45, 8.);
    assert_eq!(c.bgra.len(), 30 * 45 * 4);
    assert_eq!(c.bgra[3], 0);
    assert!(glass_core::luminance(tone(&wallpaper(true, 40, 20))) > 0.32);
    assert!(glass_core::luminance(tone(&wallpaper(false, 40, 20))) < 0.32);
}
