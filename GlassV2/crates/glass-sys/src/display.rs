//! Control Center's Display page: the built-in screen's refresh rate, HDR, scale, and night
//! light's warmth. All four are about one screen. Blocks: run it on the system worker.
//! Scale and the HDR and warmth records are formats Microsoft does not document for apps; a
//! Windows update may break them, and then the row hides or says so.
use windows::{
    Win32::{
        Devices::Display::*,
        Foundation::{E_INVALIDARG, E_NOTIMPL, LPARAM, LUID, POINT, RECT},
        Graphics::Gdi::*,
        UI::HiDpi::{
            DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, GetDpiForMonitor, MDT_EFFECTIVE_DPI,
            SetThreadDpiAwarenessContext,
        },
    },
    core::{BOOL, PCWSTR, Result},
};

#[derive(Clone, Default, PartialEq, Eq, Debug)]
pub struct Display {
    /// The rate now, and the rates this resolution offers, ascending.
    pub hz: u32,
    pub rates: Vec<u32>,
    /// None: the screen has no HDR.
    pub hdr: Option<Hdr>,
    pub scale: Option<Scale>,
    /// Night light's warmth, 0 (6500 K) to 100 (1200 K); None: never set in Windows.
    pub warmth: Option<u8>,
    /// Who may change the rate by itself.
    pub auto: Auto,
}
#[derive(Clone, Copy, Default, PartialEq, Eq, Debug)]
pub struct Hdr {
    pub wanted: bool,
    pub active: bool,
}
#[derive(Clone, Default, PartialEq, Eq, Debug)]
pub struct Scale {
    pub now: u16,
    /// The one Windows recommends.
    pub best: u16,
    /// Four at most, around `now`.
    pub choices: Vec<u16>,
}
#[derive(Clone, Copy, Default, PartialEq, Eq, Debug)]
pub enum Auto {
    #[default]
    No,
    GHelper,
    ModePicker,
}
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Change {
    Rate(u32),
    Hdr(bool),
    Scale(u16),
    Warmth(u8),
}
/// Windows' scale steps.
pub const SCALES: [u16; 12] = [100, 125, 150, 175, 200, 225, 250, 300, 350, 400, 450, 500];

impl Change {
    /// Only what a page could have asked for.
    pub fn valid(&self) -> bool {
        match *self {
            Self::Rate(hz) => (20..=1000).contains(&hz),
            Self::Hdr(_) => true,
            Self::Scale(percent) => SCALES.contains(&percent),
            Self::Warmth(percent) => percent <= 100,
        }
    }
}

// The HDR records of Windows 11 (wingdi.h) and the scale records; none is in windows-rs.
#[repr(C)]
struct HdrInfo {
    header: DISPLAYCONFIG_DEVICE_INFO_HEADER,
    value: u32,
    encoding: i32,
    bits: u32,
    mode: i32,
}
#[repr(C)]
struct HdrSet {
    header: DISPLAYCONFIG_DEVICE_INFO_HEADER,
    value: u32,
}
#[repr(C)]
struct ScaleInfo {
    header: DISPLAYCONFIG_DEVICE_INFO_HEADER,
    /// Steps from the recommended value.
    min: i32,
    current: i32,
    max: i32,
}
#[repr(C)]
struct ScaleSet {
    header: DISPLAYCONFIG_DEVICE_INFO_HEADER,
    step: i32,
}
fn header<T>(kind: i32, adapter: LUID, id: u32) -> DISPLAYCONFIG_DEVICE_INFO_HEADER {
    DISPLAYCONFIG_DEVICE_INFO_HEADER {
        r#type: DISPLAYCONFIG_DEVICE_INFO_TYPE(kind),
        size: size_of::<T>() as u32,
        adapterId: adapter,
        id,
    }
}

