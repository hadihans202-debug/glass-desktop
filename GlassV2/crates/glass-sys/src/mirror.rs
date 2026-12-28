//! The camera mirror: the camera's picture as a round mirror image, in memory only. Nothing is
//! recorded, saved, sent or written to a log; the camera runs only while a [`Camera`] lives.
//! The microphone is opened so that its level meter moves; no sound is ever taken from it.
use std::sync::{
    Arc, Mutex,
    atomic::{AtomicBool, AtomicU32, Ordering::Relaxed},
    mpsc,
};
use std::time::Duration;
use windows::{
    Win32::{
        Devices::FunctionDiscovery::PKEY_Device_FriendlyName,
        Media::{Audio::*, MediaFoundation::*},
        System::{Com::StructuredStorage::*, Com::*, Registry::*},
    },
    core::{GUID, HSTRING, Interface, Result, w},
};

/// The picture is `SIDE` x `SIDE`, premultiplied BGRA.
pub const SIDE: usize = 360;
/// Without a picture for this long, the camera counts as taken.
const FIRST: Duration = Duration::from_secs(3);

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Why {
    Off,
    Blocked,
    Busy,
    Missing,
    Broken,
}
impl Why {
    /// The one line on the card.
    pub fn words(self) -> &'static str {
        match self {
            Why::Off => "Camera is off in Control Center",
            Why::Blocked => "Windows blocks the camera for apps",
            Why::Busy => "Another app is using the camera",
            Why::Missing => "No camera found",
            Why::Broken => "The camera did not start",
        }
    }
}
fn why(e: &windows::core::Error) -> Why {
    match e.code().0 as u32 {
        // Access denied.
        0x8007_0005 => Why::Blocked,
        // Sharing violation, taken away, or it could not start streaming.
        0x8007_0020 | 0xC00D_3704 | 0xC00D_3EA2 | 0xC00D_3EA3 => Why::Busy,
        _ => Why::Broken,
    }
}

/// The middle square of a `width` x `height` BGRX picture, `side` pixels, left and right swapped
/// like a mirror, round with a soft edge. `row(y)` is the source's row `y`, top row first.
fn mirrored<'a>(
    row: impl Fn(usize) -> &'a [u8],
    [width, height]: [usize; 2],
    side: usize,
    out: &mut Vec<u8>,
) {
    let cut = width.min(height);
    let (left, top) = ((width - cut) / 2, (height - cut) / 2);
    out.clear();
    out.resize(side * side * 4, 0);
    let radius = side as f32 / 2.;
    for y in 0..side {
        // Two rows and two columns of the source average into one pixel.
        let ys = [0, 1].map(|k| top + (4 * y + 1 + 2 * k) * cut / (4 * side));
        let rows = ys.map(&row);
        for x in 0..side {
            let (dx, dy) = (x as f32 + 0.5 - radius, y as f32 + 0.5 - radius);
            let cover = ((radius - (dx * dx + dy * dy).sqrt()) / 1.5).clamp(0., 1.);
            if cover == 0. {
                continue;
            }
            let from = side - 1 - x;
            let xs = [0, 1].map(|k| left + (4 * from + 1 + 2 * k) * cut / (4 * side));
            let alpha = (cover * 255.) as u32;
            let at = (y * side + x) * 4;
            for c in 0..3 {
                let sum: u32 = rows
                    .iter()
                    .flat_map(|r| xs.map(|x| u32::from(r[x * 4 + c])))
                    .sum();
                out[at + c] = (sum / 4 * alpha / 255) as u8;
            }
            out[at + 3] = alpha as u8;
        }
    }
}

