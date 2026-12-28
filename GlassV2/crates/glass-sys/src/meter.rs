//! Peak values only, never audio capture. While music or call bars are visible,
//! the UI requests at most one pending sample from a COM worker. Dropping
//! the sender stops the worker without waiting on a driver on the UI thread.
use std::sync::{
    Arc,
    atomic::{AtomicU32, Ordering::Relaxed},
    mpsc::{self, SyncSender, TrySendError},
};
use windows::Win32::{
    Media::Audio::{
        Endpoints::{IAudioEndpointVolume, IAudioMeterInformation},
        *,
    },
    System::Com::{
        CLSCTX_ALL, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx, CoUninitialize,
    },
};

// Reuse the bar's existing endpoint notification client. Never keep or log IDs.
static OUTPUT: AtomicU32 = AtomicU32::new(0);
static COMMUNICATIONS: AtomicU32 = AtomicU32::new(0);
pub(crate) fn communications_changed() {
    COMMUNICATIONS.fetch_add(1, Relaxed);
}
pub fn communications_generation() -> u32 {
    COMMUNICATIONS.load(Relaxed)
}
static DEVICES: AtomicU32 = AtomicU32::new(0);
/// A sound device came, went or became the default one.
pub(crate) fn devices_changed() {
    DEVICES.fetch_add(1, Relaxed);
}
pub fn devices_generation() -> u32 {
    DEVICES.load(Relaxed)
}
pub(crate) fn output_changed() {
    OUTPUT.fetch_add(1, Relaxed);
}
pub fn generation() -> u32 {
    OUTPUT.load(Relaxed)
}

// Not a valid nonnegative finite peak.
const EMPTY: u32 = u32::MAX;
pub struct Meter {
    request: SyncSender<()>,
    level: Arc<AtomicU32>,
}
#[derive(Debug, PartialEq)]
pub enum Sample {
    Pending,
    Level(f32),
    Unavailable,
}
impl Meter {
    pub fn open() -> Option<Self> {
        Self::spawn(eRender, eMultimedia)
    }
    /// Only for a visible live call. The caller drops this worker on hide,
    /// mute or a change to communications_generation().
    pub fn open_communications() -> Option<Self> {
        Self::spawn(eCapture, eCommunications)
    }
    /// The default microphone, for the hold-to-speak bars while it listens.
    pub fn open_microphone() -> Option<Self> {
        Self::spawn(eCapture, eConsole)
    }
    fn spawn(flow: EDataFlow, role: ERole) -> Option<Self> {
        let (request, rx) = mpsc::sync_channel(1);
        let level = Arc::new(AtomicU32::new(EMPTY));
        let target = level.clone();
        std::thread::Builder::new()
            .name("glass-peak".into())
            .spawn(move || {
                // SAFETY: this worker owns its COM apartment and all endpoint objects.
                if unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) }.is_err() {
                    return;
                }
                monitor(&rx, &target, flow, role);
                // SAFETY: all interfaces dropped in monitor, balance the successful initialization.
                unsafe {
                    CoUninitialize();
                }
            })
            .ok()?;
        Some(Self { request, level })
    }
    pub fn sample(&self) -> Sample {
        if matches!(
            self.request.try_send(()),
            Err(TrySendError::Disconnected(_))
        ) {
            return Sample::Unavailable;
        }
        match self.level.swap(EMPTY, Relaxed) {
            EMPTY => Sample::Pending,
            bits => Sample::Level(f32::from_bits(bits)),
        }
    }
}
fn monitor(rx: &mpsc::Receiver<()>, level: &AtomicU32, flow: EDataFlow, role: ERole) {
    // SAFETY: called only by the initialized worker. Never transfer the COM interfaces.
    let (meter, volume) = unsafe {
        let Ok(devices) =
            CoCreateInstance::<_, IMMDeviceEnumerator>(&MMDeviceEnumerator, None, CLSCTX_ALL)
        else {
            return;
        };
        let Ok(device) = devices.GetDefaultAudioEndpoint(flow, role) else {
            return;
        };
        let Ok(meter): windows::core::Result<IAudioMeterInformation> =
            device.Activate(CLSCTX_ALL, None)
        else {
            return;
        };
        let volume = if flow == eCapture {
            // If mute cannot be checked, never report microphone movement.
            let Ok(volume) = device.Activate::<IAudioEndpointVolume>(CLSCTX_ALL, None) else {
                return;
            };
            Some(volume)
        } else {
            None
        };
        (meter, volume)
    };
    while rx.recv().is_ok() {
        if let Some(mic) = &volume {
            // SAFETY: the worker owns this endpoint in the same apartment.
            let Ok(muted) = (unsafe { mic.GetMute() }) else {
                break;
            };
            if muted.as_bool() {
                level.store(0f32.to_bits(), Relaxed);
                continue;
            }
        }
        // SAFETY: this thread still owns the activated interface. Failure disconnects
        // the sampler, so the UI can retry instead of reporting permanent silence.
        let Ok(value) = (unsafe { meter.GetPeakValue() }) else {
            break;
        };
        if !value.is_finite() {
            break;
        }
        level.store(value.clamp(0., 1.).to_bits(), Relaxed);
    }
}