/// The screen the four settings are about.
struct Target {
    adapter: LUID,
    source: u32,
    id: u32,
    /// Its GDI name (`\\.\DISPLAY1`), NUL-ended.
    name: [u16; 32],
}
fn gdi_name(adapter: LUID, source: u32) -> Option<[u16; 32]> {
    let mut info = DISPLAYCONFIG_SOURCE_DEVICE_NAME {
        header: header::<DISPLAYCONFIG_SOURCE_DEVICE_NAME>(
            DISPLAYCONFIG_DEVICE_INFO_GET_SOURCE_NAME.0,
            adapter,
            source,
        ),
        ..Default::default()
    };
    // SAFETY: a sized record with its own header.
    (unsafe { DisplayConfigGetDeviceInfo(&mut info.header) } == 0).then_some(info.viewGdiDeviceName)
}
fn monitor_name(monitor: HMONITOR) -> Option<[u16; 32]> {
    let mut info = MONITORINFOEXW::default();
    info.monitorInfo.cbSize = size_of::<MONITORINFOEXW>() as u32;
    // SAFETY: a sized record; the extended form is told by its size.
    unsafe { GetMonitorInfoW(monitor, (&raw mut info).cast()) }
        .as_bool()
        .then_some(info.szDevice)
}
/// The built-in screen; with the lid screen off, the primary one.
fn target() -> Option<Target> {
    let (mut paths, mut modes) = (0, 0);
    // SAFETY: two local counters, then buffers of those sizes; a change in between is an error.
    unsafe {
        GetDisplayConfigBufferSizes(QDC_ONLY_ACTIVE_PATHS, &mut paths, &mut modes)
            .ok()
            .ok()?;
    }
    let mut path = vec![DISPLAYCONFIG_PATH_INFO::default(); paths as usize];
    let mut mode = vec![DISPLAYCONFIG_MODE_INFO::default(); modes as usize];
    // SAFETY: as above.
    unsafe {
        QueryDisplayConfig(
            QDC_ONLY_ACTIVE_PATHS,
            &mut paths,
            path.as_mut_ptr(),
            &mut modes,
            mode.as_mut_ptr(),
            None,
        )
        .ok()
        .ok()?;
    }
    path.truncate(paths as usize);
    let internal = path.iter().find(|p| {
        matches!(
            p.targetInfo.outputTechnology,
            DISPLAYCONFIG_OUTPUT_TECHNOLOGY_INTERNAL
                | DISPLAYCONFIG_OUTPUT_TECHNOLOGY_DISPLAYPORT_EMBEDDED
        )
    });
    let primary = || {
        // SAFETY: a read-only monitor lookup.
        let at = unsafe { MonitorFromPoint(POINT::default(), MONITOR_DEFAULTTOPRIMARY) };
        let name = monitor_name(at)?;
        path.iter()
            .find(|p| gdi_name(p.sourceInfo.adapterId, p.sourceInfo.id).is_some_and(|n| n == name))
    };
    let chosen = internal.or_else(primary)?;
    Some(Target {
        adapter: chosen.targetInfo.adapterId,
        source: chosen.sourceInfo.id,
        id: chosen.targetInfo.id,
        name: gdi_name(chosen.sourceInfo.adapterId, chosen.sourceInfo.id)?,
    })
}

fn current_mode(t: &Target) -> Option<DEVMODEW> {
    let mut mode = DEVMODEW {
        dmSize: size_of::<DEVMODEW>() as u16,
        ..Default::default()
    };
    // SAFETY: a NUL-ended name and a sized record.
    unsafe {
        EnumDisplaySettingsW(PCWSTR(t.name.as_ptr()), ENUM_CURRENT_SETTINGS, &mut mode).as_bool()
    }
    .then_some(mode)
}
/// (width, height, colour depth, rate).
type Mode = (u32, u32, u32, u32);
fn mode_of(m: &DEVMODEW) -> Mode {
    (
        m.dmPelsWidth,
        m.dmPelsHeight,
        m.dmBitsPerPel,
        m.dmDisplayFrequency,
    )
}
/// The rates the current resolution and depth offer.
fn rates(all: impl Iterator<Item = Mode>, now: Mode) -> Vec<u32> {
    let mut out: Vec<u32> = all
        .filter(|m| (m.0, m.1, m.2) == (now.0, now.1, now.2) && m.3 > 1)
        .map(|m| m.3)
        .collect();
    out.sort_unstable();
    out.dedup();
    out
}
fn all_rates(t: &Target, now: Mode) -> Vec<u32> {
    let modes = (0..2000).map_while(|i| {
        let mut mode = DEVMODEW {
            dmSize: size_of::<DEVMODEW>() as u16,
            ..Default::default()
        };
        // SAFETY: as above.
        unsafe {
            EnumDisplaySettingsW(
                PCWSTR(t.name.as_ptr()),
                ENUM_DISPLAY_SETTINGS_MODE(i),
                &mut mode,
            )
            .as_bool()
        }
        .then(|| mode_of(&mode))
    });
    rates(modes, now)
}

