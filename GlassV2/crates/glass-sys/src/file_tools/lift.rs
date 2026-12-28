//! "Lift the subject out of a picture". The shell finds the piece under the press on a small copy
//! ([`cut`]) and hands its outline to a helper process ([`file`]) that writes the full-size PNG
//! with a clear background into a private temp folder. All on this PC: the owner's model file
//! ([`subject_model`](super::subject_model)) when it is there, else colours only.
use super::{
    Why, out,
    picture::{MAX_AREA, Picture, Save, Source},
    serve::Ctx,
    subject::{Small, between, colours, near, one_part, refine},
};
use std::{
    path::{Path, PathBuf},
    time::{Duration, SystemTime},
};

/// The long side the cut is worked out on.
const LONG: usize = 256;
/// The helper takes the outline as text of this many characters at most.
const MAX_TEXT: usize = 65_535;

/// The piece under the press: one byte per dot (0 or 255) of a small copy of the picture.
#[derive(Clone, PartialEq, Eq)]
pub struct Mask {
    pub size: (u32, u32),
    pub alpha: Vec<u8>,
}
impl Mask {
    /// The mask scaled to the picture it came from (BGRA pixels), soft at the edges and following
    /// them: what the lifted layer is multiplied by.
    pub fn over(&self, bgra: &[u8], (w, h): (u32, u32)) -> Option<Vec<u8>> {
        let (w, h) = (w as usize, h as usize);
        if w == 0 || h == 0 || bgra.len() != w * h * 4 {
            return None;
        }
        let small = Small::new(bgra, (w, h), self.size.0.max(self.size.1) as usize);
        let (mw, mh) = (self.size.0 as usize, self.size.1 as usize);
        if mw == 0 || mh == 0 || self.alpha.len() != mw * mh {
            return None;
        }
        // The two copies may differ by a rounding.
        let mut p = Vec::with_capacity(small.w * small.h);
        for y in 0..small.h {
            for x in 0..small.w {
                let at = y * mh / small.h * mw + x * mw / small.w;
                p.push(f32::from(self.alpha[at]) / 255.);
            }
        }
        Some(refine(&small, &p, bgra, (w, h)))
    }
    /// Width, height, then run lengths, clear first. `None` when too busy for the pipe.
    fn text(&self) -> Option<String> {
        use std::fmt::Write as _;
        let mut text = format!("{} {}", self.size.0, self.size.1);
        let (mut on, mut run) = (false, 0u32);
        for a in &self.alpha {
            if (*a > 127) != on {
                let _ = write!(text, " {run}");
                (on, run) = (!on, 0);
            }
            run += 1;
        }
        let _ = write!(text, " {run}");
        (text.len() <= MAX_TEXT).then_some(text)
    }
    fn read(text: &str) -> Option<Self> {
        let mut words = text.split(' ').map(|w| w.parse::<u32>().ok());
        let (w, h) = (words.next()??, words.next()??);
        if !(1..=LONG as u32).contains(&w) || !(1..=LONG as u32).contains(&h) {
            return None;
        }
        let all = (w * h) as usize;
        let mut alpha = Vec::with_capacity(all);
        let mut value = 0;
        for run in words {
            let run = run? as usize;
            if run > all - alpha.len() {
                return None;
            }
            alpha.resize(alpha.len() + run, value);
            value = 255 - value;
        }
        (alpha.len() == all).then_some(Self {
            size: (w, h),
            alpha,
        })
    }
}

