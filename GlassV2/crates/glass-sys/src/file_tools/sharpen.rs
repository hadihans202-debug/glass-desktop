//! "Make sharper": a larger, crisper copy of one picture. "2x larger" is made by the owner's model
//! file ([`sharpen_model`](super::sharpen_model)) when it is there and runs, else by the plain
//! enlarge and sharpen here, which add no new detail; "Same size" is always the plain one. Like "Hide
//! private parts" it is a window, not a job: [`open`] starts `GlassV2.exe --sharpen <our process
//! id>` (the window is `desktop_extras`'), which reads the picture once, shows before and after,
//! and saves a copy beside the original.
use super::{
    Tool, Why, cover, out,
    picture::{Format, MAX_AREA, Picture, Save, Source},
    subject::between,
};
use std::path::{Path, PathBuf};

/// Opens the window for one picture. The caller has just been clicked.
pub fn open(file: &Path) -> Result<(), Why> {
    cover::window(Tool::Sharper, "--sharpen", file)
}
/// In the window's process: the picture it was started for.
pub fn asked() -> Option<PathBuf> {
    cover::given(Tool::Sharper)
}

/// Both sides of the line, same size, premultiplied BGRA.
pub struct Pair {
    pub size: (u32, u32),
    /// The plain enlarged picture (or the picture itself).
    pub before: Vec<u8>,
    pub after: Vec<u8>,
}
/// The picture from the one time it was read. Every call needs a multithreaded COM thread
/// ([`crate::status::Worker`]), so none may run on a window's thread.
pub struct Original {
    path: PathBuf,
    zone: Option<u8>,
    jpg: bool,
    /// As read: 12 megapixels at most.
    pub size: (u32, u32),
    /// Larger than 12 megapixels, so the copy gets 12.
    pub shrunk: bool,
    dots: Vec<u8>,
}
impl Original {
    pub fn read(path: &Path) -> Result<Self, Why> {
        if out::online_only(path).map_err(|_| Why::Gone)? {
            return Err(Why::Online);
        }
        let source = Source::open(path)?;
        let jpg = source.format == Format::Jpeg;
        let picture = source.read(MAX_AREA)?;
        Ok(Self {
            path: path.to_owned(),
            zone: out::zone(path),
            jpg,
            size: (picture.width, picture.height),
            shrunk: picture.shrunk,
            dots: picture.dots().to_vec(),
        })
    }
    /// "2x larger" only when the result stays within 12 megapixels.
    pub fn can_double(&self) -> bool {
        u64::from(self.size.0) * u64::from(self.size.1) * 4 <= MAX_AREA
    }
    /// Takes up to a minute for a large picture: on a worker.
    pub fn make(&self, twice: bool) -> Pair {
        self.make_with(twice, &mut |_, _| true)
            .expect("never stopped")
    }
    /// [`make`](Self::make) that tells how far it is: `each(done, all)` parts. False from it stops
    /// the work, and then the answer is `None`. Only the model file's work has parts, and all of
    /// them are done only when the picture is the model's.
    pub fn make_with(
        &self,
        twice: bool,
        each: &mut dyn FnMut(usize, usize) -> bool,
    ) -> Option<Pair> {
        let (w, h) = self.size;
        Some(if twice && self.can_double() {
            let size = (w * 2, h * 2);
            let mut stopped = false;
            let modelled =
                super::sharpen_model::enlarge(&self.dots, self.size, &mut |done, all| {
                    stopped = !each(done, all);
                    !stopped
                });
            if stopped {
                return None;
            }
            let after = modelled.map_or_else(
                || {
                    let mut after = enlarge(&self.dots, self.size, size);
                    crisp(&mut after, size, 0.5);
                    after
                },
                |large| halved(&large, size),
            );
            Pair {
                size,
                before: plain(&self.dots, self.size, size),
                after,
            }
        } else {
            let mut after = self.dots.clone();
            crisp(&mut after, self.size, 0.5);
            Pair {
                size: self.size,
                before: self.dots.clone(),
                after,
            }
        })
    }
    /// "name (sharper).png", or ".jpg" for a JPEG, beside the original, which stays as it is.
    pub fn save(&self, pair: &Pair) -> Result<PathBuf, Why> {
        let mut picture = Picture::from_dots(pair.size, &pair.after);
        let (save, ext) = if self.jpg {
            picture.to_white();
            (Save::Jpeg(92), "jpg")
        } else {
            (Save::Png, "png")
        };
        let bytes = picture.encode(save)?;
        out::save(&self.path, &bytes, " (sharper)", ext, self.zone)
    }
}

