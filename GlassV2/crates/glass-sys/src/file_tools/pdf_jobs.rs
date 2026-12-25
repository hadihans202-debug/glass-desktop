//! The PDF actions. Windows can only draw a PDF page, so every page that comes out of one is a
//! picture ([`super::Tool::warning`] says so first). A bundle is all inputs or nothing. One page is
//! in memory at a time.
use super::{
    Note, Why,
    out::{self, PathTemp, Temp},
    pdf::{Word, Writer},
    picture::{self, MAX_AREA, Picture, Save, Source},
    serve::{Ctx, bundle},
    zip::read_failed,
};
use crate::controls::within;
use std::{
    collections::BTreeSet,
    fs::{File, OpenOptions},
    io::Write,
    os::windows::fs::OpenOptionsExt,
    path::{Path, PathBuf},
    sync::mpsc,
    time::Duration,
};
use windows::{
    Data::Pdf::{PdfDocument, PdfPage, PdfPageRenderOptions},
    Globalization::Language,
    Graphics::Imaging::BitmapEncoder,
    Media::Ocr::OcrEngine,
    Storage::Streams::{IRandomAccessStream, InMemoryRandomAccessStream},
    Win32::{
        Foundation::{E_OUTOFMEMORY, ERROR_TIMEOUT},
        Storage::FileSystem::FILE_SHARE_READ,
        System::WinRT::CreateRandomAccessStreamOnFile,
    },
    core::{HSTRING, Interface, h},
};

const MAX_PAGES: u32 = 500;
/// 2400 x 1800, by area: a page of print stays sharp.
const PAGE_AREA: u64 = 2400 * 1800;
/// How wide a photo's page is, in points (A4).
const A4: f32 = 595.;
const WAIT: Duration = Duration::from_secs(60);

/// Asked with the pages that will be drawn, not with the length of the book.
fn few(pages: u32) -> Result<(), Why> {
    if pages > MAX_PAGES {
        return Err(Why::ManyPages);
    }
    Ok(())
}
fn why(e: &windows::core::Error) -> Why {
    match e.code() {
        E_OUTOFMEMORY => Why::TooLarge,
        c if c == ERROR_TIMEOUT.to_hresult() => Why::Stuck,
        _ => Why::PdfClosed,
    }
}

struct Doc {
    doc: PdfDocument,
    pages: u32,
    /// Pixels that come out for one asked for: Windows multiplies by the screen's scale (1.8 at
    /// 180 %), even for a file.
    scale: f32,
    /// Nobody may write the file while we read it.
    _file: File,
}
impl Doc {
    /// Ask [`out::online_only`] first ([`bundle`] does).
    fn open(path: &Path) -> Result<Self, Why> {
        let io = |e: std::io::Error| read_failed(&e);
        let path = path.canonicalize().map_err(io)?;
        let file = OpenOptions::new()
            .read(true)
            .share_mode(FILE_SHARE_READ.0)
            .open(&path)
            .map_err(io)?;
        let (doc, pages, scale) = (|| {
            // SAFETY: terminated path for the call; 0 = read only. A typed stream comes back.
            let stream: IRandomAccessStream =
                unsafe { CreateRandomAccessStreamOnFile(&HSTRING::from(path.as_path()), 0)? };
            let doc = within(PdfDocument::LoadFromStreamAsync(&stream)?, WAIT)?;
            let pages = doc.PageCount()?;
            // Measured on a tiny drawing of the first page.
            let scale = if pages == 0 {
                1.
            } else {
                shot(&doc.GetPage(0)?, (200, 200))?.wide() as f32 / 200.
            };
            Ok((doc, pages, scale))
        })()
        .map_err(|e| why(&e))?;
        match pages {
            0 => Err(Why::PdfClosed),
            _ => Ok(Self {
                doc,
                pages,
                scale,
                _file: file,
            }),
        }
    }
    /// Page `i` (from 0) drawn at `dpi`, at most `cap` pixels, and its size in points.
    fn draw(&self, i: u32, dpi: f32, cap: u64) -> Result<(Picture, (f32, f32)), Why> {
        let (page, size) = (|| {
            let page = self.doc.GetPage(i)?;
            let size = page.Size()?;
            Ok((page, size))
        })()
        .map_err(|e| why(&e))?;
        // 96 units to the inch.
        let dots = |v: f32| (v * dpi / 96.).ceil() as u32;
        let wide = (dots(size.Width), dots(size.Height));
        if wide.0 == 0 || wide.1 == 0 {
            return Err(Why::PdfClosed);
        }
        let to = area(cap, |cap| picture::fit(wide, cap))?;
        let ask = |v: u32| ((v as f32 / self.scale).round() as u32).max(1);
        let source = shot(&page, (ask(to.0), ask(to.1))).map_err(|e| why(&e))?;
        let mut picture = source.read(u64::MAX)?;
        picture.to_white();
        Ok((picture, (size.Width * 0.75, size.Height * 0.75)))
    }
}
/// The page stretched over `size`, on white.
fn shot(page: &PdfPage, size: (u32, u32)) -> windows::core::Result<Source> {
    let options = PdfPageRenderOptions::new()?;
    options.SetDestinationWidth(size.0)?;
    options.SetDestinationHeight(size.1)?;
    // The paper's own colours, whatever theme Windows has.
    options.SetIsIgnoringHighContrast(true)?;
    options.SetBitmapEncoderId(BitmapEncoder::BmpEncoderId()?)?;
    let drawn: IRandomAccessStream = InMemoryRandomAccessStream::new()?.cast()?;
    let action = page.RenderWithOptionsToStreamAsync(&drawn, &options)?;
    let (tx, rx) = mpsc::sync_channel(1);
    action.when(move |done| {
        let _ = tx.send(done);
    })?;
    match rx.recv_timeout(WAIT) {
        Ok(done) => done?,
        // A damaged page can keep Windows busy for ever.
        Err(_) => {
            let _ = action.Cancel();
            return Err(ERROR_TIMEOUT.to_hresult().into());
        }
    }
    drawn.Seek(0)?;
    Source::memory(&drawn)
}
/// A long picture or page gets more room before it is refused.
fn area<T>(cap: u64, read: impl Fn(u64) -> Result<T, Why>) -> Result<T, Why> {
    match read(cap) {
        Err(Why::TooLong) => read(MAX_AREA),
        r => r,
    }
}

