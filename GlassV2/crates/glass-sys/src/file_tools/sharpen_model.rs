//! "Make sharper" by the owner's model file (Real-ESRGAN General x4v3): the picture four times as
//! large, worked in tiles. Without the file, or when Windows cannot run it in time, the caller
//! uses its own enlarge and sharpen instead. The file as published (IR 10, opset 21, its weights in
//! a second file) does NOT load in Windows' engine: 80070057 on the graphics chip and on the
//! processor (27 Dec 2026). A copy of it as IR 8, opset 17 with the weights inside loads and runs.
use super::{
    engine::{DEVICES, Engine, model},
    sharpen,
};
use std::{
    path::Path,
    sync::mpsc,
    time::{Duration, Instant},
};

pub(super) const TIMES: usize = 4;
/// The model's one input size, both ways.
const TILE: usize = 128;
/// Neighbouring tiles share this many dots, and fade into each other over them.
const OVER: usize = 16;
/// No sign of life (loading, or one tile) for this long: given up.
const STUCK: Duration = Duration::from_secs(20);
/// The most one picture may take, judged after the first tiles.
const LIMIT: Duration = Duration::from_secs(60);

enum Told {
    /// Tiles done, of how many. A new start (another device) begins at 0 again.
    Step(usize, usize),
    Done(Option<Vec<u8>>),
}