/// Cuts out what was pressed. `bgra` is the picture (the 512 px preview is fine), `press` the
/// pointer as parts 0..1 of it. `None` = "No clear subject here". Takes a moment: call it on a
/// worker.
pub fn cut(bgra: &[u8], (w, h): (u32, u32), press: (f32, f32)) -> Option<Mask> {
    let (w, h) = (w as usize, h as usize);
    if w < 16 || h < 16 || bgra.len() != w * h * 4 {
        return None;
    }
    let small = Small::new(bgra, (w, h), LONG);
    let (sw, sh) = (small.w, small.h);
    let at = |v: f32, n: usize| ((v.clamp(0., 1.) * n as f32) as usize).min(n - 1);
    let (px, py) = (at(press.0, sw), at(press.1, sh));
    let on = super::subject_model::under(bgra, (w, h), (sw, sh), py * sw + px);
    model_first(&small, on, (px, py))
}
/// The model's piece `on`, or the colours' when there is none or it is refused.
fn model_first(small: &Small, on: Option<Vec<bool>>, press: (usize, usize)) -> Option<Mask> {
    if let Some(mask) = on.and_then(|on| masked(small, &on)) {
        return Some(mask);
    }
    by_colours(small, press)
}
/// The piece under dot `px`, `py` by its colours alone.
fn by_colours(small: &Small, (px, py): (usize, usize)) -> Option<Mask> {
    let (sw, sh) = (small.w, small.h);
    let radius = (sw.min(sh) * 4 / 100).max(2);
    let frame = (sw.min(sh) * 3 / 100).max(1);
    // Surely the subject: round the press. Likely background: the frame (people are often cut
    // off by the picture's edge, so it is only likely).
    let sure =
        |i: usize| (i % sw).abs_diff(px).pow(2) + (i / sw).abs_diff(py).pow(2) <= radius * radius;
    let likely = |i: usize| {
        let (x, y) = (i % sw, i / sw);
        x < frame || y < frame || x >= sw - frame || y >= sh - frame
    };
    let mut on: Vec<bool> = (0..sw * sh).map(sure).collect();
    // A frame dot with the pressed colour is the subject running out of the picture, so it does
    // not teach what background looks like (unless that leaves nothing to learn from).
    let pressed: Vec<[f32; 3]> = (0..sw * sh)
        .filter(|i| sure(*i))
        .map(|i| small.rgb[i])
        .collect();
    let pressed = colours(&pressed, 3);
    let frame_only = |i: usize| likely(i) && !sure(i);
    let mut back: Vec<bool> = (0..sw * sh)
        .map(|i| frame_only(i) && near(&pressed, small.rgb[i]) > 24. * 24.)
        .collect();
    if !back.contains(&true) {
        back = (0..sw * sh).map(frame_only).collect();
    }
    let smooth = links(small);
    for _ in 0..4 {
        let pick = |of: &[bool]| -> Vec<[f32; 3]> {
            small
                .rgb
                .iter()
                .zip(of)
                .filter_map(|(c, on)| on.then_some(*c))
                .collect()
        };
        let (front, rear) = (colours(&pick(&on), 5), colours(&pick(&back), 5));
        if front.is_empty() || rear.is_empty() {
            return None;
        }
        // The price of calling a dot background (the source side) and subject (the sink side).
        let price = |model: &[[f32; 3]], i: usize| {
            ((near(model, small.rgb[i]) / 800.).min(8.) * SCALE) as i32
        };
        let mut source: Vec<i32> = (0..sw * sh).map(|i| price(&rear, i)).collect();
        let mut sink: Vec<i32> = (0..sw * sh).map(|i| price(&front, i)).collect();
        for i in 0..sw * sh {
            if sure(i) {
                (source[i], sink[i]) = (1 << 20, 0);
            } else if likely(i) {
                sink[i] += (2. * SCALE) as i32;
            }
        }
        let next = min_cut(sw, sh, source, sink, smooth.clone());
        if next == on {
            break;
        }
        back = next.iter().map(|o| !o).collect();
        on = next;
    }
    one_part(&mut on, sw, sh, Some(py * sw + px));
    fill_holes(&mut on, sw, sh);
    let mean = |yes: bool| {
        let of: Vec<_> = small
            .rgb
            .iter()
            .zip(&on)
            .filter(|(_, o)| **o == yes)
            .collect();
        colours(&of.iter().map(|(c, _)| **c).collect::<Vec<_>>(), 3)
    };
    let (inside, outside) = (mean(true), mean(false));
    let apart = inside
        .iter()
        .map(|c| near(&outside, *c))
        .fold(0f32, f32::max);
    // Nothing that stands out.
    if apart < 24. * 24. {
        return None;
    }
    masked(small, &on)
}
/// `None` for only the disc round the press, or nearly the whole picture.
fn masked(small: &Small, on: &[bool]) -> Option<Mask> {
    let area = on.iter().filter(|o| **o).count() as f32 / on.len() as f32;
    (0.01..=0.85).contains(&area).then(|| Mask {
        size: (small.w as u32, small.h as u32),
        alpha: on.iter().map(|o| if *o { 255 } else { 0 }).collect(),
    })
}

