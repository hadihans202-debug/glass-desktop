use super::spring::Spring;
use super::{Baked, bake};

/// Independent of the crate's formulas: RK4 on x'' = -k (x - 1) - c x'. Calls `f(t, x, v)` at every step.
fn simulate(k: f32, c: f32, v0: f32, until: f64, steps: usize, mut f: impl FnMut(f64, f64, f64)) {
    let (k, c, h) = (k as f64, c as f64, until / steps as f64);
    let acc = |x: f64, v: f64| -k * (x - 1.0) - c * v;
    let (mut x, mut v) = (0.0, v0 as f64);
    f(0.0, x, v);
    for i in 1..=steps {
        let (x1, v1) = (v, acc(x, v));
        let (x2, v2) = (v + h / 2.0 * v1, acc(x + h / 2.0 * x1, v + h / 2.0 * v1));
        let (x3, v3) = (v + h / 2.0 * v2, acc(x + h / 2.0 * x2, v + h / 2.0 * v2));
        let (x4, v4) = (v + h * v3, acc(x + h * x3, v + h * v3));
        x += h / 6.0 * (x1 + 2.0 * x2 + 2.0 * x3 + x4);
        v += h / 6.0 * (v1 + 2.0 * v2 + 2.0 * v3 + v4);
        f(i as f64 * h, x, v);
    }
}

fn check_shape(b: &Baked) {
    let f = &b.frames;
    assert!((2..=64).contains(&f.len()), "{} frames", f.len());
    assert_eq!((f[0], f[f.len() - 1]), ((0.0, 0.0), (1.0, 1.0)));
    assert!(f.windows(2).all(|w| w[0].0 < w[1].0), "{f:?}");
    assert!(f.iter().all(|p| p.1.is_finite()));
    assert!(b.duration > 0.0 && b.duration <= 5.0 && b.max_error.is_finite());
}

/// Bakes, then compares with the simulation: error, `max_error`, settling. Returns the result.
fn check(k: f32, c: f32, v0: f32, eps: f32) -> Baked {
    let b = bake(k, c, v0, eps);
    let name = format!(
        "k={k} c={c} v0={v0} eps={eps}: {} frames, {} s, err {}",
        b.frames.len(),
        b.duration,
        b.max_error
    );
    check_shape(&b);
    let (d, e) = (b.duration as f64, eps as f64);
    let (mut seg, mut worst) = (0, 0.0f64);
    simulate(k, c, v0, d, 40_000, |t, x, _| {
        let p = t / d;
        while seg + 2 < b.frames.len() && p > b.frames[seg + 1].0 as f64 {
            seg += 1;
        }
        let [(p0, y0), (p1, y1)] =
            [b.frames[seg], b.frames[seg + 1]].map(|(p, v)| (p as f64, v as f64));
        worst = worst.max((y0 + (y1 - y0) * (p - p0) / (p1 - p0) - x).abs());
    });
    let slack = 1e-7 + 1e-3 * worst;
    assert!(
        (worst - b.max_error as f64).abs() < slack,
        "measured {worst}, {name}"
    );

    // Settled from `duration` on, and not before it.
    let (mut late, mut early) = (0.0f64, 0.0f64);
    simulate(k, c, v0, 8.0, 80_000, |t, x, v| {
        let off = ((x - 1.0).abs() / e).max(v.abs() / (e * 10.0));
        if t >= d {
            late = late.max(off);
        } else if t >= d - 2e-4 {
            early = early.max(off);
        }
    });
    if b.duration < 5.0 {
        assert!(late <= 1.0 + 1e-3, "late {late}, {name}");
        assert!(early >= 0.95, "early {early}, {name}");
    } else {
        assert!(late.max(early) >= 0.95, "capped too eagerly, {name}");
    }
    println!("{name}");
    b
}

#[test]
fn everyday_springs_meet_eps() {
    for (k, c) in [
        (170.0, 26.0),
        (300.0, 20.0),
        (400.0, 28.0),
        (100.0, 10.0),
        (1000.0, 40.0),
        (200.0, 60.0),
        (50.0, 100.0),
    ] {
        for v0 in [0.0, 8.0, -8.0] {
            for eps in [0.01, 0.002, 0.001] {
                let b = check(k, c, v0, eps);
                if b.duration < 5.0 {
                    assert!(b.max_error <= eps, "k={k} c={c} v0={v0} eps={eps} {b:?}");
                }
            }
        }
    }
}

#[test]
fn critical_and_nearly_critical_agree() {
    for v0 in [0.0, 20.0, -5.0, 10.0] {
        let exact = check(100.0, 20.0, v0, 0.001);
        assert!(exact.max_error <= 0.001);
        for c in [
            20.0f32.next_down(),
            20.0f32.next_up(),
            19.9999,
            20.0001,
            19.99,
            20.01,
        ] {
            let near = check(100.0, c, v0, 0.001);
            assert!(near.max_error <= 0.001);
            assert!((near.duration - exact.duration).abs() < 0.01);
            assert!(near.frames.len().abs_diff(exact.frames.len()) <= 1);
        }
    }
}

#[test]
fn formulas_match_simulation() {
    for (k, c, v0) in [
        (100.0, 20.0, 3.0),
        (100.0, 20.000002, 3.0),
        (100.0, 5.0, -4.0),
        (40.0, 50.0, 9.0),
        (90.0, 0.0, 1.0),
    ] {
        let s = Spring::new(k as f64, c as f64, v0 as f64);
        simulate(k, c, v0, 2.0, 20_000, |t, x, v| {
            assert!(
                (s.at(0, t) + 1.0 - x).abs() < 1e-7 && (s.at(1, t) - v).abs() < 1e-7,
                "{k} {c} {t} {} {}",
                s.at(0, t) + 1.0 - x,
                s.at(1, t) - v
            );
            assert!((s.at(2, t) + k as f64 * (x - 1.0) + c as f64 * v).abs() < 1e-5);
            for n in 0..3 {
                assert!(s.at(n, t).abs() <= s.bound(n, t) * (1.0 + 1e-9) + 1e-9);
            }
        });
    }
}

