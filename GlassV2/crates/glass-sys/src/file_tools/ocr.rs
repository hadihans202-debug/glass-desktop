//! "Copy text from picture": Windows' own reader, on this PC. The words go from the helper straight
//! to the clipboard; the shell only hears how many lines.
use super::{
    Why, out,
    picture::{Picture, Source},
    serve::Ctx,
    sharpen,
};
use crate::controls::within;
use std::{path::Path, time::Duration};
use windows::{
    Graphics::Imaging::SoftwareBitmap,
    Media::Ocr::OcrEngine,
    Win32::{
        Foundation::{E_FAIL, GlobalFree, HANDLE},
        System::{DataExchange::*, Memory::*, Ole::CF_UNICODETEXT},
    },
    core::{PCWSTR, w},
};

/// Our own clipboard format next to such text: the island must not show the words (a photo of a
/// password or an ID card). Win+V still keeps them.
pub(crate) const PICTURE_TEXT: PCWSTR = w!("GlassV2.PictureText");
/// By area, like every picture; more only costs memory.
const AREA: u64 = 3200 * 2400;
const WAIT: Duration = Duration::from_secs(30);

pub(super) fn copy_text(ctx: &mut Ctx, path: &Path) -> Result<(), Why> {
    ctx.progress(0, 0);
    if out::online_only(path).map_err(|_| Why::Gone)? {
        return Err(Why::Online);
    }
    let lines = read(ctx, path)?;
    ctx.check()?;
    put(&contents(&lines)).map_err(|_| Why::NoCopy)?;
    ctx.copied(lines.len() as u32);
    Ok(())
}

fn read(ctx: &Ctx, path: &Path) -> Result<Vec<String>, Why> {
    // shortcut: one language of the owner's list per run (Windows' choice), offer a pick if a
    // second language is ever missed.
    let engine = OcrEngine::TryCreateFromUserProfileLanguages().map_err(|_| Why::NoReader)?;
    let long = OcrEngine::MaxImageDimension().map_err(|_| Why::NoReader)?;
    let source = Source::open(path)?;
    let mut picture = source
        .read(source.cap(AREA, long))
        .map_err(|why| match why {
            Why::TooLong => Why::LongText,
            why => why,
        })?;
    // Dark words on see-through would be dark on black.
    picture.to_white();
    ctx.check()?;
    let lines = (|| -> windows::core::Result<Vec<String>> {
        let bitmap = picture.bitmap()?;
        drop(picture);
        let found = within(engine.RecognizeAsync(&bitmap)?, WAIT)?;
        found
            .Lines()?
            .into_iter()
            .map(|l| Ok(l.Text()?.to_string_lossy()))
            .collect()
    })()
    .map_err(|_| Why::Broken)?;
    let lines: Vec<String> = lines.into_iter().filter(|l| !l.trim().is_empty()).collect();
    if lines.is_empty() {
        return Err(Why::NoWords);
    }
    Ok(lines)
}

/// One line of text and where it stands: left, top, right, bottom in the given pixels.
#[derive(Clone, PartialEq, Eq)]
pub struct Line {
    pub text: String,
    pub at: [i32; 4],
}
/// Reading a small piece of screen twice as large finds far more of its words.
const SMALL: u64 = 1600 * 700;