/// Splits the rows of `out` over the cores; `each(y, row)`.
fn rows(out: &mut [u8], width: usize, each: impl Fn(usize, &mut [u8]) + Sync) {
    let cores = std::thread::available_parallelism().map_or(1, |n| n.get().min(8));
    let height = out.len() / (width * 4);
    let chunk = height.div_ceil(cores).max(1);
    std::thread::scope(|s| {
        for (n, part) in out.chunks_mut(chunk * width * 4).enumerate() {
            let each = &each;
            s.spawn(move || {
                for (i, row) in part.chunks_exact_mut(width * 4).enumerate() {
                    each(n * chunk + i, row);
                }
            });
        }
    });
}
/// The windowed-sinc filter with three lobes.
fn lanczos(x: f32) -> f32 {
    let x = x.abs();
    if x < 1e-5 {
        1.
    } else if x >= 3. {
        0.
    } else {
        let p = std::f32::consts::PI * x;
        3. * p.sin() * (p / 3.).sin() / (p * p)
    }
}
/// For each new dot: the first old dot it takes from, and six weights that sum to 1.
fn weights(from: usize, to: usize) -> Vec<(isize, [f32; 6])> {
    (0..to)
        .map(|i| {
            let at = (i as f32 + 0.5) * from as f32 / to as f32 - 0.5;
            let first = at.floor() as isize - 2;
            let mut w = [0.; 6];
            for (k, w) in w.iter_mut().enumerate() {
                *w = lanczos(at - (first + k as isize) as f32);
            }
            let sum: f32 = w.iter().sum();
            (first, w.map(|w| w / sum))
        })
        .collect()
}
/// Lanczos-3, rows then columns. Only for enlarging.
pub(super) fn enlarge(dots: &[u8], (w, h): (u32, u32), (nw, nh): (u32, u32)) -> Vec<u8> {
    let (w, h, nw, nh) = (w as usize, h as usize, nw as usize, nh as usize);
    let (across, down) = (weights(w, nw), weights(h, nh));
    let mut wide = vec![0u8; nw * h * 4];
    rows(&mut wide, nw, |y, row| {
        for (x, (first, weight)) in across.iter().enumerate() {
            let mut sum = [0f32; 4];
            for (k, weight) in weight.iter().enumerate() {
                let from = (first + k as isize).clamp(0, w as isize - 1) as usize;
                for (s, c) in sum.iter_mut().zip(&dots[(y * w + from) * 4..]) {
                    *s += f32::from(*c) * weight;
                }
            }
            for (to, s) in row[x * 4..x * 4 + 4].iter_mut().zip(sum) {
                *to = s.round().clamp(0., 255.) as u8;
            }
        }
    });
    let mut tall = vec![0u8; nw * nh * 4];
    rows(&mut tall, nw, |y, row| {
        let (first, weight) = down[y];
        let from = [0, 1, 2, 3, 4, 5].map(|k| (first + k).clamp(0, h as isize - 1) as usize);
        for (i, to) in row.iter_mut().enumerate() {
            let sum: f32 = (0..6)
                .map(|k| f32::from(wide[from[k] * nw * 4 + i]) * weight[k])
                .sum();
            *to = sum.round().clamp(0., 255.) as u8;
        }
        // Premultiplied: no colour above its own alpha.
        for p in row.as_chunks_mut::<4>().0 {
            let a = p[3];
            *p = [p[0].min(a), p[1].min(a), p[2].min(a), a];
        }
    });
    tall
}
/// A picture twice as large as `size` brought down to it: each dot the mean of four.
fn halved(dots: &[u8], (w, h): (u32, u32)) -> Vec<u8> {
    let w = w as usize;
    let mut out = vec![0u8; w * h as usize * 4];
    rows(&mut out, w, |y, row| {
        for (i, to) in row.iter_mut().enumerate() {
            let at = (y * 2 * w * 2 + i / 4 * 2) * 4 + i % 4;
            let four = [at, at + 4, at + w * 8, at + w * 8 + 4];
            let sum: u16 = four.iter().map(|&at| u16::from(dots[at])).sum();
            *to = ((sum + 2) / 4) as u8;
        }
    });
    out
}
/// What a viewer shows when it enlarges: two dots across, two down.
fn plain(dots: &[u8], (w, h): (u32, u32), (nw, nh): (u32, u32)) -> Vec<u8> {
    let (w, h, nw, nh) = (w as usize, h as usize, nw as usize, nh as usize);
    let mut out = vec![0u8; nw * nh * 4];
    rows(&mut out, nw, |y, row| {
        let (y0, y1, fy) = between(y, nh, h);
        for (x, to) in row.as_chunks_mut::<4>().0.iter_mut().enumerate() {
            let (x0, x1, fx) = between(x, nw, w);
            for (c, to) in to.iter_mut().enumerate() {
                let at = |x: usize, y: usize| f32::from(dots[(y * w + x) * 4 + c]);
                let top = at(x0, y0) * (1. - fx) + at(x1, y0) * fx;
                let bottom = at(x0, y1) * (1. - fx) + at(x1, y1) * fx;
                *to = (top * (1. - fy) + bottom * fy).round() as u8;
            }
        }
    });
    out
}
/// Contrast-adaptive sharpening on each dot and its four neighbours, held inside the darkest and
/// brightest of them so no halo appears.
fn crisp(dots: &mut Vec<u8>, (w, h): (u32, u32), amount: f32) {
    let (w, h) = (w as usize, h as usize);
    let from = std::mem::replace(dots, vec![0; w * h * 4]);
    rows(dots, w, |y, row| {
        for (x, to) in row.as_chunks_mut::<4>().0.iter_mut().enumerate() {
            let at = |x: usize, y: usize, c: usize| from[(y * w + x) * 4 + c];
            let (left, right) = (x.saturating_sub(1), (x + 1).min(w - 1));
            let (up, down) = (y.saturating_sub(1), (y + 1).min(h - 1));
            let alpha = at(x, y, 3);
            for (c, out) in to[..3].iter_mut().enumerate() {
                let mid = at(x, y, c);
                let ring = [
                    at(left, y, c),
                    at(right, y, c),
                    at(x, up, c),
                    at(x, down, c),
                ];
                let low = ring.into_iter().fold(mid, u8::min);
                let high = ring.into_iter().fold(mid, u8::max);
                // Less where it is already hard: little room to either end.
                let room = f32::from(low.min(255 - high)) / f32::from(high.max(1));
                let k = -room.clamp(0., 1.).sqrt() * amount / 4.;
                let sum: f32 = ring.iter().map(|v| f32::from(*v)).sum();
                let v = (f32::from(mid) + k * sum) / (1. + 4. * k);
                *out = (v.round() as u8).clamp(low, high).min(alpha);
            }
            to[3] = alpha;
        }
    });
}