/// HDR's (supported, the owner's switch, showing HDR now) from the record's numbers.
fn hdr_of(value: u32, mode: i32) -> Option<Hdr> {
    (value & (1 << 4) != 0).then_some(Hdr {
        wanted: value & (1 << 5) != 0,
        active: mode == 2,
    })
}
fn hdr(t: &Target) -> Option<Hdr> {
    let mut info = HdrInfo {
        header: header::<HdrInfo>(15, t.adapter, t.id),
        value: 0,
        encoding: 0,
        bits: 0,
        mode: 0,
    };
    // SAFETY: the record's header carries its own size.
    if unsafe { DisplayConfigGetDeviceInfo(&mut info.header) } != 0 {
        return None;
    }
    hdr_of(info.value, info.mode)
}

/// The scale rows from Windows' steps (`min`, `max` from the recommended one) and the percent
/// the screen has now. None when they do not fit the table: a wrong guess is never offered.
/// Only 125 to 250 % is offered, so no choice can make the screen unusable.
fn scale_of(min: i32, max: i32, now: u16) -> Option<Scale> {
    let best = usize::try_from(-min).ok()?;
    let top = best.checked_add(usize::try_from(max).ok()?)?;
    let at = SCALES.iter().position(|&s| s == now)?;
    if best >= SCALES.len() || at > top {
        return None;
    }
    let allowed: Vec<u16> = SCALES
        .iter()
        .enumerate()
        .filter(|&(i, &s)| i <= top && (125..=250).contains(&s))
        .map(|(_, &s)| s)
        .collect();
    let here = allowed
        .iter()
        .position(|&s| s >= now)
        .unwrap_or(allowed.len());
    let first = here.saturating_sub(2).min(allowed.len().saturating_sub(4));
    Some(Scale {
        now,
        best: SCALES[best],
        choices: allowed.iter().skip(first).take(4).copied().collect(),
    })
}
fn scale_steps(t: &Target) -> Option<(i32, i32)> {
    let mut info = ScaleInfo {
        header: header::<ScaleInfo>(-3, t.adapter, t.source),
        min: 0,
        current: 0,
        max: 0,
    };
    // SAFETY: as above.
    (unsafe { DisplayConfigGetDeviceInfo(&mut info.header) } == 0).then_some((info.min, info.max))
}
/// The percent the screen has now (Windows' own "current" step can be wrong).
fn percent_now(t: &Target) -> Option<u16> {
    struct Find([u16; 32], Option<HMONITOR>);
    unsafe extern "system" fn each(m: HMONITOR, _: HDC, _: *mut RECT, data: LPARAM) -> BOOL {
        // SAFETY: the caller's `Find`, alive during the enumeration.
        let find = unsafe { &mut *(data.0 as *mut Find) };
        if monitor_name(m) == Some(find.0) {
            find.1 = Some(m);
            return false.into();
        }
        true.into()
    }
    let mut find = Find(t.name, None);
    // SAFETY: a plain callback on a local value.
    let _ =
        unsafe { EnumDisplayMonitors(None, None, Some(each), LPARAM((&raw mut find) as isize)) };
    let monitor = find.1?;
    let (mut x, mut y) = (0, 0);
    // A thread that is not DPI aware is told 96 for every screen.
    // SAFETY: this thread's own awareness, put back at once; a monitor just listed and two
    // local outputs.
    let read = unsafe {
        let was = SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        let read = GetDpiForMonitor(monitor, MDT_EFFECTIVE_DPI, &mut x, &mut y);
        SetThreadDpiAwarenessContext(was);
        read
    };
    read.ok()?;
    u16::try_from((x * 100 + 48) / 96).ok()
}

