//! The first six seconds of a video as a GIF that plays again and again.
use super::{
    Why,
    media::{Video, WAIT, look, span, unread},
    out,
    serve::Ctx,
    zip::part,
};
use crate::controls::within;
use std::{
    path::{Path, PathBuf},
    time::Duration,
};
use windows::{
    Foundation::TimeSpan,
    Graphics::Imaging::*,
    Media::Editing::{MediaClip, MediaComposition, VideoFramePrecision},
    Win32::{
        Graphics::Imaging::{
            CLSID_WICImagingFactory, GUID_ContainerFormatGif, GUID_WICPixelFormat8bppIndexed,
            GUID_WICPixelFormat32bppBGR, IWICImagingFactory, IWICMetadataQueryWriter,
            WICBitmapDitherTypeErrorDiffusion, WICBitmapEncoderNoCache, WICBitmapPaletteTypeCustom,
        },
        System::Com::{
            CLSCTX_INPROC_SERVER, CoCreateInstance, STREAM_SEEK_SET,
            StructuredStorage::{InitPropVariantFromBuffer, PROPVARIANT},
        },
        UI::Shell::SHCreateMemStream,
    },
    core::{HSTRING, h},
};
use windows_collections::IIterable;

const SECONDS: f64 = 6.;
const PER_SECOND: f64 = 10.;
/// The long side.
const SIDE: u32 = 480;
/// Pictures taken in one go; Cancel is looked at in between.
const AT_ONCE: usize = 10;

/// One picture, BGRA.
pub(super) struct Still {
    pub width: u32,
    pub height: u32,
    pub pixels: Vec<u8>,
}
/// Still pictures out of a video, upright.
pub(super) struct Frames {
    all: MediaComposition,
    size: (i32, i32),
}
impl Frames {
    pub fn open(v: &Video, side: u32) -> windows::core::Result<Self> {
        let clip = within(MediaClip::CreateFromFileAsync(&v.file)?, WAIT)?;
        let all = MediaComposition::new()?;
        all.Clips()?.Append(&clip)?;
        let (w, h) = if v.turned {
            (v.size.1, v.size.0)
        } else {
            v.size
        };
        let long = w.max(h);
        let to = |n: u32| (n * side.min(long) / long).max(1) as i32;
        Ok(Self {
            all,
            size: (to(w), to(h)),
        })
    }
    /// The pictures at these times, asked for together: Windows then reads the video once and
    /// does not search again for each.
    pub fn at(&self, seconds: &[f64]) -> windows::core::Result<Vec<Still>> {
        let times: IIterable<TimeSpan> =
            seconds.iter().map(|s| span(*s)).collect::<Vec<_>>().into();
        let (w, h) = self.size;
        let all = self
            .all
            .GetThumbnailsAsync(&times, w, h, VideoFramePrecision::NearestFrame)?;
        within(all, WAIT)?
            .into_iter()
            .map(|p| Self::still(&p))
            .collect()
    }
    fn still(picture: &ImageStream) -> windows::core::Result<Still> {
        // One picture that hangs must not hang the job.
        const ONE: Duration = Duration::from_secs(10);
        let d = within(BitmapDecoder::CreateAsync(picture)?, ONE)?;
        let pixels = within(
            d.GetPixelDataTransformedAsync(
                BitmapPixelFormat::Bgra8,
                BitmapAlphaMode::Ignore,
                &BitmapTransform::new()?,
                ExifOrientationMode::IgnoreExifOrientation,
                ColorManagementMode::DoNotColorManage,
            )?,
            ONE,
        )?;
        let pixels = pixels.DetachPixelData()?.to_vec();
        Ok(Still {
            width: d.PixelWidth()?,
            height: d.PixelHeight()?,
            pixels,
        })
    }
}

pub(super) fn gif(ctx: &mut Ctx, path: &Path) -> Result<PathBuf, Why> {
    let v = look(path)?;
    let count = ((v.length.min(SECONDS) * PER_SECOND) as u32).max(1);
    let frames = Frames::open(&v, SIDE).map_err(|e| unread(&e))?;
    let mut to = Writer::new().map_err(|_| Why::Broken)?;
    let times: Vec<f64> = (0..count).map(|i| f64::from(i) / PER_SECOND).collect();
    for (i, some) in times.chunks(AT_ONCE).enumerate() {
        ctx.check()?;
        part(ctx, (i * AT_ONCE) as u64, u64::from(count));
        for s in frames.at(some).map_err(|e| unread(&e))? {
            ctx.check()?;
            to.add(&s).map_err(|_| Why::Broken)?;
        }
    }
    let bytes = to.end().map_err(|_| Why::Broken)?;
    out::save(path, &bytes, "", "gif", out::zone(path))
}

