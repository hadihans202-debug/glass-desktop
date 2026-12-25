//! What is plugged into the laptop: the charger's kind, wired headphones and HDMI screens. Read only,
//! no names of devices or screens. [`Plugs`] tells a real plug from a restart, a wake or a display change.
use crate::status::Worker;
use windows::{
    Win32::{
        Devices::{Display::*, FunctionDiscovery::PKEY_Device_EnumeratorName},
        Foundation::*,
        Media::Audio::*,
        Storage::FileSystem::*,
        System::{
            Com::{StructuredStorage::*, *},
            IO::DeviceIoControl,
        },
    },
    core::w,
};

/// `None` is "could not read", never "nothing there".
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Ports {
    pub ac: Option<bool>,
    /// The charger is on a USB-C port (Windows does not say which side), not on the barrel.
    pub usb_c: Option<bool>,
    /// Wired headphones or a headset in the 3.5 mm socket.
    pub jack: Option<bool>,
    /// Screens connected over HDMI, switched on or not.
    pub hdmi: Option<u32>,
}
/// The laptop whose left side `glass_ui::laptop_side` draws.
pub fn drawn_laptop() -> bool {
    crate::controls::system::product().is_some_and(|p| p.contains("GA403"))
}
impl Ports {
    /// Everything at once. Blocking: call from a worker.
    pub fn read() -> Self {
        let ac = crate::status::power().ok().and_then(|p| p.ac);
        Self {
            ac,
            usb_c: (ac == Some(true)).then(charger_usb_c).flatten(),
            jack: jack(),
            hdmi: hdmi_screens(),
        }
    }
    /// The charger is in the round socket.
    pub fn barrel(self) -> bool {
        self.ac == Some(true) && self.usb_c == Some(false)
    }
}

/// Which charger, as G-Helper reads it: barrel is bit 1, USB-C bit 2.
fn charger(raw: u32) -> Option<bool> {
    let value = raw.checked_sub(65536).filter(|&v| v > 0)?;
    Some(value & 1 == 0)
}
pub fn charger_usb_c() -> Option<bool> {
    let request = [0x53545344u32, 8, 0x0012006c, 0];
    let mut out = [0u32; 4];
    let mut size = 0;
    // SAFETY: a fixed status query (DSTS writes nothing), 16-byte buffers, the handle closed even on failure.
    unsafe {
        let device = CreateFileW(
            w!(r"\\.\ATKACPI"),
            GENERIC_READ.0 | GENERIC_WRITE.0,
            FILE_SHARE_READ | FILE_SHARE_WRITE,
            None,
            OPEN_EXISTING,
            FILE_ATTRIBUTE_NORMAL,
            None,
        )
        .ok()?;
        let asked = DeviceIoControl(
            device,
            0x0022240c,
            Some(request.as_ptr().cast()),
            16,
            Some(out.as_mut_ptr().cast()),
            16,
            Some(&mut size),
            None,
        );
        let _ = CloseHandle(device);
        asked.ok()?;
    }
    (size >= 4).then(|| charger(out[0])).flatten()
}

/// Headphones on the sound chip itself: Bluetooth, USB and HDMI sound come from other enumerators.
fn wired(form: Option<u32>, enumerator: &str) -> bool {
    [Headphones, Headset]
        .iter()
        .any(|k| form == Some(k.0 as u32))
        && enumerator.eq_ignore_ascii_case("HDAUDIO")
}
pub fn jack() -> Option<bool> {
    let _com = Worker::new().ok()?;
    // SAFETY: COM lives on this thread until `_com` drops; every value is cleared after its conversion.
    unsafe {
        let devices: IMMDeviceEnumerator =
            CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL).ok()?;
        let all = devices
            .EnumAudioEndpoints(eRender, DEVICE_STATE_ACTIVE)
            .ok()?;
        for i in 0..all.GetCount().ok()? {
            let Ok(store) = all.Item(i).and_then(|d| d.OpenPropertyStore(STGM_READ)) else {
                continue;
            };
            let form = store
                .GetValue(&PKEY_AudioEndpoint_FormFactor)
                .ok()
                .and_then(|mut v| {
                    let form = PropVariantToUInt32(&v).ok();
                    let _ = PropVariantClear(&mut v);
                    form
                });
            let from = store
                .GetValue(&PKEY_Device_EnumeratorName)
                .ok()
                .and_then(|mut v| {
                    let mut text = [0u16; 32];
                    let read = PropVariantToString(&v, &mut text);
                    let _ = PropVariantClear(&mut v);
                    read.ok()?;
                    let len = text.iter().position(|&c| c == 0)?;
                    Some(String::from_utf16_lossy(&text[..len]))
                });
            if wired(form, from.as_deref().unwrap_or("")) {
                return Some(true);
            }
        }
    }
    Some(false)
}