const SCALE: f32 = 100.;
/// The eight neighbours, each beside its opposite.
const NEXT: [(isize, isize); 8] = [
    (1, 0),
    (-1, 0),
    (0, 1),
    (0, -1),
    (1, 1),
    (-1, -1),
    (-1, 1),
    (1, -1),
];
/// What it costs to part two neighbours: much between alike colours, little across an edge.
/// 0 also where there is no neighbour.
fn links(small: &Small) -> Vec<[i32; 8]> {
    let (w, h) = (small.w as isize, small.h as isize);
    let other = |i: usize, (dx, dy): (isize, isize)| {
        let (x, y) = (i as isize % w + dx, i as isize / w + dy);
        (x >= 0 && y >= 0 && x < w && y < h).then(|| (y * w + x) as usize)
    };
    let gap = |a: usize, b: usize| super::subject::distance(small.rgb[a], small.rgb[b]);
    let (mut sum, mut n) = (0f64, 0u32);
    for i in 0..small.rgb.len() {
        for d in [NEXT[0], NEXT[2]] {
            if let Some(j) = other(i, d) {
                sum += f64::from(gap(i, j));
                n += 1;
            }
        }
    }
    let beta = 1. / (2. * (sum / f64::from(n.max(1))) as f32).max(1.);
    (0..small.rgb.len())
        .map(|i| {
            NEXT.map(|d| {
                other(i, d).map_or(0, |j| {
                    let far = if d.0 != 0 && d.1 != 0 { 1.414 } else { 1. };
                    (SCALE * 1.5 * (-beta * gap(i, j)).exp() / far) as i32
                })
            })
        })
        .collect()
}
/// The cheapest split of the grid into subject (true) and the rest: a maximum flow (Dinic's
/// method, levels counted from the sink) from `source` through the neighbour links to `sink`.
fn min_cut(
    w: usize,
    h: usize,
    mut source: Vec<i32>,
    mut sink: Vec<i32>,
    mut link: Vec<[i32; 8]>,
) -> Vec<bool> {
    let n = w * h;
    let step = NEXT.map(|(dx, dy)| dy * w as isize + dx);
    // A link with no room is also every neighbour that is not there, so the sum is in range.
    let next = |i: usize, d: usize| (i as isize + step[d]) as usize;
    for (s, t) in source.iter_mut().zip(&mut sink) {
        let both = (*s).min(*t);
        (*s, *t) = (*s - both, *t - both);
    }
    let mut level = vec![u32::MAX; n];
    let mut queue = Vec::with_capacity(n);
    let mut arc = vec![0u8; n];
    let mut path: Vec<usize> = Vec::new();
    loop {
        level.fill(u32::MAX);
        queue.clear();
        for i in 0..n {
            if sink[i] > 0 {
                level[i] = 0;
                queue.push(i);
            }
        }
        let mut at = 0;
        while at < queue.len() {
            let i = queue[at];
            at += 1;
            let (x, y) = ((i % w) as isize, (i / w) as isize);
            for (d, (dx, dy)) in NEXT.into_iter().enumerate() {
                let (x, y) = (x + dx, y + dy);
                if x < 0 || y < 0 || x >= w as isize || y >= h as isize {
                    continue;
                }
                let j = next(i, d);
                // Flow could come to `i` from `j` over `j`'s link back.
                if level[j] == u32::MAX && link[j][d ^ 1] > 0 {
                    level[j] = level[i] + 1;
                    queue.push(j);
                }
            }
        }
        arc.fill(0);
        let mut moved = false;
        for start in 0..n {
            while source[start] > 0 && level[start] != u32::MAX {
                path.clear();
                let mut i = start;
                // Downhill to a dot that reaches the sink.
                while sink[i] == 0 {
                    let d = arc[i] as usize;
                    if d == 8 {
                        level[i] = u32::MAX;
                        let Some(back) = path.pop() else {
                            break;
                        };
                        i = back;
                        arc[i] += 1;
                        continue;
                    }
                    if link[i][d] > 0 && level[next(i, d)].checked_add(1) == Some(level[i]) {
                        path.push(i);
                        i = next(i, d);
                    } else {
                        arc[i] += 1;
                    }
                }
                if sink[i] == 0 {
                    break;
                }
                let room = path
                    .iter()
                    .map(|p| link[*p][arc[*p] as usize])
                    .fold(source[start].min(sink[i]), i32::min);
                source[start] -= room;
                sink[i] -= room;
                for &p in &path {
                    let d = arc[p] as usize;
                    link[p][d] -= room;
                    link[next(p, d)][d ^ 1] += room;
                }
                moved = true;
            }
        }
        if !moved {
            break;
        }
    }
    // The subject is what the source can still reach.
    let mut on: Vec<bool> = source.iter().map(|s| *s > 0).collect();
    queue.clear();
    queue.extend((0..n).filter(|i| on[*i]));
    let mut at = 0;
    while at < queue.len() {
        let i = queue[at];
        at += 1;
        for d in 0..8 {
            if link[i][d] > 0 && !on[next(i, d)] {
                on[next(i, d)] = true;
                queue.push(next(i, d));
            }
        }
    }
    on
}
/// Background that the picture's edge cannot reach belongs to the subject.
fn fill_holes(on: &mut [bool], w: usize, h: usize) {
    let mut open = vec![false; on.len()];
    let mut queue: Vec<usize> = (0..on.len())
        .filter(|i| {
            let (x, y) = (i % w, i / w);
            !on[*i] && (x == 0 || y == 0 || x == w - 1 || y == h - 1)
        })
        .collect();
    for &i in &queue {
        open[i] = true;
    }
    while let Some(i) = queue.pop() {
        let (x, y) = (i % w, i / w);
        let beside = [
            (x > 0).then(|| i - 1),
            (x + 1 < w).then(|| i + 1),
            (y > 0).then(|| i - w),
            (y + 1 < h).then(|| i + w),
        ];
        for j in beside.into_iter().flatten() {
            if !on[j] && !open[j] {
                open[j] = true;
                queue.push(j);
            }
        }
    }
    for (on, open) in on.iter_mut().zip(open) {
        *on = !open;
    }
}

