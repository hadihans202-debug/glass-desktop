//! What is the subject of a picture: the shared colour parts ([`lift`](super::lift) uses them too),
//! the soft mask for the depth wallpaper ([`mask`]), and real depth ([`depth`]) when the owner's
//! model file is there. Pixels stay in memory; nothing here writes or logs them.

/// A small working copy: red, green, blue 0..255.
pub(super) struct Small {
    pub w: usize,
    pub h: usize,
    pub rgb: Vec<[f32; 3]>,
}
impl Small {
    /// Area average of BGRA pixels down to a long side of `long` at most.
    pub(super) fn new(bgra: &[u8], (w, h): (usize, usize), long: usize) -> Self {
        let scale = (long as f32 / w.max(h) as f32).min(1.);
        let to = |v: usize| ((v as f32 * scale).round() as usize).clamp(1, v);
        let (sw, sh) = (to(w), to(h));
        let mut rgb = Vec::with_capacity(sw * sh);
        for y in 0..sh {
            let (top, bottom) = (y * h / sh, ((y + 1) * h / sh).max(y * h / sh + 1));
            for x in 0..sw {
                let (left, right) = (x * w / sw, ((x + 1) * w / sw).max(x * w / sw + 1));
                let mut sum = [0u32; 3];
                for row in top..bottom {
                    for dot in bgra[(row * w + left) * 4..(row * w + right) * 4]
                        .as_chunks::<4>()
                        .0
                    {
                        for (s, c) in sum.iter_mut().zip([dot[2], dot[1], dot[0]]) {
                            *s += u32::from(c);
                        }
                    }
                }
                let n = ((bottom - top) * (right - left)) as f32;
                rgb.push(sum.map(|s| s as f32 / n));
            }
        }
        Self { w: sw, h: sh, rgb }
    }
    pub(super) fn luma(&self) -> Vec<f32> {
        self.rgb.iter().map(|c| luma(*c)).collect()
    }
}
fn luma([r, g, b]: [f32; 3]) -> f32 {
    (0.299 * r + 0.587 * g + 0.114 * b) / 255.
}

pub(super) fn distance(a: [f32; 3], b: [f32; 3]) -> f32 {
    (0..3).map(|i| (a[i] - b[i]) * (a[i] - b[i])).sum()
}
/// Squared distance to the nearest colour of a model.
pub(super) fn near(model: &[[f32; 3]], p: [f32; 3]) -> f32 {
    model
        .iter()
        .map(|m| distance(*m, p))
        .fold(f32::MAX, f32::min)
}
/// Up to `k` colour groups (k-means, started evenly along brightness, so a run repeats).
pub(super) fn colours(pixels: &[[f32; 3]], k: usize) -> Vec<[f32; 3]> {
    if pixels.is_empty() {
        return Vec::new();
    }
    let mut sorted = pixels.to_vec();
    sorted.sort_by(|a, b| luma(*a).total_cmp(&luma(*b)));
    let mut centres: Vec<_> = (0..k)
        .map(|i| sorted[(2 * i + 1) * sorted.len() / (2 * k)])
        .collect();
    for _ in 0..6 {
        let mut sums = vec![([0f32; 3], 0f32); k];
        for p in pixels {
            let best = (0..k)
                .min_by(|a, b| distance(centres[*a], *p).total_cmp(&distance(centres[*b], *p)))
                .unwrap_or(0);
            for (sum, c) in sums[best].0.iter_mut().zip(p) {
                *sum += c;
            }
            sums[best].1 += 1.;
        }
        for (centre, (sum, n)) in centres.iter_mut().zip(sums) {
            if n > 0. {
                *centre = sum.map(|s| s / n);
            }
        }
    }
    centres
}

