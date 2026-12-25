//! Exact motion of the spring. `n` is the derivative everywhere: 0 = distance from 1, 1 = velocity, 2 = acceleration.

pub struct Spring {
    /// f_n(t) = e^(-a t) (p[n] C(t) + q[n] S(t)), with C = cos/cosh(w t) and S = sin/sinh(w t) / w.
    a: f64,
    w: f64,
    k: f64,
    p: [f64; 3],
    q: [f64; 3],
    /// Over-damped only: f_n(t) = sum of m r^n e^(r t).
    modes: Option<[(f64, f64); 2]>,
}

impl Spring {
    pub fn new(k: f64, c: f64, v0: f64) -> Self {
        let a = c / 2.0;
        let (mut k, mut disc) = (k, a * a - k);
        // Critical: softening k by one part in 1e12 moves the position by about 1e-12 and avoids w = 0.
        if disc.abs() < 1e-12 * k {
            disc = 1e-12 * k;
            k = a * a - disc;
        }
        let w = disc.abs().sqrt();
        let y0 = -1.0;
        let modes = (disc > 0.0).then(|| {
            let slow = -k / (a + w); // same as w - a, without the cancellation
            let fast = -(a + w);
            [
                ((v0 - fast * y0) / (2.0 * w), slow),
                ((slow * y0 - v0) / (2.0 * w), fast),
            ]
        });
        Spring {
            a,
            w,
            k,
            p: [y0, v0, -k * y0 - c * v0],
            q: [
                v0 + a * y0,
                -(a * v0 + k * y0),
                (2.0 * a * a - k) * v0 + a * k * y0,
            ],
            modes,
        }
    }

    pub fn at(&self, n: usize, t: f64) -> f64 {
        match self.modes {
            Some(m) => m
                .iter()
                .map(|(m, r)| m * r.powi(n as i32) * (r * t).exp())
                .sum(),
            None => {
                let (sin, cos) = (self.w * t).sin_cos();
                (-self.a * t).exp() * (self.p[n] * cos + self.q[n] * sin / self.w)
            }
        }
    }

    /// A bound on |f_n| at `t` and at every later time.
    pub fn bound(&self, n: usize, t: f64) -> f64 {
        let (wide, rate) = match self.modes {
            Some(m) => (
                m.iter()
                    .map(|(m, r)| (m * r.powi(n as i32)).abs() * (r * t).exp())
                    .sum::<f64>(),
                -m[0].1,
            ),
            None => {
                let swing = self.p[0].hypot(self.q[0] / self.w) * self.k.sqrt().powi(n as i32);
                (swing * (-self.a * t).exp(), self.a)
            }
        };
        // `wide` explodes near critical damping; |C| <= 1 and |S| <= t hold there. NaN (rate 0) loses in `min`.
        let (p, q) = (self.p[n].abs(), self.q[n].abs());
        let peak = t.max(1.0 / rate - p / q);
        wide.min((p + q * peak) * (-rate * peak).exp())
    }

    /// The time after which |f_n| (n = 0 or 1) stays within `limit`, at most `cap`.
    pub fn settle(&self, n: usize, limit: f64, cap: f64) -> f64 {
        let out = |t: f64| self.at(n, t).abs() > limit;
        // First turning point of f_n, and the spacing of the later ones.
        let (first, step) = match self.modes {
            Some([(m0, r0), (m1, r1)]) => {
                let d = n as i32 + 1;
                let ratio = -(m1 * r1.powi(d)) / (m0 * r0.powi(d));
                // ln of a negative ratio is NaN: no turning point.
                (
                    Some(ratio.ln() / (r0 - r1)).filter(|t| *t > 0.0 && t.is_finite()),
                    f64::INFINITY,
                )
            }
            None => {
                let step = std::f64::consts::PI / self.w;
                let t = (-self.p[n + 1] * self.w / self.q[n + 1]).atan() / self.w;
                (Some(if t < 0.0 { t + step } else { t }), step)
            }
        };
        // f_n runs monotonically from `lo` (outside) to `hi` (inside), and stays inside after that.
        let (mut lo, hi) = match first {
            Some(t) if out(t) => {
                let shrink = self.a * step; // log of the ratio between neighbouring peaks
                let j = if self.modes.is_some() {
                    0.0
                } else {
                    ((self.at(n, t).abs() / limit).ln() / shrink).floor()
                };
                let lo = if j > 0.0 { t + j * step } else { t };
                (lo, lo + step)
            }
            _ if out(0.0) => (0.0, first.unwrap_or(f64::INFINITY)),
            _ => return 0.0,
        };
        let mut hi = hi.min(cap);
        if lo >= cap || out(hi) && hi == cap {
            return cap;
        }
        for _ in 0..60 {
            let mid = 0.5 * (lo + hi);
            if out(mid) { lo = mid } else { hi = mid }
        }
        hi
    }
}