fn count_hdmi(paths: &[DISPLAYCONFIG_PATH_INFO]) -> u32 {
    let mut seen: Vec<(u32, i32, u32)> = vec![];
    for target in paths.iter().map(|p| &p.targetInfo) {
        let id = (
            target.adapterId.LowPart,
            target.adapterId.HighPart,
            target.id,
        );
        if target.targetAvailable.as_bool()
            && target.outputTechnology == DISPLAYCONFIG_OUTPUT_TECHNOLOGY_HDMI
            && !seen.contains(&id)
        {
            seen.push(id);
        }
    }
    seen.len() as u32
}
/// Connected, not active: "PC screen only" and back is no plug.
pub fn hdmi_screens() -> Option<u32> {
    let (mut paths, mut modes) = (vec![], vec![]);
    // A screen may come between the two calls: ask again.
    for _ in 0..3 {
        let (mut p, mut m) = (0, 0);
        // SAFETY: both calls get the lengths of the arrays they fill.
        let result = unsafe {
            GetDisplayConfigBufferSizes(QDC_ALL_PATHS, &mut p, &mut m)
                .ok()
                .ok()?;
            paths.resize(p as usize, DISPLAYCONFIG_PATH_INFO::default());
            modes.resize(m as usize, DISPLAYCONFIG_MODE_INFO::default());
            QueryDisplayConfig(
                QDC_ALL_PATHS,
                &mut p,
                paths.as_mut_ptr(),
                &mut m,
                modes.as_mut_ptr(),
                None,
            )
        };
        if result.is_ok() {
            return Some(count_hdmi(&paths[..p as usize]));
        }
        if result != ERROR_INSUFFICIENT_BUFFER {
            return None;
        }
    }
    None
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Plug {
    Barrel,
    UsbC,
    Hdmi,
    Headphones,
}
impl Plug {
    pub fn title(self) -> &'static str {
        match self {
            Self::Barrel => "Charger · left",
            // Either side: no socket is claimed.
            Self::UsbC => "USB-C charger",
            Self::Hdmi => "HDMI · left",
            Self::Headphones => "Headphones · left",
        }
    }
    /// The lit socket of the left side, counted from the back (`glass_ui::laptop_side`).
    pub fn socket(self) -> Option<usize> {
        match self {
            Self::Barrel => Some(0),
            Self::Hdmi => Some(1),
            Self::Headphones => Some(4),
            Self::UsbC => None,
        }
    }
}
/// Turns readings into "just plugged in". Times are any steady milliseconds.
#[derive(Clone, Debug, Default)]
pub struct Plugs {
    last: Ports,
    /// The charger came at this time and its kind is not known yet.
    unknown: Option<u64>,
    fell: Option<u64>,
}
impl Plugs {
    /// The firmware may need this long after a power change (G-Helper waits as long).
    const KIND_MS: u64 = 2000;
    /// A screen that leaves and is back this soon was not unplugged.
    const BOUNCE_MS: u64 = 5000;

