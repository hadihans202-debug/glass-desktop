//! Where screenshot tools save (Windows' own folder, Lightshot, ShareX), a watch on such a
//! folder, and a small picture of a new file. Used by the HUD's thumbnails and the island's shelf.
use crate::pilot_data::Image;
use std::{
    os::windows::ffi::OsStrExt as _,
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};
use windows::{
    Win32::{
        Foundation::*,
        Graphics::Imaging::*,
        Storage::FileSystem::*,
        System::{Com::*, Environment::ExpandEnvironmentStringsW, Registry::*},
        UI::Shell::*,
    },
    core::{GUID, HSTRING, PCWSTR},
};

fn known(id: &GUID) -> Option<PathBuf> {
    // SAFETY: the shell allocates the string; it is freed after the copy.
    unsafe {
        let p = SHGetKnownFolderPath(id, KF_FLAG_DEFAULT, None).ok()?;
        let s = p.to_string().ok();
        CoTaskMemFree(Some(p.0.cast()));
        s.map(PathBuf::from)
    }
}
fn reg_string(root: HKEY, key: &str, value: &str) -> Option<String> {
    let mut buf = [0u16; 1024];
    let mut bytes = (buf.len() * 2) as u32;
    // SAFETY: a bounded REG_SZ read into a stack buffer.
    let ok = unsafe {
        RegGetValueW(
            root,
            &HSTRING::from(key),
            &HSTRING::from(value),
            RRF_RT_REG_SZ,
            None,
            Some(buf.as_mut_ptr().cast()),
            Some(&mut bytes),
        )
    };
    let len = (bytes as usize / 2).saturating_sub(1).min(buf.len());
    (ok.is_ok() && len > 0).then(|| String::from_utf16_lossy(&buf[..len]))
}
fn expand(s: &str) -> String {
    let mut out = [0u16; 1024];
    // SAFETY: a bounded output buffer; the result length is checked.
    let n = unsafe { ExpandEnvironmentStringsW(&HSTRING::from(s), Some(&mut out)) } as usize;
    if n == 0 || n > out.len() {
        return s.into();
    }
    String::from_utf16_lossy(&out[..n - 1])
}

