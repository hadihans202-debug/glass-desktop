//! The scrolling screenshot: joining the pictures, turning the wheel and saving the long page.
//! The pictures live in memory until the one finished file; nothing else is written or logged.
//! Downward only. The window over the page and the run belong to desktop-extras.
use crate::file_tools::out;
use std::{
    ffi::OsStr,
    path::{Path, PathBuf},
    time::{Duration, Instant},
};
use windows::Win32::{
    Graphics::Imaging::*,
    System::Com::*,
    UI::{Input::KeyboardAndMouse::*, WindowsAndMessaging::*},
};

/// About 240 MB of picture.
const PIXELS: usize = 60_000_000;
/// Columns of a row that are compared; the right edge (the scroll bar) is left out.
const CELLS: usize = 32;
const SCROLL_BAR: usize = 24;

/// V1's name for a screenshot saved by Glass.
pub fn shot_name(y: u16, mo: u16, d: u16, h: u16, mi: u16, s: u16) -> String {
    format!("Screenshot {y:04}-{mo:02}-{d:02} {h:02}{mi:02}{s:02}.png")
}

type Row = [u8; CELLS];
/// One row's brightness means.
fn signs(shot: &[u8], width: usize) -> Vec<Row> {
    let used = if width > SCROLL_BAR * 4 {
        width - SCROLL_BAR
    } else {
        width
    };
    shot.chunks_exact(width * 4)
        .map(|row| {
            std::array::from_fn(|cell| {
                let (a, b) = (cell * used / CELLS, (cell + 1) * used / CELLS);
                let part = &row[a * 4..b.max(a + 1).min(width) * 4];
                let sum: u32 = part
                    .as_chunks::<4>()
                    .0
                    .iter()
                    .map(|p| (u32::from(p[0]) + u32::from(p[1]) * 2 + u32::from(p[2])) / 4)
                    .sum();
                (sum / (part.len() as u32 / 4).max(1)) as u8
            })
        })
        .collect()
}
fn same(a: &Row, b: &Row) -> bool {
    a.iter().zip(b).all(|(a, b)| a.abs_diff(*b) <= 1)
}
/// How far the middle moved up between two pictures. None: no move fits, or two fit equally
/// well (a blank page).
fn moved(a: &[Row], b: &[Row]) -> Option<usize> {
    let n = a.len().min(b.len());
    let least = (n / 10).max(16);
    let (mut best, mut at, mut ties) = (0.0f32, 0, 0);
    for s in 1..n.saturating_sub(least) {
        let shared = n - s;
        let hit = (0..shared).filter(|&i| same(&a[s + i], &b[i])).count();
        let score = hit as f32 / shared as f32;
        if score > best {
            (best, at, ties) = (score, s, 0);
        } else if score == best {
            ties += 1;
        }
    }
    (best >= 0.6 && ties == 0).then_some(at)
}

