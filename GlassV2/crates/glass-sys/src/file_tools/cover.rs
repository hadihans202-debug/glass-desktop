//! "Hide private parts": solid boxes painted over a copy of one picture. Not a job: the shell (or
//! the HUD) calls [`open`], which starts the editor window (`desktop_extras::cover_window`) as
//! `GlassV2.exe --cover <our process id>`, with the path over stdin.
//!
//! The picture is decoded once, when the editor opens, and those pixels are what gets covered and
//! saved. Reading the file again could put the boxes on another picture. A cover is one colour over
//! the pixels before the PNG is made: no blur to read back, no layer to take off, and [`Picture`]
//! writes no metadata.
use super::{
    Tool, Why, enabled, ocr, out,
    picture::{MAX_AREA, Picture, Save, Source},
    serve::{Request, fits},
};
use crate::lyrics_server::script::elevated;
use std::{
    io::Write,
    os::windows::ffi::OsStrExt,
    path::{Path, PathBuf},
    process::{Command, Stdio},
};
use windows::{
    Win32::{
        System::{
            DataExchange::RegisterClipboardFormatW,
            Ole::{CF_DIB, CF_HDROP},
        },
        UI::WindowsAndMessaging::AllowSetForegroundWindow,
    },
    core::w,
};

/// The one cover colour, as on screen.
pub const COLOUR: u32 = 0xff1c1c1e;

/// Opens the editor for one picture. The caller has just been clicked, so it may hand the front on.
pub fn open(file: &Path) -> Result<(), Why> {
    window(Tool::Cover, "--cover", file)
}
/// Starts a file tool that has a window of its own: `GlassV2.exe <flag> <our process id>`.
pub(super) fn window(tool: Tool, flag: &str, file: &Path) -> Result<(), Why> {
    if !enabled() {
        return Err(Why::Off);
    }
    // The editor would refuse too, but then nobody could say so.
    if elevated() != Some(false) {
        return Err(Why::Elevated);
    }
    // Only ever ourselves: this module is also linked into ModePicker.
    let exe = std::env::current_exe().map_err(|_| Why::Broken)?;
    if !exe
        .file_name()
        .is_some_and(|n| n.eq_ignore_ascii_case("GlassV2.exe"))
    {
        return Err(Why::Broken);
    }
    let request = Request {
        tool,
        files: vec![file.to_owned()],
        typed: String::new(),
    };
    let bytes = request.encode().ok_or(Why::Broken)?;
    let mut cmd = Command::new(exe);
    cmd.args([flag, &std::process::id().to_string()])
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    if let Some(root) = std::env::var_os("SystemRoot") {
        // Never hold the owner's folder open.
        cmd.current_dir(PathBuf::from(root).join("System32"));
    }
    let mut child = cmd.spawn().map_err(|_| Why::Broken)?;
    // SAFETY: a plain call with our child's process id; a refusal only costs the front.
    let _ = unsafe { AllowSetForegroundWindow(child.id()) };
    child
        .stdin
        .take()
        .and_then(|mut to| to.write_all(&bytes).ok())
        .ok_or(Why::Broken)
}
/// In the editor's process: the picture it was started for.
pub fn asked() -> Option<PathBuf> {
    given(Tool::Cover)
}
pub(super) fn given(tool: Tool) -> Option<PathBuf> {
    if elevated() != Some(false) || !enabled() {
        return None;
    }
    let mut request = Request::read(&mut std::io::stdin().lock())?;
    (request.tool == tool && fits(&request))
        .then(|| request.files.pop())
        .flatten()
}