/// The bars' height step for a peak: 0 silent, then 1..=4 on a loudness (dB) scale, so quiet
/// music still moves them. The bar redraws only when the step changes.
pub fn step(peak: f32) -> u8 {
    if peak < 0.003 {
        return 0;
    }
    let db = 20. * peak.log10(); // -50 dB .. 0 dB
    (((db + 50.) / 12.5).ceil() as i32).clamp(1, 4) as u8
}

#[cfg(test)]
mod tests {
    #[test]
    fn music_meter_bounds_requests_and_distinguishes_silence() {
        use super::*;
        let (request, rx) = mpsc::sync_channel(1);
        let m = Meter {
            request,
            level: Arc::new(AtomicU32::new(EMPTY)),
        };
        for _ in 0..100 {
            assert_eq!(m.sample(), Sample::Pending);
        }
        assert_eq!(rx.try_iter().count(), 1);
        m.level.store(0f32.to_bits(), Relaxed);
        assert_eq!(m.sample(), Sample::Level(0.));
        assert_eq!(m.sample(), Sample::Pending);
        drop(rx);
        assert_eq!(m.sample(), Sample::Unavailable);
    }
    #[test]
    fn loudness_steps() {
        let s = super::step;
        assert_eq!(
            [s(0.), s(0.002), s(0.004), s(0.05), s(0.2), s(1.)],
            [0, 0, 1, 2, 3, 4]
        );
    }
}

#[test]
#[ignore = "Owner-operated communications mute check. No capture or device changes."]
fn hardware_mute_roundtrip() -> windows::core::Result<()> {
    use std::time::{Duration, Instant};
    assert_eq!(std::env::var("GLASS_MIC_CONFIRM").as_deref(), Ok("yes"));
    assert!(!crate::desktop::game_holds_screen());
    // SAFETY: this test thread owns the apartment and all endpoint objects.
    unsafe {
        CoInitializeEx(None, COINIT_MULTITHREADED).ok()?;
    }
    let result = (|| -> windows::core::Result<()> {
        // SAFETY: in-apartment read-only endpoint, no stream is opened.
        let volume: IAudioEndpointVolume = unsafe {
            let devices: IMMDeviceEnumerator =
                CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)?;
            devices
                .GetDefaultAudioEndpoint(eCapture, eCommunications)?
                .Activate(CLSCTX_ALL, None)?
        };
        // SAFETY: only reads the current endpoint mute bit.
        let muted = || unsafe { volume.GetMute().map(|b| b.as_bool()) };
        let meter = Meter::open_communications().expect("meter worker");
        let initial = muted()?;
        let mut last = initial;
        let mut flips = 0;
        let (mut quiet, mut peak, mut unexpected) = (0, 0, 0);
        let start = Instant::now();
        let mut stable = start;
        eprintln!("meter ready");
        while start.elapsed() < Duration::from_secs(60) {
            let now = muted()?;
            if now != last {
                last = now;
                flips += 1;
                stable = Instant::now();
            }
            if let Sample::Level(v) = meter.sample()
                && stable.elapsed() > Duration::from_millis(100)
            {
                if now {
                    quiet += 1;
                    if v > 0. {
                        unexpected += 1;
                    }
                } else if v > 0. {
                    peak += 1;
                }
            }
            if flips >= 2 && stable.elapsed() > Duration::from_millis(750) {
                break;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        eprintln!(
            "mute changes={flips} restored={} muted samples={quiet} nonzero while muted={unexpected} unmuted activity={}",
            last == initial,
            peak > 0
        );
        assert!(flips >= 2 && last == initial && quiet > 0 && unexpected == 0);
        Ok(())
    })();
    // SAFETY: matches the successful initialization above.
    unsafe { CoUninitialize() };
    result
}