/// The premultiplied BGRA picture, [`TIMES`] as wide and high. `each(done, all)` hears of every
/// tile; false stops. `None` = no model, stopped, or it did not work.
pub(super) fn enlarge(
    dots: &[u8],
    size: (u32, u32),
    each: &mut dyn FnMut(usize, usize) -> bool,
) -> Option<Vec<u8>> {
    // One file: the weights are inside.
    let file = model("real-esrgan-x4v3", "real_esrgan_general_x4v3.onnx")?;
    let dots = dots.to_vec();
    let (say, told) = mpsc::channel();
    // On a thread that can be left behind: a run in Windows' engine cannot be stopped.
    crate::named("glass-sharpen", move || {
        let made = run(&file, &dots, size, &mut |done, all| {
            say.send(Told::Step(done, all)).is_ok()
        });
        let _ = say.send(Told::Done(made));
    });
    let mut start = Instant::now();
    loop {
        match told.recv_timeout(STUCK).ok()? {
            Told::Done(made) => return made,
            Told::Step(done, all) => {
                if done == 0 {
                    start = Instant::now();
                }
                let slow = done >= 4 && start.elapsed() * all as u32 / done as u32 > LIMIT;
                if slow || !each(done, all) {
                    return None;
                }
            }
        }
    }
}
fn run(
    file: &Path,
    dots: &[u8],
    size: (u32, u32),
    each: &mut dyn FnMut(usize, usize) -> bool,
) -> Option<Vec<u8>> {
    let _com = crate::status::Worker::new().ok()?;
    let mut stopped = false;
    for on in DEVICES {
        let Ok(engine) = Engine::load(file, on) else {
            continue;
        };
        let made = tiles(
            dots,
            size,
            &mut |done, all| {
                stopped = !each(done, all);
                !stopped
            },
            &|planes| engine.run([TILE, TILE], planes).ok(),
        );
        if made.is_some() || stopped {
            return made;
        }
    }
    None
}
/// Where the tiles start along one side; the last one ends with the picture.
fn starts(side: usize) -> Vec<usize> {
    let last = side.saturating_sub(TILE);
    (0..last).step_by(TILE - OVER).chain([last]).collect()
}
/// `model` turns the planes (red, green, blue, 0..1) of one tile into those of the large tile.
fn tiles(
    dots: &[u8],
    (w, h): (u32, u32),
    each: &mut dyn FnMut(usize, usize) -> bool,
    model: &dyn Fn(&[f32]) -> Option<Vec<f32>>,
) -> Option<Vec<u8>> {
    const BIG: usize = TILE * TIMES;
    let clear = dots.as_chunks::<4>().0.iter().any(|p| p[3] < 255);
    let big = (w * TIMES as u32, h * TIMES as u32);
    // The model knows no see-through: that part grows the plain way.
    let mut out = if clear {
        sharpen::enlarge(dots, (w, h), big)
    } else {
        vec![255; dots.len() * TIMES * TIMES]
    };
    let (w, h, nw, nh) = (w as usize, h as usize, big.0 as usize, big.1 as usize);
    let (across, down) = (starts(w), starts(h));
    let all = across.len() * down.len();
    let mut done = 0;
    let mut planes = vec![0f32; TILE * TILE * 3];
    // How much of a new dot shows over the tile before it.
    let fade = |i: usize, first: bool| {
        if first {
            1.
        } else {
            ((i as f32 + 0.5) / (OVER * TIMES) as f32).min(1.)
        }
    };
    if !each(0, all) {
        return None;
    }
    for &top in &down {
        for &left in &across {
            for (i, v) in planes.iter_mut().enumerate() {
                let (c, x, y) = (i / (TILE * TILE), i % TILE, i / TILE % TILE);
                // A picture smaller than a tile is filled up with its last row and column.
                let at = (top + y).min(h - 1) * w + (left + x).min(w - 1);
                *v = f32::from(dots[at * 4 + 2 - c]) / 255.;
            }
            let made = model(&planes)?;
            let mean = |v: &[f32]| v.iter().sum::<f32>() / v.len() as f32;
            // The engine can run a model wrongly without an error (seen with another one here):
            // the same picture, only larger, keeps its brightness. (NaN fails too.)
            let near = made.len() == BIG * BIG * 3 && (mean(&made) - mean(&planes)).abs() < 0.1;
            if !near {
                return None;
            }
            let (x0, y0) = (left * TIMES, top * TIMES);
            for y in 0..BIG.min(nh - y0) {
                let down = fade(y, top == 0);
                for x in 0..BIG.min(nw - x0) {
                    let part = down * fade(x, left == 0);
                    let to = &mut out[((y0 + y) * nw + x0 + x) * 4..][..4];
                    for c in 0..3 {
                        let new = made[(2 - c) * BIG * BIG + y * BIG + x] * 255.;
                        let v = f32::from(to[c]) * (1. - part) + new * part;
                        to[c] = (v.round() as u8).min(to[3]);
                    }
                }
            }
            done += 1;
            if !each(done, all) {
                return None;
            }
        }
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::super::engine::alone;
    use super::*;

    /// A model that only repeats each dot.
    fn plain(planes: &[f32]) -> Option<Vec<f32>> {
        let big = TILE * TIMES;
        Some(
            (0..big * big * 3)
                .map(|i| {
                    let (c, x, y) = (i / (big * big), i % big, i / big % big);
                    planes[c * TILE * TILE + y / TIMES * TILE + x / TIMES]
                })
                .collect(),
        )
    }
    #[test]
    fn tiles_meet_without_a_seam_and_can_be_stopped() {
        assert_eq!(starts(100), [0]);
        assert_eq!(starts(128), [0]);
        assert_eq!(starts(300), [0, 112, 172]);
        for (w, h) in [(300, 130), (20, 9), (128, 240)] {
            let dots: Vec<u8> = (0..w * h)
                .flat_map(|i| [(i % w % 200) as u8, (i / w % 90) as u8 * 2, 77, 255])
                .collect();
            let mut steps = Vec::new();
            let mut each = |done, all| {
                steps.push((done, all));
                true
            };
            let big = tiles(&dots, (w, h), &mut each, &plain).expect("large");
            let all = starts(w as usize).len() * starts(h as usize).len();
            assert_eq!(steps.first(), Some(&(0, all)));
            assert_eq!(steps.last(), Some(&(all, all)));
            assert_eq!(big.len(), dots.len() * 16);
            for (i, p) in big.as_chunks::<4>().0.iter().enumerate() {
                let (x, y) = (i % (w as usize * 4) / 4, i / (w as usize * 4) / 4);
                assert_eq!(p[..], dots[(y * w as usize + x) * 4..][..4], "{x} {y}");
            }
            assert!(tiles(&dots, (w, h), &mut |done, _| done < 1, &plain).is_none());
            // Black instead of the picture, broken numbers, or too few.
            for bad in [
                vec![0.; 512 * 512 * 3],
                vec![f32::NAN; 512 * 512 * 3],
                vec![],
            ] {
                let model = |_: &[f32]| Some(bad.clone());
                assert!(tiles(&dots, (w, h), &mut |_, _| true, &model).is_none());
            }
        }
        // See-through stays so, with no colour above its alpha.
        let clear = [200, 100, 50, 255, 0, 0, 0, 0].repeat(32);
        let big = tiles(&clear, (8, 8), &mut |_, _| true, &plain).expect("large");
        let dots = big.as_chunks::<4>().0;
        assert!(dots.iter().all(|p| p[0].max(p[1]).max(p[2]) <= p[3]));
        assert!(dots.iter().any(|p| p[3] == 0));
    }
    /// The real load test of the owner's model file: fails when no device runs it. Passes, doing
    /// nothing, without the file.
    #[test]
    fn the_sharper_model_loads_and_runs_in_windows() {
        let Some(file) = model("real-esrgan-x4v3", "real_esrgan_general_x4v3.onnx") else {
            return;
        };
        if !alone("file_tools::sharpen_model::tests::the_sharper_model_loads_and_runs_in_windows") {
            return;
        }
        // Checks of 8 dots, two tiles wide.
        let (w, h) = (200u32, 100u32);
        let check = |x: u32, y: u32| (x / 8 + y / 8).is_multiple_of(2);
        let dots: Vec<u8> = (0..w * h)
            .flat_map(|i| {
                let v = if check(i % w, i / w) { 220 } else { 30 };
                [v, v, v, 255]
            })
            .collect();
        let _com = crate::status::Worker::new().expect("com");
        for on in DEVICES {
            let start = Instant::now();
            let engine = match Engine::load(&file, on) {
                Ok(engine) => engine,
                Err(e) => {
                    // A code, never a path.
                    println!(
                        "sharper model, device {}: does NOT load: {:08x}",
                        on.0,
                        e.code().0
                    );
                    continue;
                }
            };
            println!(
                "sharper model, device {}: loaded in {:?}",
                on.0,
                start.elapsed()
            );
            let planes = vec![0.5; TILE * TILE * 3];
            for _ in 0..3 {
                let start = Instant::now();
                match engine.run([TILE, TILE], &planes) {
                    Ok(_) => println!("sharper model: one tile in {:?}", start.elapsed()),
                    Err(e) => println!("sharper model: does NOT run: {:08x}", e.code().0),
                }
            }
        }
        let start = Instant::now();
        let big = enlarge(&dots, (w, h), &mut |_, _| true).expect("loads and runs on a device");
        println!(
            "sharper model: the whole picture took {:?}",
            start.elapsed()
        );
        assert_eq!(big.len(), dots.len() * 16);
        // Every check's middle has its own colour.
        for y in (4..h).step_by(8) {
            for x in (4..w).step_by(8) {
                let v = big[((y * 4 * w * 4 + x * 4) * 4) as usize];
                assert_eq!(v > 125, check(x, y), "{x} {y}: {v}");
            }
        }
        assert!(
            enlarge(&dots, (w, h), &mut |_, _| false).is_none(),
            "stopped"
        );
    }
}
