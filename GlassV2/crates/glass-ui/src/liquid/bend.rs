//! V1's rounded-box refraction. The input is a packed opaque BGRA sample
//! (GDI's unused fourth byte is ignored). Output is premultiplied BGRA.
// Keep the desktop live through the native backdrop. Carry only broad colour
// through the centre, never a still image of a window or readable text.
// Each grid cell covers 32 DIP at the half-DIP-resolution sample rate.
pub(super) struct Body {
    colors: Vec<[f32; 3]>,
    cols: usize,
    amount: f32,
}
impl Body {
    const CELL: usize = 16;
    pub(super) fn new(src: &[u8], w: usize, h: usize, light: Option<bool>, amount: f32) -> Self {
        let cols = w.div_ceil(Self::CELL);
        let rows = h.div_ceil(Self::CELL);
        let mut colors = Vec::with_capacity(cols * rows);
        for y in (0..h).step_by(Self::CELL) {
            for x in (0..w).step_by(Self::CELL) {
                let mut sum = [0u32; 3];
                let end = (x + Self::CELL).min(w);
                let bottom = (y + Self::CELL).min(h);
                for row in y..bottom {
                    for pixel in src[(row * w + x) * 4..(row * w + end) * 4]
                        .as_chunks::<4>()
                        .0
                    {
                        for c in 0..3 {
                            sum[c] += u32::from(pixel[c]);
                        }
                    }
                }
                let n = ((bottom - y) * (end - x)) as f32;
                let avg = sum.map(|v| v as f32 / n);
                // Scale the entire range into the text-safe interval. Clipping
                // channels separately erased dark colours behind light menus
                // and vice versa. The icon-only Dock has no text floor.
                colors.push(match light {
                    Some(true) => avg.map(|v| 155. + v * (100. / 255.)),
                    Some(false) => avg.map(|v| v * (80. / 255.)),
                    None => avg,
                });
            }
        }
        Self {
            colors,
            cols,
            amount: amount.clamp(0., 1.),
        }
    }
    pub(super) fn blend(&self, dst: &mut [u8], w: usize, h: usize, radius: f32, continuous: bool) {
        let half = w.min(h) as f32 * 0.5;
        let radius = radius.min(half);
        let inv_half = 1. / half;
        // Continue the lip through the coarse field. The symmetric cubic
        // bends each axis inward without folding or moving the optical centre.
        let axis = |i: usize, length: usize, n: usize| {
            let center = length as f32 * 0.5;
            let x = i as f32 + 0.5;
            let offset = (center - x) / center;
            let shift = self.amount * offset * (0.04 + 0.12 * offset * offset) * center.min(48.);
            let u = ((x + shift) / Self::CELL as f32 - 0.5).max(0.);
            (u as usize, (u as usize + 1).min(n - 1), u.fract())
        };
        // Reuse both horizontal ramps until the warped cell row changes. Keep only
        // these reduced colours for this upload, never raw desktop pixels.
        let mut ramps = vec![[[0.; 3]; 2]; w];
        let mut last = None;
        for y in 0..h {
            let (a, b, v) = axis(y, h, self.colors.len() / self.cols);
            if last != Some(a) {
                for (x, pair) in ramps.iter_mut().enumerate() {
                    let (l, r, u) = axis(x, w, self.cols);
                    *pair = [a, b].map(|i| {
                        std::array::from_fn(|c| {
                            self.colors[i * self.cols + l][c] * (1. - u)
                                + self.colors[i * self.cols + r][c] * u
                        })
                    });
                }
                last = Some(a);
            }
            let dy = radius - y.min(h - 1 - y) as f32 - 0.5;
            for (x, p) in dst[y * w * 4..(y + 1) * w * 4]
                .as_chunks_mut::<4>()
                .0
                .iter_mut()
                .enumerate()
            {
                let dx = radius - x.min(w - 1 - x) as f32 - 0.5;
                if dx > 0. && dy > 0. {
                    let d2 = if continuous {
                        (dx.powi(4) + dy.powi(4)).sqrt()
                    } else {
                        dx * dx + dy * dy
                    };
                    if d2 >= radius * radius {
                        continue;
                    }
                }
                let [top, bottom] = &ramps[x];
                // Feather the coarse reflection into the underlying album or
                // panel tint, never extend a sharp desktop tap under the text.
                let edge = 1. - (radius - dx.max(dy)) * inv_half;
                let coverage = self.amount * (0.43 + 0.25 * edge * edge);
                let alpha = coverage * (1. - f32::from(p[3]) / 255.);
                for (c, out) in p[..3].iter_mut().enumerate() {
                    *out = (f32::from(*out) + (top[c] * (1. - v) + bottom[c] * v) * alpha).round()
                        as u8;
                }
                p[3] = (f32::from(p[3]) + 255. * alpha).round() as u8;
            }
        }
    }
}