/// Left, top, right, bottom in picture pixels; right and bottom are the first ones not covered.
pub type Area = [u32; 4];
/// What a box drawn on the `shown` size covers in the `full` picture: rounded outward and one
/// pixel more each side, so what looks covered is covered.
pub fn area(drawn: Area, shown: (u32, u32), full: (u32, u32)) -> Area {
    let low = |v: u32, s: u32, f: u32| {
        (u64::from(v) * u64::from(f) / u64::from(s.max(1))).saturating_sub(1) as u32
    };
    let high = |v: u32, s: u32, f: u32| {
        let end = (u64::from(v) * u64::from(f)).div_ceil(u64::from(s.max(1))) + 1;
        end.min(u64::from(f)) as u32
    };
    [
        low(drawn[0], shown.0, full.0),
        low(drawn[1], shown.1, full.1),
        high(drawn[2], shown.0, full.0),
        high(drawn[3], shown.1, full.1),
    ]
}
fn cover(dots: &mut [u8], (w, h): (u32, u32), [left, top, right, bottom]: Area) {
    let (left, right) = (left.min(w) as usize, right.min(w) as usize);
    for y in top.min(h)..bottom.min(h) {
        let row = y as usize * w as usize;
        if left < right {
            let line = &mut dots[(row + left) * 4..(row + right) * 4];
            for dot in line.as_chunks_mut::<4>().0 {
                *dot = COLOUR.to_le_bytes();
            }
        }
    }
}

/// The picture being covered: its pixels from the one time it was read. Every call needs a
/// multithreaded COM thread ([`crate::status::Worker`]), so none may run on a window's thread.
pub struct Shot {
    path: PathBuf,
    zone: Option<u8>,
    pub size: (u32, u32),
    /// Larger than 12 megapixels, so the copy will be smaller.
    pub shrunk: bool,
    dots: Vec<u8>,
}
impl Shot {
    pub fn read(path: &Path) -> Result<Self, Why> {
        if out::online_only(path).map_err(|_| Why::Gone)? {
            return Err(Why::Online);
        }
        let mut picture = Source::open(path)?.read(MAX_AREA)?;
        // Nothing see-through is left that another program could show differently.
        picture.to_white();
        Ok(Self {
            path: path.to_owned(),
            zone: out::zone(path),
            size: (picture.width, picture.height),
            shrunk: picture.shrunk,
            dots: picture.dots().to_vec(),
        })
    }
    /// The picture at `w` x `h` (never larger than itself), each dot the mean of what it stands for.
    pub fn preview(&self, w: u32, h: u32) -> Vec<u8> {
        let (fw, fh) = self.size;
        let span = |i: u32, n: u32, full: u32| {
            let at = |i: u32| (u64::from(i) * u64::from(full) / u64::from(n)) as usize;
            (at(i), at(i + 1).max(at(i) + 1))
        };
        let columns: Vec<_> = (0..w).map(|x| span(x, w, fw)).collect();
        let mut to = Vec::with_capacity(w as usize * h as usize * 4);
        for y in 0..h {
            let (top, bottom) = span(y, h, fh);
            for &(left, right) in &columns {
                let mut sum = [0u32; 3];
                for row in top..bottom {
                    let line = &self.dots[(row * fw as usize + left) * 4..][..(right - left) * 4];
                    for dot in line.as_chunks::<4>().0 {
                        for (s, c) in sum.iter_mut().zip(dot) {
                            *s += u32::from(*c);
                        }
                    }
                }
                let n = ((bottom - top) * (right - left)) as u32;
                to.extend(sum.map(|s| (s / n) as u8));
                to.push(255);
            }
        }
        to
    }
    fn covered(&self, areas: &[Area]) -> Vec<u8> {
        let mut dots = self.dots.clone();
        for area in areas {
            cover(&mut dots, self.size, *area);
        }
        dots
    }
    /// "name (edited).png" beside the original, which stays as it is; and on the clipboard in place
    /// of the uncovered one. False = saved, but the clipboard was busy.
    pub fn save(&self, areas: &[Area]) -> Result<(PathBuf, bool), Why> {
        let dots = self.covered(areas);
        let png = Picture::from_dots(self.size, &dots).encode(Save::Png)?;
        let path = out::save(&self.path, &png, " (edited)", "png", self.zone)?;
        let copied = copy(&path, png, dib(self.size, &dots));
        Ok((path, copied))
    }
}

