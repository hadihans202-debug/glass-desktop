//! Clipboard history for Spotlight: what was copied while Glass ran, newest first. In memory only:
//! nothing here is saved, logged, printed or sent, and nothing has a `Debug` that shows content.
//! OFF until [`apply`] (or [`set_on`]) turns it on; turning it off empties it at once.
//!
//! The island's worker reads each copy ([`grab`], inside its one visit to the clipboard) and hands
//! it to [`keep`]. A copy that a password app marked, one of our own (the worker asks
//! `selection::own_copy` first), or a code is never kept.
use super::{
    cover, ocr,
    picture::{MAX_AREA, Save, Source},
};
use crate::pilot_data::Image;
use std::{
    ffi::OsString,
    os::windows::ffi::{OsStrExt, OsStringExt},
    path::PathBuf,
    sync::{Arc, Mutex, MutexGuard, PoisonError},
    time::Instant,
};
use windows::{
    Storage::Streams::{DataWriter, IRandomAccessStream, InMemoryRandomAccessStream},
    Win32::{
        Foundation::HGLOBAL,
        System::{
            DataExchange::*,
            Memory::{GlobalLock, GlobalSize, GlobalUnlock},
            Ole::{CF_DIB, CF_HDROP, CF_UNICODETEXT},
        },
        UI::Shell::{DragQueryFileW, HDROP},
    },
    core::{PCWSTR, w},
};

const MAX_ITEMS: usize = 50;
const MAX_BYTES: usize = 48 << 20;
/// A longer text is not kept: cutting it would paste a broken copy.
const MAX_TEXT: usize = 64 << 10;
const MAX_PIXELS: u64 = 16_000_000;
const THUMB: u32 = 96;
/// On what this module puts back, so it does not come in a second time.
const OURS: PCWSTR = w!("GlassV2.FromHistory");

#[derive(Clone)]
pub enum Clip {
    Text(Arc<str>),
    Picture {
        png: Arc<[u8]>,
        /// 96 px on the long side at most.
        thumb: Image,
        size: (u32, u32),
    },
    Files(Vec<PathBuf>),
}
impl Clip {
    fn bytes(&self) -> usize {
        match self {
            Self::Text(t) => t.len(),
            Self::Picture { png, thumb, .. } => png.len() + thumb.pixels.len(),
            Self::Files(f) => f.iter().map(|f| f.as_os_str().len()).sum(),
        }
    }
    fn same(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Text(a), Self::Text(b)) => a == b,
            (Self::Picture { png: a, .. }, Self::Picture { png: b, .. }) => a == b,
            (Self::Files(a), Self::Files(b)) => a == b,
            _ => false,
        }
    }
}
#[derive(Clone)]
pub struct Item {
    /// Its place in time (a later copy has a larger one) and its name for [`put_back`].
    pub id: u64,
    pub clip: Clip,
    pub at: Instant,
}

#[derive(Default)]
struct Ring {
    on: bool,
    /// Bumped by every clear, so a picture still being encoded does not come back after it.
    epoch: u32,
    last: u64,
    /// Newest first.
    items: Vec<Item>,
}
/// A place in line, taken at the moment of the copy.
#[derive(Clone, Copy)]
struct Ticket {
    epoch: u32,
    id: u64,
}
impl Ring {
    fn ticket(&mut self) -> Ticket {
        self.last += 1;
        Ticket {
            epoch: self.epoch,
            id: self.last,
        }
    }
    fn add(&mut self, ticket: Ticket, clip: Clip) {
        if !self.on || ticket.epoch != self.epoch || clip.bytes() > MAX_BYTES {
            return;
        }
        // The same thing again moves up instead of showing twice.
        if self
            .items
            .iter()
            .any(|i| i.id > ticket.id && i.clip.same(&clip))
        {
            return;
        }
        self.items.retain(|i| !i.clip.same(&clip));
        let at = self.items.iter().position(|i| i.id < ticket.id);
        self.items.insert(
            at.unwrap_or(self.items.len()),
            Item {
                id: ticket.id,
                clip,
                at: Instant::now(),
            },
        );
        let mut bytes = 0;
        let mut keep = 0;
        for item in self.items.iter().take(MAX_ITEMS) {
            bytes += item.clip.bytes();
            if bytes > MAX_BYTES {
                break;
            }
            keep += 1;
        }
        self.items.truncate(keep);
    }
    fn set_on(&mut self, on: bool) {
        if !on && (self.on || !self.items.is_empty()) {
            self.clear();
        }
        self.on = on;
    }
    fn clear(&mut self) {
        self.items = Vec::new();
        self.epoch = self.epoch.wrapping_add(1);
    }
}
static RING: Mutex<Ring> = Mutex::new(Ring {
    on: false,
    epoch: 0,
    last: 0,
    items: Vec::new(),
});
/// The "clear now" stamp last seen in the settings.
static CLEARED: Mutex<Option<String>> = Mutex::new(None);
fn ring() -> MutexGuard<'static, Ring> {
    RING.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Newest first. Cheap: the contents are shared, not copied.
