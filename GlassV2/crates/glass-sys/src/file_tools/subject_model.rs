//! The subject of a picture by the owner's model file (U2-Net small), for [`lift`](super::lift).
//! Without the file, or when Windows cannot run it in time, the caller uses its colours instead.
use super::{
    engine::{DEVICES, Engine, model},
    subject::{Small, between, one_part},
};
use std::{
    path::Path,
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    time::Duration,
};

/// The model's one input size, both ways.
const SIDE: usize = 320;
/// The hand is waiting on the picture: longer than this and the colours answer.
const LIMIT: Duration = Duration::from_secs(4);

/// One run at a time. A run that hangs keeps this, so later presses go to the colours at once.
static BUSY: AtomicBool = AtomicBool::new(false);
struct Turn;
impl Drop for Turn {
    fn drop(&mut self) {
        BUSY.store(false, Ordering::Release)
    }
}

/// The subject that dot `press` of a `size` copy of the picture lies on, for each dot of that
/// copy. `None` = no model, or no subject there.
pub(super) fn under(
    bgra: &[u8],
    picture: (usize, usize),
    (w, h): (usize, usize),
    press: usize,
) -> Option<Vec<bool>> {
    let file = model("u2netp", "u2netp.onnx")?;
    if BUSY.swap(true, Ordering::AcqRel) {
        return None;
    }
    let turn = Turn;
    let input = planes(&Small::new(bgra, picture, SIDE));
    let (say, told) = mpsc::channel();
    crate::named("glass-subject", move || {
        let _turn = turn;
        let _ = say.send(run(&file, &input));
    });
    let mask = told.recv_timeout(LIMIT).ok()??;
    let mut on = fitted(&mask, (w, h));
    if !on[press] {
        return None;
    }
    one_part(&mut on, w, h, Some(press));
    Some(on)
}
/// Planes of red, green and blue, stretched to the square and normalised as it was trained.
fn planes(small: &Small) -> Vec<f32> {
    let most = small.rgb.iter().flatten().copied().fold(1., f32::max);
    let mut out = Vec::with_capacity(SIDE * SIDE * 3);
    for (c, (mean, spread)) in [(0.485, 0.229), (0.456, 0.224), (0.406, 0.225)]
        .into_iter()
        .enumerate()
    {
        for y in 0..SIDE {
            for x in 0..SIDE {
                let v = mixed(
                    |i| small.rgb[i][c],
                    (x, y),
                    (SIDE, SIDE),
                    (small.w, small.h),
                );
                out.push((v / most - mean) / spread);
            }
        }
    }
    out
}
/// Dot `x`, `y` of a picture `to` large, between the four nearest of one `from` large.
fn mixed(
    at: impl Fn(usize) -> f32,
    (x, y): (usize, usize),
    to: (usize, usize),
    from: (usize, usize),
) -> f32 {
    let (x0, x1, fx) = between(x, to.0, from.0);
    let (y0, y1, fy) = between(y, to.1, from.1);
    let row = |y: usize| at(y * from.0 + x0) * (1. - fx) + at(y * from.0 + x1) * fx;
    row(y0) * (1. - fy) + row(y1) * fy
}
fn fitted(mask: &[f32], (w, h): (usize, usize)) -> Vec<bool> {
    (0..w * h)
        .map(|i| mixed(|i| mask[i], (i % w, i / w), (w, h), (SIDE, SIDE)) > 0.5)
        .collect()
}
/// The mask, 0..1, from the first device that gives a sound one.
fn run(file: &Path, input: &[f32]) -> Option<Vec<f32>> {
    let _com = crate::status::Worker::new().ok()?;
    DEVICES.into_iter().find_map(|on| {
        let out = Engine::load(file, on).and_then(|e| e.run([SIDE, SIDE], input));
        stretched(out.ok()?)
    })
}
/// Stretched to 0..1. `None` when it is no mask, or the model saw nothing that stands out.
fn stretched(mut mask: Vec<f32>) -> Option<Vec<f32>> {
    if mask.len() != SIDE * SIDE || !mask.iter().all(|v| v.is_finite()) {
        return None;
    }
    let low = mask.iter().copied().fold(f32::MAX, f32::min);
    let high = mask.iter().copied().fold(f32::MIN, f32::max);
    if high < 0.5 || high <= low {
        return None;
    }
    for v in &mut mask {
        *v = (*v - low) / (high - low);
    }
    Some(mask)
}

#[cfg(test)]
mod tests {
    use super::super::{
        engine::alone,
        subject::tests::{disc, drawn, overlap},
    };
    use super::*;
    use std::time::Instant;

    #[test]
    fn a_mask_without_a_subject_or_with_broken_numbers_is_refused() {
        let mut mask = vec![0.1; SIDE * SIDE];
        assert!(stretched(mask.clone()).is_none(), "nothing stands out");
        assert!(stretched(vec![0.9; 9]).is_none(), "wrong size");
        mask[7] = 0.6;
        assert_eq!(stretched(mask.clone()).expect("a mask")[6..8], [0., 1.]);
        mask[8] = f32::NAN;
        assert!(stretched(mask).is_none());
    }
    /// The real load test of the owner's model file; passes, doing nothing, without one.
    #[test]
    fn the_subject_model_loads_and_runs_in_windows() {
        let Some(file) = model("u2netp", "u2netp.onnx") else {
            return;
        };
        if !alone("file_tools::subject_model::tests::the_subject_model_loads_and_runs_in_windows") {
            return;
        }
        let ball = |x, y| disc(x, y, 250, 170, 80);
        let picture = drawn(512, 341, |x, y| {
            if ball(x, y) {
                [240, 220, 180]
            } else {
                [20, 24, 30]
            }
        });
        {
            let _com = crate::status::Worker::new().expect("com");
            let input = planes(&Small::new(&picture, (512, 341), SIDE));
            for on in DEVICES {
                let start = Instant::now();
                let engine = match Engine::load(&file, on) {
                    Ok(engine) => engine,
                    // A code, never a path.
                    Err(e) => {
                        println!(
                            "subject model, device {}: does NOT load: {:08x}",
                            on.0,
                            e.code().0
                        );
                        continue;
                    }
                };
                println!(
                    "subject model, device {}: loaded in {:?}",
                    on.0,
                    start.elapsed()
                );
                for _ in 0..2 {
                    let start = Instant::now();
                    let out = engine.run([SIDE, SIDE], &input).expect("a run");
                    let took = start.elapsed();
                    let on: Vec<u8> = fitted(&stretched(out).expect("a mask"), (512, 341))
                        .iter()
                        .map(|o| u8::from(*o) * 255)
                        .collect();
                    let share = overlap(&on, 512, ball);
                    println!("subject model: ran in {took:?}, disc {share:.3}");
                    assert!(share > 0.9, "{share}");
                }
            }
        }
        // As the feature calls it.
        let start = Instant::now();
        let on = under(&picture, (512, 341), (256, 171), 85 * 256 + 125).expect("the disc");
        println!("subject model: the whole cut took {:?}", start.elapsed());
        assert!(on[85 * 256 + 125] && !on[0]);
        assert!(under(&picture, (512, 341), (256, 171), 0).is_none());
    }
}
