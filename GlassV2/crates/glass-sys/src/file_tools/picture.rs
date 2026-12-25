//! The one way pictures are read and written. Windows' own decoder: turned upright (the camera's
//! turn mark is obeyed), colours to sRGB. Written from bare pixels, so no location, date or camera
//! details can follow, and [`leaks`] checks that on every result. Needs a multithreaded COM thread
//! (the helper has one).
use super::{Item, Note, Why, out, serve::Ctx, zip::read_failed};
use crate::controls::within;
use std::{
    fs::{File, OpenOptions},
    io::Read,
    os::windows::fs::OpenOptionsExt,
    path::{Path, PathBuf},
    time::Duration,
};
use windows::{
    Foundation::{PropertyType, PropertyValue},
    Graphics::Imaging::*,
    Storage::Streams::{DataReader, DataWriter, IRandomAccessStream, InMemoryRandomAccessStream},
    Win32::{
        Foundation::{E_OUTOFMEMORY, WINCODEC_ERR_COMPONENTNOTFOUND},
        Storage::FileSystem::FILE_SHARE_READ,
        System::WinRT::CreateRandomAccessStreamOnFile,
    },
    core::{Array, HSTRING, Interface},
};

/// Results hold 12 megapixels at most (4032 x 3024); say [`Note::At12Mp`] when that shrank one.
pub const MAX_AREA: u64 = 4032 * 3024;
/// Larger sources are refused: a guard against picture bombs.
const REFUSE_AREA: u64 = 110_000_000;
/// Shrinking never takes the short side below this: a long screenshot must stay readable.
const MIN_SHORT: u32 = 600;
const WAIT: Duration = Duration::from_secs(60);

/// Told by the first bytes: phones send HEIC files named .jpg.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Format {
    Jpeg,
    Png,
    Webp,
    Heif,
    Avif,
    /// GIF or BMP: drawings and screenshots, never camera photos.
    Flat,
    Other,
}
fn format(head: &[u8]) -> Format {
    match (head.get(4..8), head.get(8..12)) {
        _ if head.starts_with(&[0xff, 0xd8, 0xff]) => Format::Jpeg,
        _ if head.starts_with(b"\x89PNG\r\n\x1a\n") => Format::Png,
        (_, Some(b"WEBP")) if head.starts_with(b"RIFF") => Format::Webp,
        (Some(b"ftyp"), Some(b"avif" | b"avis")) => Format::Avif,
        (
            Some(b"ftyp"),
            Some(b"heic" | b"heix" | b"heim" | b"heis" | b"hevc" | b"mif1" | b"msf1"),
        ) => Format::Heif,
        _ if head.starts_with(b"GIF8") || head.starts_with(b"BM") => Format::Flat,
        _ => Format::Other,
    }
}
fn unread(e: &windows::core::Error, format: Format) -> Why {
    let no_codec = e.code() == WINCODEC_ERR_COMPONENTNOTFOUND;
    match format {
        _ if e.code() == E_OUTOFMEMORY => Why::TooLarge,
        // With HEIF there but HEVC missing the code can be another one.
        Format::Heif => Why::NeedsHeif,
        Format::Avif if no_codec => Why::NeedsAv1,
        Format::Webp if no_codec => Why::NeedsWebp,
        _ => Why::Unreadable,
    }
}

/// The size within `cap` pixels, same shape, never larger. By area, not by the long edge: that
/// would crush a tall screenshot.
pub(super) fn fit((w, h): (u32, u32), cap: u64) -> Result<(u32, u32), Why> {
    let area = u64::from(w) * u64::from(h);
    if area <= cap {
        return Ok((w, h));
    }
    let scale = (cap as f64 / area as f64).sqrt();
    let to = |v: u32| (f64::from(v) * scale) as u32;
    let new = (to(w), to(h));
    if new.0.min(new.1) < MIN_SHORT.min(w.min(h)) {
        return Err(Why::TooLong);
    }
    Ok(new)
}