/// Pictures\Screenshots (it can be moved).
pub fn screenshots() -> Option<PathBuf> {
    known(&FOLDERID_Screenshots)
}
/// Where Lightshot saved last, when that folder is there.
pub fn lightshot_folder() -> Option<PathBuf> {
    reg_string(
        HKEY_CURRENT_USER,
        r"Software\SkillBrains\Lightshot",
        "LastSavedDir",
    )
    .map(PathBuf::from)
    .filter(|p| p.is_dir())
}
/// Where ShareX saves: its custom folder when switched on, else <personal>\Screenshots.
pub fn sharex_folder(personal: &str, json: Option<&str>) -> String {
    let after = |key: &str| {
        let json = json?;
        let at = json.find(&format!("\"{key}\""))? + key.len() + 2;
        Some(json[at..].trim_start().strip_prefix(':')?.trim_start())
    };
    if after("UseCustomScreenshotsPath").is_some_and(|v| v.starts_with("true"))
        && let Some(custom) = after("CustomScreenshotsPath")
            // A JSON string with its escapes undone.
            .and_then(|v| {
                serde_json::Deserializer::from_str(v)
                    .into_iter::<String>()
                    .next()?
                    .ok()
            })
            .filter(|c| !c.is_empty())
    {
        return custom;
    }
    format!("{}\\Screenshots", personal.trim_end_matches('\\'))
}
/// ShareX's screenshot folder, when ShareX has been used here (its settings folder is there).
pub fn sharex_dir() -> Option<PathBuf> {
    let personal = [HKEY_LOCAL_MACHINE, HKEY_CURRENT_USER]
        .into_iter()
        .find_map(|root| reg_string(root, r"SOFTWARE\ShareX", "PersonalPath"))
        .filter(|p| !p.trim().is_empty())
        .map(|p| PathBuf::from(expand(&p)))
        .or_else(|| {
            // ShareX's docs: Documents\ShareX; Documents can be moved (OneDrive).
            let moved = known(&FOLDERID_Documents).map(|d| d.join("ShareX"));
            let plain = known(&FOLDERID_Profile).map(|d| d.join(r"Documents\ShareX"));
            [moved, plain].into_iter().flatten().find(|p| p.is_dir())
        })
        .filter(|p| p.is_dir())?;
    let json = std::fs::read_to_string(personal.join("ApplicationConfig.json")).ok();
    let folder = sharex_folder(&personal.to_string_lossy(), json.as_deref());
    Some(PathBuf::from(expand(&folder)))
}
/// A new file in a watched folder is a screenshot: an image; in Lightshot's folder (often
/// Downloads) only its own "Screenshot..." names.
pub fn counts(name: &str, lightshot: bool) -> bool {
    let n = name
        .rsplit(['\\', '/'])
        .next()
        .unwrap_or_default()
        .to_lowercase();
    let image = [".png", ".jpg", ".jpeg", ".bmp", ".gif"]
        .iter()
        .any(|e| n.ends_with(e));
    image && (!lightshot || n.starts_with("screenshot"))
}
/// New screenshots in `dir`: a blocking directory read on its own thread (no polling). While
/// `rest` is set nothing is told. The thread lives as long as the process: start it once.
pub fn watch_folder(
    dir: PathBuf,
    deep: bool,
    lightshot: bool,
    rest: Arc<AtomicBool>,
    found: impl Fn(PathBuf) + Send + 'static,
) {
    crate::named("shot-watch", move || {
        // SAFETY: one directory handle owned by this thread; the buffer is u32-aligned and each
        // record is bounds-checked against the bytes Windows returned.
        unsafe {
            let Ok(handle) = CreateFileW(
                &HSTRING::from(dir.as_os_str()),
                FILE_LIST_DIRECTORY.0,
                FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
                None,
                OPEN_EXISTING,
                FILE_FLAG_BACKUP_SEMANTICS,
                None,
            ) else {
                return;
            };
            let mut buf = vec![0u32; 16 * 1024];
            loop {
                let mut got = 0;
                if ReadDirectoryChangesW(
                    handle,
                    buf.as_mut_ptr().cast(),
                    (buf.len() * 4) as u32,
                    deep,
                    FILE_NOTIFY_CHANGE_FILE_NAME,
                    Some(&mut got),
                    None,
                    None,
                )
                .is_err()
                {
                    let _ = CloseHandle(handle);
                    return;
                }
                if rest.load(Ordering::Acquire) {
                    continue;
                }
                let bytes = std::slice::from_raw_parts(buf.as_ptr().cast::<u8>(), got as usize);
                for name in added(bytes) {
                    if counts(&name, lightshot) {
                        found(dir.join(name));
                    }
                }
            }
        }
    });
}
/// The names added or renamed to, out of `FILE_NOTIFY_INFORMATION` records.
fn added(bytes: &[u8]) -> Vec<String> {
    let (mut out, mut at) = (vec![], 0usize);
    while at + 12 <= bytes.len() {
        let word = |i: usize| {
            u32::from_le_bytes([
                bytes[at + i],
                bytes[at + i + 1],
                bytes[at + i + 2],
                bytes[at + i + 3],
            ])
        };
        let (next, action, len) = (word(0) as usize, word(4), word(8) as usize);
        if [FILE_ACTION_ADDED.0, FILE_ACTION_RENAMED_NEW_NAME.0].contains(&action) {
            let name: Vec<u16> = bytes
                .get(at + 12..at + 12 + len)
                .unwrap_or_default()
                .as_chunks::<2>()
                .0
                .iter()
                .map(|c| u16::from_le_bytes(*c))
                .collect();
            out.push(String::from_utf16_lossy(&name));
        }
        if next == 0 {
            break;
        }
        at += next;
    }
    out
}

