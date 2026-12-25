//! Fewest-links polyline through the corridor spring +- tol (greedy farthest-reaching line, after Imai & Iri).
//! Corners may lie off the curve, which needs about 30 % fewer frames than corners on it.

use super::spring::Spring;
use super::{JUMP, MAX_FRAMES};

type Point = (f64, f64);

/// 64 lines cover far fewer samples than this, so running out means "does not fit" or "only a tail near 1 is left".
const MAX_SAMPLES: usize = 4096;
/// Share of the tolerance given up for the bend of the curve between two samples.
const SAG: f64 = 1.0 / 64.0;

#[derive(Clone, Copy)]
struct Line {
    at: Point,
    slope: f64,
    /// Index of the touched point on the other side, and on this side (always the later of the two).
    pivot: usize,
    touch: usize,
}

impl Line {
    fn y(&self, t: f64) -> f64 {
        self.at.1 + self.slope * (t - self.at.0)
    }
}

/// A finished line and the time window in which the next one has to take over.
struct Link {
    line: Line,
    from: f64,
    to: f64,
}

/// Side 0 is the lower wall, side 1 the upper. `lines[1]` is the steepest line that fits so far (it touches the upper
/// wall last), `lines[0]` the least steep.
struct Funnel {
    walls: [Vec<Point>; 2],
    lines: [Option<Line>; 2],
    links: Vec<Link>,
}

const SIGN: [f64; 2] = [-1.0, 1.0];

impl Funnel {
    fn new(start: Point) -> Self {
        Funnel {
            walls: [vec![start], vec![start]],
            lines: [None, None],
            links: Vec::new(),
        }
    }

    fn step(&mut self, t: f64, wall: [f64; 2]) {
        for side in 0..2 {
            // The line leaning furthest away from this wall crosses it: no single line gets past `t`.
            if let Some(line) =
                self.lines[1 - side].filter(|l| SIGN[side] * (l.y(t) - wall[side]) > 0.0)
            {
                self.break_at(line, side, t, wall[side]);
                break;
            }
        }
        for side in 0..2 {
            let p = (t, wall[side]);
            let old = self.lines[side];
            if old.is_none_or(|l| SIGN[side] * (l.y(t) - p.1) > 0.0) {
                self.lines[side] = Some(self.tangent(side, p, old.map_or(0, |l| l.pivot)));
            }
        }
        for side in 0..2 {
            self.walls[side].push((t, wall[side]));
        }
    }

    /// The outermost line of `side` that ends in `p` and still clears the other wall.
    fn tangent(&self, side: usize, p: Point, first: usize) -> Line {
        let touch = self.walls[side].len();
        let mut best = Line {
            at: p,
            slope: SIGN[side] * f64::INFINITY,
            pivot: first,
            touch,
        };
        for (i, q) in self.walls[1 - side].iter().enumerate().skip(first) {
            let slope = (p.1 - q.1) / (p.0 - q.0);
            if q.0 < p.0 && SIGN[side] * (best.slope - slope) >= 0.0 {
                best = Line {
                    slope,
                    pivot: i,
                    ..best
                };
            }
        }
        best
    }

    /// Ends the current link with `line`, which leaves through wall `side` just before `t`.
    fn break_at(&mut self, line: Line, side: usize, t: f64, wall: f64) {
        let prev = self.walls[side][self.walls[side].len() - 1];
        let (d0, d1) = (line.y(prev.0) - prev.1, line.y(t) - wall);
        let exit = prev.0 + (t - prev.0) * (d0 / (d0 - d1)).clamp(0.0, 1.0 - 1e-6);
        let from = self.walls[1 - side][line.touch].0;
        self.links.push(Link {
            line,
            from,
            to: exit,
        });

        // The next line has to cross this one between its last touch and its exit. Keeping the far wall from the touch
        // on, and starting the near wall at the exit, says exactly that.
        self.walls[1 - side].drain(..line.touch);
        self.walls[side] = vec![(exit, line.y(exit))];
        self.lines[1 - side] = None;
        self.lines[side] = Some(Line {
            pivot: 0,
            touch: 0,
            ..line
        });
    }