/// Windows' own GIF writer, with 256 colours chosen for each picture.
struct Writer {
    make: IWICImagingFactory,
    stream: windows::Win32::System::Com::IStream,
    encoder: windows::Win32::Graphics::Imaging::IWICBitmapEncoder,
}
impl Writer {
    fn new() -> windows::core::Result<Self> {
        // SAFETY: plain COM calls on objects that live through them; this thread has COM.
        unsafe {
            let make: IWICImagingFactory =
                CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER)?;
            let stream = SHCreateMemStream(None).ok_or(windows::core::Error::from(
                windows::Win32::Foundation::E_OUTOFMEMORY,
            ))?;
            let encoder = make.CreateEncoder(&GUID_ContainerFormatGif, std::ptr::null())?;
            encoder.Initialize(&stream, WICBitmapEncoderNoCache)?;
            // Play for ever.
            let about = encoder.GetMetadataQueryWriter()?;
            set(&about, h!("/appext/Application"), &bytes(b"NETSCAPE2.0")?)?;
            set(&about, h!("/appext/Data"), &bytes(&[3, 1, 0, 0, 0])?)?;
            Ok(Self {
                make,
                stream,
                encoder,
            })
        }
    }
    fn add(&mut self, s: &Still) -> windows::core::Result<()> {
        let (w, h) = (s.width, s.height);
        // SAFETY: as above; the pixel slice carries its own length and Windows copies it.
        unsafe {
            let picture = self.make.CreateBitmapFromMemory(
                w,
                h,
                &GUID_WICPixelFormat32bppBGR,
                w * 4,
                &s.pixels,
            )?;
            let palette = self.make.CreatePalette()?;
            palette.InitializeFromBitmap(&picture, 256, false)?;
            let few = self.make.CreateFormatConverter()?;
            few.Initialize(
                &picture,
                &GUID_WICPixelFormat8bppIndexed,
                WICBitmapDitherTypeErrorDiffusion,
                &palette,
                0.,
                WICBitmapPaletteTypeCustom,
            )?;
            let mut frame = None;
            self.encoder
                .CreateNewFrame(&mut frame, std::ptr::null_mut())?;
            let frame = frame.ok_or(windows::core::Error::empty())?;
            frame.Initialize(None)?;
            frame.SetSize(w, h)?;
            frame.SetPixelFormat(&mut GUID_WICPixelFormat8bppIndexed.clone())?;
            frame.SetPalette(&palette)?;
            let wait = PROPVARIANT::from((100. / PER_SECOND) as u16);
            set(
                &frame.GetMetadataQueryWriter()?,
                h!("/grctlext/Delay"),
                &wait,
            )?;
            frame.WriteSource(&few, std::ptr::null())?;
            frame.Commit()
        }
    }
    fn end(self) -> windows::core::Result<Vec<u8>> {
        // SAFETY: as above; the buffer is as long as it says.
        unsafe {
            self.encoder.Commit()?;
            let mut len = 0;
            let from_end = windows::Win32::System::Com::STREAM_SEEK_END;
            self.stream.Seek(0, from_end, Some(&mut len))?;
            self.stream.Seek(0, STREAM_SEEK_SET, None)?;
            let mut all = vec![0; len as usize];
            let mut read = 0;
            self.stream
                .Read(all.as_mut_ptr().cast(), all.len() as u32, Some(&mut read))
                .ok()?;
            all.truncate(read as usize);
            Ok(all)
        }
    }
}
fn bytes(b: &[u8]) -> windows::core::Result<PROPVARIANT> {
    // SAFETY: the slice is live and its length is given.
    unsafe { InitPropVariantFromBuffer(b.as_ptr().cast(), b.len() as u32) }
}
fn set(to: &IWICMetadataQueryWriter, name: &HSTRING, v: &PROPVARIANT) -> windows::core::Result<()> {
    // SAFETY: terminated name and an initialized value for the call.
    unsafe { to.SetMetadataByName(name, v) }
}

#[cfg(test)]
mod tests {
    use super::super::{Tool, media, out::tests::Dir, serve::tests::local, zip::tests::made};
    use super::*;
    #[test]
    fn a_gif_of_the_clip() {
        let _com = crate::status::Worker::new().expect("com");
        let d = Dir::new("gif");
        let path = media::tests::clip(&d, "a.mp4", (640, 360), true);
        media::tests::as_phone(&path);
        let (end, said) = local(false, |c| media::run(c, Tool::Gif, &[path], ""));
        assert_eq!(end, Ok(()));
        let made = made(&said).expect("gif");
        assert_eq!(made, d.0.join("a.gif"));
        let bytes = std::fs::read(&made).expect("bytes");
        assert!(bytes.windows(16).any(|w| w == b"NETSCAPE2.0\x03\x01\0\0\0"));
        // Every picture stays for a tenth of a second.
        let waits = bytes
            .windows(4)
            .filter(|w| w[..3] == [0x21, 0xf9, 4])
            .count();
        assert_eq!(waits, 30);
        let at = bytes.windows(3).position(|w| w == [0x21, 0xf9, 4]);
        let at = at.expect("control");
        assert_eq!(bytes[at + 4..at + 6], [10, 0]);
        // Upright, 480 on the long side, and in the right colours.
        assert_eq!(
            bytes[6..10],
            [270u16.to_le_bytes(), 480u16.to_le_bytes()].concat()
        );
        assert!(d.names().iter().all(|n| !n.starts_with('~')));
        let (end, _) = local(true, |c| gif(c, &made).map(drop));
        assert!(end.is_err());
    }
}