/// G-Helper's "change the screen with the charger", or ModePicker's "rate by itself".
fn auto_of(ghelper: Option<&str>, modepicker: Option<&str>) -> Auto {
    let on = ghelper
        .and_then(|t| serde_json::from_str::<serde_json::Value>(t).ok())
        .is_some_and(|v| {
            matches!(&v["screen_auto"], serde_json::Value::Number(n) if n.as_i64() == Some(1))
                || v["screen_auto"].as_str() == Some("1")
        });
    if on {
        return Auto::GHelper;
    }
    let own = modepicker.is_some_and(|t| {
        t.lines()
            .filter_map(|l| l.split_once('='))
            .any(|(k, v)| k.trim() == "autohz" && matches!(v.trim(), "1" | "true" | "True" | "on"))
    });
    if own { Auto::ModePicker } else { Auto::No }
}
fn auto() -> Auto {
    let read = |root: &str, file: &str| {
        let path = std::path::PathBuf::from(std::env::var_os(root)?).join(file);
        std::fs::read_to_string(path).ok()
    };
    auto_of(
        read("APPDATA", r"GHelper\config.json").as_deref(),
        read("LOCALAPPDATA", r"GlassV2\ModePicker\extras.txt").as_deref(),
    )
}

/// The page's values now; None when Windows would not say which screen or rate.
pub fn read() -> Option<Display> {
    let t = target()?;
    let now = mode_of(&current_mode(&t)?);
    Some(Display {
        hz: now.3,
        rates: all_rates(&t, now),
        hdr: hdr(&t),
        scale: scale_steps(&t).and_then(|(min, max)| scale_of(min, max, percent_now(&t)?)),
        warmth: crate::controls::system::warmth(),
        auto: auto(),
    })
}