/// An opened picture; nothing is decoded yet.
pub struct Source {
    decoder: BitmapDecoder,
    /// As stored, before the camera's turn.
    size: (u32, u32),
    pub format: Format,
    /// The file's size.
    pub bytes: u64,
    /// Nobody may write the file while we read it.
    _file: Option<File>,
}
impl Source {
    /// Ask [`out::online_only`] first ([`super::serve::each`] does).
    pub fn open(path: &Path) -> Result<Self, Why> {
        match Self::first(path)? {
            (source, false) => Ok(source),
            (_, true) => Err(Why::SeveralPages),
        }
    }
    /// Pixels across, as stored.
    pub(super) fn wide(&self) -> u32 {
        self.size.0
    }
    /// Our own picture, still in memory.
    pub(super) fn memory(stream: &IRandomAccessStream) -> windows::core::Result<Self> {
        let decoder = within(BitmapDecoder::CreateAsync(stream)?, WAIT)?;
        Ok(Self {
            size: (decoder.PixelWidth()?, decoder.PixelHeight()?),
            decoder,
            format: Format::Other,
            bytes: stream.Size()?,
            _file: None,
        })
    }
    /// Like [`Source::open`], but a moving picture gives its first one (true = it moves). One with
    /// several pages (TIFF) is still refused: the others would be lost.
    pub(super) fn first(path: &Path) -> Result<(Self, bool), Why> {
        let io = |e: std::io::Error| read_failed(&e);
        // The `\\?\` form, for long paths.
        let path = path.canonicalize().map_err(io)?;
        let mut file = OpenOptions::new()
            .read(true)
            .share_mode(FILE_SHARE_READ.0)
            .open(&path)
            .map_err(io)?;
        let mut head = Vec::new();
        file.by_ref().take(12).read_to_end(&mut head).map_err(io)?;
        let bytes = file.metadata().map_err(io)?.len();
        let format = format(&head);
        let (decoder, size, frames) = (|| {
            // SAFETY: terminated path for the call; 0 = read only. A typed stream comes back.
            let stream: IRandomAccessStream =
                unsafe { CreateRandomAccessStreamOnFile(&HSTRING::from(path.as_path()), 0)? };
            let d = within(BitmapDecoder::CreateAsync(&stream)?, WAIT)?;
            let size = (d.PixelWidth()?, d.PixelHeight()?);
            let frames = d.FrameCount()?;
            Ok((d, size, frames))
        })()
        .map_err(|e| unread(&e, format))?;
        // A HEIC may count helper pictures too; Windows gives its main one.
        // shortcut: an animated PNG counts as one frame, read its acTL chunk if one is ever missed.
        let several = frames > 1 && !matches!(format, Format::Heif | Format::Avif);
        if several && (head.starts_with(b"II") || head.starts_with(b"MM")) {
            return Err(Why::SeveralPages);
        }
        match u64::from(size.0) * u64::from(size.1) {
            0 => Err(Why::Unreadable),
            REFUSE_AREA.. => Err(Why::TooLarge),
            _ => Ok((
                Self {
                    decoder,
                    size,
                    format,
                    bytes,
                    _file: Some(file),
                },
                several,
            )),
        }
    }
    /// The cap for [`Source::read`] that also keeps the long side within `long`.
    pub fn cap(&self, cap: u64, long: u32) -> u64 {
        let (w, h) = self.size;
        let scale = f64::from(long) / f64::from(w.max(h));
        cap.min((f64::from(w) * f64::from(h) * scale * scale) as u64)
    }
    /// The pixels, at most `cap` of them. Hold one [`Picture`] at a time: 12 megapixels are 49 MB
    /// (measured: a 48 megapixel JPEG peaks at 101 MB in the helper, 0.6 s).
    pub fn read(&self, cap: u64) -> Result<Picture, Why> {
        let (w, h) = fit(self.size, cap)?;
        (|| {
            let to = BitmapTransform::new()?;
            to.SetInterpolationMode(BitmapInterpolationMode::Fant)?;
            // Given before the turn, so in stored width and height.
            to.SetScaledWidth(w)?;
            to.SetScaledHeight(h)?;
            let turned = self.decoder.OrientedPixelWidth()? != self.size.0;
            let pixels = within(
                self.decoder.GetPixelDataTransformedAsync(
                    BitmapPixelFormat::Bgra8,
                    BitmapAlphaMode::Premultiplied,
                    &to,
                    ExifOrientationMode::RespectExifOrientation,
                    ColorManagementMode::ColorManageToSRgb,
                )?,
                WAIT,
            )?
            .DetachPixelData()?;
            let (width, height) = if turned { (h, w) } else { (w, h) };
            Ok(Picture {
                width,
                height,
                shrunk: (w, h) != self.size,
                pixels,
            })
        })()
        .map_err(|e| unread(&e, self.format))
        .and_then(|p| match p.pixels.len() == w as usize * h as usize * 4 {
            true => Ok(p),
            false => Err(Why::Unreadable),
        })
    }
}