/// Keeps one joined part of `on` (8 neighbours): the one holding `at`, else the largest.
pub(super) fn one_part(on: &mut [bool], w: usize, h: usize, at: Option<usize>) {
    let mut seen = vec![false; on.len()];
    let mut best: Vec<usize> = Vec::new();
    let starts: Box<dyn Iterator<Item = usize>> = match at {
        Some(at) => Box::new(std::iter::once(at)),
        None => Box::new(0..on.len()),
    };
    for start in starts {
        if !on[start] || seen[start] {
            continue;
        }
        seen[start] = true;
        let mut part = vec![start];
        let mut i = 0;
        while i < part.len() {
            let (x, y) = (part[i] % w, part[i] / w);
            for ny in y.saturating_sub(1)..(y + 2).min(h) {
                for nx in x.saturating_sub(1)..(x + 2).min(w) {
                    let n = ny * w + nx;
                    if on[n] && !seen[n] {
                        seen[n] = true;
                        part.push(n);
                    }
                }
            }
            i += 1;
        }
        if part.len() > best.len() {
            best = part;
        }
    }
    on.fill(false);
    for i in best {
        on[i] = true;
    }
}

/// The mean of each `2r + 1` square (cut at the edges).
fn boxed(v: &[f32], w: usize, h: usize, r: usize) -> Vec<f32> {
    let mut sums = vec![0f64; (w + 1) * (h + 1)];
    for y in 0..h {
        let mut row = 0f64;
        for x in 0..w {
            row += f64::from(v[y * w + x]);
            sums[(y + 1) * (w + 1) + x + 1] = sums[y * (w + 1) + x + 1] + row;
        }
    }
    let mut out = Vec::with_capacity(w * h);
    for y in 0..h {
        let (top, bottom) = (y.saturating_sub(r), (y + r + 1).min(h));
        for x in 0..w {
            let (left, right) = (x.saturating_sub(r), (x + r + 1).min(w));
            let at = |x: usize, y: usize| sums[y * (w + 1) + x];
            let sum = at(right, bottom) - at(left, bottom) - at(right, top) + at(left, top);
            out.push((sum / ((bottom - top) * (right - left)) as f64) as f32);
        }
    }
    out
}
/// A guided filter that follows the picture's edges, worked out small and laid over the full
/// picture: the mask `p` (0..1, one per dot of `small`) becomes one of `full` BGRA pixels, 0..255.
pub(super) fn refine(small: &Small, p: &[f32], bgra: &[u8], (w, h): (usize, usize)) -> Vec<u8> {
    const R: usize = 4;
    const EPS: f32 = 1e-3;
    let guide = small.luma();
    let (sw, sh) = (small.w, small.h);
    let mean = |v: &[f32]| boxed(v, sw, sh, R);
    let times = |a: &[f32], b: &[f32]| a.iter().zip(b).map(|(a, b)| a * b).collect::<Vec<_>>();
    let (mi, mp) = (mean(&guide), mean(p));
    let (mii, mip) = (mean(&times(&guide, &guide)), mean(&times(&guide, p)));
    let a: Vec<f32> = (0..p.len())
        .map(|i| (mip[i] - mi[i] * mp[i]) / (mii[i] - mi[i] * mi[i] + EPS))
        .collect();
    let b: Vec<f32> = (0..p.len()).map(|i| mp[i] - a[i] * mi[i]).collect();
    let (a, b) = (mean(&a), mean(&b));
    let mut out = Vec::with_capacity(w * h);
    for y in 0..h {
        let (y0, y1, fy) = between(y, h, sh);
        for x in 0..w {
            let (x0, x1, fx) = between(x, w, sw);
            let mix = |v: &[f32]| {
                let top = v[y0 * sw + x0] * (1. - fx) + v[y0 * sw + x1] * fx;
                let bottom = v[y1 * sw + x0] * (1. - fx) + v[y1 * sw + x1] * fx;
                top * (1. - fy) + bottom * fy
            };
            let d = &bgra[(y * w + x) * 4..];
            let i = luma([d[2].into(), d[1].into(), d[0].into()]);
            // Cleared and filled parts stay exactly so: only the edge is soft.
            let q = ((mix(&a) * i + mix(&b) - 0.04) / 0.92).clamp(0., 1.);
            out.push((q * 255.).round() as u8);
        }
    }
    out
}
/// Where dot `i` of `from` falls among `to` dots: the two neighbours and how far to the second.
pub(super) fn between(i: usize, from: usize, to: usize) -> (usize, usize, f32) {
    let at = ((i as f32 + 0.5) * to as f32 / from as f32 - 0.5).clamp(0., (to - 1) as f32);
    let first = at as usize;
    (first, (first + 1).min(to - 1), at - first as f32)
}