type Pdf<'a> = Writer<&'a mut File>;
/// Checks the inputs, lets `fill` write the pages and gives the file its name beside the first one.
fn make(
    ctx: &mut Ctx,
    files: &[PathBuf],
    tag: &str,
    fill: impl FnOnce(&mut Ctx, &mut Pdf) -> Result<(), Why>,
) -> Result<PathBuf, Why> {
    let zone = bundle(ctx, files)?;
    let (Some(dir), Some(stem)) = (files[0].parent(), files[0].file_stem()) else {
        return Err(Why::CantSave);
    };
    let mut temp = Temp::new(dir, zone)?;
    let mut to = Writer::new(temp.file()).map_err(|e| out::failed(&e))?;
    fill(ctx, &mut to)?;
    to.finish().map_err(|e| out::failed(&e))?;
    ctx.check()?;
    let made = temp.publish(stem, tag, "pdf")?;
    ctx.made(&made);
    Ok(made)
}
/// Gives how many of the words went in.
fn put(
    to: &mut Pdf,
    picture: &Picture,
    quality: u8,
    size: (f32, f32),
    words: &[Word],
) -> Result<usize, Why> {
    let jpeg = picture.encode(Save::Jpeg(quality))?;
    to.page(&jpeg, (picture.width, picture.height), size, words)
        .map_err(|e| out::failed(&e))
}

/// A photo for a page, and whether it is the first of a moving picture.
fn load(path: &Path) -> Result<(Picture, bool), Why> {
    let (source, moves) = Source::first(path)?;
    let mut picture = area(PAGE_AREA, |cap| source.read(cap))?;
    picture.to_white();
    Ok((picture, moves))
}
fn photo(
    ctx: &mut Ctx,
    to: &mut Pdf,
    i: usize,
    path: &Path,
    read: Option<&OcrEngine>,
) -> Result<usize, Why> {
    let (picture, moves) = ctx.input(i, load(path))?;
    if moves {
        ctx.note(Note::FirstOnly);
    }
    let words = match read {
        Some(engine) => words(ctx, engine, &picture)?,
        None => Vec::new(),
    };
    let size = (A4, A4 * picture.height as f32 / picture.width as f32);
    put(to, &picture, 80, size, &words)
}