#[test]
fn dock_keeps_colour_and_menus_keep_contrast_without_flattening() {
    let color =
        |rgb: [u8; 3], light| Body::new(&[rgb[0], rgb[1], rgb[2], 0], 1, 1, light, 1.).colors[0];
    assert_eq!(color([24, 48, 96], None), [24., 48., 96.]);
    for (light, rgb, lo, hi) in [
        (true, [24, 48, 96], 155., 255.),
        (false, [120, 160, 240], 0., 80.),
    ] {
        let [a, b, c] = color(rgb, Some(light));
        assert!(a < b && b < c);
        assert_eq!(color([0; 3], Some(light)), [lo; 3]);
        assert_eq!(color([255; 3], Some(light)), [hi; 3]);
    }
}

#[test]
fn body_ramps_preserve_every_scanline_at_double_scale() {
    // 2880 physical pixels at 200%, one sample per two DIP, partial last cell.
    let (w, h) = (2880 / 4, 61);
    let mut pixels = vec![0; w * h * 4];
    for (i, p) in pixels.as_chunks_mut::<4>().0.iter_mut().enumerate() {
        p[0] = ((i / w) % 80) as u8;
        p[1] = ((i % w) % 80) as u8;
    }
    let body = Body::new(&pixels, w, h, Some(false), 1.);
    pixels.fill(0);
    body.blend(&mut pixels, w, h, 0., true);
    for (i, p) in pixels.as_chunks::<4>().0.iter().enumerate() {
        let sample = |k: usize, n: usize| {
            let position = k as f32 + 0.5;
            let radial = 1. - 2. * position / n as f32;
            let shift = (0.04 * radial + 0.12 * radial.powi(3)) * (n as f32 / 2.).min(48.);
            let center = ((position + shift) / 16. - 0.5).max(0.);
            let n = n.div_ceil(16);
            (
                center as usize,
                (center as usize + 1).min(n - 1),
                center.fract(),
            )
        };
        let (y, x) = (i / w, i % w);
        let (a, b, v) = sample(y, h);
        let (l, r, u) = sample(x, w);
        let depth = x.min(w - 1 - x).min(y).min(h - 1 - y) as f32 + 0.5;
        let opacity = 0.43 + 0.25 * (1. - depth / 30.5).powi(2);
        for (c, value) in p[..3].iter().enumerate() {
            let row = |y: usize| {
                body.colors[y * body.cols + l][c] * (1. - u) + body.colors[y * body.cols + r][c] * u
            };
            assert_eq!(
                *value,
                ((row(a) * (1. - v) + row(b) * v) * opacity).round() as u8
            );
        }
    }
}

#[test]
fn full_panel_bends_coarse_colours_past_the_lip_and_preserves_tint_at_center() {
    // Expanded song panel at 200%, sampled at one pixel per two DIP.
    let (w, h) = (160, 148);
    let mut src = vec![0; w * h * 4];
    for row in src.chunks_exact_mut(w * 4) {
        row[2 * 16 * 4..8 * 16 * 4].fill(255);
    }
    let body = Body::new(&src, w, h, Some(false), 1.);
    bend(&mut src, w, h, 10., 13., 1., true);
    let at = |x: usize| (h / 2 * w + x) * 4;
    assert_eq!(src[at(25) + 3], 0);
    body.blend(&mut src, w, h, 10., true);
    // The unbent cell transition begins at x=24. Refraction brings
    // substantially more of the bright cell into x=25 from both sides.
    assert!(src[at(25)] > 8);
    assert_eq!(src[at(25)], src[at(w - 26)]);
    let alpha = |x: usize| src[at(x) + 3];
    assert!(alpha(7) > alpha(25) && alpha(25) > alpha(80));
    assert!((6..80).all(|x| alpha(x).abs_diff(alpha(x + 1)) <= 2));
}