/// Reads BGRA pixels in memory (a piece of the screen) and gives each line with its place; two
/// columns stay two. Every installed reader language is tried (four at most) and the one that
/// read the most is kept. Nothing is saved. Takes a moment: on a worker.
pub fn lines(bgra: &[u8], (w, h): (u32, u32)) -> Result<Vec<Line>, Why> {
    if w == 0 || h == 0 || bgra.len() != w as usize * h as usize * 4 {
        return Err(Why::Unreadable);
    }
    let _com = crate::status::Worker::new().map_err(|_| Why::Broken)?;
    let long = OcrEngine::MaxImageDimension().map_err(|_| Why::NoReader)?;
    if w.max(h) > long {
        return Err(Why::LongText);
    }
    // A screen read's fourth byte means nothing.
    let mut dots = bgra.to_vec();
    for p in dots.as_chunks_mut::<4>().0 {
        p[3] = 255;
    }
    let twice = u64::from(w) * u64::from(h) <= SMALL && w.max(h) * 2 <= long;
    let factor = 1 + i32::from(twice);
    let picture = if twice {
        let size = (w * 2, h * 2);
        let big = sharpen::enlarge(&dots, (w, h), size);
        Picture::from_dots(size, &big)
    } else {
        Picture::from_dots((w, h), &dots)
    };
    dots.fill(0);
    let engines = engines()?;
    let found = (|| -> windows::core::Result<Vec<Line>> {
        let bitmap = picture.bitmap()?;
        let mut best: (usize, Vec<Line>) = (0, Vec::new());
        for engine in &engines {
            let lines = boxes(engine, &bitmap, factor)?;
            let letters = lines
                .iter()
                .map(|l| l.text.chars().filter(|c| c.is_alphanumeric()).count())
                .sum();
            if letters > best.0 {
                best = (letters, lines);
            }
        }
        Ok(best.1)
    })()
    .map_err(|_| Why::Broken)?;
    if found.is_empty() {
        return Err(Why::NoWords);
    }
    Ok(found)
}
/// The owner's own language first, then each other installed reader.
fn engines() -> Result<Vec<OcrEngine>, Why> {
    let own = OcrEngine::TryCreateFromUserProfileLanguages().ok();
    let tag = |e: &OcrEngine| e.RecognizerLanguage().and_then(|l| l.LanguageTag()).ok();
    let first = own.as_ref().and_then(tag);
    let others = OcrEngine::AvailableRecognizerLanguages()
        .map(|all| all.into_iter().collect::<Vec<_>>())
        .unwrap_or_default();
    let engines: Vec<_> = own
        .into_iter()
        .chain(
            others
                .iter()
                .filter(|l| l.LanguageTag().ok() != first)
                .filter_map(|l| OcrEngine::TryCreateFromLanguage(l).ok()),
        )
        .take(4)
        .collect();
    if engines.is_empty() {
        return Err(Why::NoReader);
    }
    Ok(engines)
}
fn boxes(
    engine: &OcrEngine,
    bitmap: &SoftwareBitmap,
    factor: i32,
) -> windows::core::Result<Vec<Line>> {
    let found = within(engine.RecognizeAsync(bitmap)?, WAIT)?;
    let mut lines = Vec::new();
    for line in found.Lines()? {
        let mut words = Vec::new();
        for word in line.Words()? {
            let r = word.BoundingRect()?;
            words.push((
                word.Text()?.to_string_lossy(),
                [r.X, r.Y, r.X + r.Width, r.Y + r.Height].map(|v| v.round() as i32 / factor),
            ));
        }
        lines.extend(joined(words));
    }
    Ok(lines)
}
/// Words of one of Windows' lines, parted again where a column's gap lies between them.
fn joined(words: Vec<(String, [i32; 4])>) -> Vec<Line> {
    let mut lines: Vec<Line> = Vec::new();
    for (text, at) in words {
        match lines.last_mut() {
            Some(line)
                if at[0] - line.at[2] <= 2 * (line.at[3] - line.at[1]).max(at[3] - at[1]) =>
            {
                line.text.push(' ');
                line.text.push_str(&text);
                line.at = [
                    line.at[0].min(at[0]),
                    line.at[1].min(at[1]),
                    line.at[2].max(at[2]),
                    line.at[3].max(at[3]),
                ];
            }
            _ => lines.push(Line { text, at }),
        }
    }
    lines
}
/// The lens's "Copy": the same clipboard contents as "Copy text from picture". On a worker.
pub fn copy_words(lines: &[String]) -> bool {
    // Tests never touch the owner's clipboard.
    !cfg!(test) && put(&contents(lines)).is_ok()
}