#[derive(Clone, Copy, Debug)]
pub enum Save {
    /// Quality in percent. Call [`Picture::to_white`] first.
    Jpeg(u8),
    Png,
}
/// Upright pixels, BGRA with premultiplied alpha.
pub struct Picture {
    pub width: u32,
    pub height: u32,
    /// Smaller than the source.
    pub shrunk: bool,
    pixels: Array<u8>,
}
impl Picture {
    /// Pixels of our own, already upright and in this form.
    pub(super) fn from_dots((width, height): (u32, u32), dots: &[u8]) -> Self {
        let mut pixels = Array::with_len(dots.len());
        pixels.copy_from_slice(dots);
        Self {
            width,
            height,
            shrunk: false,
            pixels,
        }
    }
    pub(super) fn dots(&self) -> &[u8] {
        &self.pixels
    }
    pub fn see_through(&self) -> bool {
        self.pixels.as_chunks::<4>().0.iter().any(|p| p[3] < 255)
    }
    /// A quarter turn as the owner sees it. Holds two copies for a moment.
    fn turn(self, left: bool) -> Self {
        let (w, h) = (self.width as usize, self.height as usize);
        let from = self.pixels.as_chunks::<4>().0;
        let mut pixels = Array::with_len(from.len() * 4);
        for (i, to) in pixels.as_chunks_mut::<4>().0.iter_mut().enumerate() {
            // The new picture is `h` wide.
            let (x, y) = (i % h, i / h);
            *to = if left {
                from[x * w + w - 1 - y]
            } else {
                from[(h - 1 - x) * w + y]
            };
        }
        Self {
            width: self.height,
            height: self.width,
            shrunk: self.shrunk,
            pixels,
        }
    }
    /// See-through parts become white, for JPEG. True if there were any ([`Note::White`]).
    pub fn to_white(&mut self) -> bool {
        let mut any = false;
        for p in self.pixels.as_chunks_mut::<4>().0 {
            let gap = 255 - p[3];
            if gap > 0 {
                any = true;
                *p = [p[0], p[1], p[2], p[3]].map(|c| c.saturating_add(gap));
            }
        }
        any
    }
    /// The same pixels for Windows' text reader.
    pub(super) fn bitmap(&self) -> windows::core::Result<SoftwareBitmap> {
        let bytes = DataWriter::new()?;
        bytes.WriteBytes(&self.pixels)?;
        SoftwareBitmap::CreateCopyFromBuffer(
            &bytes.DetachBuffer()?,
            BitmapPixelFormat::Bgra8,
            self.width as i32,
            self.height as i32,
        )
    }
    /// The finished file's bytes, checked for leftovers.
    pub fn encode(&self, save: Save) -> Result<Vec<u8>, Why> {
        let bytes = self.encoded(save).map_err(|e| {
            if e.code() == E_OUTOFMEMORY {
                Why::TooLarge
            } else {
                Why::Broken
            }
        })?;
        if leaks(&bytes) {
            return Err(Why::Details);
        }
        Ok(bytes)
    }
    fn encoded(&self, save: Save) -> windows::core::Result<Vec<u8>> {
        let to = InMemoryRandomAccessStream::new()?;
        let options = BitmapPropertySet::new()?;
        let (id, alpha) = match save {
            Save::Jpeg(percent) => {
                let quality = PropertyValue::CreateSingle(f32::from(percent) / 100.)?;
                options.Insert(
                    windows::core::h!("ImageQuality"),
                    &BitmapTypedValue::Create(&quality, PropertyType::Single)?,
                )?;
                (BitmapEncoder::JpegEncoderId()?, BitmapAlphaMode::Ignore)
            }
            Save::Png => (
                BitmapEncoder::PngEncoderId()?,
                BitmapAlphaMode::Premultiplied,
            ),
        };
        let encoder = within(
            BitmapEncoder::CreateWithEncodingOptionsAsync(id, &to, &options)?,
            WAIT,
        )?;
        encoder.SetPixelData(
            BitmapPixelFormat::Bgra8,
            alpha,
            self.width,
            self.height,
            96.,
            96.,
            &self.pixels,
        )?;
        encoder.FlushAsync()?.join()?;
        let mut bytes = vec![0; to.Size()? as usize];
        let reader = DataReader::CreateDataReader(&to.GetInputStreamAt(0)?)?;
        within::<u32>(reader.LoadAsync(bytes.len() as u32)?.cast()?, WAIT)?;
        reader.ReadBytes(&mut bytes)?;
        Ok(bytes)
    }
}

/// Is there anything in these JPEG or PNG bytes besides the picture (location, date, camera,
/// thumbnail, comment, something behind the end)? Only known harmless parts pass; bytes it cannot
/// follow count as a leak.
pub fn leaks(bytes: &[u8]) -> bool {
    let clean = match format(bytes) {
        Format::Jpeg => clean_jpeg(bytes),
        Format::Png => clean_png(bytes),
        _ => None,
    };
    clean.is_none()
}
fn clean_jpeg(bytes: &[u8]) -> Option<()> {
    let mut left = bytes.strip_prefix(&[0xff, 0xd8])?;
    loop {
        let (&[0xff, marker], rest) = left.split_first_chunk()? else {
            return None;
        };
        if marker == 0xd9 {
            return rest.is_empty().then_some(());
        }
        let len = u16::from_be_bytes(*rest.first_chunk()?) as usize;
        let (part, rest) = rest.split_at_checked(len)?;
        left = rest;
        match marker {
            // The JFIF header, without a thumbnail inside.
            0xe0 if len == 16 && part[2..].starts_with(b"JFIF\0") => {}
            // Tables and frame headers.
            0xc0..=0xcf | 0xdb | 0xdd => {}
            // A scan: up to the next real marker (not a stuffed 00 or a restart).
            0xda => {
                let end = left
                    .windows(2)
                    .position(|w| w[0] == 0xff && !matches!(w[1], 0 | 0xd0..=0xd7 | 0xff))?;
                left = &left[end..];
            }
            _ => return None,
        }
    }
}
fn clean_png(bytes: &[u8]) -> Option<()> {
    let mut left = bytes.get(8..)?;
    loop {
        let len = u32::from_be_bytes(*left.first_chunk()?) as usize;
        let name = left.get(4..8)?;
        left = left.get(len.checked_add(12)?..)?;
        match name {
            b"IEND" => return left.is_empty().then_some(()),
            b"IHDR" | b"PLTE" | b"tRNS" | b"sRGB" | b"gAMA" | b"cHRM" | b"pHYs" | b"sBIT"
            | b"IDAT" => {}
            _ => return None,
        }
    }
}

