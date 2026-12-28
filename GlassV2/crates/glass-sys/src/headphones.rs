//! Headphones pulled out or lost: tells it once, so the bar can pause what plays.
//!
//! One worker that sleeps on Windows' own device notices. Whether it was a pull or the owner's own
//! choice of another device is decided by the old device: picked away, it is still there.
//! Device ids and names stay in this file's memory: nothing here is logged or stored.
use std::{
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    time::{Duration, Instant},
};
use windows::{
    Win32::{
        Devices::FunctionDiscovery::PKEY_Device_FriendlyName,
        Foundation::{ERROR_NOT_FOUND, PROPERTYKEY},
        Media::Audio::*,
        System::Com::{
            CLSCTX_ALL, CoCreateInstance, CoTaskMemFree, STGM_READ, StructuredStorage::*,
        },
    },
    core::{HSTRING, PCWSTR, Result, implement},
};

/// How long the old device may take to go after the sound left it: Windows tells both, in either
/// order.
const LATE: Duration = Duration::from_millis(1500);

/// Pause now? `game` and `voice`: a game has the front, and a call or the microphone is in use.
pub fn pauses(on: bool, playing: bool, game: bool, voice: bool) -> bool {
    on && playing && !(game && voice)
}
/// Worn on the head, by Windows' form factor or, for a Bluetooth or USB pair that calls itself a
/// speaker, by its name.
fn worn(form: Option<u32>, name: &str) -> bool {
    let name = name.to_lowercase();
    [Headphones, Headset]
        .iter()
        .any(|k| form == Some(k.0 as u32))
        || ["headphone", "headset", "buds", "airpods", "earphone"]
            .iter()
            .any(|w| name.contains(w))
}

/// The default playback device.
#[derive(Clone, PartialEq)]
struct Ear {
    id: String,
    worn: bool,
}
#[derive(Default)]
struct Rule {
    last: Option<Ear>,
    /// Headphones the sound just left while they were still there, until when that counts.
    left: Option<(String, Instant)>,
}
impl Rule {
    /// The default device is `now` (None: no device at all). `there`: that device is still plugged
    /// in or connected. True: the headphones in use are gone.
    fn step(&mut self, now: Option<Ear>, there: impl Fn(&str) -> bool, at: Instant) -> bool {
        let old = std::mem::replace(&mut self.last, now);
        let now = self.last.as_ref();
        if now.is_some_and(|n| n.worn) {
            self.left = None;
            return false;
        }
        if let Some(old) = old.filter(|o| o.worn && now.is_none_or(|n| n.id != o.id)) {
            self.left = Some((old.id, at + LATE));
        }
        self.left
            .take_if(|(id, until)| at > *until || !there(id))
            .is_some_and(|l| at <= l.1)
    }
}

enum Ask {
    Look,
    Stop,
}
#[implement(IMMNotificationClient)]
struct Notices(mpsc::Sender<Ask>);
impl IMMNotificationClient_Impl for Notices_Impl {
    fn OnDeviceStateChanged(&self, _: &PCWSTR, _: DEVICE_STATE) -> Result<()> {
        let _ = self.0.send(Ask::Look);
        Ok(())
    }
    fn OnDeviceAdded(&self, _: &PCWSTR) -> Result<()> {
        Ok(())
    }
    fn OnDeviceRemoved(&self, _: &PCWSTR) -> Result<()> {
        let _ = self.0.send(Ask::Look);
        Ok(())
    }
    fn OnDefaultDeviceChanged(&self, flow: EDataFlow, role: ERole, _: &PCWSTR) -> Result<()> {
        if flow == eRender && role == eMultimedia {
            let _ = self.0.send(Ask::Look);
        }
        Ok(())
    }
    fn OnPropertyValueChanged(&self, _: &PCWSTR, _: &PROPERTYKEY) -> Result<()> {
        Ok(())
    }
}

/// The default playback device; an error is "could not read", never "nothing there".
fn ear(devices: &IMMDeviceEnumerator) -> Result<Option<Ear>> {
    // SAFETY: this worker's apartment; every value and the id are freed after their conversion.
    unsafe {
        let device = match devices.GetDefaultAudioEndpoint(eRender, eMultimedia) {
            Ok(device) => device,
            Err(e) if e.code() == ERROR_NOT_FOUND.to_hresult() => return Ok(None),
            Err(e) => return Err(e),
        };
        let raw = device.GetId()?;
        let id = raw.to_string();
        CoTaskMemFree(Some(raw.0.cast()));
        let store = device.OpenPropertyStore(STGM_READ)?;
        let form = store
            .GetValue(&PKEY_AudioEndpoint_FormFactor)
            .ok()
            .and_then(|mut v| {
                let form = PropVariantToUInt32(&v).ok();
                let _ = PropVariantClear(&mut v);
                form
            });
        let name = store.GetValue(&PKEY_Device_FriendlyName).map(|mut v| {
            let mut text = [0u16; 256];
            let read = PropVariantToString(&v, &mut text);
            let _ = PropVariantClear(&mut v);
            let len = text.iter().position(|&c| c == 0).unwrap_or(0);
            String::from_utf16_lossy(&text[..if read.is_ok() { len } else { 0 }])
        });
        Ok(Some(Ear {
            id: id?,
            worn: worn(form, &name.unwrap_or_default()),
        }))
    }
}
/// Unknown counts as there: then nothing is paused.
fn there(devices: &IMMDeviceEnumerator, id: &str) -> bool {
    // SAFETY: this worker's apartment, a string that lives through the call.
    unsafe {
        devices
            .GetDevice(&HSTRING::from(id))
            .and_then(|d| d.GetState())
    }
    .map_or_else(
        |e| e.code() != ERROR_NOT_FOUND.to_hresult(),
        |s| s == DEVICE_STATE_ACTIVE,
    )
}