/// The picture as Windows' oldest clipboard form: a header, then the rows from the bottom up.
pub(super) fn dib((w, h): (u32, u32), dots: &[u8]) -> Vec<u8> {
    let mut block = Vec::with_capacity(40 + dots.len());
    for v in [40, w, h, 1 | 32 << 16, 0, dots.len() as u32, 0, 0, 0, 0] {
        block.extend(v.to_le_bytes());
    }
    for row in dots.chunks_exact(w as usize * 4).rev() {
        block.extend(row);
    }
    block
}
/// The file and the picture, as the screenshot card's Copy does.
fn copy(file: &Path, png: Vec<u8>, dib: Vec<u8>) -> bool {
    // Tests never touch the real clipboard.
    if cfg!(test) {
        return true;
    }
    // A 20-byte DROPFILES, then the wide list.
    let mut drop = vec![0u8; 20];
    (drop[0], drop[16]) = (20, 1);
    let name = file.as_os_str().encode_wide().chain([0, 0]);
    drop.extend(name.flat_map(u16::to_le_bytes));
    // SAFETY: a terminated literal.
    let png_format = unsafe { RegisterClipboardFormatW(w!("PNG")) };
    ocr::put(&[
        (CF_HDROP.0.into(), drop),
        (png_format, png),
        (CF_DIB.0.into(), dib),
    ])
    .is_ok()
}

#[cfg(test)]
mod tests {
    use super::super::{
        out::tests::Dir,
        picture::tests::{at, sample, with_exif},
    };
    use super::*;
    use crate::status::Worker;