/// The main subject of a picture: one byte per pixel, 255 = subject, soft at the edge. `hint` is a
/// box the owner drew, `[x, y, width, height]` as parts 0..1 of the picture. `None` when no
/// subject can be trusted (then the wallpaper stays flat).
pub fn mask(bgra: &[u8], [w, h]: [u32; 2], hint: Option<[f32; 4]>) -> Option<Vec<u8>> {
    /// Colours closer than this to the background are background (squared RGB distance).
    const SAME: f32 = 32. * 32.;
    let (w, h) = (w as usize, h as usize);
    if w < 8 || h < 8 || bgra.len() != w * h * 4 {
        return None;
    }
    let small = Small::new(bgra, (w, h), 240);
    let (sw, sh) = (small.w, small.h);
    let part = |v: f32, n: usize| (v.clamp(0., 1.) * n as f32) as usize;
    let [bx, by, bw, bh] = hint.unwrap_or([0.25, 0.2, 0.5, 0.65]);
    let inner = [
        part(bx, sw),
        part(by, sh),
        part(bx + bw, sw),
        part(by + bh, sh),
    ];
    let inside = |x: usize, y: usize, [l, t, r, b]: [usize; 4]| x >= l && x < r && y >= t && y < b;
    // The edge the background is learnt from: the picture's frame, or a ring around the box
    // (never all that is outside it: a second thing of the same colour may stand there).
    let ring = hint.map(|_| {
        [
            part(bx - bw * 0.3, sw),
            part(by - bh * 0.3, sh),
            part(bx + bw * 1.3, sw),
            part(by + bh * 1.3, sh),
        ]
    });
    let frame = (sw.min(sh) / 16).max(1);
    let edge = |x: usize, y: usize| match ring {
        Some(ring) => inside(x, y, ring) && !inside(x, y, inner),
        None => x < frame || y < frame || x >= sw - frame || y >= sh - frame,
    };
    let allowed = |x: usize, y: usize| hint.is_none() || inside(x, y, inner);
    let dots: Vec<(usize, usize, [f32; 3])> = (0..sw * sh)
        .map(|i| (i % sw, i / sw, small.rgb[i]))
        .collect();
    let pick = |f: &dyn Fn(usize, usize, usize) -> bool| -> Vec<[f32; 3]> {
        dots.iter()
            .enumerate()
            .filter(|(i, (x, y, _))| f(*i, *x, *y))
            .map(|(_, d)| d.2)
            .collect()
    };
    let mut back = colours(&pick(&|_, x, y| edge(x, y)), 8);
    if back.is_empty() {
        return None;
    }
    let mut on: Vec<bool> = dots
        .iter()
        .map(|(x, y, c)| inside(*x, *y, inner) && near(&back, *c) > SAME)
        .collect();
    let mut front = Vec::new();
    for _ in 0..8 {
        front = colours(&pick(&|i, _, _| on[i]), 5);
        if front.is_empty() {
            return None;
        }
        let next: Vec<bool> = dots
            .iter()
            .map(|(x, y, c)| {
                let far = near(&back, *c);
                allowed(*x, *y) && far > SAME && near(&front, *c) < far
            })
            .collect();
        if next == on {
            break;
        }
        on = next;
        if hint.is_none() {
            back = colours(&pick(&|i, x, y| edge(x, y) || !on[i]), 8);
        }
    }
    one_part(&mut on, sw, sh, None);
    // Trusted only when it is a fair part of the picture and unlike what is around it.
    let area = on.iter().filter(|o| **o).count() as f32 / on.len() as f32;
    let least = if hint.is_some() { 0.004 } else { 0.04 };
    let apart = front.iter().map(|c| near(&back, *c)).sum::<f32>() / front.len().max(1) as f32;
    if !(least..=0.6).contains(&area) || apart < 40. * 40. {
        return None;
    }
    let p: Vec<f32> = on.iter().map(|o| f32::from(*o)).collect();
    Some(refine(&small, &p, bgra, (w, h)))
}