/// Where the frames come from: the real camera, or a made-up one in tests.
trait Source {
    /// Waits for the next picture and writes it, ready to show, into `out`. False: none this time.
    fn next(&mut self, out: &mut Vec<u8>) -> std::result::Result<bool, Why>;
    fn level(&mut self) -> f32 {
        0.
    }
}
/// Ends the source from another thread, so a waiting `next` returns.
type Stop = Box<dyn FnOnce() + Send>;
#[derive(Default)]
struct Shared {
    /// The newest picture and whether it was not taken yet.
    newest: Mutex<(Vec<u8>, bool)>,
    stop: Mutex<Option<Stop>>,
    closed: AtomicBool,
    level: AtomicU32,
    error: Mutex<Option<Why>>,
    mic: Mutex<Option<String>>,
}
impl Shared {
    fn end(&self) {
        if let Some(stop) = self.stop.lock().ok().and_then(|mut s| s.take()) {
            stop();
        }
    }
    fn fail(&self, why: Why) {
        if !self.closed.load(Relaxed)
            && let Ok(mut e) = self.error.lock()
        {
            e.get_or_insert(why);
        }
    }
}
/// An open camera. Dropping it turns the camera off, without making the caller wait.
pub struct Camera {
    shared: Arc<Shared>,
    worker: Option<std::thread::JoinHandle<()>>,
}
impl Camera {
    /// Returns at once. `wake` runs after every new picture and after an error.
    pub fn open(wake: impl Fn() + Send + Sync + 'static) -> Self {
        Self::start(real, Arc::new(wake), FIRST)
    }
    fn start(
        open: impl FnOnce(&Shared) -> std::result::Result<Box<dyn Source>, Why> + Send + 'static,
        wake: Arc<dyn Fn() + Send + Sync>,
        first: Duration,
    ) -> Self {
        let shared = Arc::new(Shared::default());
        let mine = shared.clone();
        let worker = crate::named("glass-mirror", move || {
            let shared = mine;
            let (seen, waiting) = mpsc::channel::<()>();
            // A camera that never sends a picture leaves `next` waiting: this ends it.
            let (watched, woke) = (shared.clone(), wake.clone());
            let watch = crate::named("glass-mirror-watch", move || {
                if waiting.recv_timeout(first) == Err(mpsc::RecvTimeoutError::Timeout) {
                    watched.fail(Why::Busy);
                    watched.end();
                    woke();
                }
            });
            // SAFETY: this worker owns its apartment; balanced below.
            let com = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) }.is_ok();
            let run = || -> std::result::Result<(), Why> {
                let mut source = open(&shared)?;
                let mut back = Vec::new();
                let mut seen = Some(seen);
                while !shared.closed.load(Relaxed) {
                    if !source.next(&mut back)? {
                        continue;
                    }
                    if let Some(seen) = seen.take() {
                        let _ = seen.send(());
                    }
                    shared.level.store(source.level().to_bits(), Relaxed);
                    if let Ok(mut newest) = shared.newest.lock() {
                        std::mem::swap(&mut newest.0, &mut back);
                        newest.1 = true;
                    }
                    wake();
                }
                Ok(())
            };
            if let Err(e) = run() {
                shared.fail(e);
                wake();
            }
            shared.end();
            let _ = watch.join();
            if com {
                // SAFETY: the source and its objects are gone with `run`.
                unsafe { CoUninitialize() };
            }
        });
        Self {
            shared,
            worker: Some(worker),
        }
    }
    /// Swaps the newest picture into `into` (hand the same buffer back each time). False: no new
    /// one.
    pub fn frame(&self, into: &mut Vec<u8>) -> bool {
        let Ok(mut newest) = self.shared.newest.lock() else {
            return false;
        };
        if !std::mem::take(&mut newest.1) {
            return false;
        }
        std::mem::swap(&mut newest.0, into);
        true
    }
    /// The microphone's peak, 0 to 1, as of the newest picture.
    pub fn level(&self) -> f32 {
        f32::from_bits(self.shared.level.load(Relaxed))
    }
    /// The microphone's name, once known.
    pub fn mic(&self) -> Option<String> {
        self.shared.mic.lock().ok()?.clone()
    }
    pub fn error(&self) -> Option<Why> {
        *self.shared.error.lock().ok()?
    }
}
impl Drop for Camera {
    fn drop(&mut self) {
        self.shared.closed.store(true, Relaxed);
        let (shared, worker) = (self.shared.clone(), self.worker.take());
        // A driver may take a moment to close: not on the caller's (drawing) thread.
        crate::named("glass-mirror-close", move || {
            shared.end();
            if let Some(worker) = worker {
                let _ = worker.join();
            }
        });
    }
}