#[derive(PartialEq, Eq, Debug)]
pub enum Step {
    /// This many rows of the page are new.
    Added(usize),
    /// Nothing moved: two of these in a row are the end of the page.
    Same,
    /// The two pictures do not fit together; what was joined so far stands.
    Unsure,
    /// As tall as it can be.
    Full,
}
/// The page so far. Feed it pictures of the same box (BGRA, top row first).
pub struct Page {
    width: usize,
    height: usize,
    /// Rows from the first picture's top down to `end` of the last one.
    page: Vec<u8>,
    end: usize,
    last: Vec<u8>,
    signs: Vec<Row>,
}
impl Page {
    pub fn new(first: Vec<u8>, width: u32, height: u32) -> Option<Self> {
        let (width, height) = (width as usize, height as usize);
        (width > 0 && height > 0 && first.len() == width * height * 4).then(|| Self {
            width,
            height,
            page: first.clone(),
            end: height,
            signs: signs(&first, width),
            last: first,
        })
    }
    /// The height of the finished page.
    pub fn height(&self) -> u32 {
        (self.page.len() / (self.width * 4) + self.height - self.end) as u32
    }
    pub fn add(&mut self, next: Vec<u8>) -> Step {
        if next.len() != self.last.len() {
            return Step::Unsure;
        }
        let h = self.height;
        let b = signs(&next, self.width);
        let a = &self.signs;
        let still = (0..h).filter(|&i| same(&a[i], &b[i])).count();
        // A blinking spot alone is no move.
        if still * 100 >= h * 98 {
            return Step::Same;
        }
        // Fixed bars: equal at the top and bottom while the middle moved.
        let top = (0..h).take_while(|&i| same(&a[i], &b[i])).count();
        let bottom = (0..h - top)
            .take_while(|&i| same(&a[h - 1 - i], &b[h - 1 - i]))
            .count();
        let Some(s) = moved(&a[top..h - bottom], &b[top..h - bottom]) else {
            return Step::Unsure;
        };
        let line = self.width * 4;
        let before = self.page.len() / line;
        // A bar seen only now (the first picture had it in the page) comes off again.
        if bottom > h - self.end {
            let off = bottom - (h - self.end);
            self.page
                .truncate(self.page.len().saturating_sub(off * line));
            self.end = h - bottom;
        }
        let from = self.end.saturating_sub(s).max(top);
        let to = h - bottom;
        if from < to {
            self.page.extend_from_slice(&next[from * line..to * line]);
        }
        self.end = to;
        let added = (self.page.len() / line).saturating_sub(before).max(1);
        self.signs = b;
        self.last = next;
        if self.width * (self.height() as usize) >= PIXELS {
            let keep = (PIXELS / self.width).saturating_sub(h - self.end);
            self.page.truncate(keep * line);
            return Step::Full;
        }
        Step::Added(added)
    }
    /// The whole page: what was joined and the rest of the last picture (its bottom bar).
    fn finish(mut self) -> (Vec<u8>, u32, u32) {
        let line = self.width * 4;
        self.page.extend_from_slice(&self.last[self.end * line..]);
        let height = (self.page.len() / line) as u32;
        (self.page, self.width as u32, height)
    }
    /// Writes the page as a PNG named `name` (" (2)" when taken) into `dir`. It appears there
    /// whole: until then it has no picture's name. Needs COM on the calling thread.
    pub fn save(self, dir: &Path, name: &str) -> Option<PathBuf> {
        std::fs::create_dir_all(dir).ok()?;
        let (page, width, height) = self.finish();
        let png = encode(page, width, height).ok()?;
        let mut temp = out::Temp::new(dir, None).ok()?;
        std::io::Write::write_all(temp.file(), &png).ok()?;
        let stem = name.strip_suffix(".png").unwrap_or(name);
        temp.publish(OsStr::new(stem), "", "png").ok()
    }
}
/// PNG bytes of BGRA rows, written strip by strip. No metadata.
fn encode(mut page: Vec<u8>, width: u32, height: u32) -> windows::core::Result<Vec<u8>> {
    // Screen reads leave the fourth byte empty.
    for p in page.as_chunks_mut::<4>().0 {
        p[3] = 255;
    }
    // SAFETY: a WIC encoder over a memory stream; every slice handed in lives for its call.
    unsafe {
        let wic: IWICImagingFactory =
            CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER)?;
        let stream = windows::Win32::System::Com::StructuredStorage::CreateStreamOnHGlobal(
            Default::default(),
            true,
        )?;
        let encoder = wic.CreateEncoder(&GUID_ContainerFormatPng, std::ptr::null())?;
        encoder.Initialize(&stream, WICBitmapEncoderNoCache)?;
        let mut frame = None;
        encoder.CreateNewFrame(&mut frame, std::ptr::null_mut())?;
        let frame = frame.ok_or_else(windows::core::Error::empty)?;
        frame.Initialize(None)?;
        frame.SetSize(width, height)?;
        let mut format = GUID_WICPixelFormat32bppBGRA;
        frame.SetPixelFormat(&mut format)?;
        if format != GUID_WICPixelFormat32bppBGRA {
            return Err(windows::core::Error::from(
                windows::Win32::Foundation::E_FAIL,
            ));
        }
        let line = width * 4;
        for strip in page.chunks(line as usize * 256) {
            frame.WritePixels(strip.len() as u32 / line, line, strip)?;
        }
        frame.Commit()?;
        encoder.Commit()?;
        let mut size = 0;
        stream.Seek(0, STREAM_SEEK_CUR, Some(&mut size))?;
        stream.Seek(0, STREAM_SEEK_SET, None)?;
        let mut out = vec![0u8; size as usize];
        let mut read = 0;
        stream
            .Read(out.as_mut_ptr().cast(), out.len() as u32, Some(&mut read))
            .ok()?;
        out.truncate(read as usize);
        Ok(out)
    }
}