    fn finish(self, end: f64) -> Vec<Point> {
        let mut path = vec![(0.0, 0.0)];
        let last = self.lines[1].expect("at least one step was made");
        let nexts = self.links.iter().skip(1).map(|l| l.line).chain([last]);
        for (link, next) in self.links.iter().zip(nexts) {
            let a = link.line;
            let t = a.at.0 + (next.y(a.at.0) - a.at.1) / (a.slope - next.slope);
            let t = if t.is_nan() {
                link.to
            } else {
                t.clamp(link.from, link.to)
            };
            path.push((t, a.y(t)));
        }
        path.push((end, last.y(end)));
        path
    }
}

/// Time step over which the curve bends away from its chord by at most `sag`.
fn stride(s: &Spring, t: f64, sag: f64) -> f64 {
    (8.0 * sag / s.bound(2, t)).sqrt()
}

/// Corners (time, value) from (0, 0) to (end, 1) within `tol` of the spring, or None if that takes over 64 frames.
/// With `jump` only the final step to 1 may leave the corridor.
pub fn fit(s: &Spring, end: f64, tol: f64, jump: bool) -> Option<Vec<Point>> {
    let stop = if jump { end * (1.0 - JUMP) } else { end };
    let wall = tol * (1.0 - SAG);
    let mut funnel = Funnel::new((0.0, 0.0));
    let (mut t, mut samples) = (0.0, 0);
    loop {
        t += stride(s, t, tol * SAG);
        samples += 1;
        let tail = samples == MAX_SAMPLES && t < stop;
        if tail && s.bound(0, t) > tol {
            return None;
        }
        let last = tail || t >= stop;
        t = t.min(stop);
        let x = 1.0 + s.at(0, t);
        funnel.step(
            t,
            if last && (tail || !jump) {
                [1.0, 1.0]
            } else {
                [x - wall, x + wall]
            },
        );

        let extra = (tail || jump) as usize;
        if funnel.links.len() + 2 + extra > MAX_FRAMES {
            return None;
        }
        if last {
            let mut path = funnel.finish(t);
            if extra == 1 {
                path.push((end, 1.0));
            }
            return Some(path);
        }
    }
}

/// Largest distance between the finished frames and the spring.
pub fn measure(s: &Spring, end: f64, frames: &[(f32, f32)], tol: f64) -> f64 {
    let mut worst = 0.0f64;
    let mut samples = 0;
    for (i, pair) in frames.windows(2).enumerate() {
        let [(t0, v0), (t1, v1)] = [pair[0], pair[1]].map(|(p, v)| (p as f64 * end, v as f64));
        let slope = (v1 - v0) / (t1 - t0);
        let error = |t: f64| (1.0 + s.at(0, t) - v0 - slope * (t - t0)).abs();
        let drift = |t: f64| s.at(1, t) - slope;
        worst = worst.max(error(t0)).max(error(t1));
        let mut t = t0;
        while t < t1 {
            let next = (t + stride(s, t, tol * SAG)).min(t1);
            worst = worst.max(error(next));
            if drift(t) * drift(next) < 0.0 {
                let (mut lo, mut hi) = (t, next);
                for _ in 0..30 {
                    let mid = 0.5 * (lo + hi);
                    if drift(lo) * drift(mid) <= 0.0 {
                        hi = mid
                    } else {
                        lo = mid
                    }
                }
                worst = worst.max(error(lo));
            }
            t = next;
            samples += 1;
            if samples > 4 * MAX_SAMPLES {
                // Too many swings to visit: use the bound on the spring plus the distance of the frames from 1.
                let here = (v0 + slope * (t - t0) - 1.0).abs();
                let rest = frames[i + 1..]
                    .iter()
                    .fold(here, |m, f| m.max((f.1 as f64 - 1.0).abs()));
                return worst.max(s.bound(0, t) + rest);
            }
        }
    }
    worst
}