/// Makes one change. `check` is asked right before each write (the permit of the command).
pub(crate) fn set(change: Change, check: &dyn Fn() -> Result<()>) -> Result<()> {
    if !change.valid() {
        return Err(E_INVALIDARG.into());
    }
    // Tests never change the screen.
    if cfg!(test) {
        return Err(E_NOTIMPL.into());
    }
    if let Change::Warmth(percent) = change {
        return crate::controls::system::set_warmth(percent, check);
    }
    let t = target().ok_or(E_NOTIMPL)?;
    let ok = |status: i32| {
        if status == 0 {
            Ok(())
        } else {
            Err(windows::core::Error::from(
                windows::Win32::Foundation::WIN32_ERROR(status as u32),
            ))
        }
    };
    match change {
        Change::Rate(hz) => {
            let mut mode = current_mode(&t).ok_or(E_NOTIMPL)?;
            let now = mode_of(&mode);
            if !all_rates(&t, now).contains(&hz) {
                return Err(E_INVALIDARG.into());
            }
            if now.3 == hz {
                return Ok(());
            }
            mode.dmDisplayFrequency = hz;
            mode.dmFields = DM_DISPLAYFREQUENCY;
            for flags in [CDS_TEST, CDS_UPDATEREGISTRY] {
                check()?;
                // SAFETY: a NUL-ended name and the screen's own mode with one field changed.
                let done = unsafe {
                    ChangeDisplaySettingsExW(
                        PCWSTR(t.name.as_ptr()),
                        Some(&mode),
                        None,
                        flags,
                        None,
                    )
                };
                if done != DISP_CHANGE_SUCCESSFUL {
                    return Err(E_NOTIMPL.into());
                }
            }
            Ok(())
        }
        Change::Hdr(on) => {
            if hdr(&t).ok_or(E_NOTIMPL)?.wanted == on {
                return Ok(());
            }
            let packet = HdrSet {
                header: header::<HdrSet>(16, t.adapter, t.id),
                value: u32::from(on),
            };
            check()?;
            // SAFETY: the record's header carries its own size.
            ok(unsafe { DisplayConfigSetDeviceInfo(&packet.header) })?;
            (hdr(&t).is_some_and(|h| h.wanted == on))
                .then_some(())
                .ok_or(E_NOTIMPL.into())
        }
        Change::Scale(percent) => {
            let (min, max) = scale_steps(&t).ok_or(E_NOTIMPL)?;
            let step = scale_step(min, max, percent).ok_or(E_INVALIDARG)?;
            let packet = ScaleSet {
                header: header::<ScaleSet>(-4, t.adapter, t.source),
                step,
            };
            check()?;
            // SAFETY: as above.
            ok(unsafe { DisplayConfigSetDeviceInfo(&packet.header) })
        }
        Change::Warmth(_) => Ok(()),
    }
}
/// The step from the recommended scale that means `percent`, if Windows allows it here.
fn scale_step(min: i32, max: i32, percent: u16) -> Option<i32> {
    let at = i32::try_from(SCALES.iter().position(|&s| s == percent)?).ok()?;
    let step = at.checked_add(min)?;
    (min..=max).contains(&step).then_some(step)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn rates_keep_only_this_resolution() {
        let all = [
            (2880, 1800, 32, 120),
            (2880, 1800, 32, 60),
            (1920, 1200, 32, 165),
            (2880, 1800, 16, 90),
            (2880, 1800, 32, 60),
        ];
        assert_eq!(rates(all.into_iter(), (2880, 1800, 32, 120)), [60, 120]);
    }
    #[test]
    fn scale_steps_map_to_percent() {
        let s = scale_of(-4, 5, 200).expect("fits");
        assert_eq!((s.now, s.best), (200, 200));
        assert_eq!(s.choices, [150, 175, 200, 225]);
        assert_eq!(
            scale_of(-4, 0, 200).expect("top").choices,
            [125, 150, 175, 200]
        );
        assert_eq!(
            scale_of(-4, 5, 100).expect("low").choices,
            [125, 150, 175, 200]
        );
        assert_eq!(scale_of(-4, 5, 190), None, "not a step");
        assert_eq!(scale_of(-1, 1, 200), None, "beyond Windows' own top");
        assert_eq!(scale_of(4, 1, 200), None);
        assert_eq!(scale_step(-4, 5, 200), Some(0));
        assert_eq!(scale_step(-4, 5, 150), Some(-2));
        assert_eq!(scale_step(-4, 0, 250), None);
        assert_eq!(scale_step(-4, 5, 110), None);
    }
    #[test]
    fn the_packets_have_windows_sizes() {
        assert_eq!(size_of::<DISPLAYCONFIG_DEVICE_INFO_HEADER>(), 20);
        assert_eq!((size_of::<HdrInfo>(), size_of::<HdrSet>()), (36, 24));
        assert_eq!((size_of::<ScaleInfo>(), size_of::<ScaleSet>()), (32, 24));
        assert_eq!(hdr_of(0, 0), None, "no HDR: the row hides");
        let hdr = |value, mode| hdr_of(value, mode).expect("hdr");
        assert!(!hdr(0x10, 0).wanted);
        assert_eq!(
            hdr(0x30, 0),
            Hdr {
                wanted: true,
                active: false
            }
        );
        assert!(hdr(0x30, 2).active);
    }
    #[test]
    fn who_may_change_the_rate_and_only_sane_changes() {
        assert_eq!(
            auto_of(Some(r#"{"screen_auto":1}"#), Some("autohz=1")),
            Auto::GHelper
        );
        assert_eq!(
            auto_of(Some(r#"{"screen_auto":0}"#), Some("a=1\nautohz=1")),
            Auto::ModePicker
        );
        assert_eq!(auto_of(None, Some("autohz=0")), Auto::No);
        assert!(Change::Rate(60).valid() && !Change::Rate(5).valid());
        assert!(Change::Scale(175).valid() && !Change::Scale(180).valid());
        assert!(!Change::Warmth(101).valid());
        for change in [Change::Rate(60), Change::Hdr(true), Change::Warmth(5)] {
            assert!(set(change, &|| Ok(())).is_err(), "a test never writes");
        }
    }
    /// Read only: whatever this PC answers must be coherent.
    #[test]
    fn a_read_of_the_real_screen_is_coherent() {
        let _com = crate::status::Worker::new();
        let Some(d) = read() else {
            return;
        };
        assert!(d.rates.contains(&d.hz), "{d:?}");
        assert!(d.warmth.is_none_or(|w| w <= 100));
        if let Some(s) = &d.scale {
            assert!(s.choices.len() <= 4 && SCALES.contains(&s.best));
        }
        println!("{d:?}");
    }
}