#[test]
fn center_carries_background_colour_without_copying_detail() {
    for light in [true, false] {
        let mut src = vec![0; 96 * 64 * 4];
        for (i, p) in src.as_chunks_mut::<4>().0.iter_mut().enumerate() {
            p[if i % 96 < 48 { 0 } else { 2 }] = 255;
        }
        let body = Body::new(&src, 96, 64, Some(light), 1.);
        bend(&mut src, 96, 64, 14., 13., 1., true);
        body.blend(&mut src, 96, 64, 14., true);
        let at = |x: usize| &src[(32 * 96 + x) * 4..(32 * 96 + x + 1) * 4];
        assert!(at(24)[0] > at(24)[2] && at(72)[0] < at(72)[2]);
        assert!((100..128).contains(&at(24)[3]));
        assert_eq!(src[3], 0);
        assert!(
            src.as_chunks::<4>()
                .0
                .iter()
                .all(|p| p[..3].iter().all(|&v| v <= p[3]))
        );
    }
}

pub(super) fn bend(
    pixels: &mut [u8],
    width: usize,
    height: usize,
    radius: f32,
    rim: f32,
    strength: f32,
    continuous: bool,
) {
    if width.checked_mul(height).and_then(|n| n.checked_mul(4)) != Some(pixels.len())
        || width < 2
        || height < 2
        || !radius.is_finite()
        || !rim.is_finite()
        || !strength.is_finite()
        || rim <= 0.
        || strength <= 0.
    {
        pixels.fill(0);
        return;
    }
    let half = width.min(height) as f32 * 0.5;
    let radius = radius.clamp(0., half);
    let rim = rim.min(half);
    let strength = strength.min(1.);
    // Beyond the visible lip alpha is zero. Skip all bilinear taps there,
    // but retain the full rim distance for the displacement curve.
    let lip = rim * (12. / 26.);
    // Walk from the outside inward along both axes. Every bilinear tap
    // is either this pixel or still untouched. No second sample buffer.
    let mid_x = (width - 1) / 2;
    let mid_y = (height - 1) / 2;
    for j in 0..height {
        let y = if j <= mid_y { j } else { height - (j - mid_y) };
        let dy = y.min(height - 1 - y) as f32 + 0.5;
        // Between the lip and the corner tangent only the two corners
        // can contribute. Zero the long transparent span in one operation.
        let margin = if dy < lip {
            width.div_ceil(2)
        } else if dy < radius {
            radius.ceil() as usize
        } else {
            lip.ceil() as usize
        };
        for i in 0..margin {
            for x in [i, width - 1 - i] {
                let dst = (y * width + x) * 4;
                let dx = i as f32 + 0.5;
                // Analytic inward normal of the rounded box signed distance.
                let qx = radius - dx;
                let qy = radius - dy;
                let (depth, nx, ny) = if qx > 0. && qy > 0. {
                    if continuous {
                        // The plate uses the fourth norm. Its unit normal points
                        // along (x³, y³), rather than out from the circle center.
                        let r = (qx.powi(4) + qy.powi(4)).sqrt().sqrt();
                        let (gx, gy) = (qx.powi(3), qy.powi(3));
                        let len = (gx * gx + gy * gy).sqrt().max(f32::MIN_POSITIVE);
                        (radius - r, gx / len, gy / len)
                    } else {
                        let r = (qx * qx + qy * qy).sqrt();
                        (radius - r, qx / r, qy / r)
                    }
                } else if dx < dy {
                    (dx, 1., 0.)
                } else {
                    (dy, 0., 1.)
                };
                if depth <= 0. || depth >= lip {
                    pixels[dst..dst + 4].fill(0);
                } else {
                    let edge = 1. - depth / rim;
                    let smooth = edge * edge * (3. - 2. * edge);
                    // V1 used 9 DIP of displacement for a 26 DIP rim.
                    let shift = (9. / 26.) * rim * smooth * edge * strength;
                    // The optical face sits above the tint. Keep its footprint inside
                    // the outer 12 DIP, before the text inset. Use the full 26 DIP
                    // displacement curve so the bend stays visible near the lip.
                    let fade = (1. - depth / lip).max(0.);
                    let alpha = fade * fade * (3. - 2. * fade) * depth.min(1.) * strength;
                    let sx = if x <= mid_x { 1isize } else { -1 };
                    let sy = if y <= mid_y { 1isize } else { -1 };
                    let u = (nx * shift).min((mid_x - i) as f32);
                    let v = (ny * shift).min((mid_y - y.min(height - 1 - y)) as f32);
                    let ax = x.saturating_add_signed(sx * u as isize);
                    let ay = y.saturating_add_signed(sy * v as isize);
                    let bx = ax.saturating_add_signed(sx * (u.fract() > 0.) as isize);
                    let by = ay.saturating_add_signed(sy * (v.fract() > 0.) as isize);
                    let lerp = |a: f32, b: f32, t: f32| a + (b - a) * t;
                    for c in 0..3 {
                        let tap = |a: usize, b: usize| pixels[(b * width + a) * 4 + c] as f32;
                        let top = lerp(tap(ax, ay), tap(bx, ay), u.fract());
                        let bottom = lerp(tap(ax, by), tap(bx, by), u.fract());
                        pixels[dst + c] = (lerp(top, bottom, v.fract()) * alpha).round() as u8;
                    }
                    pixels[dst + 3] = (255. * alpha).round() as u8;
                }
                if i == width - 1 - i {
                    break;
                }
            }
        }
        if margin <= width / 2 {
            pixels[(y * width + margin) * 4..(y * width + width - margin) * 4].fill(0);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::bend;

    #[test]
    fn bend_displaces_stripes_on_both_axes_without_bleeding_corners() {
        let (w, h) = (97usize, 81usize);
        let mut grid = vec![0u8; w * h * 4];
        for (i, p) in grid.as_chunks_mut::<4>().0.iter_mut().enumerate() {
            let (x, y) = (i % w, i / w);
            p[0] = if matches!(x,8..=10|86..=88) { 255 } else { 0 };
            p[1] = if matches!(y,8..=10|70..=72) { 255 } else { 0 };
            p[2] = 255;
        }
        bend(&mut grid, w, h, 30., 26., 1., false);
        let pixel = |x: usize, y: usize| &grid[(y * w + x) * 4..(y * w + x + 1) * 4];
        for x in [1, 95] {
            assert!(pixel(x, 40)[0] > 240);
        }
        for y in [1, 79] {
            assert!(pixel(48, y)[1] > 240);
        }
        assert_eq!(pixel(0, 0), [0; 4]);
        assert_eq!(pixel(48, 40), [0; 4]);
        assert!(
            grid.as_chunks::<4>()
                .0
                .iter()
                .all(|p| p[..3].iter().all(|c| *c <= p[3]))
        );
    }

    #[test]
    fn continuous_corners_follow_the_plate_at_double_scale() {
        // 336 x 204 DIP panel at 200%, sampled at quarter resolution.
        let (w, h) = (168, 102);
        let mut pixels = vec![255; w * h * 4];
        bend(&mut pixels, w, h, 17.5, 13., 1., true);
        let alpha = |x: usize, y: usize| pixels[(y * w + x) * 4 + 3];
        assert_eq!(alpha(1, 1), 0);
        // This point is inside the continuous corner but outside the old circle.
        assert!(alpha(3, 3) > 150);
        assert_eq!(alpha(3, 3), alpha(w - 4, h - 4));
        assert_eq!(alpha(w / 2, 8), 0);
        assert_eq!(alpha(1, 8), alpha(w - 2, 8));
    }

    #[test]
    fn optical_face_preserves_text_inset_at_owner_scale() {
        // Control Center at 200%, sampled every four physical pixels.
        let (w, h) = (356, 844);
        let mut pixels = vec![255; w * h * 4];
        bend(&mut pixels, w, h, 11., 13., 1., false);
        let alpha = |x: usize| pixels[(h / 2 * w + x) * 4 + 3];
        assert!(alpha(1) > 200);
        assert!(alpha(1) > alpha(3) && alpha(3) > alpha(5));
        assert_eq!(alpha(6), 0);
        assert_eq!(alpha(w - 7), 0);
    }

    #[test]
    fn bend_is_symmetric_and_zero_strength_clears_every_pixel() {
        for (w, h) in [(80, 60), (79, 63), (2, 5), (5, 2)] {
            let mut p = vec![255; w * h * 4];
            bend(&mut p, w, h, 22., 12., 0.7, false);
            assert!(
                p.as_chunks::<4>()
                    .0
                    .iter()
                    .eq(p.as_chunks::<4>().0.iter().rev())
            );
            bend(&mut p, w, h, 22., 12., 0., false);
            assert!(p.iter().all(|v| *v == 0));
        }
    }
}