/// What [`remade`] does to a picture.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Change {
    Jpg,
    Png,
    NoLocation,
    Turn { left: bool },
}
/// Convert, Remove location and Turn: a new file from the bare pixels, 12 megapixels at most.
pub(super) fn remade(ctx: &mut Ctx, path: &Path, change: Change) -> Result<PathBuf, Why> {
    let source = Source::open(path)?;
    let named = Item::new(path, false);
    // In a mixed pick. A file whose name and content differ is still converted.
    match (change, source.format) {
        (Change::Jpg, Format::Jpeg) if named.jpg => return Err(Why::IsJpg),
        (Change::Png, Format::Png) if named.png => return Err(Why::IsPng),
        _ => {}
    }
    let mut picture = source.read(MAX_AREA)?;
    ctx.check()?;
    if let Change::Turn { left } = change {
        picture = picture.turn(left);
    }
    let jpg = match (change, source.format) {
        (Change::Jpg, _) => true,
        (Change::Png, _) => false,
        (_, Format::Jpeg) => true,
        (_, Format::Png | Format::Flat) => false,
        _ => !picture.see_through(),
    };
    let white = jpg && picture.to_white();
    let (tag, quality) = match change {
        Change::Jpg | Change::Png => ("", 92),
        Change::NoLocation => (" (no location)", 92),
        Change::Turn { .. } => (" (turned)", 95),
    };
    let (save, ext) = if jpg {
        (Save::Jpeg(quality), "jpg")
    } else {
        (Save::Png, "png")
    };
    let bytes = picture.encode(save)?;
    ctx.check()?;
    let made = out::save(path, &bytes, tag, ext, out::zone(path))?;
    for (is, note) in [
        (change == Change::NoLocation, Note::NoDetails),
        (white, Note::White),
        (picture.shrunk, Note::At12Mp),
    ] {
        if is {
            ctx.note(note);
        }
    }
    Ok(made)
}

/// "Smaller": a JPG of at most 2 MB or 500 KB. Quality goes down first, then the size.
pub(super) fn smaller(ctx: &mut Ctx, path: &Path, two_mb: bool) -> Result<PathBuf, Why> {
    // Decimal, so under the limit whichever way a site counts.
    let (limit, cap, tag, already, missed) = if two_mb {
        (
            2_000_000,
            MAX_AREA,
            " (under 2 MB)",
            Why::Already2Mb,
            Why::Not2Mb,
        )
    } else {
        (
            500_000,
            2560 * 1920,
            " (under 500 KB)",
            Why::Already500Kb,
            Why::Not500Kb,
        )
    };
    let source = Source::open(path)?;
    // A small HEIC or WebP still becomes a JPG: many upload pages refuse those.
    if source.bytes <= limit && matches!(source.format, Format::Jpeg | Format::Png) {
        return Err(already);
    }
    let (bytes, white) = shrink(ctx, &source, limit as usize, cap)?.ok_or(missed)?;
    let made = out::save(path, &bytes, tag, "jpg", out::zone(path))?;
    if white {
        ctx.note(Note::White);
    }
    Ok(made)
}
/// The bytes and whether see-through parts became white; `None` = not possible.
fn shrink(
    ctx: &Ctx,
    source: &Source,
    limit: usize,
    mut cap: u64,
) -> Result<Option<(Vec<u8>, bool)>, Why> {
    for round in 0..4 {
        let mut picture = match source.read(cap) {
            Err(Why::TooLong) if round > 0 => return Ok(None),
            p => p?,
        };
        let white = picture.to_white();
        let qualities: &[u8] = if round == 0 {
            &[85, 75, 65, 55]
        } else {
            &[75, 55]
        };
        let mut len = 0;
        for &quality in qualities {
            ctx.check()?;
            let bytes = picture.encode(Save::Jpeg(quality))?;
            len = bytes.len();
            if len <= limit {
                return Ok(Some((bytes, white)));
            }
        }
        // The size that should fit at the lowest quality, with some room.
        let area = f64::from(picture.width) * f64::from(picture.height);
        cap = (area * limit as f64 / len as f64 * 0.9) as u64;
    }
    Ok(None)
}

#[cfg(test)]
pub(super) mod tests {
    use super::super::{out::tests::Dir, serve::Reply, serve::tests::local};
    use super::*;
    use crate::status::Worker;