/// Real depth for the wallpaper (Depth Anything V2 Small) through Windows' own engine on the
/// low-power GPU: one byte per pixel, 255 = nearest. The model is loaded for this call only and
/// freed with it. `None` = no file, or Windows cannot run it: use [`mask`] and a flat ramp.
/// Takes about a second: call it on a worker.
pub fn depth(bgra: &[u8], [w, h]: [u32; 2]) -> Option<Vec<u8>> {
    if w < 8 || h < 8 || bgra.len() != w as usize * h as usize * 4 {
        return None;
    }
    // One colour has nothing near or far, and the model's noise, stretched to 0..255, would
    // invent a subject on it.
    let flat = (bgra.as_chunks::<4>().0.iter())
        .all(|p| p[..3].iter().zip(bgra).all(|(a, b)| a.abs_diff(*b) < 8));
    if flat {
        return None;
    }
    let file = super::engine::model("depth-anything-v2-small", "model_fp16.onnx")?;
    let _com = crate::status::Worker::new().ok()?;
    infer(&file, bgra, (w as usize, h as usize)).ok().flatten()
}
fn infer(
    file: &std::path::Path,
    bgra: &[u8],
    (w, h): (usize, usize),
) -> windows::core::Result<Option<Vec<u8>>> {
    use windows::AI::MachineLearning::LearningModelDeviceKind;
    // The model's own training size; both sides are whole patches of 14.
    let long = w.max(h) as f32;
    let side = |v: usize| (((v as f32 * 518. / long / 14.).round() as usize).max(2)) * 14;
    let (mw, mh) = (side(w), side(h));
    // Planes of red, green and blue, normalised as the model was trained.
    let mut planes = vec![0f32; mw * mh * 3];
    for y in 0..mh {
        let (y0, y1, fy) = between(y, mh, h);
        for x in 0..mw {
            let (x0, x1, fx) = between(x, mw, w);
            for (plane, (channel, mean, spread)) in
                [(2, 0.485, 0.229), (1, 0.456, 0.224), (0, 0.406, 0.225)]
                    .into_iter()
                    .enumerate()
            {
                let at = |x: usize, y: usize| f32::from(bgra[(y * w + x) * 4 + channel]) / 255.;
                let top = at(x0, y0) * (1. - fx) + at(x1, y0) * fx;
                let bottom = at(x0, y1) * (1. - fx) + at(x1, y1) * fx;
                planes[plane * mw * mh + y * mw + x] =
                    (top * (1. - fy) + bottom * fy - mean) / spread;
            }
        }
    }
    let engine = super::engine::Engine::load(file, LearningModelDeviceKind::DirectXMinPower)?;
    let far = engine.run([mh, mw], &planes)?;
    if far.len() != mw * mh {
        return Ok(None);
    }
    let (low, high) = far
        .iter()
        .fold((f32::MAX, f32::MIN), |(l, h), v| (l.min(*v), h.max(*v)));
    if !(high - low).is_finite() || high <= low {
        return Ok(None);
    }
    let mut depth = Vec::with_capacity(w * h);
    for y in 0..h {
        let (y0, y1, fy) = between(y, h, mh);
        for x in 0..w {
            let (x0, x1, fx) = between(x, w, mw);
            let top = far[y0 * mw + x0] * (1. - fx) + far[y0 * mw + x1] * fx;
            let bottom = far[y1 * mw + x0] * (1. - fx) + far[y1 * mw + x1] * fx;
            let v = top * (1. - fy) + bottom * fy;
            depth.push(((v - low) / (high - low) * 255.).round() as u8);
        }
    }
    Ok(Some(depth))
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;
    /// BGRA pixels from `paint(x, y)` = red, green, blue.
    pub fn drawn(w: usize, h: usize, paint: impl Fn(usize, usize) -> [u8; 3]) -> Vec<u8> {
        let mut out = Vec::with_capacity(w * h * 4);
        for y in 0..h {
            for x in 0..w {
                let [r, g, b] = paint(x, y);
                out.extend([b, g, r, 255]);
            }
        }
        out
    }
    /// The share of pixels that agree with `truth`, of those either side says yes to.
    pub fn overlap(mask: &[u8], w: usize, truth: impl Fn(usize, usize) -> bool) -> f32 {
        let (mut both, mut any) = (0, 0);
        for (i, m) in mask.iter().enumerate() {
            let (a, b) = (*m > 127, truth(i % w, i / w));
            both += u32::from(a && b);
            any += u32::from(a || b);
        }
        both as f32 / any.max(1) as f32
    }
    pub fn disc(x: usize, y: usize, cx: usize, cy: usize, r: usize) -> bool {
        x.abs_diff(cx).pow(2) + y.abs_diff(cy).pow(2) <= r * r
    }
    #[test]
    fn a_ball_on_sky_is_found_and_a_plain_gradient_is_not() {
        let ball = |x, y| disc(x, y, 240, 160, 80);
        let sky = |x: usize, y: usize| [120, 170 + (y / 20) as u8, 230 + (x % 3) as u8];
        let picture = drawn(
            480,
            300,
            |x, y| {
                if ball(x, y) { [210, 30, 30] } else { sky(x, y) }
            },
        );
        let found = mask(&picture, [480, 300], None).expect("the ball");
        assert_eq!(found.len(), 480 * 300);
        assert!(overlap(&found, 480, ball) > 0.95);
        for paint in [
            |x: usize, _: usize| [(x / 2) as u8, 90, 90],
            |_: usize, y: usize| [(y * 255 / 300) as u8; 3],
            |_: usize, _: usize| [128; 3],
        ] {
            assert!(mask(&drawn(480, 300, paint), [480, 300], None).is_none());
        }
        assert!(mask(&[0; 16], [480, 300], None).is_none(), "wrong length");
        let flat = drawn(480, 300, |_, _| [90; 3]);
        assert!(
            depth(&flat, [480, 300]).is_none(),
            "one colour has no depth"
        );
    }
    #[test]
    fn a_box_picks_the_smaller_of_two_balls() {
        let small = |x, y| disc(x, y, 380, 110, 36);
        let picture = drawn(480, 300, |x, y| {
            if small(x, y) || disc(x, y, 170, 170, 90) {
                [210, 30, 30]
            } else {
                [120, 180, 235]
            }
        });
        let hint = [325. / 480., 55. / 300., 110. / 480., 110. / 300.];
        let found = mask(&picture, [480, 300], Some(hint)).expect("the small ball");
        assert!(overlap(&found, 480, small) > 0.9);
    }
    /// The real load test of the owner's model file; passes, doing nothing, without one.
    #[test]
    fn the_depth_model_loads_and_runs_in_windows() {
        let file = super::super::engine::model("depth-anything-v2-small", "model_fp16.onnx");
        let Some(file) = file else {
            return;
        };
        let _com = crate::status::Worker::new().expect("com");
        let picture = drawn(480, 300, |x, y| {
            if disc(x, y, 240, 200, 90) {
                [210, 30, 30]
            } else {
                [(y / 2) as u8 + 60, 180, 235]
            }
        });
        match infer(&file, &picture, (480, 300)) {
            Ok(Some(depth)) => {
                assert_eq!(depth.len(), 480 * 300);
                eprintln!(
                    "depth model ran: ball {} against sky {}",
                    depth[200 * 480 + 240],
                    depth[20 * 480 + 20]
                );
            }
            Ok(None) => eprintln!("depth model: loaded, gave nothing usable"),
            // A code, never a path.
            Err(e) => eprintln!(
                "depth model does not run in Windows' engine: {:08x}",
                e.code().0
            ),
        }
    }
}