/// Dropping it ends the worker.
pub struct Watch {
    gone: Arc<AtomicBool>,
    ask: mpsc::Sender<Ask>,
}
impl Watch {
    /// `wake` runs on the worker each time [`Watch::gone`] has something to tell.
    pub fn start(wake: impl Fn() + Send + 'static) -> Option<Self> {
        let gone = Arc::new(AtomicBool::new(false));
        let (ask, asked) = mpsc::channel();
        let (told, notices) = (gone.clone(), ask.clone());
        std::thread::Builder::new()
            .name("glass-headphones".into())
            .spawn(move || {
                let _ = work(notices, &asked, &|| {
                    told.store(true, Ordering::Release);
                    wake()
                });
            })
            .ok()?;
        Some(Self { gone, ask })
    }
    /// The headphones in use went away since the last call.
    pub fn gone(&self) -> bool {
        self.gone.swap(false, Ordering::AcqRel)
    }
}
impl Drop for Watch {
    fn drop(&mut self) {
        let _ = self.ask.send(Ask::Stop);
    }
}
fn work(notices: mpsc::Sender<Ask>, asked: &mpsc::Receiver<Ask>, tell: &dyn Fn()) -> Result<()> {
    let _com = crate::status::Worker::new()?;
    // SAFETY: typed activation in this worker's apartment.
    let devices: IMMDeviceEnumerator =
        unsafe { CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)? };
    let client: IMMNotificationClient = Notices(notices).into();
    // SAFETY: taken back below, before the client goes.
    unsafe { devices.RegisterEndpointNotificationCallback(&client)? };
    let mut rule = Rule {
        last: ear(&devices).ok().flatten(),
        left: None,
    };
    while let Ok(Ask::Look) = asked.recv() {
        // Windows' audio service restarting is no pulled plug.
        let Ok(now) = ear(&devices) else { continue };
        if rule.step(now, |id| there(&devices, id), Instant::now()) {
            tell()
        }
    }
    // SAFETY: registered above with the same client.
    unsafe { devices.UnregisterEndpointNotificationCallback(&client) }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn ear(id: &str, worn: bool) -> Option<Ear> {
        Some(Ear {
            id: id.into(),
            worn,
        })
    }
    fn wearing(id: &str) -> Rule {
        Rule {
            last: ear(id, true),
            left: None,
        }
    }
    #[test]
    fn a_pull_is_told_once_and_a_pick_never() {
        let t = Instant::now();
        // Pulled out: the sound moves to the speakers and the old device is gone.
        let mut r = wearing("wire");
        assert!(r.step(ear("laptop", false), |_| false, t));
        assert!(!r.step(ear("laptop", false), |_| false, t), "told twice");
        // The owner picks the speakers himself: the headphones are still there.
        let mut r = wearing("wire");
        assert!(!r.step(ear("laptop", false), |_| true, t));
        // ... and takes them out a while later: nothing played there any more.
        assert!(!r.step(ear("laptop", false), |_| false, t + LATE * 2));
        assert!(r.left.is_none());
    }
    #[test]
    fn windows_may_tell_the_two_changes_in_either_order() {
        let t = Instant::now();
        let mut r = wearing("buds");
        assert!(!r.step(ear("laptop", false), |_| true, t));
        assert!(r.step(ear("laptop", false), |_| false, t + LATE / 2));
        let mut r = wearing("buds");
        assert!(!r.step(ear("buds", true), |_| false, t));
        assert!(r.step(ear("laptop", false), |_| false, t));
        // No other device at all: gone is gone.
        assert!(wearing("buds").step(None, |_| false, t));
    }
    #[test]
    fn to_headphones_or_between_speakers_is_no_pull() {
        let t = Instant::now();
        let mut r = Rule {
            last: ear("laptop", false),
            left: None,
        };
        assert!(!r.step(ear("wire", true), |_| false, t));
        // From one pair to another, or a headset that turns to its call mode.
        assert!(!r.step(ear("buds", true), |_| false, t));
        let mut r = Rule {
            last: ear("tv", false),
            left: None,
        };
        assert!(!r.step(ear("laptop", false), |_| false, t));
    }
    #[test]
    fn only_what_plays_is_paused_and_never_under_a_games_voice_chat() {
        assert!(pauses(true, true, false, false));
        assert!(!pauses(false, true, false, false), "switched off");
        assert!(!pauses(true, false, false, false), "nothing plays");
        assert!(!pauses(true, true, true, true), "voice chat in a game");
        assert!(pauses(true, true, true, false) && pauses(true, true, false, true));
    }
    #[test]
    fn headphones_by_form_or_by_name() {
        let (speakers, phones, headset) = (Some(1), Some(3), Some(5));
        assert!(worn(phones, "") && worn(headset, "Speakers"));
        assert!(worn(speakers, "Speakers (Buds2 Pro)") && worn(None, "AirPods"));
        assert!(!worn(speakers, "Speakers (Realtek)") && !worn(None, ""));
    }
    /// Reads only: the worker starts on this machine's devices, says nothing and ends.
    #[test]
    fn the_worker_starts_quietly_and_ends_with_its_watch() {
        let (woke, wakes) = mpsc::channel();
        let watch = Watch::start(move || _ = woke.send(())).expect("thread");
        let _ = watch.ask.send(Ask::Look);
        assert!(wakes.recv_timeout(Duration::from_millis(300)).is_err());
        assert!(!watch.gone());
        drop(watch);
        assert_eq!(
            wakes.recv_timeout(Duration::from_secs(5)),
            Err(mpsc::RecvTimeoutError::Disconnected)
        );
    }
}