    pub fn update(&mut self, now: u64, seen: Ports) -> Option<Plug> {
        let rose = |was: Option<bool>, is| was == Some(false) && is == Some(true);
        if rose(self.last.ac, seen.ac) {
            self.unknown = Some(now);
        } else if seen.ac == Some(false) {
            self.unknown = None;
        }
        let mut plug = None;
        if let Some(since) = self.unknown {
            plug = seen
                .usb_c
                .map(|usb| if usb { Plug::UsbC } else { Plug::Barrel });
            // Still unknown after the one retry: say nothing.
            if plug.is_some() || now >= since + Self::KIND_MS {
                self.unknown = None;
            }
        }
        if let (Some(was), Some(is)) = (self.last.hdmi, seen.hdmi) {
            let bounced = self.fell.is_some_and(|t| now < t + Self::BOUNCE_MS);
            if is > was && !bounced {
                plug = plug.or(Some(Plug::Hdmi));
            } else if is < was {
                self.fell = Some(now);
            }
        }
        if rose(self.last.jack, seen.jack) {
            plug = plug.or(Some(Plug::Headphones));
        }
        self.keep(seen);
        plug
    }
    /// Take the state as it is, without a card: after a game, a sleep or the screen coming back.
    pub fn rebase(&mut self, seen: Ports) {
        (self.unknown, self.fell) = (None, None);
        self.keep(seen);
    }
    /// When to read once more although nothing changed.
    pub fn retry_at(&self) -> Option<u64> {
        self.unknown.map(|t| t + Self::KIND_MS)
    }
    /// A failed read keeps what was known: it is not an unplug.
    fn keep(&mut self, seen: Ports) {
        self.last = Ports {
            ac: seen.ac.or(self.last.ac),
            usb_c: seen.usb_c,
            jack: seen.jack.or(self.last.jack),
            hdmi: seen.hdmi.or(self.last.hdmi),
        };
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    const OFF: Ports = Ports {
        ac: Some(false),
        usb_c: None,
        jack: Some(false),
        hdmi: Some(0),
    };
    const ON: Ports = Ports {
        ac: Some(true),
        ..OFF
    };

    #[test]
    fn a_start_or_a_failed_read_is_no_plug() {
        let all = Ports {
            ac: Some(true),
            usb_c: Some(false),
            jack: Some(true),
            hdmi: Some(1),
        };
        let mut p = Plugs::default();
        assert_eq!(p.update(0, Ports::default()), None);
        assert_eq!(p.update(1, all), None, "restarted while plugged in");
        assert_eq!(p.update(2, Ports::default()), None);
        assert_eq!(p.update(3, all), None, "one failed read");
    }
    #[test]
    fn the_charger_kind_may_come_late() {
        let barrel = Ports {
            usb_c: Some(false),
            ..ON
        };
        let usb = Ports {
            usb_c: Some(true),
            ..ON
        };
        let mut p = Plugs::default();
        p.update(0, OFF);
        assert_eq!(p.update(100, barrel), Some(Plug::Barrel));
        assert_eq!(p.update(200, barrel), None, "once");
        p.update(300, OFF);
        assert_eq!((p.update(1000, ON), p.retry_at()), (None, Some(3000)));
        assert_eq!(p.update(3000, usb), Some(Plug::UsbC));
        p.update(4000, OFF);
        p.update(5000, ON);
        assert_eq!((p.update(7000, ON), p.retry_at()), (None, None), "gives up");
        assert_eq!(p.update(9000, barrel), None);
        assert_eq!(Plug::UsbC.socket(), None);
    }
    #[test]
    fn hdmi_and_headphones() {
        let hdmi = |n| Ports {
            hdmi: Some(n),
            ..OFF
        };
        let mut p = Plugs::default();
        p.update(0, OFF);
        assert_eq!(p.update(1, hdmi(1)), Some(Plug::Hdmi));
        p.update(1000, OFF);
        assert_eq!(p.update(3000, hdmi(1)), None, "back within 5 s");
        p.update(4000, OFF);
        assert_eq!(p.update(9000, hdmi(1)), Some(Plug::Hdmi));
        p.rebase(hdmi(2));
        assert_eq!(p.update(9001, hdmi(2)), None, "came during a game");
        let jack = Ports {
            jack: Some(true),
            ..hdmi(2)
        };
        assert_eq!(p.update(9100, jack), Some(Plug::Headphones));
    }
    #[test]
    fn values_are_decoded() {
        assert_eq!(charger(0), None);
        assert_eq!(charger(65536), None);
        assert_eq!(charger(65536 + 1), Some(false), "barrel");
        assert_eq!(charger(65536 + 2), Some(true), "USB-C");
        assert_eq!(charger(65536 + 3), Some(false), "both");
        let (speakers, phones, headset) = (Some(1), Some(3), Some(5));
        assert!(wired(phones, "HDAUDIO") && wired(headset, "hdaudio"));
        assert!(!wired(phones, "BTHENUM") && !wired(phones, "USB") && !wired(phones, ""));
        assert!(!wired(speakers, "HDAUDIO") && !wired(None, "HDAUDIO"));
        let path = |id, on: bool, kind| {
            let mut p = DISPLAYCONFIG_PATH_INFO::default();
            (p.targetInfo.id, p.targetInfo.targetAvailable) = (id, on.into());
            p.targetInfo.outputTechnology = kind;
            p
        };
        let (hdmi, inner) = (
            DISPLAYCONFIG_OUTPUT_TECHNOLOGY_HDMI,
            DISPLAYCONFIG_OUTPUT_TECHNOLOGY_INTERNAL,
        );
        let paths = [
            path(1, true, hdmi),
            path(1, true, hdmi),
            path(2, false, hdmi),
            path(3, true, inner),
        ];
        assert_eq!(count_hdmi(&paths), 1);
    }
}