    /// Differs per pixel; `secret` changes only what lies in 10..20 x 6..12.
    fn shot(secret: u8) -> Vec<u8> {
        sample(64, 40, Save::Png, |x, y| {
            let hidden = (10..20).contains(&x) && (6..12).contains(&y);
            [x as u8, y as u8, if hidden { secret } else { 200 }, 255]
        })
    }
    #[test]
    fn what_is_under_a_cover_cannot_be_told_from_the_file() {
        let _com = Worker::new().expect("com");
        let d = Dir::new("cover");
        let mut saved = Vec::new();
        for secret in [0, 250] {
            let from = d.0.join(format!("{secret}.png"));
            std::fs::write(&from, shot(secret)).expect("file");
            let before = std::fs::read(&from).expect("source");
            let shot = Shot::read(&from).expect("shot");
            // Written over while the editor is open: the boxes belong to what was opened.
            std::fs::write(&from, self::shot(77)).expect("file");
            let area = area([5, 3, 10, 6], (32, 20), shot.size);
            let (to, copied) = shot.save(&[area]).expect("saved");
            assert!(copied);
            assert_ne!(std::fs::read(&from).expect("source"), before);
            let name = to.file_name().expect("name").to_string_lossy().into_owned();
            assert_eq!(name, format!("{secret} (edited).png"));
            saved.push(std::fs::read(to).expect("saved"));
        }
        assert!(saved[0] == saved[1], "only the covered part differed");
        // And the rest is the picture itself.
        std::fs::write(d.0.join("s.png"), &saved[0]).expect("file");
        let p = Source::open(&d.0.join("s.png"))
            .and_then(|s| s.read(MAX_AREA))
            .expect("read");
        assert_eq!(at(&p, 30, 30), [30, 30, 200, 255]);
        assert_eq!(at(&p, 12, 8), COLOUR.to_le_bytes());
        let left = d.names();
        assert!(!left.iter().any(|n| n.contains("glass-partial")));
    }
    #[test]
    fn a_taken_name_is_never_written_over() {
        let _com = Worker::new().expect("com");
        let d = Dir::new("cover-taken");
        let from = d.0.join("a.png");
        std::fs::write(&from, shot(1)).expect("file");
        std::fs::write(d.0.join("a (edited).png"), b"mine").expect("file");
        let (to, _) = Shot::read(&from).expect("shot").save(&[]).expect("saved");
        assert_eq!(to, d.0.join("a (edited) (2).png"));
        let mine = std::fs::read(d.0.join("a (edited).png")).expect("old");
        assert_eq!(mine, b"mine");
    }
    #[test]
    fn a_box_covers_at_least_what_it_showed() {
        let full = (2880, 1801);
        for shown in [(1213, 758), (2880, 1801), (97, 61), (4000, 2500)] {
            for drawn in [[0, 0, 1, 1], [13, 7, 40, 9], [90, 50, shown.0, shown.1]] {
                let a = area(drawn, shown, full);
                for (i, (s, f)) in [
                    (shown.0, full.0),
                    (shown.1, full.1),
                    (shown.0, full.0),
                    (shown.1, full.1),
                ]
                .into_iter()
                .enumerate()
                {
                    let seen = f64::from(drawn[i]) * f64::from(f) / f64::from(s);
                    if i < 2 {
                        assert!(f64::from(a[i]) <= seen, "{shown:?} {drawn:?}");
                    } else {
                        assert!(f64::from(a[i]) >= seen && a[i] <= f, "{shown:?} {drawn:?}");
                    }
                }
            }
        }
    }
    #[test]
    fn covers_stop_at_the_edges() {
        let mut dots = vec![9u8; 4 * 3 * 4];
        cover(&mut dots, (4, 3), [2, 1, 99, 99]);
        cover(&mut dots, (4, 3), [50, 0, 60, 3]);
        cover(&mut dots, (4, 3), [3, 0, 1, 3]);
        let dark = dots.as_chunks::<4>().0.iter();
        let dark: Vec<_> = dark.map(|d| *d == COLOUR.to_le_bytes()).collect();
        let row = [false, false, true, true];
        assert_eq!(dark, [[false; 4], row, row].concat());
    }
    #[test]
    fn a_turned_photo_is_upright_and_see_through_becomes_white() {
        let _com = Worker::new().expect("com");
        let d = Dir::new("cover-photo");
        let jpg = sample(60, 20, Save::Jpeg(90), |_, _| [90, 90, 90, 255]);
        let clear = sample(8, 8, Save::Png, |_, _| [0; 4]);
        for (name, bytes) in [("p.jpg", with_exif(&jpg, 6)), ("c.png", clear)] {
            std::fs::write(d.0.join(name), bytes).expect("file");
        }
        assert_eq!(
            Shot::read(&d.0.join("p.jpg")).expect("photo").size,
            (20, 60)
        );
        let clear = Shot::read(&d.0.join("c.png")).expect("clear");
        assert!(clear.dots.iter().all(|c| *c == 255));
        let gone = Shot::read(&d.0.join("none.png"));
        assert_eq!(gone.err(), Some(Why::Gone));
    }
    #[test]
    fn the_preview_is_the_mean_of_what_it_stands_for() {
        let shot = Shot {
            path: "a.png".into(),
            zone: None,
            size: (4, 2),
            shrunk: false,
            dots: (0..8u8).flat_map(|i| [i * 10, 0, 100, 255]).collect(),
        };
        assert_eq!(shot.preview(4, 2), shot.dots, "full size: itself");
        assert_eq!(shot.preview(2, 1), [25, 0, 100, 255, 45, 0, 100, 255]);
        let block = dib(shot.size, &shot.dots);
        assert_eq!((block.len(), block[40]), (40 + 32, 40), "bottom row first");
        assert_eq!(
            block[..16],
            [40, 0, 0, 0, 4, 0, 0, 0, 2, 0, 0, 0, 1, 0, 32, 0]
        );
    }
}