pub fn list() -> Vec<Item> {
    ring().items.clone()
}
pub fn on() -> bool {
    ring().on
}
/// "Remove" on a row.
pub fn remove(id: u64) {
    ring().items.retain(|i| i.id != id);
}
/// "Clear all".
pub fn clear() {
    ring().clear();
}
pub fn set_on(on: bool) {
    ring().set_on(on);
}
/// The bar's one call at start and after every change of the settings file: `spotlight_clips=1`
/// turns the history on (off by default), and a new `spotlight_clips_clear=<time>` (the button in
/// Settings, another process) empties it.
pub fn apply(settings: &str) {
    set_on(crate::quick::value(settings, "spotlight_clips") == Some("1"));
    let stamp = crate::quick::value(settings, "spotlight_clips_clear").unwrap_or("");
    let mut seen = CLEARED.lock().unwrap_or_else(PoisonError::into_inner);
    if seen.as_deref().is_some_and(|s| s != stamp) {
        clear();
    }
    *seen = Some(stamp.to_owned());
}

/// What one copy held, still undecoded.
pub(crate) enum Raw {
    Files(Vec<PathBuf>),
    Text(String),
    /// A picture file's bytes (PNG, or a BMP made of Windows' plain form).
    Picture(Vec<u8>),
}
/// May a copy that carries these private formats be kept?
fn may_keep(has: impl Fn(PCWSTR) -> bool) -> bool {
    ![
        w!("ExcludeClipboardContentFromMonitorProcessing"),
        w!("Clipboard Viewer Ignore"),
        // "Copy text from picture": a photo of a password or an ID card.
        ocr::PICTURE_TEXT,
        OURS,
    ]
    .into_iter()
    .any(has)
}
/// A login code is never kept: digits alone, or a short message that carries one.
fn secret(text: &str) -> bool {
    let t = text.trim();
    let digits = t.chars().filter(char::is_ascii_digit).count();
    let only = t
        .chars()
        .all(|c| c.is_ascii_digit() || c == ' ' || c == '-');
    // A short code, or a payment card's number.
    only && ((4..=8).contains(&digits) || (13..=19).contains(&digits))
        || t.len() <= 400 && crate::login_code::find(t).is_some()
}
/// The bytes of one format, `most` at most.
///
/// # Safety
/// The clipboard is open on this thread.
unsafe fn read(format: u32, most: usize) -> Option<Vec<u8>> {
    // SAFETY: the handle belongs to the open clipboard; the copy stays inside the block's size.
    unsafe {
        let g = HGLOBAL(GetClipboardData(format).ok()?.0);
        let size = GlobalSize(g);
        let p = GlobalLock(g).cast::<u8>();
        let bytes = (!p.is_null() && size > 0 && size <= most)
            .then(|| std::slice::from_raw_parts(p, size).to_vec());
        let _ = GlobalUnlock(g);
        bytes
    }
}
/// The file header Windows' decoder wants in front of the clipboard's plain picture, so it reads
/// it as a BMP. `None` when the header makes no sense.
fn bmp(dib: &[u8]) -> Option<Vec<u8>> {
    let word = |at: usize| Some(u32::from_le_bytes(*dib.get(at..)?.first_chunk()?));
    let header = word(0)? as usize;
    let (width, height) = (word(4)? as i32, word(8)? as i32);
    let bits = u16::from_le_bytes(*dib.get(14..)?.first_chunk()?);
    let pixels = u64::from(width.unsigned_abs()) * u64::from(height.unsigned_abs());
    if !(40..=124).contains(&header) || pixels == 0 || pixels > MAX_PIXELS {
        return None;
    }
    let masks = if header == 40 && word(16)? == 3 {
        12
    } else {
        0
    };
    let palette = match word(32)? {
        0 if bits <= 8 => 1usize << bits,
        n => n as usize,
    };
    let start = 14 + header + masks + palette.checked_mul(4)?;
    if start > 14 + dib.len() {
        return None;
    }
    let mut file = Vec::with_capacity(14 + dib.len());
    file.extend(b"BM");
    file.extend(((14 + dib.len()) as u32).to_le_bytes());
    file.extend([0; 4]);
    file.extend((start as u32).to_le_bytes());
    file.extend(dib);
    Some(file)
}
/// This copy's content, if the history is on and may keep it. Order: files, text, picture.
///
/// # Safety
/// The clipboard is open on this thread.
pub(crate) unsafe fn grab() -> Option<Raw> {
    // SAFETY: only reads of the open clipboard; the names are terminated literals.
    unsafe {
        let has = |format: u32| IsClipboardFormatAvailable(format).is_ok();
        let named = |name: PCWSTR| {
            let f = RegisterClipboardFormatW(name);
            f != 0 && has(f)
        };
        if !on() || !may_keep(named) {
            return None;
        }
        if has(CF_HDROP.0.into()) {
            let drop = HDROP(GetClipboardData(CF_HDROP.0.into()).ok()?.0);
            let count = DragQueryFileW(drop, u32::MAX, None).min(1000);
            let files: Vec<PathBuf> = (0..count)
                .filter_map(|i| {
                    let mut name = vec![0; DragQueryFileW(drop, i, None) as usize + 1];
                    let n = DragQueryFileW(drop, i, Some(&mut name)) as usize;
                    (n > 0).then(|| OsString::from_wide(&name[..n]).into())
                })
                .collect();
            return (!files.is_empty()).then_some(Raw::Files(files));
        }
        if has(CF_UNICODETEXT.0.into()) {
            let bytes = read(CF_UNICODETEXT.0.into(), MAX_TEXT * 2 + 2)?;
            let units: Vec<u16> = bytes
                .as_chunks::<2>()
                .0
                .iter()
                .map(|u| u16::from_le_bytes(*u))
                .take_while(|u| *u != 0)
                .collect();
            let text = String::from_utf16_lossy(&units);
            let fits = text.len() <= MAX_TEXT && !text.trim().is_empty() && !secret(&text);
            return fits.then_some(Raw::Text(text));
        }
        let png = RegisterClipboardFormatW(w!("PNG"));
        if png != 0 && has(png) {
            return read(png, MAX_BYTES).map(Raw::Picture);
        }
        if has(CF_DIB.0.into()) {
            let dib = read(CF_DIB.0.into(), MAX_PIXELS as usize * 4 + 4096)?;
            return bmp(&dib).map(Raw::Picture);
        }
        None
    }
}
/// After the clipboard is closed again: into the ring. A picture is encoded on a short-lived
/// thread of its own.
pub(crate) fn keep(raw: Raw) {
    let ticket = ring().ticket();
    match raw {
        Raw::Files(files) => ring().add(ticket, Clip::Files(files)),
        Raw::Text(text) => ring().add(ticket, Clip::Text(text.into())),
        Raw::Picture(bytes) => {
            let _ = std::thread::Builder::new()
                .name("clip-picture".into())
                .spawn(move || {
                    if let Some(clip) = picture(bytes) {
                        ring().add(ticket, clip);
                    }
                });
        }
    }
}
fn stream(bytes: &[u8]) -> windows::core::Result<IRandomAccessStream> {
    use windows::core::Interface;
    let stream = InMemoryRandomAccessStream::new()?;
    let writer = DataWriter::CreateDataWriter(&stream)?;
    writer.WriteBytes(bytes)?;
    writer.StoreAsync()?.join()?;
    writer.DetachStream()?;
    stream.Seek(0)?;
    stream.cast()
}
/// The decoded pixels of picture bytes, `cap` of them at most. Needs a multithreaded COM thread.
fn decode(bytes: &[u8], cap: impl FnOnce(&Source) -> u64) -> Option<super::picture::Picture> {
    let source = Source::memory(&stream(bytes).ok()?).ok()?;
    let cap = cap(&source);
    source.read(cap).ok()
}
fn picture(bytes: Vec<u8>) -> Option<Clip> {
    let _com = crate::status::Worker::new().ok()?;
    let source = Source::memory(&stream(&bytes).ok()?).ok()?;
    let full = source.read(MAX_PIXELS).ok()?;
    if full.shrunk {
        return None;
    }
    let size = (full.width, full.height);
    let png: Arc<[u8]> = if bytes.starts_with(b"\x89PNG") {
        bytes.into()
    } else {
        // A BMP's 32nd bit is no alpha: make it solid.
        let mut dots = full.dots().to_vec();
        for p in dots.as_chunks_mut::<4>().0 {
            p[3] = 255;
        }
        super::picture::Picture::from_dots(size, &dots)
            .encode(Save::Png)
            .ok()?
            .into()
    };
    drop(full);
    let thumb = small(&png, THUMB)?;
    Some(Clip::Picture { png, thumb, size })
}
fn small(png: &[u8], long: u32) -> Option<Image> {
    let picture = decode(png, |s| s.cap(MAX_AREA, long))?;
    Some(Image {
        width: picture.width,
        height: picture.height,
        pixels: picture.dots().into(),
    })
}
/// The picture of a row, `long` pixels on its long side at most, for the pane. Decodes: call it
/// on a worker.
pub fn preview(id: u64, long: u32) -> Option<Image> {
    let png = {
        let ring = ring();
        match &ring.items.iter().find(|i| i.id == id)?.clip {
            Clip::Picture { png, .. } => png.clone(),
            _ => return None,
        }
    };
    let _com = crate::status::Worker::new().ok()?;
    small(&png, long)
}