/// Settings "Lift subjects" (on unless turned off).
pub fn enabled() -> bool {
    on(&crate::settings_text())
}
fn on(settings: &str) -> bool {
    crate::quick::value(settings, "lift_subject") != Some("0")
}
/// Where the lifted PNGs wait to be dragged or copied.
fn folder() -> PathBuf {
    std::env::temp_dir().join("glass-lift")
}
/// Removes lifted pictures older than an hour (never right after a drop: Explorer may still be
/// copying). Call it when the shell starts; every new lift does it too.
pub fn sweep() {
    sweep_in(&folder(), SystemTime::now());
}
fn sweep_in(folder: &Path, now: SystemTime) {
    let Ok(entries) = std::fs::read_dir(folder) else {
        return;
    };
    for entry in entries.flatten() {
        let old = entry
            .metadata()
            .and_then(|m| Ok((m.is_file(), m.modified()?)))
            .is_ok_and(|(file, at)| {
                file && now
                    .duration_since(at)
                    .is_ok_and(|a| a > Duration::from_secs(3600))
            });
        if old {
            let _ = std::fs::remove_file(entry.path());
        }
    }
}
/// The look closed with no drag: the lifted file goes now. Only ever one of ours.
pub fn discard(png: &Path) {
    if png.parent() == Some(folder().as_path()) {
        let _ = std::fs::remove_file(png);
    }
}