const CAMERA_KEY: &str =
    r"Software\Microsoft\Windows\CurrentVersion\CapabilityAccessManager\ConsentStore\webcam";
/// What Windows' own privacy switches already say.
fn refused() -> Option<Why> {
    let denied = |root: HKEY, key: &str| {
        let mut value = [0u16; 16];
        let mut size = size_of_val(&value) as u32;
        // SAFETY: a bounded string read into our buffer.
        let read = unsafe {
            RegGetValueW(
                root,
                &HSTRING::from(key),
                w!("Value"),
                RRF_RT_REG_SZ,
                None,
                Some(value.as_mut_ptr().cast()),
                Some(&mut size),
            )
        };
        read.is_ok() && String::from_utf16_lossy(&value).trim_end_matches('\0') == "Deny"
    };
    if denied(HKEY_CURRENT_USER, CAMERA_KEY) || denied(HKEY_LOCAL_MACHINE, CAMERA_KEY) {
        return Some(Why::Off);
    }
    denied(HKEY_CURRENT_USER, &format!(r"{CAMERA_KEY}\NonPackaged")).then_some(Why::Blocked)
}

/// From `mfidl.h` of the Windows SDK (not in windows-rs): share the camera with a call.
const SHARE_MODE: GUID = GUID::from_u128(0x44d1a9bc_2999_4238_ae43_0730ceb2ab1b);
const FIRST_VIDEO: u32 = MF_SOURCE_READER_FIRST_VIDEO_STREAM.0 as u32;

struct Device {
    reader: IMFSourceReader,
    size: [usize; 2],
    /// Keeps the microphone's level meter alive. Nothing is ever read from it.
    _mic: Option<IAudioClient>,
    meter: Option<crate::meter::Meter>,
    heard: f32,
    _started: Started,
}
struct Started;
impl Drop for Started {
    fn drop(&mut self) {
        // SAFETY: balances this worker's successful MFStartup.
        unsafe {
            let _ = MFShutdown();
        }
    }
}
/// Media Foundation objects may be called from any thread.
struct Anywhere(IMFMediaSource);
// SAFETY: a free-threaded Media Foundation source; only `Shutdown` is called on the other thread.
unsafe impl Send for Anywhere {}
impl Anywhere {
    fn shut(self) {
        // SAFETY: a live source; a second Shutdown is harmless.
        unsafe {
            let _ = self.0.Shutdown();
        }
    }
}