/// "Photos to one PDF"; `search` puts the words Windows can read invisibly over each photo.
pub(super) fn photos(ctx: &mut Ctx, files: &[PathBuf], search: bool) -> Result<(), Why> {
    let engine = if search { Some(reader()?) } else { None };
    let tag = if search { " (searchable)" } else { "" };
    let mut found = 0;
    make(ctx, files, tag, |ctx, to| {
        for (i, file) in files.iter().enumerate() {
            ctx.check()?;
            ctx.progress(i as u32, files.len() as u32);
            found += photo(ctx, to, i, file, engine.as_ref())?;
        }
        Ok(())
    })?;
    if search && found == 0 {
        ctx.note(Note::NoText);
    }
    Ok(())
}
/// Windows' own text reader: English, else whatever language is there.
fn reader() -> Result<OcrEngine, Why> {
    Language::CreateLanguage(h!("en-US"))
        .and_then(|l| OcrEngine::TryCreateFromLanguage(&l))
        .or_else(|_| OcrEngine::TryCreateFromUserProfileLanguages())
        .map_err(|_| Why::NoReader)
}
// shortcut: the page's tilt is ignored, so marks on a crooked photo sit a little off; turn the text
// matrix by TextAngle if that is ever missed.
fn words(ctx: &mut Ctx, engine: &OcrEngine, picture: &Picture) -> Result<Vec<Word>, Why> {
    if OcrEngine::MaxImageDimension().is_ok_and(|max| picture.width.max(picture.height) > max) {
        ctx.note(Note::PageUnread);
        return Ok(Vec::new());
    }
    (|| {
        let mut all = Vec::new();
        for line in within(engine.RecognizeAsync(&picture.bitmap()?)?, WAIT)?.Lines()? {
            for word in line.Words()? {
                let at = word.BoundingRect()?;
                all.push(Word {
                    text: word.Text()?.to_string_lossy(),
                    x: at.X,
                    y: at.Y,
                    width: at.Width,
                    height: at.Height,
                });
            }
        }
        Ok(all)
    })()
    .map_err(|e: windows::core::Error| match why(&e) {
        Why::PdfClosed => Why::Broken,
        w => w,
    })
}

/// "Join into one PDF": PDFs and pictures in the given order.
pub(super) fn join(ctx: &mut Ctx, files: &[PathBuf]) -> Result<(), Why> {
    make(ctx, files, " (joined)", |ctx, to| {
        // Every PDF is opened once first: a bad one stops the job at once, and the total is known.
        let mut counts = Vec::new();
        for (i, file) in files.iter().enumerate() {
            ctx.check()?;
            ctx.progress(0, 0);
            let pdf = super::Item::new(file, false).kind == super::Kind::Pdf;
            let doc = pdf.then(|| Doc::open(file)).transpose();
            counts.push(ctx.input(i, doc)?.map(|d| d.pages));
        }
        let total: u32 = counts.iter().map(|c| c.unwrap_or(1)).sum();
        few(total)?;
        let mut done = 0;
        for (i, (file, pages)) in files.iter().zip(counts).enumerate() {
            let doc = pages.map(|_| Doc::open(file)).transpose();
            let doc = ctx.input(i, doc)?;
            for page in 0..pages.unwrap_or(1) {
                ctx.check()?;
                ctx.progress(done, total);
                match &doc {
                    Some(doc) => {
                        let (picture, size) = ctx.input(i, doc.draw(page, 150., PAGE_AREA))?;
                        put(to, &picture, 80, size, &[])?;
                    }
                    None => {
                        photo(ctx, to, i, file, None)?;
                    }
                }
                done += 1;
            }
        }
        Ok(())
    })
    .map(drop)
}

/// "PDF pages to pictures": a new folder beside the PDF.
pub(super) fn pictures(ctx: &mut Ctx, file: &Path) -> Result<(), Why> {
    let zone = bundle(ctx, &[file.to_owned()])?;
    let (Some(dir), Some(stem)) = (file.parent(), file.file_stem()) else {
        return Err(Why::CantSave);
    };
    let doc = Doc::open(file)?;
    few(doc.pages)?;
    let temp = PathTemp::new(dir, "", zone, |p| ctx.temp(p))?;
    // For the long names inside.
    let folder = temp.path().canonicalize().map_err(|e| out::failed(&e))?;
    for i in 0..doc.pages {
        ctx.check()?;
        ctx.progress(i, doc.pages);
        let (picture, _) = doc.draw(i, 150., PAGE_AREA)?;
        let bytes = picture.encode(Save::Jpeg(85))?;
        let path = folder.join(format!("page {:03}.jpg", i + 1));
        File::create_new(&path)
            .and_then(|mut f| f.write_all(&bytes).and_then(|()| f.sync_all()))
            .map_err(|e| out::failed(&e))?;
        out::mark(&path, zone)?;
    }
    ctx.check()?;
    let made = temp.publish(stem, " (pages)", "")?;
    ctx.made(&made);
    Ok(())
}