/// The full-size PNG of the piece, made by a helper process of its own (nothing shows on the
/// island). Call it on a worker; `newer` says the answer is no longer wanted. The refusals are
/// File tools' own lines: off, another job running, a game.
pub fn file(picture: &Path, mask: &Mask, newer: &mut dyn FnMut() -> bool) -> Result<PathBuf, Why> {
    if !enabled() {
        return Err(Why::Off);
    }
    let text = mask.text().ok_or(Why::TooLarge)?;
    super::job::lifted(picture.to_owned(), text, newer)
}
/// In the helper: picture plus outline gives the PNG.
pub(super) fn make(ctx: &mut Ctx, path: &Path, outline: &str) -> Result<(), Why> {
    let mask = Mask::read(outline).ok_or(Why::Broken)?;
    if out::online_only(path).map_err(|_| Why::Gone)? {
        return Err(Why::Online);
    }
    let to = folder();
    std::fs::create_dir_all(&to).map_err(|e| out::failed(&e))?;
    sweep_in(&to, SystemTime::now());
    ctx.progress(0, 0);
    let made = write(path, &mask, &to)?;
    ctx.made(&made);
    Ok(())
}
fn write(path: &Path, mask: &Mask, to: &Path) -> Result<PathBuf, Why> {
    let picture = Source::open(path)?.read(MAX_AREA)?;
    let size = (picture.width, picture.height);
    let mut dots = picture.dots().to_vec();
    drop(picture);
    let alpha = mask.over(&dots, size).ok_or(Why::Broken)?;
    keep(&mut dots, size, &alpha);
    let png = Picture::from_dots(size, &dots).encode(Save::Png)?;
    let name = path.file_name().ok_or(Why::CantSave)?;
    out::save(&to.join(name), &png, " (cut-out)", "png", out::zone(path))
}
/// Keeps `alpha` of each premultiplied pixel, and takes the old background's colour out of the
/// soft edge so no halo of it follows.
fn keep(dots: &mut [u8], (w, h): (u32, u32), alpha: &[u8]) {
    let (w, h) = (w as usize, h as usize);
    // The background's colour, roughly, per block: the mean of what is left behind.
    const CELLS: usize = 32;
    let cell = |x: usize, y: usize| y * CELLS / h * CELLS + x * CELLS / w;
    let mut sums = vec![([0u64; 3], 0u64); CELLS * CELLS];
    for (i, dot) in dots.as_chunks::<4>().0.iter().enumerate() {
        if alpha[i] == 0 {
            let sum = &mut sums[cell(i % w, i / w)];
            for (s, c) in sum.0.iter_mut().zip(dot) {
                *s += u64::from(*c);
            }
            sum.1 += 1;
        }
    }
    let mut behind: Vec<Option<[f32; 3]>> = sums
        .iter()
        .map(|(s, n)| (*n > 0).then(|| s.map(|s| s as f32 / *n as f32)))
        .collect();
    // A block inside the subject takes a neighbour's colour.
    for _ in 0..CELLS {
        let before = behind.clone();
        for (i, b) in behind.iter_mut().enumerate() {
            if b.is_none() {
                let (x, y) = (i % CELLS, i / CELLS);
                *b = [
                    (x > 0).then(|| i - 1),
                    (x + 1 < CELLS).then(|| i + 1),
                    (y > 0).then(|| i - CELLS),
                    (y + 1 < CELLS).then(|| i + CELLS),
                ]
                .into_iter()
                .flatten()
                .find_map(|j| before[j]);
            }
        }
    }
    let (ys, xs): (Vec<_>, Vec<_>) = (
        (0..h).map(|y| between(y, h, CELLS)).collect(),
        (0..w).map(|x| between(x, w, CELLS)).collect(),
    );
    for (i, dot) in dots.as_chunks_mut::<4>().0.iter_mut().enumerate() {
        let a = f32::from(alpha[i]) / 255.;
        if alpha[i] == 0 {
            *dot = [0; 4];
            continue;
        }
        if alpha[i] == 255 {
            continue;
        }
        let ((x0, _, _), (y0, _, _)) = (xs[i % w], ys[i / w]);
        let full = f32::from(dot[3]) / 255.;
        let new = a * full;
        if let Some(b) = behind[y0 * CELLS + x0] {
            for (c, b) in dot.iter_mut().zip(b) {
                // What the subject's own colour must have been, then premultiplied again.
                let own = ((f32::from(*c) - (1. - a) * b * full) / a).clamp(0., 255. * full);
                *c = (own * a).round() as u8;
            }
        } else {
            for c in &mut dot[..3] {
                *c = (f32::from(*c) * a).round() as u8;
            }
        }
        dot[3] = (new * 255.).round() as u8;
        let most = dot[3];
        for c in &mut dot[..3] {
            *c = (*c).min(most);
        }
    }
}
/// "Copy": the lifted PNG and Windows' plain picture form on a white background (old apps know
/// no see-through). No file goes on the clipboard: the temp one is deleted later. Call it on a
/// worker.
pub fn copy(png: &Path) -> bool {
    // Tests never touch the owner's clipboard.
    !cfg!(test) && clipboard(png).is_ok_and(|c| super::ocr::put(&c).is_ok())
}
fn clipboard(png: &Path) -> Result<[(u32, Vec<u8>); 2], Why> {
    use windows::Win32::System::{DataExchange::RegisterClipboardFormatW, Ole::CF_DIB};
    let _com = crate::status::Worker::new().map_err(|_| Why::Broken)?;
    let bytes = std::fs::read(png).map_err(|_| Why::Gone)?;
    let mut picture = Source::open(png)?.read(MAX_AREA)?;
    picture.to_white();
    let dib = super::cover::dib((picture.width, picture.height), picture.dots());
    // SAFETY: a terminated literal.
    let format = unsafe { RegisterClipboardFormatW(windows::core::w!("PNG")) };
    Ok([(format, bytes), (CF_DIB.0.into(), dib)])
}