fn devices() -> Result<Vec<IMFActivate>> {
    // SAFETY: the array and each entry are ours to free; entries are moved out before.
    unsafe {
        let mut wanted = None;
        MFCreateAttributes(&mut wanted, 1)?;
        let wanted = wanted.ok_or_else(windows::core::Error::empty)?;
        wanted.SetGUID(
            &MF_DEVSOURCE_ATTRIBUTE_SOURCE_TYPE,
            &MF_DEVSOURCE_ATTRIBUTE_SOURCE_TYPE_VIDCAP_GUID,
        )?;
        let (mut list, mut count) = (std::ptr::null_mut(), 0);
        MFEnumDeviceSources(&wanted, &mut list, &mut count)?;
        let out = (0..count as usize)
            .filter_map(|i| std::ptr::read(list.add(i)))
            .collect();
        CoTaskMemFree(Some(list.cast()));
        Ok(out)
    }
}
/// The smallest native size with 480 rows or more at 30 pictures a second.
fn best(sizes: &[(u32, u32, u32)]) -> Option<usize> {
    (0..sizes.len()).min_by_key(|&i| {
        let (w, h, fps) = sizes[i];
        (h < 480, fps < 29, fps > 31, u64::from(w) * u64::from(h))
    })
}
fn reader(source: &IMFMediaSource) -> Result<(IMFSourceReader, [usize; 2])> {
    // SAFETY: our own live source and freshly made media types.
    unsafe {
        let mut how = None;
        MFCreateAttributes(&mut how, 1)?;
        let how = how.ok_or_else(windows::core::Error::empty)?;
        how.SetUINT32(&MF_SOURCE_READER_ENABLE_VIDEO_PROCESSING, 1)?;
        let reader = MFCreateSourceReaderFromMediaSource(source, &how)?;
        let mut types = Vec::new();
        while let Ok(t) = reader.GetNativeMediaType(FIRST_VIDEO, types.len() as u32) {
            types.push(t);
        }
        let sizes: Vec<_> = types
            .iter()
            .map(|t| {
                let size = t.GetUINT64(&MF_MT_FRAME_SIZE).unwrap_or(0);
                let rate = t.GetUINT64(&MF_MT_FRAME_RATE).unwrap_or(0);
                let fps = (rate >> 32) as u32 / (rate as u32).max(1);
                ((size >> 32) as u32, size as u32, fps)
            })
            .collect();
        let pick = best(&sizes).ok_or_else(windows::core::Error::empty)?;
        reader.SetCurrentMediaType(FIRST_VIDEO, None, &types[pick])?;
        let want = MFCreateMediaType()?;
        want.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)?;
        want.SetGUID(&MF_MT_SUBTYPE, &MFVideoFormat_RGB32)?;
        want.SetUINT64(&MF_MT_FRAME_SIZE, types[pick].GetUINT64(&MF_MT_FRAME_SIZE)?)?;
        reader.SetCurrentMediaType(FIRST_VIDEO, None, &want)?;
        let size = reader
            .GetCurrentMediaType(FIRST_VIDEO)?
            .GetUINT64(&MF_MT_FRAME_SIZE)?;
        Ok((
            reader,
            [(size >> 32) as usize, (size & 0xffff_ffff) as usize],
        ))
    }
}
/// A shared stream on the calls' microphone, started and never read, and the mic's name.
fn microphone() -> Result<(IAudioClient, Option<String>)> {
    // SAFETY: the worker's apartment; the format is freed after Initialize.
    unsafe {
        let all: IMMDeviceEnumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)?;
        let device = all.GetDefaultAudioEndpoint(eCapture, eCommunications)?;
        let name = device.OpenPropertyStore(STGM_READ).ok().and_then(|store| {
            let mut value = store.GetValue(&PKEY_Device_FriendlyName).ok()?;
            let mut text = [0u16; 256];
            let read = PropVariantToString(&value, &mut text);
            let _ = PropVariantClear(&mut value);
            let len = text.iter().position(|&c| c == 0)?;
            read.ok()?;
            Some(String::from_utf16_lossy(&text[..len]))
        });
        let client: IAudioClient = device.Activate(CLSCTX_ALL, None)?;
        let format = client.GetMixFormat()?;
        let made = client.Initialize(AUDCLNT_SHAREMODE_SHARED, 0, 10_000_000, 0, format, None);
        CoTaskMemFree(Some(format.cast()));
        made?;
        client.Start()?;
        Ok((client, name))
    }
}
fn real(shared: &Shared) -> std::result::Result<Box<dyn Source>, Why> {
    // Tests never open the camera.
    if cfg!(test) {
        return Err(Why::Missing);
    }
    if let Some(no) = refused() {
        return Err(no);
    }
    // SAFETY: balanced by `Started`.
    unsafe { MFStartup(MF_VERSION, MFSTARTUP_NOSOCKET) }.map_err(|e| why(&e))?;
    let started = Started;
    let cameras = devices().map_err(|e| why(&e))?;
    let camera = cameras.first().ok_or(Why::Missing)?;
    // SAFETY: our own activation object; the attribute only asks to share.
    let source: IMFMediaSource = unsafe {
        let _ = camera.SetUINT32(&SHARE_MODE, 1);
        camera.ActivateObject().or_else(|_| {
            // Refused: open the camera for ourselves.
            let _ = camera.DeleteItem(&SHARE_MODE);
            let _ = camera.DetachObject();
            camera.ActivateObject()
        })
    }
    .map_err(|e| why(&e))?;
    let stop = Anywhere(source.cast().map_err(|e| why(&e))?);
    if let Ok(mut slot) = shared.stop.lock() {
        *slot = Some(Box::new(move || stop.shut()));
    }
    if shared.closed.load(Relaxed) {
        return Err(Why::Broken);
    }
    let (reader, size) = reader(&source).map_err(|e| why(&e))?;
    let mic = microphone().ok();
    if let (Some((_, name)), Ok(mut slot)) = (&mic, shared.mic.lock()) {
        slot.clone_from(name);
    }
    Ok(Box::new(Device {
        reader,
        size,
        _mic: mic.map(|m| m.0),
        meter: crate::meter::Meter::open_communications(),
        heard: 0.,
        _started: started,
    }))
}
impl Source for Device {
    fn next(&mut self, out: &mut Vec<u8>) -> std::result::Result<bool, Why> {
        // SAFETY: a synchronous read of our own reader; the buffer is locked while it is read.
        unsafe {
            let (mut flags, mut sample) = (0, None);
            self.reader
                .ReadSample(
                    FIRST_VIDEO,
                    0,
                    None,
                    Some(&mut flags),
                    None,
                    Some(&mut sample),
                )
                .map_err(|e| why(&e))?;
            if flags & (MF_SOURCE_READERF_ERROR.0 | MF_SOURCE_READERF_ENDOFSTREAM.0) as u32 != 0 {
                return Err(Why::Busy);
            }
            let Some(sample) = sample else {
                return Ok(false);
            };
            let flat: IMF2DBuffer = sample
                .ConvertToContiguousBuffer()
                .and_then(|b| b.cast())
                .map_err(|e| why(&e))?;
            let (mut top, mut pitch) = (std::ptr::null_mut(), 0);
            flat.Lock2D(&mut top, &mut pitch).map_err(|e| why(&e))?;
            let [width, height] = self.size;
            // The pitch is negative for a bottom-up picture; `top` is the top row either way.
            mirrored(
                |y| std::slice::from_raw_parts(top.offset(y as isize * pitch as isize), width * 4),
                [width, height],
                SIDE,
                out,
            );
            let _ = flat.Unlock2D();
        }
        Ok(true)
    }
    fn level(&mut self) -> f32 {
        if let Some(meter) = &self.meter
            && let crate::meter::Sample::Level(peak) = meter.sample()
        {
            self.heard = peak;
        }
        self.heard
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Instant;

    #[test]
    fn the_picture_is_a_round_mirror_image_of_the_middle() {
        for [width, height] in [[64, 48], [96, 54]] {
            // Red on the left half, blue on the right half; a green band outside the square.
            let cut = width.min(height);
            let source: Vec<Vec<u8>> = (0..height)
                .map(|_| {
                    (0..width)
                        .flat_map(|x| {
                            if x < (width - cut) / 2 {
                                [0, 255, 0, 0]
                            } else if x < width / 2 {
                                [0, 0, 255, 0]
                            } else if x < (width + cut) / 2 {
                                [255, 0, 0, 0]
                            } else {
                                [0, 255, 0, 0]
                            }
                        })
                        .collect()
                })
                .collect();
            let mut out = Vec::new();
            mirrored(|y| &source[y], [width, height], 40, &mut out);
            let at = |x: usize, y: usize| <[u8; 4]>::try_from(&out[(y * 40 + x) * 4..][..4]).ok();
            assert_eq!(at(5, 20), Some([255, 0, 0, 255]), "blue is now left");
            assert_eq!(at(34, 20), Some([0, 0, 255, 255]), "red is now right");
            for corner in [at(0, 0), at(39, 0), at(0, 39), at(39, 39)] {
                assert_eq!(corner, Some([0; 4]));
            }
            // No green of the cut-off sides, and premultiplied everywhere.
            assert!(out.as_chunks::<4>().0.iter().all(|p| p[1] == 0));
            assert!(
                out.as_chunks::<4>()
                    .0
                    .iter()
                    .all(|p| p[..3].iter().all(|c| *c <= p[3]))
            );
        }
    }
    #[test]
    fn the_smallest_good_size_is_picked() {
        let sizes = [
            (320, 240, 30),
            (1920, 1080, 30),
            (640, 480, 30),
            (640, 480, 15),
            (1280, 720, 30),
        ];
        assert_eq!(best(&sizes), Some(2));
        assert_eq!(best(&sizes[..1]), Some(0));
        assert_eq!(best(&[]), None);
    }

    struct Fake(Arc<AtomicBool>, mpsc::Sender<()>);
    impl Source for Fake {
        fn next(&mut self, out: &mut Vec<u8>) -> std::result::Result<bool, Why> {
            std::thread::sleep(Duration::from_millis(5));
            if self.0.load(Relaxed) {
                return Err(Why::Busy);
            }
            out.clear();
            out.push(7);
            Ok(true)
        }
        fn level(&mut self) -> f32 {
            0.5
        }
    }
    impl Drop for Fake {
        fn drop(&mut self) {
            let _ = self.1.send(());
        }
    }
    fn until(mut what: impl FnMut() -> bool) {
        let start = Instant::now();
        while !what() {
            assert!(start.elapsed() < Duration::from_secs(10), "never happened");
            std::thread::sleep(Duration::from_millis(5));
        }
    }
    #[test]
    fn dropping_it_stops_it_and_a_silent_camera_ends_with_an_error() {
        let (off, (gone, ended)) = (Arc::new(AtomicBool::new(false)), mpsc::channel());
        let stop = off.clone();
        let camera = Camera::start(
            move |shared| {
                let flag = stop.clone();
                *shared.stop.lock().expect("slot") =
                    Some(Box::new(move || flag.store(true, Relaxed)));
                Ok(Box::new(Fake(stop, gone)) as Box<dyn Source>)
            },
            Arc::new(|| {}),
            FIRST,
        );
        let mut frame = Vec::new();
        until(|| camera.frame(&mut frame));
        assert_eq!((frame.as_slice(), camera.level()), (&[7u8][..], 0.5));
        assert_eq!(camera.error(), None);
        drop(camera);
        ended
            .recv_timeout(Duration::from_secs(10))
            .expect("stopped");
        assert!(off.load(Relaxed));

        // A source that waits until it is stopped, without ever a picture.
        struct Silent(mpsc::Receiver<()>);
        impl Source for Silent {
            fn next(&mut self, _: &mut Vec<u8>) -> std::result::Result<bool, Why> {
                let _ = self.0.recv();
                Err(Why::Broken)
            }
        }
        let camera = Camera::start(
            |shared| {
                let (end, wait) = mpsc::channel();
                *shared.stop.lock().expect("slot") = Some(Box::new(move || drop(end)));
                Ok(Box::new(Silent(wait)) as Box<dyn Source>)
            },
            Arc::new(|| {}),
            Duration::from_millis(50),
        );
        until(|| camera.error().is_some());
        assert_eq!(camera.error(), Some(Why::Busy));
        // The real one is never opened here.
        let camera = Camera::open(|| {});
        until(|| camera.error().is_some());
        assert_eq!(camera.error(), Some(Why::Missing));
    }
    #[test]
    fn nothing_is_taken_or_kept() {
        let source = include_str!("mirror.rs");
        let code = &source[..source.find("#[cfg(test)]").expect("the tests")];
        for never in [
            "std::fs",
            "GetBuffer",
            "println",
            "eprint",
            "log::",
            "File::",
        ] {
            assert!(!code.contains(never), "{never}");
        }
    }
}