/// "Make a scanned PDF smaller": kept only when at least a tenth is gone.
pub(super) fn smaller(ctx: &mut Ctx, file: &Path) -> Result<(), Why> {
    let before = file.metadata().map_err(|_| Why::Gone)?.len();
    let most = before / 10 * 9;
    let made = make(ctx, &[file.to_owned()], " (smaller)", |ctx, to| {
        let doc = Doc::open(file)?;
        few(doc.pages)?;
        for i in 0..doc.pages {
            ctx.check()?;
            ctx.progress(i, doc.pages);
            let (picture, size) = doc.draw(i, 110., 1600 * 1200)?;
            put(to, &picture, 60, size, &[])?;
            // Room for the page list at the end (about 100 bytes a page).
            if to.len() + 500 + u64::from(doc.pages) * 100 > most {
                return Err(Why::AlreadySmall);
            }
        }
        Ok(())
    })?;
    if let Ok(after) = made.metadata() {
        ctx.sizes(before, after.len());
    }
    Ok(())
}

/// "Save some pages as a new PDF": the typed pages stay, each once, in the PDF's own order.
pub(super) fn some(ctx: &mut Ctx, file: &Path, typed: &str) -> Result<(), Why> {
    let ranges = ranges(typed).ok_or(Why::PageText)?;
    bundle(ctx, &[file.to_owned()])?;
    let doc = Doc::open(file)?;
    if ranges.iter().any(|r| r.1 > doc.pages) {
        return Err(Why::NoSuchPage);
    }
    let pages: BTreeSet<u32> = ranges.into_iter().flat_map(|(a, b)| a..=b).collect();
    few(pages.len() as u32)?;
    let tag = match pages.len() {
        1 => " (1 page)".into(),
        n => format!(" ({n} pages)"),
    };
    make(ctx, &[file.to_owned()], &tag, |ctx, to| {
        for (i, page) in pages.iter().enumerate() {
            ctx.check()?;
            ctx.progress(i as u32, pages.len() as u32);
            let (picture, size) = doc.draw(page - 1, 150., PAGE_AREA)?;
            put(to, &picture, 80, size, &[])?;
        }
        Ok(())
    })
    .map(drop)
}
/// "2-5, 8" as first and last pages; `None` = not understood.
pub(super) fn ranges(typed: &str) -> Option<Vec<(u32, u32)>> {
    typed
        .split([',', ';', '\u{60c}'])
        .map(|part| {
            let mut ends = part.split(['-', '\u{2013}']).map(|n| n.trim().parse().ok());
            let first: u32 = ends.next()??;
            let last = ends.next().unwrap_or(Some(first))?;
            (ends.next().is_none() && 0 < first && first <= last).then_some((first, last))
        })
        .collect()
}

#[cfg(test)]
pub(super) mod tests {
    use super::super::{
        ocr::tests::drawn,
        out::tests::Dir,
        pdf::tests::{check, find},
        picture::tests::{at, noise, sample, with_exif},
        serve::{Reply, tests::local},
    };
    use super::*;
    use crate::status::Worker;

    const RED: [u8; 4] = [0, 0, 255, 255];
    const GREEN: [u8; 4] = [0, 200, 0, 255];
    const BLUE: [u8; 4] = [255, 0, 0, 255];
    fn picture(d: &Dir, name: &str, w: u32, h: u32, color: [u8; 4]) -> PathBuf {
        let save = if name.ends_with("png") {
            Save::Png
        } else {
            Save::Jpeg(90)
        };
        let path = d.0.join(name);
        std::fs::write(&path, sample(w, h, save, |_, _| color)).expect("picture");
        path
    }
    /// A PDF with one page per colour, 200 x 100 points.
    fn pdf(d: &Dir, name: &str, colors: &[[u8; 4]]) -> PathBuf {
        let mut bytes = Vec::new();
        let mut w = Writer::new(&mut bytes).expect("start");
        for c in colors {
            let jpeg = sample(80, 40, Save::Jpeg(90), |_, _| *c);
            w.page(&jpeg, (80, 40), (200., 100.), &[]).expect("page");
        }
        w.finish().expect("finish");
        let path = d.0.join(name);
        std::fs::write(&path, bytes).expect("pdf");
        path
    }
    pub fn draw_one() {
        let d = Dir::new("one");
        colors(&pdf(&d, "a.pdf", &[RED]), &[RED]);
    }
    fn near(a: [u8; 4], b: [u8; 4]) -> bool {
        a.iter().zip(b).all(|(a, b)| a.abs_diff(b) < 12)
    }
    /// Each page as Windows draws it: its middle colour and size in points.
    fn seen(path: &Path) -> Vec<([u8; 4], (f32, f32))> {
        let pages = check(&std::fs::read(path).expect("result"));
        let doc = Doc::open(path).expect("opens");
        assert_eq!(doc.pages as usize, pages);
        (0..doc.pages)
            .map(|i| {
                let (p, size) = doc.draw(i, 96., PAGE_AREA).expect("draws");
                (at(&p, p.width / 2, p.height / 2), size)
            })
            .collect()
    }
    fn colors(path: &Path, want: &[[u8; 4]]) {
        let got = seen(path);
        assert_eq!(got.len(), want.len());
        assert!(got.iter().zip(want).all(|(g, w)| near(g.0, *w)), "{got:?}");
    }
    fn ok(action: impl FnOnce(&mut Ctx) -> Result<(), Why>) -> (PathBuf, Vec<Reply>) {
        let (end, said) = local(false, action);
        assert_eq!(end, Ok(()));
        let made = said.iter().find_map(|r| match r {
            Reply::Made(p) => Some(p.clone()),
            _ => None,
        });
        (made.expect("made"), said)
    }