#[cfg(test)]
mod tests {
    use super::super::{
        out::tests::Dir,
        picture::{
            leaks,
            tests::{at, sample},
        },
        subject::tests::{disc, drawn, overlap},
    };
    use super::*;

    fn noisy(x: usize, y: usize) -> [u8; 3] {
        let n = ((x * 7919 + y * 104_729) % 37) as u8;
        [20 + n, 60 + n, 190 + n]
    }
    #[test]
    fn a_red_circle_is_lifted_from_a_noisy_field() {
        let circle = |x, y| disc(x, y, 250, 150, 90);
        let picture = drawn(512, 341, |x, y| {
            if circle(x, y) {
                [200, 30, 40]
            } else {
                noisy(x, y)
            }
        });
        let mask = cut(&picture, (512, 341), (250. / 512., 150. / 341.)).expect("circle");
        let full = mask.over(&picture, (512, 341)).expect("full size");
        assert!(overlap(&full, 512, circle) > 0.95);
        // A press beside it gives the background's part or nothing, never a crash.
        let back = cut(&picture, (512, 341), (0.02, 0.02));
        assert!(back.is_none_or(|m| {
            m.over(&picture, (512, 341))
                .is_some_and(|f| f[150 * 512 + 250] < 128)
        }));
        for press in [(-1., 2.), (1., 1.), (f32::NAN, 0.5)] {
            let _ = cut(&picture, (512, 341), press);
        }
    }
    #[test]
    fn a_refused_piece_of_the_model_leaves_it_to_the_colours() {
        let picture = drawn(256, 192, |x, y| {
            if disc(x, y, 128, 96, 40) {
                [200, 30, 40]
            } else {
                noisy(x, y)
            }
        });
        let small = Small::new(&picture, (256, 192), LONG);
        let all = small.w * small.h;
        let some = |n: usize| Some((0..all).map(|i| i < n).collect::<Vec<_>>());
        let press = (128, 96);
        let colours = by_colours(&small, press).expect("the disc");
        for on in [None, some(1), some(all)] {
            assert!(model_first(&small, on, press).as_ref() == Some(&colours));
        }
        let half = model_first(&small, some(all / 2), press).expect("the model's");
        assert!(half != colours);
    }
    #[test]
    fn a_subject_on_the_edge_is_not_cut_there_and_a_flat_picture_has_none() {
        // A head and body that run out of the bottom.
        let body =
            |x: usize, y: usize| disc(x, y, 200, 120, 60) || (x > 140 && x < 260 && y >= 120);
        let picture = drawn(400, 300, |x, y| {
            if body(x, y) {
                [180, 120, 90]
            } else {
                noisy(x, y)
            }
        });
        let mask = cut(&picture, (400, 300), (0.5, 0.6)).expect("body");
        let full = mask.over(&picture, (400, 300)).expect("full size");
        assert!(overlap(&full, 400, body) > 0.93);
        assert!(full[299 * 400 + 200] > 200, "kept down to the last row");
        let flat = drawn(400, 300, |_, _| [90, 90, 90]);
        assert!(cut(&flat, (400, 300), (0.5, 0.5)).is_none());
        assert!(
            cut(&[0; 8], (400, 300), (0.5, 0.5)).is_none(),
            "wrong length"
        );
    }
    #[test]
    fn the_outline_crosses_the_pipe_or_is_refused() {
        let mask = Mask {
            size: (5, 3),
            alpha: [0, 255, 255, 0, 0, 0, 0, 255, 0, 0, 0, 0, 0, 0, 255].into(),
        };
        let text = mask.text().expect("short");
        assert_eq!(text, "5 3 1 2 4 1 6 1");
        assert!(Mask::read(&text) == Some(mask));
        // Every other dot: far more than the field holds.
        let busy = Mask {
            size: (256, 256),
            alpha: (0..256 * 256)
                .map(|i| if i % 2 == 0 { 0 } else { 255 })
                .collect(),
        };
        assert!(busy.text().is_none());
        for bad in ["", "5 3", "5 3 16", "5 3 1 x", "0 3 0", "999 1 999"] {
            assert!(Mask::read(bad).is_none(), "{bad:?}");
        }
    }
    #[test]
    fn the_png_keeps_its_size_clear_corners_and_the_internet_mark() {
        let _com = crate::status::Worker::new().expect("com");
        let d = Dir::new("lift");
        let from = d.0.join("cat.png");
        let paint = |x: u32, y: u32| {
            if disc(x as usize, y as usize, 100, 80, 40) {
                [30, 30, 200, 255]
            } else {
                [220, 180, 120, 255]
            }
        };
        std::fs::write(&from, sample(200, 160, Save::Png, paint)).expect("picture");
        std::fs::write(
            format!("{}:Zone.Identifier", from.display()),
            "[ZoneTransfer]\r\nZoneId=3\r\n",
        )
        .expect("mark");
        let small = Source::open(&from)
            .and_then(|s| s.read(MAX_AREA))
            .expect("read");
        let mask = cut(small.dots(), (200, 160), (0.5, 0.5)).expect("disc");
        let made = write(&from, &mask, &d.0).expect("png");
        assert_eq!(made, d.0.join("cat (cut-out).png"));
        assert_eq!(out::zone(&made), Some(3));
        assert!(!leaks(&std::fs::read(&made).expect("bytes")));
        let p = Source::open(&made)
            .and_then(|s| s.read(MAX_AREA))
            .expect("reopen");
        assert_eq!((p.width, p.height), (200, 160));
        assert_eq!(at(&p, 0, 0), [0; 4]);
        assert_eq!(at(&p, 199, 159), [0; 4]);
        assert_eq!(at(&p, 100, 80), [30, 30, 200, 255]);
        // The plain form for old apps is white where the PNG is clear.
        let [_, (_, dib)] = clipboard(&made).expect("clipboard forms");
        assert_eq!(dib[40..44], [255; 4]);
        // An hour later it is swept; only our own folder is ever discarded from.
        discard(&made);
        assert!(made.exists(), "not in the lift folder");
        sweep_in(&d.0, SystemTime::now());
        assert!(made.exists());
        sweep_in(&d.0, SystemTime::now() + Duration::from_secs(3700));
        assert!(!made.exists());
    }
    #[test]
    fn lifting_is_on_until_turned_off() {
        assert!(on("") && on("lift_subject=1"));
        assert!(!on("lift_subject=0\r\n"));
    }
}