    /// `paint` gives premultiplied BGRA.
    pub fn sample(
        w: u32,
        h: u32,
        save: Save,
        mut paint: impl FnMut(u32, u32) -> [u8; 4],
    ) -> Vec<u8> {
        let dots: Vec<u8> = (0..h)
            .flat_map(|y| (0..w).map(move |x| (x, y)))
            .flat_map(|(x, y)| paint(x, y))
            .collect();
        let mut pixels = Array::with_len(dots.len());
        pixels.copy_from_slice(&dots);
        Picture {
            width: w,
            height: h,
            shrunk: false,
            pixels,
        }
        .encode(save)
        .expect("sample")
    }
    /// Hard to compress.
    pub fn noise() -> impl FnMut(u32, u32) -> [u8; 4] {
        let mut n = 7u32;
        move |_, _| {
            n ^= n << 13;
            n ^= n >> 17;
            n ^= n << 5;
            let [a, b, c, _] = n.to_le_bytes();
            [a, b, c, 255]
        }
    }
    /// What a phone writes behind the header: turn mark `turn` and a location block.
    pub fn with_exif(jpeg: &[u8], turn: u8) -> Vec<u8> {
        let mut exif = b"Exif\0\0II*\0\x08\0\0\0\x02\0".to_vec();
        exif.extend([0x12, 1, 3, 0, 1, 0, 0, 0, turn, 0, 0, 0]);
        exif.extend([0x25, 0x88, 4, 0, 1, 0, 0, 0, 38, 0, 0, 0]);
        exif.extend([0; 4]);
        // The GPS block: north, 25 degrees.
        exif.extend([1, 0, 1, 0, 2, 0, 2, 0, 0, 0, b'N', 0, 0, 0, 0, 0, 0, 0]);
        let mut all = vec![0xff, 0xd8, 0xff, 0xe1];
        all.extend((exif.len() as u16 + 2).to_be_bytes());
        all.extend(exif);
        all.extend(&jpeg[2..]);
        all
    }
    pub fn at(p: &Picture, x: u32, y: u32) -> [u8; 4] {
        p.pixels.as_chunks::<4>().0[(y * p.width + x) as usize]
    }