    #[test]
    fn photos_become_pages_in_order_upright_and_without_details() {
        let _com = Worker::new().expect("com");
        let d = Dir::new("photos");
        // Stored lying down, turned right by its mark: red on top.
        let photo = with_exif(
            &sample(
                64,
                32,
                Save::Jpeg(95),
                |x, _| if x < 32 { RED } else { BLUE },
            ),
            6,
        );
        std::fs::write(d.0.join("phone.jpg"), &photo).expect("photo");
        std::fs::write(d.0.join("phone.pdf"), b"mine").expect("taken name");
        let clear = d.0.join("clear.png");
        std::fs::write(&clear, sample(40, 40, Save::Png, |_, _| [0; 4])).expect("png");
        let files = [
            d.0.join("phone.jpg"),
            picture(&d, "b.png", 300, 100, GREEN),
            clear,
        ];
        let (made, _) = ok(|c| photos(c, &files, false));
        assert_eq!(made, d.0.join("phone (2).pdf"), "never over a file");
        assert_eq!(std::fs::read(d.0.join("phone.pdf")).expect("old"), b"mine");
        let bytes = std::fs::read(&made).expect("pdf");
        assert!(find(&bytes, b"Exif").is_none());
        let pages = seen(&made);
        assert_eq!(pages[0].1.0.round(), 595.);
        assert!((pages[0].1.1 - 1190.).abs() < 1. && (pages[1].1.1 - 198.3).abs() < 1.);
        assert!(near(pages[1].0, GREEN));
        assert!(near(pages[2].0, [255; 4]), "see-through is white");
        let (top, _) = Doc::open(&made)
            .and_then(|p| p.draw(0, 96., PAGE_AREA))
            .expect("draw");
        assert!(near(at(&top, 200, 100), RED) && near(at(&top, 200, top.height - 100), BLUE));
        assert_eq!(std::fs::read(&files[0]).expect("source"), photo);
    }
    #[test]
    fn a_picture_that_cannot_be_read_stops_the_pdf_and_is_named_by_number() {
        let _com = Worker::new().expect("com");
        let d = Dir::new("bad");
        let good = picture(&d, "a.jpg", 20, 20, RED);
        let bad = d.0.join("bad.heic");
        std::fs::write(&bad, b"no picture").expect("bad");
        let (end, said) = local(false, |c| photos(c, &[good.clone(), bad.clone()], false));
        assert_eq!(end, Err(Why::Unreadable));
        assert_eq!(said.last(), Some(&Reply::At(2)));
        // Two frames of 1 x 1: the first, and it is said.
        let mut gif = b"GIF89a\x01\0\x01\0\x80\0\0\0\0\0\xff\xff\xff".to_vec();
        gif.extend(b"\x2c\0\0\0\0\x01\0\x01\0\0\x02\x02\x44\x01\0".repeat(2));
        gif.push(b';');
        std::fs::write(d.0.join("moves.gif"), gif).expect("gif");
        let (_, said) = ok(|c| photos(c, &[d.0.join("moves.gif")], false));
        assert!(said.contains(&Reply::Note(Note::FirstOnly)));
        // Cancelled, or with a file that is gone: nothing is left.
        let (end, _) = local(true, |c| photos(c, std::slice::from_ref(&good), false));
        assert_eq!(end, Err(Why::Stopped));
        let (end, said) = local(false, |c| photos(c, &[d.0.join("gone.jpg")], false));
        assert_eq!((end, said), (Err(Why::Gone), vec![Reply::At(1)]));
        assert_eq!(d.names(), ["a.jpg", "bad.heic", "moves.gif", "moves.pdf"]);
    }
    #[test]
    fn several_pages_in_one_picture_are_never_lost_quietly() {
        let _com = Worker::new().expect("com");
        let d = Dir::new("tiff");
        // Two 1 x 1 grey pages; page 2 starts at byte 8 + 98.
        let page = |at: u32, next: u32| {
            let mut b = 8u16.to_le_bytes().to_vec();
            for (tag, kind, value) in [
                (256u16, 3u16, 1u32),
                (257, 3, 1),
                (258, 3, 8),
                (259, 3, 1),
                (262, 3, 1),
                (273, 4, at),
                (278, 3, 1),
                (279, 4, 1),
            ] {
                b.extend(tag.to_le_bytes());
                b.extend(kind.to_le_bytes());
                b.extend(1u32.to_le_bytes());
                b.extend(value.to_le_bytes());
            }
            b.extend(next.to_le_bytes());
            b
        };
        let tiff = |both: bool| {
            let mut t = b"II*\0\x08\0\0\0".to_vec();
            t.extend(page(4, if both { 110 } else { 0 }));
            t.extend(page(4, 0));
            t
        };
        let path = d.0.join("scan.tif");
        std::fs::write(&path, tiff(true)).expect("tiff");
        let (end, _) = local(false, |c| photos(c, std::slice::from_ref(&path), false));
        assert_eq!(end, Err(Why::SeveralPages));
        std::fs::write(&path, tiff(false)).expect("tiff");
        ok(|c| photos(c, std::slice::from_ref(&path), false));
    }
    #[test]
    fn cloud_only_files_stop_a_bundle_and_are_counted() {
        use windows::Win32::Storage::FileSystem::{FILE_ATTRIBUTE_OFFLINE, SetFileAttributesW};
        let d = Dir::new("cloudpdf");
        let files = ["a.jpg", "b.jpg", "c.jpg"].map(|n| d.0.join(n));
        for f in &files {
            std::fs::write(f, b"x").expect("file");
        }
        for f in &files[1..] {
            // SAFETY: attribute change on our own test file.
            unsafe { SetFileAttributesW(&HSTRING::from(f.as_path()), FILE_ATTRIBUTE_OFFLINE) }
                .expect("attribute");
        }
        let (end, said) = local(false, |c| photos(c, &files, false));
        assert_eq!(end, Err(Why::Online));
        assert_eq!(said, vec![Reply::Skip(Why::Online); 2]);
        assert_eq!(d.names().len(), 3);
    }
    #[test]
    fn join_keeps_order_and_page_sizes_and_the_download_mark() {
        let _com = Worker::new().expect("com");
        let d = Dir::new("join");
        let files = [
            pdf(&d, "one.pdf", &[RED, GREEN]),
            picture(&d, "two.png", 60, 60, BLUE),
            pdf(&d, "three.PDF", &[GREEN]),
        ];
        out::mark(&files[2], Some(3)).expect("mark");
        // The last one is turned.
        let turned = std::fs::read(&files[2]).expect("pdf");
        let spot = find(&turned, b"/Rotate 0 ").expect("place");
        let mut turned = turned;
        turned[spot..spot + 10].copy_from_slice(b"/Rotate 90");
        std::fs::write(&files[2], &turned).expect("turned");
        let (made, _) = ok(|c| join(c, &files));
        assert_eq!(made, d.0.join("one (joined).pdf"));
        assert_eq!(out::zone(&made), Some(3));
        colors(&made, &[RED, GREEN, BLUE, GREEN]);
        let sizes: Vec<_> = seen(&made)
            .iter()
            .map(|p| (p.1.0.round(), p.1.1.round()))
            .collect();
        assert_eq!(
            sizes,
            [(200., 100.), (200., 100.), (595., 595.), (100., 200.)]
        );
        // A PDF that does not open: no output at all.
        std::fs::write(&files[2], b"%PDF-1.4 garbage").expect("bad");
        std::fs::remove_file(&made).expect("clean");
        let (end, said) = local(false, |c| join(c, &files));
        assert_eq!(end, Err(Why::PdfClosed));
        assert_eq!(said.last(), Some(&Reply::At(3)));
        assert_eq!(d.names().len(), 3);
    }
    #[test]
    fn a_folder_past_260_letters_works_too() {
        let _com = Worker::new().expect("com");
        let d = Dir::new("deep");
        let deep = d.0.join("x".repeat(120)).join("y".repeat(120));
        std::fs::create_dir_all(&deep).expect("folders");
        let files = [
            deep.join(pdf(&d, "one.pdf", &[RED]).file_name().expect("name")),
            deep.join(
                picture(&d, "two.png", 60, 60, BLUE)
                    .file_name()
                    .expect("name"),
            ),
        ];
        for f in &files {
            std::fs::rename(d.0.join(f.file_name().expect("name")), f).expect("move");
        }
        assert!(files[0].as_os_str().len() > 260);
        let (made, _) = ok(|c| join(c, &files));
        colors(&made, &[RED, BLUE]);
        let (made, _) = ok(|c| pictures(c, &files[0]));
        assert!(made.join("page 001.jpg").is_file());
        assert_eq!(std::fs::read_dir(&deep).expect("folder").count(), 4);
    }
    #[test]
    fn a_locked_pdf_says_so() {
        let _com = Worker::new().expect("com");
        let d = Dir::new("locked");
        let path = pdf(&d, "a.pdf", &[RED]);
        let bytes = std::fs::read(&path).expect("pdf");
        let root = find(&bytes, b"/Root 1 0 R").expect("trailer");
        // Encrypted with some password: no key opens these check values.
        let lock = format!(
            "/Encrypt << /Filter /Standard /V 1 /R 2 /P -4 /O <{0}> /U <{0}> >> /ID [<00> <00>] ",
            "5a".repeat(32)
        );
        let locked = [&bytes[..root], lock.as_bytes(), &bytes[root..]].concat();
        std::fs::write(&path, locked).expect("locked");
        for end in [
            local(false, |c| pictures(c, &path)).0,
            local(false, |c| some(c, &path, "1")).0,
            local(false, |c| smaller(c, &path)).0,
        ] {
            assert_eq!(end, Err(Why::PdfClosed));
        }
        assert_eq!(d.names(), ["a.pdf"]);
    }
    #[test]
    fn pages_become_pictures_in_a_new_folder() {
        let _com = Worker::new().expect("com");
        let d = Dir::new("pagepics");
        let path = pdf(&d, "talk.pdf", &[RED, GREEN, BLUE]);
        out::mark(&path, Some(3)).expect("mark");
        std::fs::create_dir(d.0.join("talk (pages)")).expect("taken");
        let (made, said) = ok(|c| pictures(c, &path));
        assert_eq!(made, d.0.join("talk (pages) (2)"));
        assert!(said.iter().any(|r| matches!(r, Reply::Temp(_))));
        for (i, color) in [RED, GREEN, BLUE].into_iter().enumerate() {
            let page = made.join(format!("page 00{}.jpg", i + 1));
            assert!(!picture::leaks(&std::fs::read(&page).expect("page")));
            assert_eq!(out::zone(&page), Some(3));
            let p = Source::open(&page)
                .and_then(|s| s.read(MAX_AREA))
                .expect("read");
            // 200 points at 150 dpi, rounded up.
            assert!(
                p.width.abs_diff(417) < 5 && p.height.abs_diff(209) < 5,
                "{} x {}",
                p.width,
                p.height
            );
            assert!(near(at(&p, 50, 50), color));
        }
        let (end, _) = local(true, |c| pictures(c, &path));
        assert_eq!(end, Err(Why::Stopped));
        let names = ["talk (pages)", "talk (pages) (2)", "talk.pdf"];
        assert_eq!(d.names(), names, "a stopped one leaves nothing");
        assert_eq!(
            std::fs::read_dir(d.0.join(names[0])).expect("old").count(),
            0
        );
    }
    #[test]
    fn a_big_scan_shrinks_and_a_small_one_is_left_alone() {
        let _com = Worker::new().expect("com");
        let d = Dir::new("scan");
        let mut bytes = Vec::new();
        let mut w = Writer::new(&mut bytes).expect("start");
        let jpeg = sample(1700, 2200, Save::Jpeg(95), noise());
        for _ in 0..2 {
            w.page(&jpeg, (1700, 2200), (612., 792.), &[])
                .expect("page");
        }
        w.finish().expect("finish");
        let path = d.0.join("scan.pdf");
        std::fs::write(&path, &bytes).expect("scan");
        let (made, said) = ok(|c| smaller(c, &path));
        let after = made.metadata().expect("size").len();
        assert_eq!(said.last(), Some(&Reply::Sizes(bytes.len() as u64, after)));
        assert_eq!(made, d.0.join("scan (smaller).pdf"));
        assert!(after < bytes.len() as u64 / 2);
        let sizes: Vec<_> = seen(&made).iter().map(|p| p.1.0.round()).collect();
        assert_eq!(sizes, [612.; 2]);
        assert_eq!(std::fs::read(&path).expect("source"), bytes);
        let tiny = pdf(&d, "tiny.pdf", &[RED]);
        let (end, _) = local(false, |c| smaller(c, &tiny));
        assert_eq!(end, Err(Why::AlreadySmall));
        assert_eq!(d.names().len(), 3);
    }
    #[test]
    fn typed_pages_are_kept() {
        assert_eq!(ranges("2-5, 8"), Some(vec![(2, 5), (8, 8)]));
        assert_eq!(ranges(" 1 \u{2013} 3;4"), Some(vec![(1, 3), (4, 4)]));
        for bad in [
            "",
            "0",
            "5-2",
            "1-2-3",
            "a",
            "2,",
            "-3",
            "1 2",
            "4294967296",
        ] {
            assert_eq!(ranges(bad), None, "{bad}");
        }
        let _com = Worker::new().expect("com");
        let d = Dir::new("some");
        let path = pdf(&d, "five.pdf", &[RED, GREEN, RED, BLUE, RED]);
        let (made, _) = ok(|c| some(c, &path, "4, 2, 2-2"));
        assert_eq!(made, d.0.join("five (2 pages).pdf"));
        colors(&made, &[GREEN, BLUE]);
        for (typed, why) in [
            ("4-6", Why::NoSuchPage),
            ("1-4000000000", Why::NoSuchPage),
            ("all", Why::PageText),
        ] {
            assert_eq!(local(false, |c| some(c, &path, typed)).0, Err(why));
        }
        assert_eq!(d.names().len(), 2);
    }
    #[test]
    fn a_big_book_gives_some_pages_but_never_more_than_500() {
        let _com = Worker::new().expect("com");
        let d = Dir::new("book");
        let mut book = vec![RED; 501];
        book[2] = GREEN;
        let path = pdf(&d, "book.pdf", &book);
        let (made, _) = ok(|c| some(c, &path, "2-5"));
        colors(&made, &[RED, GREEN, RED, RED]);
        for end in [
            local(false, |c| some(c, &path, "1-501")).0,
            local(false, |c| pictures(c, &path)).0,
            local(false, |c| smaller(c, &path)).0,
            local(false, |c| join(c, std::slice::from_ref(&path))).0,
        ] {
            assert_eq!(end, Err(Why::ManyPages));
        }
        assert_eq!(d.names().len(), 2);
    }
    #[test]
    fn printed_words_can_be_searched_and_change_nothing_to_see() {
        let _com = Worker::new().expect("com");
        let d = Dir::new("search");
        let path = d.0.join("print.png");
        std::fs::write(&path, drawn("HELLO WORLD 123", 900, 200)).expect("png");
        if reader().is_err() {
            // A PC without a text reader: the job says so and leaves nothing.
            let (end, _) = local(false, |c| photos(c, std::slice::from_ref(&path), true));
            assert_eq!(end, Err(Why::NoReader));
            return;
        }
        let (made, said) = ok(|c| photos(c, std::slice::from_ref(&path), true));
        assert_eq!(made, d.0.join("print (searchable).pdf"));
        assert!(!said.contains(&Reply::Note(Note::NoText)));
        let bytes = std::fs::read(&made).expect("pdf");
        assert!(find(&bytes, b"(HELLO ) Tj").is_some() && find(&bytes, b"3 Tr").is_some());
        let (plain, _) = ok(|c| photos(c, std::slice::from_ref(&path), false));
        let draw = |p: &Path| {
            let page = Doc::open(p).and_then(|d| d.draw(0, 96., PAGE_AREA));
            page.expect("draws").0
        };
        let (a, b) = (draw(&made), draw(&plain));
        assert!((0..a.height).all(|y| (0..a.width).all(|x| at(&a, x, y) == at(&b, x, y))));
        let blank = picture(&d, "blank.png", 200, 200, [255; 4]);
        let (_, said) = ok(|c| photos(c, &[blank], true));
        assert!(said.contains(&Reply::Note(Note::NoText)));
    }
}
