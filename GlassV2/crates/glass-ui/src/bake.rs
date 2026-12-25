//! Bakes a damped spring (mass 1, moving 0 -> 1) into few linear keyframes with a bounded error.

mod fit;
mod spring;
#[cfg(test)]
mod tests;

use spring::Spring;

const MAX_FRAMES: usize = 64;
const CAP: f64 = 5.0;
/// Width (share of the duration) of the closing step to 1 when the spring is cut off at the cap while still away from 1.
const JUMP: f64 = 1.0 / 4096.0;

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Baked {
    /// Seconds until the spring has settled, at most 5.
    pub duration: f32,
    /// (progress 0..=1 of `duration`, value), strictly increasing progress, (0, 0) first and (1, 1) last.
    pub frames: Vec<(f32, f32)>,
    /// Largest distance between the interpolated frames and the exact spring over the whole duration.
    /// Above `eps` when 64 frames are not enough, or when the spring is still away from 1 at the 5 s cap.
    /// 0 for the linear fallback, which has no spring to compare with.
    pub max_error: f32,
}

/// Bakes a spring of stiffness `k`, damping `c` and initial velocity `v0` (units per second) to within `eps`.
///
/// Invalid input (non-finite, `k <= 0`, `c < 0`, `eps <= 0`, or values too large for f32) gives a linear 0.2 s move.
pub(crate) fn bake(k: f32, c: f32, v0: f32, eps: f32) -> Baked {
    let valid = [k, c, v0, eps].iter().all(|x| x.is_finite()) && k > 0.0 && c >= 0.0 && eps > 0.0;
    let s = Spring::new(k as f64, c as f64, v0 as f64);
    if !valid || s.bound(0, 0.0) >= f32::MAX as f64 {
        return Baked {
            duration: 0.2,
            frames: vec![(0.0, 0.0), (1.0, 1.0)],
            max_error: 0.0,
        };
    }
    let eps = eps as f64;

    let settled = s.settle(0, eps, CAP).max(s.settle(1, eps * 10.0, CAP));
    let mut duration = settled as f32;
    if (duration as f64) < settled {
        duration = duration.next_up();
    }
    if duration <= 0.0 {
        duration = 1e-3; // eps so loose that the start already counts as settled
    }
    let end = duration as f64;

    // No frame list ending at 1 can beat this distance, so step to 1 at the very end and stay accurate before it.
    let gap = s.at(0, end).abs();
    let jump = gap > eps;
    let mut best = solve(&s, end, eps, jump);
    if jump && best.1 > gap * 1.01 {
        let other = solve(&s, end, gap, false);
        if other.1 < best.1 {
            best = other;
        }
    }
    Baked {
        duration,
        frames: best.0,
        max_error: best.1 as f32,
    }
}

/// Fewest frames within `tol`, or the smallest workable tolerance above it. Returns the frames and their real error.
fn solve(s: &Spring, end: f64, tol: f64, jump: bool) -> (Vec<(f32, f32)>, f64) {
    let tol = tol.max(1e-8 * s.bound(0, 0.0)); // f32 frames cannot be more accurate than this
    let attempt = |t: f64| {
        fit::fit(s, end, t, jump).map(|path| {
            let frames = to_frames(&path, end);
            let err = fit::measure(s, end, &frames, t);
            (frames, err)
        })
    };
    if let Some(mut best) = attempt(tol) {
        // Rounding to f32 (or the fixed end point) can cost a hair more than `tol`: aim slightly lower.
        let mut target = tol;
        let mut err = best.1;
        for _ in 0..6 {
            if jump || err <= tol {
                break;
            }
            target -= 2.0 * (err - tol);
            let Some(next) = (target > 0.0).then(|| attempt(target)).flatten() else {
                break;
            };
            err = next.1;
            if err < best.1 {
                best = next;
            }
        }
        return best;
    }
    // Ends: once the tolerance exceeds the whole swing, a couple of lines are enough.
    let (mut lo, mut hi) = (tol, tol * 2.0);
    let mut best = loop {
        if let Some(b) = attempt(hi) {
            break b;
        }
        lo = hi;
        hi *= 2.0;
    };
    for _ in 0..14 {
        let mid = 0.5 * (lo + hi);
        match attempt(mid) {
            Some(b) => {
                hi = mid;
                // With `jump` the closing step dominates the error, but the rest still gets closer to the spring.
                if jump || b.1 < best.1 {
                    best = b;
                }
            }
            None => lo = mid,
        }
    }
    best
}

fn to_frames(path: &[(f64, f64)], end: f64) -> Vec<(f32, f32)> {
    let mut out = vec![(0.0f32, 0.0f32)];
    for &(t, v) in &path[1..path.len() - 1] {
        let p = (t / end) as f32;
        if p > out[out.len() - 1].0 && p < 1.0 {
            out.push((p, v as f32));
        }
    }
    out.push((1.0, 1.0));
    out
}