#[test]
fn undamped_is_capped_and_honest() {
    for k in [1.0, 10.0, 100.0, 400.0, 3000.0] {
        let b = check(k, 0.0, 0.0, 0.005);
        assert_eq!(b.duration, 5.0);
        assert!(b.max_error <= 2.0);
    }
    // Only the closing step to 1 may be far off; before it the frames follow the swing closely.
    let b = bake(100.0, 0.0, 0.0, 0.005);
    let before = b.frames[..b.frames.len() - 1].iter();
    let off = before
        .map(|&(p, x)| (1.0 - (p as f64 * 50.0).cos() - x as f64).abs())
        .fold(0.0, f64::max);
    println!(
        "undamped k=100 follows within {off}, {} frames",
        b.frames.len()
    );
    assert!(off < 0.04);
}

#[test]
fn too_strict_eps_gives_best_effort() {
    let b = check(300.0, 8.0, 0.0, 1e-5);
    assert!(b.max_error > 1e-5 && b.max_error < 0.02, "{}", b.max_error);
    assert!(b.frames.len() >= 60);
    // The same spring at that error must not need more frames, and well below it must fail.
    assert!(bake(300.0, 8.0, 0.0, b.max_error * 0.8).max_error > b.max_error * 0.8);
}

/// Frames needed when every corner lies on the curve and each line is stretched as far as it goes.
fn on_curve_frames(k: f32, c: f32, eps: f32, duration: f32) -> usize {
    let s = Spring::new(k as f64, c as f64, 0.0);
    let n = 4000;
    let at = |i: usize| s.at(0, duration as f64 * i as f64 / n as f64);
    let ok = |a: usize, b: usize| {
        (a..=b).all(|i| {
            (at(a) + (at(b) - at(a)) * (i - a) as f64 / (b - a) as f64 - at(i)).abs() <= eps as f64
        })
    };
    let (mut a, mut count) = (0, 1);
    while a < n {
        let mut b = a + 1;
        while b < n && ok(a, b + 1) {
            b += 1;
        }
        (a, count) = (b, count + 1);
    }
    count
}

#[test]
fn uses_clearly_fewer_frames_than_corners_on_the_curve() {
    for (k, c, eps) in [
        (300.0, 20.0, 0.001),
        (170.0, 26.0, 0.002),
        (100.0, 10.0, 0.002),
    ] {
        let b = bake(k, c, 0.0, eps);
        let plain = on_curve_frames(k, c, eps, b.duration);
        println!(
            "k={k} c={c} eps={eps}: {} frames, corners on curve {plain}",
            b.frames.len()
        );
        assert!(b.frames.len() as f64 <= plain as f64 * 0.8 + 1.0);
    }
}

#[test]
fn invalid_input_is_linear() {
    let (nan, inf) = (f32::NAN, f32::INFINITY);
    for (k, c, v0, eps) in [
        (0.0, 1.0, 0.0, 0.01),
        (-5.0, 1.0, 0.0, 0.01),
        (nan, 1.0, 0.0, 0.01),
        (inf, 1.0, 0.0, 0.01),
        (100.0, nan, 0.0, 0.01),
        (100.0, -1.0, 0.0, 0.01),
        (100.0, inf, 0.0, 0.01),
        (100.0, 1.0, nan, 0.01),
        (100.0, 1.0, inf, 0.01),
        (100.0, 1.0, 0.0, 0.0),
        (100.0, 1.0, 0.0, -0.1),
        (100.0, 1.0, 0.0, nan),
    ] {
        let b = bake(k, c, v0, eps);
        assert_eq!((b.duration, b.frames), (0.2, vec![(0.0, 0.0), (1.0, 1.0)]));
    }
}

#[test]
fn extreme_values_stay_well_formed_and_quick() {
    let mut slowest = (std::time::Duration::ZERO, String::new());
    for k in [f32::MIN_POSITIVE, 1.0, 1e4, 1e8, f32::MAX] {
        for c in [0.0, 1e-3, 1.0, 1e6, f32::MAX] {
            for v0 in [0.0, 30.0, -1e4, f32::MAX] {
                for eps in [f32::MIN_POSITIVE, 1e-3, 2.0, f32::MAX] {
                    let start = std::time::Instant::now();
                    let b = bake(k, c, v0, eps);
                    let took = start.elapsed();
                    if took > slowest.0 {
                        slowest = (took, format!("k={k} c={c} v0={v0} eps={eps}"));
                    }
                    check_shape(&b);
                }
            }
        }
    }
    println!("slowest (debug): {slowest:?}");
}

/// A wide sweep: whenever `max_error` is above eps, there has to be a reason for it.
#[test]
fn random_sweep() {
    let mut seed = 0x9E37_79B9_7F4A_7C15u64;
    let mut rnd = |lo: f32, hi: f32| {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        lo * (hi / lo).powf((seed >> 40) as f32 / (1u64 << 24) as f32)
    };
    for i in 0..300 {
        let (k, ratio, eps) = (rnd(5.0, 5000.0), rnd(0.02, 5.0), rnd(1e-4, 0.05));
        let v0 = [0.0, 1.0, -1.0][i % 3] * rnd(0.1, 60.0);
        let b = check(k, 2.0 * ratio * k.sqrt(), v0, eps);
        assert!(
            b.max_error <= eps || b.frames.len() >= 60 || b.duration == 5.0,
            "{b:?}"
        );
    }
}