/// Everything for one visit to the clipboard, the flags before the words.
fn contents(lines: &[String]) -> [(u32, Vec<u8>); 3] {
    let words = lines.join("\r\n");
    let words = words.encode_utf16().chain([0]).flat_map(u16::to_le_bytes);
    // SAFETY: both names are terminated literals.
    let [cloud, marker] = [w!("CanUploadToCloudClipboard"), PICTURE_TEXT]
        .map(|name| unsafe { RegisterClipboardFormatW(name) });
    [
        // Never to the owner's other devices.
        (cloud, vec![0; 4]),
        (marker, vec![1]),
        (CF_UNICODETEXT.0.into(), words.collect()),
    ]
}
/// Puts these formats and bytes on the clipboard, in this order, in place of what was there.
pub(crate) fn put(contents: &[(u32, Vec<u8>)]) -> windows::core::Result<()> {
    // SAFETY: the clipboard is opened and closed here, on one thread. Each block goes to the
    // clipboard on success and is freed here otherwise; the copy stays inside the block's size.
    unsafe {
        // The bar and the clipboard history open it for a moment on every change.
        let mut tries = 0;
        while let Err(e) = OpenClipboard(None) {
            tries += 1;
            if tries == 20 {
                return Err(e);
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        let result = EmptyClipboard().and_then(|()| {
            for (format, bytes) in contents {
                let block = GlobalAlloc(GMEM_MOVEABLE, bytes.len())?;
                let to = GlobalLock(block).cast::<u8>();
                let set = if to.is_null() || *format == 0 {
                    Err(E_FAIL.into())
                } else {
                    std::ptr::copy_nonoverlapping(bytes.as_ptr(), to, bytes.len());
                    let _ = GlobalUnlock(block);
                    SetClipboardData(*format, Some(HANDLE(block.0)))
                };
                // An error stops here: the words never go without the flags before them.
                if let Err(e) = set {
                    let _ = GlobalFree(Some(block));
                    return Err(e);
                }
            }
            Ok(())
        });
        let _ = CloseClipboard();
        result
    }
}

#[cfg(test)]
pub(super) mod tests {
    use super::super::{
        out::tests::Dir,
        picture::{Save, tests::sample},
        serve::tests::local,
    };
    use super::*;
    use windows::Win32::{Foundation::RECT, Graphics::Gdi::*};

    /// Black words on white, drawn off screen.
    pub fn drawn(text: &str, w: i32, h: i32) -> Vec<u8> {
        let mut dots = vec![0u8; (w * h * 4) as usize];
        // SAFETY: a memory-only canvas of our own, freed at the end; the bits are read before that
        // and GDI has finished with them (GdiFlush).
        unsafe {
            let dc = CreateCompatibleDC(None);
            let mut info = BITMAPINFO::default();
            info.bmiHeader.biSize = size_of::<BITMAPINFOHEADER>() as u32;
            (info.bmiHeader.biWidth, info.bmiHeader.biHeight) = (w, -h);
            (info.bmiHeader.biPlanes, info.bmiHeader.biBitCount) = (1, 32);
            let mut bits = std::ptr::null_mut();
            let bitmap =
                CreateDIBSection(Some(dc), &info, DIB_RGB_COLORS, &mut bits, None, 0).expect("dib");
            let font = CreateFontIndirectW(&LOGFONTW {
                lfHeight: -48,
                ..Default::default()
            });
            let before = SelectObject(dc, bitmap.into());
            let plain = SelectObject(dc, font.into());
            let _ = PatBlt(dc, 0, 0, w, h, WHITENESS);
            let mut area = RECT {
                left: 40,
                top: 40,
                right: w,
                bottom: h,
            };
            let mut text: Vec<u16> = text.encode_utf16().collect();
            DrawTextW(dc, &mut text, &mut area, DT_LEFT | DT_NOPREFIX);
            let _ = GdiFlush();
            std::ptr::copy_nonoverlapping(bits.cast::<u8>(), dots.as_mut_ptr(), dots.len());
            SelectObject(dc, plain);
            SelectObject(dc, before);
            let _ = DeleteObject(font.into());
            let _ = DeleteObject(bitmap.into());
            let _ = DeleteDC(dc);
        }
        sample(w as u32, h as u32, Save::Png, |x, y| {
            let i = ((y * w as u32 + x) * 4) as usize;
            [dots[i], dots[i + 1], dots[i + 2], 255]
        })
    }
    fn found(path: &Path) -> Result<Vec<String>, Why> {
        let mut lines = vec![];
        let (end, said) = local(false, |c| {
            lines = read(c, path)?;
            Ok(())
        });
        assert!(said.is_empty(), "the words never go over the pipe");
        end.map(|()| lines)
    }
    /// Also the proof that Windows reads for a program without a package.
    #[test]
    fn windows_reads_a_drawn_text() {
        let _com = crate::status::Worker::new().expect("com");
        let d = Dir::new("ocr");
        let white = |_, _| [255; 4];
        for (name, bytes) in [
            ("words.png", drawn("HELLO 123\nSecond line", 700, 260)),
            ("blank.png", sample(400, 300, Save::Png, white)),
            // Shrinking it far enough would make every word a smear.
            ("long.png", sample(620, 16_000, Save::Png, white)),
        ] {
            std::fs::write(d.0.join(name), bytes).expect("picture");
        }
        let words = d.0.join("words.png");
        if OcrEngine::TryCreateFromUserProfileLanguages().is_err() {
            eprintln!("skipped: Windows has no text reader for this account's languages");
            assert_eq!(found(&words), Err(Why::NoReader));
            return;
        }
        assert_eq!(
            found(&words),
            Ok(vec!["HELLO 123".into(), "Second line".into()])
        );
        assert_eq!(found(&d.0.join("long.png")), Err(Why::LongText));
        // All of these stop before the clipboard: a test must never touch the owner's.
        for (file, cancel, why) in [
            ("blank.png", false, Why::NoWords),
            ("none.png", false, Why::Gone),
            ("words.png", true, Why::Stopped),
        ] {
            let (end, _) = local(cancel, |c| copy_text(c, &d.0.join(file)));
            assert_eq!(end, Err(why));
        }
    }
    #[test]
    fn lines_come_back_with_their_places_and_columns_stay_two() {
        let _com = crate::status::Worker::new().expect("com");
        let word = |t: &str, x: i32| (t.to_string(), [x, 10, x + 40, 30]);
        let two = joined(vec![word("a", 0), word("b", 50), word("c", 300)]);
        assert!(two.len() == 2 && two[0].text == "a b" && two[0].at == [0, 10, 90, 30]);
        assert!(two[1].at[0] == 300);
        if OcrEngine::TryCreateFromUserProfileLanguages().is_err() {
            eprintln!("skipped: Windows has no text reader for this account's languages");
            return;
        }
        let (w, h) = (900u32, 200u32);
        let file = drawn(
            "HELLO LEFT                    RIGHT SIDE",
            w as i32,
            h as i32,
        );
        let d = Dir::new("ocr-lines");
        let path = d.0.join("two.png");
        std::fs::write(&path, file).expect("picture");
        let picture = Source::open(&path)
            .and_then(|s| s.read(AREA))
            .expect("read");
        let found = lines(picture.dots(), (w, h)).expect("words");
        assert_eq!(found.len(), 2);
        assert!(found[0].text == "HELLO LEFT" && found[1].text == "RIGHT SIDE");
        // Places are in the given pixels, though a small picture is read twice as large.
        let [left, top, right, bottom] = found[0].at;
        assert!((30..60).contains(&left) && (40..80).contains(&top) && right < 450 && bottom < 110);
        assert!(found[1].at[0] > 450);
        assert!(lines(&[255; 400 * 4], (20, 20)).is_err_and(|e| e == Why::NoWords));
        assert!(lines(&[0; 4], (20, 20)).is_err());
    }
    #[test]
    fn the_cloud_is_refused_before_the_words() {
        let [cloud, marker, words] = contents(&["a".into(), "\u{635}".into()]);
        // SAFETY: a terminated literal; the same name always gets the same number.
        let format = |name| unsafe { RegisterClipboardFormatW(name) };
        assert_eq!(cloud.0, format(w!("CanUploadToCloudClipboard")));
        assert_eq!(cloud.1, [0; 4]);
        assert_eq!(marker.0, format(w!("GlassV2.PictureText")));
        assert_eq!(words.0, u32::from(CF_UNICODETEXT.0));
        assert_eq!(words.1, [0x61, 0, 13, 0, 10, 0, 0x35, 6, 0, 0]);
    }
}