    #[test]
    fn size_is_capped_by_area_and_stays_readable() {
        assert_eq!(fit((8064, 6048), MAX_AREA), Ok((4032, 3024)));
        assert_eq!(fit((640, 480), MAX_AREA), Ok((640, 480)));
        let (w, h) = fit((1080, 12_000), 2560 * 1920).expect("tall");
        assert!(w >= MIN_SHORT && u64::from(w) * u64::from(h) <= 2560 * 1920);
        assert_eq!(fit((1080, 60_000), 2560 * 1920), Err(Why::TooLong));
        // Already narrow: never made narrower.
        assert_eq!(fit((200, 4000), 400_000), Err(Why::TooLong));
    }
    #[test]
    fn the_first_bytes_tell_the_format_and_the_missing_add_on() {
        for (head, is) in [
            (&b"\xff\xd8\xff\xe0"[..], Format::Jpeg),
            (b"\x89PNG\r\n\x1a\n", Format::Png),
            (b"RIFF\0\0\0\0WEBP", Format::Webp),
            (b"\0\0\0\x18ftypheic", Format::Heif),
            (b"\0\0\0\x18ftypavif", Format::Avif),
            (b"\0\0\0\x18ftypisom", Format::Other),
            (b"GIF89a", Format::Flat),
            (b"BM\0\0", Format::Flat),
            (b"", Format::Other),
        ] {
            assert_eq!(format(head), is);
        }
        let missing = WINCODEC_ERR_COMPONENTNOTFOUND.into();
        assert_eq!(unread(&missing, Format::Webp), Why::NeedsWebp);
        assert_eq!(unread(&missing, Format::Other), Why::Unreadable);
        assert_eq!(unread(&E_OUTOFMEMORY.into(), Format::Heif), Why::TooLarge);
    }
    #[test]
    fn a_phone_photo_comes_out_upright_without_its_details() {
        let _com = Worker::new().expect("com");
        let d = Dir::new("upright");
        // Stored lying down: red left half, blue right half. Turn mark 6 = turn right to see it.
        let plain = sample(64, 32, Save::Jpeg(95), |x, _| {
            if x < 32 {
                [0, 0, 255, 255]
            } else {
                [255, 0, 0, 255]
            }
        });
        assert!(!leaks(&plain));
        let photo = with_exif(&plain, 6);
        assert!(leaks(&photo), "the check sees the location");
        let path = d.0.join("photo.jpg");
        std::fs::write(&path, &photo).expect("photo");
        let p = Source::open(&path)
            .and_then(|s| s.read(MAX_AREA))
            .expect("read");
        assert_eq!((p.width, p.height, p.shrunk), (32, 64, false));
        assert!(
            at(&p, 16, 8)[2] > 200 && at(&p, 16, 56)[0] > 200,
            "red on top"
        );
        // Scaled: the turn must not swap the sides.
        let p = Source::open(&path)
            .and_then(|s| s.read(64 * 32))
            .expect("read");
        assert_eq!((p.width, p.height), (32, 64));
        for save in [Save::Jpeg(80), Save::Png] {
            assert!(!leaks(&p.encode(save).expect("encode")));
        }
        assert_eq!(
            std::fs::read(&path).expect("source"),
            photo,
            "original untouched"
        );
    }
    #[test]
    fn leftovers_of_any_kind_are_seen() {
        let _com = Worker::new().expect("com");
        let paint = |x, y| [x as u8, y as u8, 9, 255];
        let jpeg = sample(16, 16, Save::Jpeg(80), paint);
        let png = sample(16, 16, Save::Png, paint);
        assert!(!leaks(&jpeg) && !leaks(&png));
        let behind = |b: &[u8]| [b, &b"motion video"[..]].concat();
        assert!(leaks(&behind(&jpeg)) && leaks(&behind(&png)));
        for marker in [0xe1, 0xe2, 0xed, 0xfe] {
            let part = [0xff, marker, 0, 4, 1, 2];
            assert!(leaks(&[&jpeg[..2], &part, &jpeg[2..]].concat()));
        }
        for name in [b"eXIf", b"iTXt", b"tEXt", b"zTXt", b"tIME"] {
            // After the header chunk (8 + 25 bytes); the check sum is not looked at.
            let part = [&[0, 0, 0, 0][..], name, &[0; 4]].concat();
            assert!(leaks(&[&png[..33], &part, &png[33..]].concat()));
        }
        assert!(leaks(&jpeg[..jpeg.len() - 1]) && leaks(&png[..40]) && leaks(b"GIF89a"));
    }
    #[test]
    fn see_through_becomes_white() {
        let _com = Worker::new().expect("com");
        let d = Dir::new("white");
        let path = d.0.join("logo.png");
        let half = |x, _| if x < 8 { [0; 4] } else { [0, 0, 128, 128] };
        std::fs::write(&path, sample(16, 16, Save::Png, half)).expect("png");
        let mut p = Source::open(&path)
            .and_then(|s| s.read(MAX_AREA))
            .expect("read");
        assert!(p.to_white());
        assert_eq!(at(&p, 0, 0), [255; 4]);
        let [b, g, r, a] = at(&p, 12, 12);
        assert!(b == g && (120..=135).contains(&b) && r > 250 && a == 255);
        assert!(!p.to_white());
    }
    #[test]
    fn several_pages_and_damaged_files_are_left_out() {
        let _com = Worker::new().expect("com");
        let d = Dir::new("pages");
        // Two frames of 1 x 1.
        let mut gif = b"GIF89a\x01\0\x01\0\x80\0\0\0\0\0\xff\xff\xff".to_vec();
        let frame = b"\x2c\0\0\0\0\x01\0\x01\0\0\x02\x02\x44\x01\0";
        gif.extend(frame);
        let one = [&gif[..], b";"].concat();
        gif.extend(frame);
        gif.push(b';');
        for (name, bytes, why) in [
            ("two.gif", &gif[..], Some(Why::SeveralPages)),
            ("one.gif", &one, None),
            (
                "bad.jpg",
                b"\xff\xd8\xff\xe0 no picture",
                Some(Why::Unreadable),
            ),
            ("empty.png", b"", Some(Why::Unreadable)),
        ] {
            let path = d.0.join(name);
            std::fs::write(&path, bytes).expect("file");
            assert_eq!(Source::open(&path).err(), why, "{name}");
        }
        assert_eq!(Source::open(&d.0.join("none")).err(), Some(Why::Gone));
    }
    /// Runs one change in this process: what was made and the notes, or the reason.
    fn change(path: &Path, change: Change) -> Result<(PathBuf, Vec<Note>), Why> {
        let mut made = None;
        let (end, said) = local(false, |c| {
            made = Some(remade(c, path, change)?);
            Ok(())
        });
        let notes = said.into_iter().map(|r| match r {
            Reply::Note(n) => n,
            other => panic!("{other:?}"),
        });
        end.map(|()| (made.expect("made"), notes.collect()))
    }
    fn reopen(path: &Path) -> Picture {
        Source::open(path)
            .and_then(|s| s.read(MAX_AREA))
            .expect("reopen")
    }
    /// A file in a format only the tests write.
    fn foreign(encoder: windows::core::GUID, w: u32, h: u32, dot: [u8; 4]) -> Vec<u8> {
        let to = InMemoryRandomAccessStream::new().expect("stream");
        let make = || -> windows::core::Result<Vec<u8>> {
            let e = within(BitmapEncoder::CreateAsync(encoder, &to)?, WAIT)?;
            let dots = dot.repeat((w * h) as usize);
            let alpha = if dot[3] < 255 {
                BitmapAlphaMode::Straight
            } else {
                BitmapAlphaMode::Ignore
            };
            e.SetPixelData(BitmapPixelFormat::Bgra8, alpha, w, h, 96., 96., &dots)?;
            e.FlushAsync()?.join()?;
            let mut bytes = vec![0; to.Size()? as usize];
            let r = DataReader::CreateDataReader(&to.GetInputStreamAt(0)?)?;
            within::<u32>(r.LoadAsync(bytes.len() as u32)?.cast()?, WAIT)?;
            r.ReadBytes(&mut bytes)?;
            Ok(bytes)
        };
        make().expect("foreign")
    }