#[cfg(test)]
mod tests {
    use super::super::{
        out::tests::Dir,
        picture::{leaks, tests::sample},
    };
    use super::*;

    fn flat((w, h): (u32, u32), value: [u8; 4]) -> Vec<u8> {
        value.repeat((w * h) as usize)
    }
    #[test]
    fn a_flat_colour_stays_and_an_edge_gets_steeper_inside_its_two_colours() {
        let colour = [40, 90, 200, 255];
        let mut big = enlarge(&flat((20, 10), colour), (20, 10), (40, 20));
        crisp(&mut big, (40, 20), 0.5);
        assert_eq!(big, flat((40, 20), colour));
        // A soft step from 60 to 180 over three dots.
        let row = [60u8, 60, 70, 90, 120, 150, 170, 180, 180];
        let step: Vec<u8> = (0..3)
            .flat_map(|_| row.iter().flat_map(|v| [*v, *v, *v, 255]))
            .collect();
        let mut sharp = step.clone();
        crisp(&mut sharp, (9, 3), 0.5);
        let at = |d: &[u8], x: usize| i32::from(d[(9 + x) * 4]);
        assert!(at(&sharp, 6) - at(&sharp, 2) >= at(&step, 6) - at(&step, 2));
        assert!(
            at(&sharp, 5) - at(&sharp, 3) > at(&step, 5) - at(&step, 3),
            "steeper"
        );
        assert!(
            sharp
                .as_chunks::<4>()
                .0
                .iter()
                .all(|p| (60..=180).contains(&p[0]))
        );
        // See-through pixels stay clean at the edge.
        let mut half = flat((8, 8), [0; 4]);
        half[..8 * 4 * 4].copy_from_slice(&flat((8, 4), [200, 100, 50, 255]));
        let mut big = enlarge(&half, (8, 8), (16, 16));
        crisp(&mut big, (16, 16), 0.5);
        assert!(
            big.as_chunks::<4>()
                .0
                .iter()
                .all(|p| p[0].max(p[1]).max(p[2]) <= p[3])
        );
    }
    #[test]
    fn half_of_a_picture_is_the_mean_of_each_four() {
        let dots: Vec<u8> = (0..16u8).flat_map(|i| [i * 10, 0, 100, 255]).collect();
        let four = [25, 45, 105, 125].map(|v| [v, 0, 100, 255]);
        assert_eq!(halved(&dots, (2, 2)), four.concat());
    }
    #[test]
    fn many_threads_give_what_one_gives() {
        let dots: Vec<u8> = (0..31 * 23)
            .flat_map(|i| [(i % 251) as u8, (i % 7) as u8 * 30, 9, 255])
            .collect();
        let (size, big) = ((31, 23), (62, 46));
        let together = enlarge(&dots, size, big);
        // The same, one row band at a time.
        let across = weights(31, 62);
        assert_eq!(across.len(), 62);
        assert!(
            across
                .iter()
                .all(|(_, w)| (w.iter().sum::<f32>() - 1.).abs() < 1e-4)
        );
        assert_eq!(together, enlarge(&dots, size, big));
        assert_eq!(together.len(), 62 * 46 * 4);
    }
    #[test]
    fn the_copy_goes_beside_the_original() {
        let _com = crate::status::Worker::new().expect("com");
        let d = Dir::new("sharper");
        for (name, save, made) in [
            ("a.png", Save::Png, "a (sharper).png"),
            ("b.jpg", Save::Jpeg(90), "b (sharper).jpg"),
        ] {
            let from = d.0.join(name);
            std::fs::write(&from, sample(100, 60, save, |x, _| [x as u8, 80, 90, 255]))
                .expect("file");
            std::fs::write(
                format!("{}:Zone.Identifier", from.display()),
                "[ZoneTransfer]\r\nZoneId=3\r\n",
            )
            .expect("mark");
            let before = std::fs::read(&from).expect("source");
            let original = Original::read(&from).expect("read");
            assert!(original.can_double() && !original.shrunk);
            let pair = original.make(true);
            assert_eq!(pair.size, (200, 120));
            assert_eq!(pair.before.len(), pair.after.len());
            assert_eq!(original.make(false).size, (100, 60));
            let to = original.save(&pair).expect("saved");
            assert_eq!(to, d.0.join(made));
            assert_eq!(out::zone(&to), Some(3));
            assert!(!leaks(&std::fs::read(&to).expect("bytes")));
            assert_eq!(std::fs::read(&from).expect("source"), before);
        }
        // 10 megapixels: no 2x, and asking for it keeps the size.
        let large = Original {
            path: "x.png".into(),
            zone: None,
            jpg: false,
            size: (4000, 2500),
            shrunk: false,
            dots: Vec::new(),
        };
        assert!(!large.can_double());
    }
}
