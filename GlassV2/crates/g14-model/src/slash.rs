//! The lid light (ASUS Slash) as the model shows it: how bright each of its seven segments is.
//! The patterns are drawn after their names; the real strip's exact steps are not published.

/// One run of a pattern.
const RUN: u64 = 1400;
/// G-Helper's order of names: "Static" is the one that does not move.
pub const STATIC: usize = 15;

fn hash(n: u64) -> f32 {
    (n.wrapping_mul(0x9E37_79B9_7F4A_7C15) >> 48) as f32 / 65535.
}
/// Segment light 0..1, `ms` after the pattern began; `pause` seconds of dark between two runs.
/// `pattern` counts G-Helper's 19 names.
pub fn levels(pattern: usize, ms: u64, pause: u8) -> [f32; 7] {
    if pattern == STATIC {
        return [1.; 7];
    }
    let cycle = RUN + u64::from(pause.min(5)) * 1000;
    let at = ms % cycle;
    if at >= RUN {
        return [0.; 7];
    }
    let p = at as f32 / RUN as f32;
    let run = ms / cycle;
    let step = (p * 14.) as u64;
    let wave = |x: f32| 0.5 + 0.5 * (std::f32::consts::TAU * x).cos();
    std::array::from_fn(|i| {
        let x = i as f32 / 6.;
        // A soft spot at `c` (0..1 along the strip).
        let spot = |c: f32, wide: f32| (1. - (x - c).abs() / wide).max(0.);
        let v = match pattern {
            // Bounce
            0 => spot(1. - (2. * p - 1.).abs(), 0.28),
            // Slash
            1 => spot(p * 1.6 - 0.3, 0.2).max(spot(p * 1.6 - 0.8, 0.2)),
            // Loading: fills, then empties from the same end.
            2 => f32::from(u8::from(if p < 0.5 {
                x <= p * 2.2
            } else {
                x >= (p - 0.5) * 2.2
            })),
            // Bit Stream
            3 => f32::from(u8::from(hash(i as u64 + step) > 0.5)),
            // Transmission: pairs running.
            4 => f32::from(u8::from((i as u64 + step) % 4 < 2)),
            // Flow
            5 => wave(x - p),
            // Flux
            6 => wave(2. * x + p),
            // Phantom: a slow breath.
            7 => 1. - wave(p),
            // Spectrum
            8 => wave(x * 0.5 + p) * wave(x * 1.5 - 2. * p) + 0.1,
            // Hazard
            9 => f32::from(u8::from((i as u64 + step / 2).is_multiple_of(2))),
            // Interfacing: in from both ends.
            10 => spot(p * 0.5, 0.2).max(spot(1. - p * 0.5, 0.2)),
            // Ramp
            11 => (p * 1.5 - x * 0.5).clamp(0., 1.),
            // Game Over: empties one by one.
            12 => f32::from(u8::from(x <= 1. - p * 1.2)),
            // Start: opens from the middle.
            13 => f32::from(u8::from((x - 0.5).abs() <= p * 0.6)),
            // Buzzer
            14 => f32::from(u8::from(step.is_multiple_of(2))),
            // FX1
            16 => spot(p, 0.45),
            // FX2
            17 => f32::from(u8::from(hash(run * 31 + step * 7 + i as u64) > 0.7)),
            // FX3
            _ => wave(3. * x - 2. * p),
        };
        v.clamp(0., 1.)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_pattern_runs_pauses_and_repeats() {
        let mut runs = vec![];
        for pattern in 0..19 {
            let run: Vec<[f32; 7]> = (0..28).map(|i| levels(pattern, i * 50, 0)).collect();
            assert!(
                run.iter().flatten().all(|v| (0. ..=1.).contains(v)),
                "{pattern}"
            );
            assert!(
                run.iter().flatten().any(|v| *v > 0.5),
                "{pattern} never lights"
            );
            assert_eq!(
                pattern == STATIC,
                run.iter().all(|l| *l == run[0]),
                "{pattern}"
            );
            assert!(!runs.contains(&run), "{pattern} is another's twin");
            runs.push(run);
            // Dark between two runs, and the next run comes.
            if pattern != STATIC {
                assert_eq!(levels(pattern, RUN + 500, 2), [0.; 7]);
                assert_eq!(
                    levels(pattern, RUN + 2000, 2) != [0.; 7],
                    levels(pattern, 0, 0) != [0.; 7]
                );
            }
        }
    }
}