fn marked(mut contents: Vec<(u32, Vec<u8>)>) -> Vec<(u32, Vec<u8>)> {
    // SAFETY: a terminated literal.
    let ours = unsafe { RegisterClipboardFormatW(OURS) };
    contents.insert(0, (ours, vec![1]));
    contents
}
fn words(text: &str) -> (u32, Vec<u8>) {
    let units = text.encode_utf16().chain([0]);
    (
        CF_UNICODETEXT.0.into(),
        units.flat_map(u16::to_le_bytes).collect(),
    )
}
fn forms(clip: &Clip) -> Option<Vec<(u32, Vec<u8>)>> {
    Some(match clip {
        Clip::Text(t) => vec![words(t)],
        Clip::Files(files) => {
            // A 20-byte DROPFILES, then the wide list.
            let mut drop = vec![0u8; 20];
            (drop[0], drop[16]) = (20, 1);
            for f in files {
                let name = f.as_os_str().encode_wide().chain([0]);
                drop.extend(name.flat_map(u16::to_le_bytes));
            }
            drop.extend([0, 0]);
            vec![(CF_HDROP.0.into(), drop)]
        }
        Clip::Picture { png, .. } => {
            let _com = crate::status::Worker::new().ok()?;
            let mut picture = decode(png, |_| MAX_PIXELS)?;
            picture.to_white();
            let dib = cover::dib((picture.width, picture.height), picture.dots());
            // SAFETY: a terminated literal.
            let format = unsafe { RegisterClipboardFormatW(w!("PNG")) };
            vec![(format, png.to_vec()), (CF_DIB.0.into(), dib)]
        }
    })
}
fn put(contents: Vec<(u32, Vec<u8>)>) -> bool {
    // Tests never touch the owner's clipboard.
    !cfg!(test) && ocr::put(&marked(contents)).is_ok()
}
/// Puts an item back on the clipboard and moves it to the top. False: the clipboard is busy or
/// the item is gone. A picture is decoded first: call it on a worker.
pub fn put_back(id: u64) -> bool {
    let Some(clip) = ring()
        .items
        .iter()
        .find(|i| i.id == id)
        .map(|i| i.clip.clone())
    else {
        return false;
    };
    let done = forms(&clip).is_some_and(put);
    if done {
        let mut ring = ring();
        let ticket = ring.ticket();
        ring.add(ticket, clip);
    }
    done
}
/// "Paste as": changed words go on the clipboard without coming into the history.
pub fn put_text(text: &str) -> bool {
    put(vec![words(text)])
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text(s: &str) -> Clip {
        Clip::Text(s.into())
    }
    fn shown(ring: &Ring) -> Vec<String> {
        ring.items
            .iter()
            .map(|i| match &i.clip {
                Clip::Text(t) => t.to_string(),
                _ => "-".into(),
            })
            .collect()
    }
    fn add(ring: &mut Ring, clip: Clip) {
        let ticket = ring.ticket();
        ring.add(ticket, clip);
    }
    #[test]
    fn newest_first_once_each_and_within_the_caps() {
        let mut r = Ring::default();
        add(&mut r, text("lost: off"));
        assert!(r.items.is_empty(), "off until turned on");
        r.set_on(true);
        let late = r.ticket();
        for s in ["one", "two", "one"] {
            add(&mut r, text(s));
        }
        assert_eq!(shown(&r), ["one", "two"]);
        // A picture encoded late goes to its own place in time.
        r.add(late, text("first"));
        assert_eq!(shown(&r), ["one", "two", "first"]);
        for i in 0..60 {
            add(&mut r, text(&i.to_string()));
        }
        assert_eq!(r.items.len(), MAX_ITEMS);
        assert_eq!(shown(&r)[0], "59");
        let big = |n: u8| Clip::Text("x".repeat(MAX_BYTES / 2 - usize::from(n)).into());
        add(&mut r, big(0));
        add(&mut r, big(1));
        add(&mut r, big(2));
        assert_eq!(r.items.len(), 2, "48 MB in all");
        let before = r.ticket();
        r.set_on(false);
        assert!(r.items.is_empty(), "off empties it");
        r.set_on(true);
        r.add(before, text("from before the clear"));
        assert!(r.items.is_empty());
    }
    #[test]
    fn marked_copies_codes_and_long_texts_stay_out() {
        assert!(may_keep(|_| false));
        for mark in [
            w!("ExcludeClipboardContentFromMonitorProcessing"),
            w!("Clipboard Viewer Ignore"),
            w!("GlassV2.PictureText"),
            w!("GlassV2.FromHistory"),
        ] {
            // SAFETY: terminated literals, compared by their words.
            assert!(!may_keep(|name| unsafe {
                name.to_string().ok() == mark.to_string().ok()
            }));
        }
        for code in [
            "4829",
            "482 913",
            "1234-5678",
            "4111 1111 1111 1111",
            "Your verification code is 482913",
        ] {
            assert!(secret(code), "{code}");
        }
        for plain in [
            "123",
            "123456789",
            "room 4829 at noon",
            "2026-12-26 plan",
            "hello",
        ] {
            assert!(!secret(plain), "{plain}");
        }
    }
    #[test]
    fn what_goes_back_and_what_never_happens_in_a_test() {
        let forms = forms(&Clip::Files(vec![r"C:\a".into(), r"C:\b".into()])).expect("files");
        let (format, drop) = &forms[0];
        assert_eq!(*format, u32::from(CF_HDROP.0));
        assert_eq!(drop.len(), 20 + 2 * 5 * 2 + 2);
        assert_eq!(marked(vec![words("a")]).len(), 2);
        assert!(!put_text("never"), "the owner's clipboard is not touched");
        // A plain 2 x 2 picture gets a file header that points past its own header.
        let mut dib = vec![0u8; 40 + 16];
        (dib[0], dib[4], dib[8], dib[12], dib[14]) = (40, 2, 2, 1, 32);
        let file = bmp(&dib).expect("bmp");
        assert_eq!((&file[..2], file[10]), (&b"BM"[..], 54));
        assert!(bmp(&dib[..20]).is_none() && bmp(&[0; 60]).is_none());
        let _com = crate::status::Worker::new().expect("com");
        let Some(Clip::Picture { size, thumb, png }) = picture(file) else {
            panic!("a picture");
        };
        assert_eq!(
            (size, thumb.width, png.starts_with(b"\x89PNG")),
            ((2, 2), 2, true)
        );
    }
    #[test]
    fn the_switch_is_off_until_asked_and_nothing_is_ever_written() {
        // One test only touches the shared ring.
        apply("");
        assert!(!on());
        apply("spotlight_clips=1\r\nspotlight_clips_clear=5");
        assert!(on());
        keep(Raw::Text("kept".into()));
        assert_eq!(list().len(), 1);
        apply("spotlight_clips=1\r\nspotlight_clips_clear=5");
        assert_eq!(list().len(), 1);
        apply("spotlight_clips=1\r\nspotlight_clips_clear=6");
        assert!(list().is_empty(), "the Clear button");
        keep(Raw::Text("gone".into()));
        let id = list()[0].id;
        assert!(!put_back(id), "never in a test");
        remove(id);
        keep(Raw::Text("kept".into()));
        apply("spotlight_clips=0");
        assert!(list().is_empty() && !on());
        let source = include_str!("clips.rs");
        let source = &source[..source.find("#[cfg(test)]").expect("tests")];
        for word in ["std::fs", "File::", "println!", "eprintln!", "log("] {
            assert!(!source.contains(word), "{word}");
        }
    }
}
