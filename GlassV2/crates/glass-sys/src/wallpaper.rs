//! The wallpaper as the desktop shows it, cut to a rectangle: what lies behind the menu bar,
//! the Dock and the widgets. Read from Windows' own theme cache, never from the screen.
use std::path::{Path, PathBuf};
use windows::{
    Win32::{
        Foundation::{GENERIC_READ, POINT},
        Graphics::{Gdi::*, Imaging::*},
        System::{Com::*, Registry::*},
    },
    core::{HSTRING, Interface, PCWSTR, w},
};

fn themes() -> Option<PathBuf> {
    Some(PathBuf::from(std::env::var_os("APPDATA")?).join(r"Microsoft\Windows\Themes"))
}
fn desktop_value(name: PCWSTR) -> Option<String> {
    let mut text = [0u16; 512];
    let mut bytes = size_of_val(&text) as u32;
    // SAFETY: a typed string from a fixed HKCU key into a bounded local buffer.
    let read = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            w!(r"Control Panel\Desktop"),
            name,
            RRF_RT_REG_SZ,
            None,
            Some(text.as_mut_ptr().cast()),
            Some(&mut bytes),
        )
    };
    read.is_ok()
        .then(|| String::from_utf16_lossy(&text[..(bytes as usize / 2).saturating_sub(1)]))
}
fn stamp(path: &Path) -> Option<u64> {
    let meta = path.symlink_metadata().ok()?;
    if !meta.is_file() || meta.len() > 32 * 1024 * 1024 {
        return None;
    }
    let time = meta.modified().ok()?;
    let time = time.duration_since(std::time::UNIX_EPOCH).ok()?.as_nanos() as u64;
    Some(time ^ meta.len().rotate_left(48))
}
/// Which picture the desktop shows now, or `None` when [`pixels`] cannot tell how it lies:
/// no picture, a fit other than "Fill" or one picture per monitor. The moving wallpaper is
/// [`crate::tint::moving_wallpaper`].
pub fn version() -> Option<u64> {
    let style = desktop_value(w!("WallpaperStyle"))?;
    let picture = desktop_value(w!("WallPaper"))?;
    let themes = themes()?;
    let own = themes.join("Transcoded_000").symlink_metadata();
    let shared = themes.join("TranscodedWallpaper");
    let newer = own.and_then(|m| m.modified()).is_ok_and(|at| {
        shared
            .metadata()
            .and_then(|m| m.modified())
            .is_ok_and(|was| at > was)
    });
    (!newer && style == "10" && !picture.is_empty())
        .then(|| stamp(&shared))
        .flatten()
}
/// The size a `src` picture is drawn at to fill `screen`, and where the screen starts in it.
fn cover(src: [u32; 2], screen: [u32; 2]) -> ([u32; 2], [i32; 2]) {
    let [w, h] = src.map(|v| f64::from(v.max(1)));
    let [sw, sh] = screen.map(f64::from);
    let k = (sw / w).max(sh / h);
    let size = [
        ((w * k).round() as u32).max(screen[0]),
        ((h * k).round() as u32).max(screen[1]),
    ];
    let at = [0, 1].map(|i| ((size[i] - screen[i]) / 2) as i32);
    (size, at)
}
/// The most pixels one [`pixels`] call reads.
pub const MOST: i64 = 1_048_576;
/// The wallpaper under `rect` ([x, y, w, h] physical, wholly on the primary screen): packed
/// BGRA, one per pixel. Decodes the file: call it on a worker thread with COM.
pub fn pixels(rect: [i32; 4]) -> Option<Vec<u8>> {
    let screen = [
        crate::preview::screen_width() as u32,
        crate::preview::screen_height(),
    ];
    cut(&themes()?.join("TranscodedWallpaper"), screen, rect)
}
fn cut(path: &Path, screen: [u32; 2], [x, y, w, h]: [i32; 4]) -> Option<Vec<u8>> {
    if x < 0
        || y < 0
        || w < 2
        || h < 2
        || i64::from(x) + i64::from(w) > i64::from(screen[0])
        || i64::from(y) + i64::from(h) > i64::from(screen[1])
        || i64::from(w) * i64::from(h) > MOST
    {
        return None;
    }
    stamp(path)?;
    // SAFETY: caller has a COM apartment. WIC owns its decoder and scaler, the copied
    // rectangle lies inside the scaled picture, and each row has exactly w * 4 bytes.
    unsafe {
        let factory: IWICImagingFactory =
            CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER).ok()?;
        let frame = factory
            .CreateDecoderFromFilename(
                &HSTRING::from(path.as_os_str()),
                None,
                GENERIC_READ,
                WICDecodeMetadataCacheOnDemand,
            )
            .ok()?
            .GetFrame(0)
            .ok()?;
        let mut src = [0u32; 2];
        let [sw, sh] = &mut src;
        frame.GetSize(sw, sh).ok()?;
        if !src.iter().all(|v| (1..=16384).contains(v)) {
            return None;
        }
        let ([cw, ch], [ox, oy]) = cover(src, screen);
        let source = WICConvertBitmapSource(&GUID_WICPixelFormat32bppBGRA, &frame).ok()?;
        let scaler = factory.CreateBitmapScaler().ok()?;
        scaler
            .Initialize(&source, cw, ch, WICBitmapInterpolationModeFant)
            .ok()?;
        let area = WICRect {
            X: x + ox,
            Y: y + oy,
            Width: w,
            Height: h,
        };
        let mut out = vec![0; (w * h * 4) as usize];
        scaler
            .cast::<IWICBitmapSource>()
            .ok()?
            .CopyPixels(&area, w as u32 * 4, &mut out)
            .ok()?;
        Some(out)
    }
}
/// The whole desktop picture as the primary screen shows it, shrunk to `size` (give it the
/// screen's shape, or it is cut to `size`'s). Packed BGRA; decodes the file: worker with COM.
pub fn small([w, h]: [u32; 2]) -> Option<Vec<u8>> {
    let (w, h) = (i32::try_from(w).ok()?, i32::try_from(h).ok()?);
    cut(
        &themes()?.join("TranscodedWallpaper"),
        [w as u32, h as u32],
        [0, 0, w, h],
    )
}
/// The rectangle lies on the primary screen, whose wallpaper crop [`pixels`] knows.
pub fn on_primary([x, y, w, h]: [i32; 4]) -> bool {
    let at = POINT {
        x: x + w / 2,
        y: y + h / 2,
    };
    // SAFETY: read-only monitor lookups.
    unsafe {
        MonitorFromPoint(at, MONITOR_DEFAULTTONEAREST)
            == MonitorFromPoint(POINT::default(), MONITOR_DEFAULTTOPRIMARY)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn fill_covers_the_screen_and_centres_the_rest() {
        assert_eq!(cover([100, 100], [200, 100]), ([200, 200], [0, 50]));
        assert_eq!(cover([400, 100], [200, 100]), ([400, 100], [100, 0]));
        assert_eq!(cover([1920, 1200], [2880, 1800]), ([2880, 1800], [0, 0]));
        let ([w, h], [x, y]) = cover([1919, 1079], [2880, 1800]);
        assert!(w >= 2880 + x as u32 && h >= 1800 + y as u32);
    }
    /// A left-red, right-blue bitmap this test writes itself, cut as the desktop would show it.
    #[test]
    fn the_cut_is_what_the_desktop_shows_there() {
        let _com = crate::status::Worker::new();
        let (w, h) = (64u32, 32u32);
        let mut file = Vec::new();
        file.extend(b"BM");
        file.extend((54 + w * h * 4).to_le_bytes());
        file.extend([0; 4]);
        file.extend(54u32.to_le_bytes());
        file.extend(40u32.to_le_bytes());
        file.extend(w.to_le_bytes());
        file.extend(h.to_le_bytes());
        file.extend(1u16.to_le_bytes());
        file.extend(32u16.to_le_bytes());
        file.extend([0; 24]);
        for _ in 0..h {
            for x in 0..w {
                file.extend(if x < w / 2 {
                    [0u8, 0, 255, 255]
                } else {
                    [255, 0, 0, 255]
                });
            }
        }
        let path = std::env::temp_dir().join(format!("glass-wall-{}.bmp", std::process::id()));
        std::fs::write(&path, file).expect("own temp file");
        let left = cut(&path, [128, 64], [0, 0, 20, 10]);
        let right = cut(&path, [128, 64], [100, 50, 20, 10]);
        let outside = cut(&path, [128, 64], [120, 0, 20, 10]);
        let _ = std::fs::remove_file(&path);
        assert_eq!(left.expect("left")[..3], [0, 0, 255]);
        let right = right.expect("right");
        assert_eq!((right.len(), &right[..3]), (800, &[255u8, 0, 0][..]));
        assert!(outside.is_none(), "not wholly on the screen");
    }
}