/// A picture of the file at most `px` on its longer side, premultiplied BGRA, in memory only.
/// Call it off the UI thread: a file still being written is tried again for a second.
pub fn thumb(path: &Path, px: u32) -> Option<Image> {
    for attempt in 0..10 {
        if attempt > 0 {
            std::thread::sleep(Duration::from_millis(100));
        }
        // A missing file is not going to appear.
        if !path.is_file() {
            return None;
        }
        if let Ok(image) = decode(path, px.clamp(1, 512)) {
            return Some(image);
        }
    }
    None
}
fn decode(path: &Path, px: u32) -> windows::core::Result<Image> {
    let name: Vec<u16> = path.as_os_str().encode_wide().chain([0]).collect();
    // SAFETY: COM is initialised for this call (an already initialised thread is left alone),
    // the name is terminated, and every buffer is sized for what is copied into it. All COM
    // objects are released inside the closure, before COM is.
    unsafe {
        let com = CoInitializeEx(None, COINIT_MULTITHREADED);
        let image = (|| {
            let factory: IWICImagingFactory =
                CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER)?;
            let frame = factory
                .CreateDecoderFromFilename(
                    PCWSTR(name.as_ptr()),
                    None,
                    GENERIC_READ,
                    WICDecodeMetadataCacheOnDemand,
                )?
                .GetFrame(0)?;
            let (mut w, mut h) = (0, 0);
            frame.GetSize(&mut w, &mut h)?;
            let longest = w.max(h).max(1);
            let fit = |v: u32| {
                (u64::from(v) * u64::from(px.min(longest)) / u64::from(longest)).max(1) as u32
            };
            let (width, height) = (fit(w), fit(h));
            let scaler = factory.CreateBitmapScaler()?;
            scaler.Initialize(&frame, width, height, WICBitmapInterpolationModeFant)?;
            let converted = factory.CreateFormatConverter()?;
            converted.Initialize(
                &scaler,
                &GUID_WICPixelFormat32bppPBGRA,
                WICBitmapDitherTypeNone,
                None,
                0.,
                WICBitmapPaletteTypeCustom,
            )?;
            let mut pixels = vec![0; (width * height * 4) as usize];
            converted.CopyPixels(std::ptr::null(), width * 4, &mut pixels)?;
            Ok(Image {
                width,
                height,
                pixels: pixels.into(),
            })
        })();
        if com.is_ok() {
            CoUninitialize();
        }
        image
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc;

    #[test]
    fn screenshot_names_and_the_sharex_folder() {
        assert!(counts("Shot 1.PNG", false) && counts(r"2027\a.jpeg", false));
        assert!(counts("Screenshot_1.png", true));
        assert!(!counts("holiday.png", true));
        assert!(!counts("notes.txt", false) && !counts("a.png.crdownload", false));
        assert_eq!(sharex_folder(r"C:\P", None), r"C:\P\Screenshots");
        let custom = r#"{"UseCustomScreenshotsPath": true, "CustomScreenshotsPath": "D:\\Shots"}"#;
        assert_eq!(sharex_folder(r"C:\P", Some(custom)), r"D:\Shots");
        let off = r#"{"UseCustomScreenshotsPath": false, "CustomScreenshotsPath": "D:\\S"}"#;
        assert_eq!(sharex_folder(r"C:\P\", Some(off)), r"C:\P\Screenshots");
        let empty = r#"{"UseCustomScreenshotsPath": true, "CustomScreenshotsPath": ""}"#;
        assert_eq!(sharex_folder(r"C:\P", Some(empty)), r"C:\P\Screenshots");
    }
    /// A 2x1 24-bit BMP: one red and one blue pixel.
    fn bmp() -> Vec<u8> {
        let mut b = b"BM".to_vec();
        for v in [62u32, 0, 54, 40, 2, 1] {
            b.extend(v.to_le_bytes());
        }
        b.extend([1, 0, 24, 0]);
        b.extend([0; 24]);
        b.extend([0, 0, 255, 255, 0, 0, 0, 0]);
        b
    }
    fn folder(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("glass-shot-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("temp");
        dir
    }
    #[test]
    fn a_small_picture_has_the_files_colours() {
        let dir = folder("thumb");
        let file = dir.join("a.bmp");
        std::fs::write(&file, bmp()).expect("written");
        let image = thumb(&file, 64).expect("decoded");
        assert_eq!((image.width, image.height), (2, 1), "never enlarged");
        assert_eq!(&image.pixels[..4], [0, 0, 255, 255], "red");
        assert_eq!(thumb(&file, 1).map(|i| (i.width, i.height)), Some((1, 1)));
        assert!(thumb(&dir.join("none.png"), 64).is_none());
        let _ = std::fs::remove_dir_all(dir);
    }
    #[test]
    fn a_watched_folder_tells_pictures_only_and_nothing_while_resting() {
        let dir = folder("watch");
        let (tx, rx) = mpsc::channel();
        let rest = Arc::new(AtomicBool::new(false));
        watch_folder(dir.clone(), false, false, rest.clone(), move |p| {
            let _ = tx.send(p);
        });
        // The watch is up once a first file is told.
        let mut first = None;
        for i in 0..100 {
            std::fs::write(dir.join(format!("up{i}.png")), b"x").expect("written");
            if let Ok(p) = rx.recv_timeout(Duration::from_millis(50)) {
                first = Some(p);
                break;
            }
        }
        assert!(first.is_some(), "watching");
        std::thread::sleep(Duration::from_millis(200));
        while rx.try_recv().is_ok() {}
        std::fs::write(dir.join("note.txt"), b"x").expect("written");
        std::fs::write(dir.join("shot.png"), b"x").expect("written");
        assert_eq!(
            rx.recv_timeout(Duration::from_secs(5)),
            Ok(dir.join("shot.png"))
        );
        rest.store(true, Ordering::Release);
        std::fs::write(dir.join("behind.png"), b"x").expect("written");
        assert!(rx.recv_timeout(Duration::from_millis(300)).is_err());
        // The thread holds the folder until the process ends: its files can still go.
        let _ = std::fs::remove_dir_all(dir);
    }
}