/// Notches for the next step, about 60 % of the box, when one notch moves `per_notch` rows.
pub fn notches(box_height: u32, per_notch: u32) -> u32 {
    (box_height * 6 / 10 / per_notch.max(1)).clamp(1, 10)
}
/// Turns the wheel down under the pointer. False: Windows refused.
pub fn wheel(notches: u32) -> bool {
    let input = INPUT {
        r#type: INPUT_MOUSE,
        Anonymous: INPUT_0 {
            mi: MOUSEINPUT {
                mouseData: (-(WHEEL_DELTA as i32) * notches.clamp(1, 10) as i32) as u32,
                dwFlags: MOUSEEVENTF_WHEEL,
                ..Default::default()
            },
        },
    };
    // SAFETY: one mouse input from the stack.
    !cfg!(test) && unsafe { SendInput(&[input], size_of::<INPUT>() as i32) == 1 }
}
pub fn put_pointer([x, y]: [i32; 2]) -> bool {
    // SAFETY: a plain call with two numbers.
    !cfg!(test) && unsafe { SetCursorPos(x, y).is_ok() }
}
/// Esc is down, or was pressed since the last ask.
pub fn esc_down() -> bool {
    // SAFETY: a read-only key query.
    unsafe { GetAsyncKeyState(i32::from(VK_ESCAPE.0)) != 0 }
}
/// Why a run ends early; what it has is kept.
#[derive(Clone, Copy, Default)]
pub struct Signs {
    pub esc: bool,
    /// The pointer is not where we put it: the owner moved the mouse.
    pub moved: bool,
    pub game: bool,
    pub screen_off: bool,
    /// [`crate::search::Eye::area`] gave nothing.
    pub refused: bool,
}
impl Signs {
    pub fn stop(self) -> bool {
        self.esc || self.moved || self.game || self.screen_off || self.refused
    }
}
/// Reads until two pictures 50 ms apart are the same, 700 ms at most. None: `read` refused.
pub fn settled(mut read: impl FnMut() -> Option<Vec<u8>>) -> Option<Vec<u8>> {
    let end = Instant::now() + Duration::from_millis(700);
    let mut last = read()?;
    loop {
        std::thread::sleep(Duration::from_millis(50));
        let next = read()?;
        if next == last || Instant::now() >= end {
            return Some(next);
        }
        last = next;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const W: usize = 320;
    /// A drawn page where every row is its own.
    fn page(height: usize) -> Vec<u8> {
        let mut seed = 7u32;
        let mut out = Vec::with_capacity(W * height * 4);
        for _ in 0..height {
            let mut grey = 0;
            for x in 0..W {
                if x % 10 == 0 {
                    seed = seed.wrapping_mul(1_103_515_245).wrapping_add(12_345);
                    grey = (seed >> 16) as u8;
                }
                out.extend([grey, grey, grey, 255]);
            }
        }
        out
    }
    fn part(page: &[u8], from: usize, height: usize) -> Vec<u8> {
        page[from * W * 4..(from + height) * W * 4].to_vec()
    }
    /// The box over the page: a fixed bar, the scrolled middle, a fixed bar and a scroll bar
    /// that moves.
    fn shot(whole: &[u8], at: usize, top: &[u8], bottom: &[u8]) -> Vec<u8> {
        let mut out = [top.to_vec(), part(whole, at, 200), bottom.to_vec()].concat();
        let h = out.len() / (W * 4);
        for y in 0..h {
            let bar = if (at / 4..at / 4 + 30).contains(&y) {
                40
            } else {
                220
            };
            for x in W - 10..W {
                out[(y * W + x) * 4..][..3].fill(bar);
            }
        }
        out
    }
    fn strip(rows: &[u8]) -> Vec<u8> {
        // Without the scroll bar, which belongs to no page.
        rows.as_chunks::<{ W * 4 }>()
            .0
            .iter()
            .flat_map(|r| r[..(W - 24) * 4].to_vec())
            .collect()
    }

    #[test]
    fn a_tall_page_cut_in_steps_joins_back() {
        let whole = page(1000);
        let mut joined = Page::new(part(&whole, 0, 300), W as u32, 300).expect("a picture");
        for at in [170, 340, 510, 680] {
            assert_eq!(joined.add(part(&whole, at, 300)), Step::Added(170));
        }
        // The last step is short, and then nothing moves.
        assert_eq!(joined.add(part(&whole, 700, 300)), Step::Added(20));
        assert_eq!(joined.add(part(&whole, 700, 300)), Step::Same);
        assert_eq!(joined.height(), 1000);
        assert_eq!(joined.finish().0, whole);
    }
    #[test]
    fn fixed_bars_and_a_scroll_bar_are_there_once() {
        let whole = page(900);
        let all = page(1100);
        let (top, bottom) = (part(&all, 1000, 40), part(&all, 1060, 30));
        let mut joined =
            Page::new(shot(&whole, 0, &top, &bottom), W as u32, 270).expect("a picture");
        for at in [110, 220, 330] {
            assert!(matches!(
                joined.add(shot(&whole, at, &top, &bottom)),
                Step::Added(_)
            ));
        }
        let want = [top, part(&whole, 0, 530), bottom].concat();
        assert_eq!(joined.height(), 600);
        assert_eq!(strip(&joined.finish().0), strip(&want));
    }
    #[test]
    fn a_blank_page_is_not_guessed_and_a_blinking_spot_does_not_break_it() {
        let flat = |g: u8| [g, g, g, 255].repeat(W * 300);
        let mut blank = Page::new(flat(200), W as u32, 300).expect("a picture");
        assert_eq!(blank.add(flat(200)), Step::Same);
        // Another grey all over: no move explains it.
        assert_eq!(blank.add(flat(90)), Step::Unsure);
        // Stripes that repeat fit at many moves.
        let stripes: Vec<u8> = (0..300)
            .flat_map(|y| [if y % 20 < 10 { 0 } else { 250 }, 0, 0, 255].repeat(W))
            .collect();
        let mut again = Page::new(stripes.clone(), W as u32, 300).expect("a picture");
        let shifted = [part(&stripes, 7, 293), part(&stripes, 0, 7)].concat();
        assert_eq!(again.add(shifted), Step::Unsure);

        let whole = page(600);
        let mut spot = Page::new(part(&whole, 0, 300), W as u32, 300).expect("a picture");
        let mut next = part(&whole, 100, 300);
        next[(50 * W + 8) * 4..][..400].fill(255);
        assert_eq!(spot.add(next), Step::Added(100));
    }
    #[test]
    fn the_size_has_an_end() {
        assert_eq!(
            [notches(900, 100), notches(900, 0), notches(100, 900)],
            [5, 10, 1]
        );
        let wide = 60_000;
        let flat = |from: u32| -> Vec<u8> {
            (from..from + 800)
                .flat_map(|y| {
                    let g = (y.wrapping_mul(2_654_435_761) >> 24) as u8;
                    [g, g, g, 255].repeat(wide)
                })
                .collect()
        };
        let mut long = Page::new(flat(0), wide as u32, 800).expect("a picture");
        assert_eq!(long.add(flat(500)), Step::Full);
        assert_eq!(long.height(), 1000);
    }
    #[test]
    fn any_one_sign_stops_a_run() {
        assert!(!Signs::default().stop());
        for set in [
            |s: &mut Signs| s.esc = true,
            |s: &mut Signs| s.moved = true,
            |s: &mut Signs| s.game = true,
            |s: &mut Signs| s.screen_off = true,
            |s: &mut Signs| s.refused = true,
        ] {
            let mut s = Signs::default();
            set(&mut s);
            assert!(s.stop());
        }
        let mut n = 0;
        let got = settled(|| {
            n += 1;
            Some(vec![n.min(3)])
        });
        assert_eq!((got, n), (Some(vec![3]), 4));
        assert_eq!(settled(|| None), None);
    }
    #[test]
    fn the_saved_picture_is_a_png_of_the_right_size_without_metadata() {
        // SAFETY: this test thread's own apartment, left alive until the process ends.
        unsafe {
            let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        }
        let dir = std::env::temp_dir().join(format!("glass-tall-{}", std::process::id()));
        let shot = || Page::new(page(70), W as u32, 70).expect("a picture");
        let name = shot_name(2026, 12, 5, 19, 3, 7);
        let first = shot().save(&dir, &name).expect("saved");
        let second = shot().save(&dir, &name).expect("saved");
        assert_eq!(
            first.file_name(),
            Some(OsStr::new("Screenshot 2026-12-05 190307.png"))
        );
        assert_ne!(first, second);
        let png = std::fs::read(&first).expect("the file");
        assert_eq!(&png[1..4], b"PNG");
        assert_eq!(u32::from_be_bytes(png[16..20].try_into().expect("w")), 320);
        assert_eq!(u32::from_be_bytes(png[20..24].try_into().expect("h")), 70);
        for chunk in [b"tEXt", b"iTXt", b"eXIf", b"tIME"] {
            assert!(!png.windows(4).any(|w| w == chunk));
        }
        assert_eq!(std::fs::read_dir(&dir).expect("the folder").count(), 2);
        std::fs::remove_dir_all(dir).expect("own scratch folder");
    }
}