    #[test]
    fn every_format_converts_to_jpg_and_png() {
        let _com = Worker::new().expect("com");
        let d = Dir::new("convert");
        let red = [0, 0, 255, 255];
        let id = |id: windows::core::Result<windows::core::GUID>| id.expect("encoder");
        for (name, bytes) in [
            (
                "a.bmp",
                foreign(id(BitmapEncoder::BmpEncoderId()), 20, 10, red),
            ),
            (
                "b.gif",
                foreign(id(BitmapEncoder::GifEncoderId()), 20, 10, red),
            ),
            (
                "c.tif",
                foreign(id(BitmapEncoder::TiffEncoderId()), 20, 10, red),
            ),
            ("d.png", sample(20, 10, Save::Png, |_, _| red)),
            ("e.jpeg", sample(20, 10, Save::Jpeg(95), |_, _| red)),
        ] {
            let path = d.0.join(name);
            std::fs::write(&path, &bytes).expect("source");
            for (to, ext, same) in [
                (Change::Jpg, "jpg", name == "e.jpeg"),
                (Change::Png, "png", name == "d.png"),
            ] {
                if same {
                    let why = if ext == "jpg" { Why::IsJpg } else { Why::IsPng };
                    assert_eq!(change(&path, to), Err(why));
                    continue;
                }
                let (made, notes) = change(&path, to).expect(name);
                assert_eq!((&made, notes), (&path.with_extension(ext), vec![]));
                let head = std::fs::read(&made).expect("result");
                assert!(!leaks(&head));
                assert_eq!(format(&head) == Format::Jpeg, ext == "jpg");
                let p = reopen(&made);
                assert_eq!((p.width, p.height), (20, 10), "{name}");
                assert!(at(&p, 5, 5)[2] > 240 && at(&p, 5, 5)[0] < 15, "{name}");
            }
            assert_eq!(std::fs::read(&path).expect("source"), bytes);
        }
        // Named .png but a JPEG inside: converted, and the wrong name is kept away from.
        let wrong = d.0.join("wrong.png");
        std::fs::write(&wrong, sample(8, 8, Save::Jpeg(90), |_, _| red)).expect("wrong");
        assert_eq!(
            change(&wrong, Change::Png).expect("made").0,
            d.0.join("wrong (2).png")
        );
        let glass = d.0.join("glass.png");
        std::fs::write(&glass, sample(8, 8, Save::Png, |_, _| [0; 4])).expect("glass");
        let (made, notes) = change(&glass, Change::Jpg).expect("made");
        assert_eq!(notes, [Note::White]);
        assert!(at(&reopen(&made), 4, 4)[0] > 250);
    }
    #[test]
    fn remove_location_leaves_only_the_picture() {
        let _com = Worker::new().expect("com");
        let d = Dir::new("location");
        let blue = [255, 0, 0, 255];
        let jpeg = with_exif(&sample(40, 20, Save::Jpeg(95), |_, _| blue), 6);
        let jpeg = [&jpeg[..], b"motion video GPSLatitude"].concat();
        let png = sample(40, 20, Save::Png, |_, _| blue);
        let text = b"XML:com.adobe.xmp\0\0\0\0\0<x:xmpmeta GPSLatitude=\"25\"/>";
        let part = [
            &(text.len() as u32).to_be_bytes()[..],
            b"iTXt",
            text,
            &[0; 4],
        ]
        .concat();
        let png = [&png[..33], &part, &png[33..]].concat();
        for (name, bytes, made_name) in [
            ("p.jpg", jpeg, "p (no location).jpg"),
            ("q.png", png, "q (no location).png"),
        ] {
            assert!(leaks(&bytes), "the check sees it in the source");
            let path = d.0.join(name);
            std::fs::write(&path, &bytes).expect("source");
            let (made, notes) = change(&path, Change::NoLocation).expect(name);
            assert_eq!(
                (&made, notes),
                (&d.0.join(made_name), vec![Note::NoDetails])
            );
            let result = std::fs::read(&made).expect("result");
            assert!(!leaks(&result));
            for word in [&b"Exif"[..], b"xmpmeta", b"GPSLatitude", b"http://"] {
                assert!(!result.windows(word.len()).any(|w| w == word));
            }
            assert_eq!(std::fs::read(&path).expect("source"), bytes);
        }
        // The camera's turn is in the pixels now.
        let p = reopen(&d.0.join("p (no location).jpg"));
        assert_eq!((p.width, p.height), (20, 40));
        // A picture that is neither: PNG only when something is see-through.
        let tiff = BitmapEncoder::TiffEncoderId().expect("encoder");
        for (dot, ext) in [([0, 0, 200, 90], "png"), (blue, "jpg")] {
            let path = d.0.join(format!("{ext}.tif"));
            std::fs::write(&path, foreign(tiff, 9, 9, dot)).expect("tiff");
            let (made, _) = change(&path, Change::NoLocation).expect("tiff");
            assert_eq!(made, d.0.join(format!("{ext} (no location).{ext}")));
        }
    }
    #[test]
    fn turns_are_as_seen_and_do_not_add_up() {
        let _com = Worker::new().expect("com");
        let d = Dir::new("turn");
        // Upright: red, green / blue, white, in 16 dot squares (JPEG blocks).
        let [red, green, blue, white] = [
            [0, 0, 255, 255],
            [0, 255, 0, 255],
            [255, 0, 0, 255],
            [255; 4],
        ];
        let paint = |x, y| match (x < 16, y < 16) {
            (true, true) => red,
            (false, true) => green,
            (true, false) => blue,
            (false, false) => white,
        };
        // Wide, so a swapped width shows too: the right squares are 32 dots.
        let plain = sample(48, 32, Save::Jpeg(95), paint);
        let corners = |path: &Path| {
            let p = reopen(path);
            let (r, b) = (p.width - 4, p.height - 4);
            let seen = [(4, 4), (r, 4), (4, b), (r, b)]
                .map(|(x, y)| at(&p, x, y).map(|c| if c > 128 { 255 } else { 0 }));
            (seen, p.width, p.height)
        };
        let (left, right) = (Change::Turn { left: true }, Change::Turn { left: false });
        let path = d.0.join("a.jpg");
        std::fs::write(&path, &plain).expect("photo");
        let (once, _) = change(&path, right).expect("right");
        assert_eq!(once, d.0.join("a (turned).jpg"));
        assert_eq!(corners(&once), ([blue, red, white, green], 32, 48));
        let (l, _) = change(&path, left).expect("left");
        assert_eq!(corners(&l), ([green, white, red, blue], 32, 48));
        let (twice, _) = change(&once, right).expect("twice");
        assert_eq!(corners(&twice), ([white, blue, green, red], 48, 32));
        // Every camera mark: seen turned right = seen upright, then turned.
        for mark in 1..=8 {
            let path = d.0.join(format!("m{mark}.jpg"));
            std::fs::write(&path, with_exif(&plain, mark)).expect("photo");
            let ([a, b, c, e], w, h) = corners(&path);
            let (made, _) = change(&path, right).expect("right");
            assert_eq!(corners(&made), ([c, a, e, b], h, w), "mark {mark}");
        }
    }
    #[test]
    fn large_photos_become_12_megapixels_and_it_is_said() {
        let _com = Worker::new().expect("com");
        let d = Dir::new("large");
        let path = d.0.join("big.jpg");
        std::fs::write(&path, sample(5000, 3000, Save::Jpeg(60), |_, _| [90; 4])).expect("photo");
        let (made, notes) = change(&path, Change::NoLocation).expect("made");
        assert_eq!(notes, [Note::NoDetails, Note::At12Mp]);
        let p = reopen(&made);
        assert!(p.width > 4400 && u64::from(p.width) * u64::from(p.height) <= MAX_AREA);
    }
    #[test]
    fn smaller_lands_under_the_limit() {
        let _com = Worker::new().expect("com");
        let d = Dir::new("smaller");
        let path = d.0.join("noise.png");
        let png = sample(1600, 1200, Save::Png, noise());
        std::fs::write(&path, &png).expect("png");
        std::fs::write(d.0.join("small.jpg"), sample(8, 8, Save::Jpeg(80), noise())).expect("jpg");
        for (two_mb, limit, name) in [
            (true, 2_000_000, "noise (under 2 MB).jpg"),
            (false, 500_000, "noise (under 500 KB).jpg"),
        ] {
            let mut made = None;
            let (end, said) = local(false, |c| {
                made = Some(smaller(c, &path, two_mb)?);
                Ok(())
            });
            assert_eq!((end, said.len()), (Ok(()), 0));
            let made = made.expect("made");
            assert_eq!(made, d.0.join(name));
            let bytes = std::fs::read(made).expect("result");
            assert!(
                bytes.len() <= limit && bytes.len() > limit / 3,
                "{}",
                bytes.len()
            );
            assert!(!leaks(&bytes));
        }
        let source = Source::open(&path).expect("open");
        let (end, _) = local(false, |c| {
            assert!(
                shrink(c, &source, 100, 2560 * 1920)?.is_none(),
                "impossible"
            );
            smaller(c, &d.0.join("small.jpg"), false).map(drop)
        });
        assert_eq!(end, Err(Why::Already500Kb));
        let (end, _) = local(true, |c| smaller(c, &path, true).map(drop));
        assert_eq!(end, Err(Why::Stopped));
        assert_eq!(d.names().len(), 4, "nothing else is left");
        assert_eq!(std::fs::read(&path).expect("source"), png);
    }
}
