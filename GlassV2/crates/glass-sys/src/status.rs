//! Run blocking COM/WinRT calls on initialized workers, never in paint or input.
use windows::{
    Devices::Radios::*,
    Media::Control::*,
    Networking::Connectivity::*,
    UI::Notifications::{Management::*, *},
    Win32::{
        Devices::Display::*,
        Foundation::*,
        Graphics::Gdi::*,
        Media::Audio::{Endpoints::*, *},
        Storage::FileSystem::*,
        System::{Com::*, IO::*, Power::*},
    },
    core::{Interface, Result, w},
};
#[derive(Clone)]
pub struct Power {
    pub present: Option<bool>,
    pub charging: Option<bool>,
    pub percent: Option<u8>,
    pub ac: Option<bool>,
    pub saver: bool,
    pub remaining_seconds: Option<u32>,
}
fn power_fields(p: SYSTEM_POWER_STATUS) -> Power {
    Power {
        present: (p.BatteryFlag != 255).then_some(p.BatteryFlag & 128 == 0),
        charging: (p.BatteryFlag != 255 && p.BatteryFlag & 128 == 0)
            .then_some(p.BatteryFlag & 8 != 0),
        percent: (p.BatteryLifePercent <= 100).then_some(p.BatteryLifePercent),
        ac: match p.ACLineStatus {
            0 => Some(false),
            1 => Some(true),
            _ => None,
        },
        saver: p.SystemStatusFlag != 0,
        remaining_seconds: (p.BatteryLifeTime != u32::MAX).then_some(p.BatteryLifeTime),
    }
}
pub fn power() -> Result<Power> {
    let mut p = SYSTEM_POWER_STATUS::default();
    // SAFETY: stack output is the native power status structure.
    unsafe {
        GetSystemPowerStatus(&mut p)?;
    }
    Ok(power_fields(p))
}
/// The battery as the firmware reports it (no admin needed).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Cell {
    pub percent: Option<u8>,
    pub ac: Option<bool>,
    pub charging: bool,
    /// Into the battery (negative: out of it). None until Windows knows.
    pub rate_mw: Option<i32>,
    pub now_mwh: u32,
    pub full_mwh: u32,
}
fn cell_from(s: SYSTEM_BATTERY_STATE, power: Option<&Power>) -> Option<Cell> {
    (s.BatteryPresent && s.MaxCapacity > 0).then(|| Cell {
        percent: power.and_then(|p| p.percent),
        ac: power.and_then(|p| p.ac),
        charging: s.Charging,
        rate_mw: (s.Rate != 0x8000_0000).then_some(s.Rate as i32),
        now_mwh: s.RemainingCapacity,
        full_mwh: s.MaxCapacity,
    })
}
/// None without a battery.
pub fn cell() -> Option<Cell> {
    let mut s = SYSTEM_BATTERY_STATE::default();
    // SAFETY: the output buffer is the documented structure for SystemBatteryState.
    let read = unsafe {
        CallNtPowerInformation(
            SystemBatteryState,
            None,
            0,
            Some((&raw mut s).cast()),
            size_of::<SYSTEM_BATTERY_STATE>() as u32,
        )
    };
    read.is_ok()
        .then(|| cell_from(s, power().ok().as_ref()))
        .flatten()
}
/// "1h 05m", or "7m".
pub fn duration(minutes: f64) -> String {
    let m = minutes as i64;
    if m >= 60 {
        format!("{}h {:02}m", m / 60, m % 60)
    } else {
        format!("{m}m")
    }
}
/// Time until the charge limit is reached; None when unknown or already there.
pub fn charge_eta(full_mwh: f64, now_mwh: f64, limit: i32, rate_mw: f64) -> Option<String> {
    let to_go = full_mwh * f64::from(limit) / 100.0 - now_mwh;
    (to_go > 0.0 && rate_mw > 0.0).then(|| duration(to_go / rate_mw * 60.0))
}
#[test]
fn the_battery_record_and_the_time_to_the_limit() {
    let mut raw = SYSTEM_BATTERY_STATE {
        BatteryPresent: true,
        Charging: true,
        MaxCapacity: 70_000,
        RemainingCapacity: 35_000,
        Rate: 42_000,
        ..Default::default()
    };
    let cell = cell_from(raw, None).expect("a battery");
    assert_eq!(
        (cell.rate_mw, cell.now_mwh, cell.full_mwh),
        (Some(42_000), 35_000, 70_000)
    );
    raw.Rate = 0x8000_0000;
    assert_eq!(cell_from(raw, None).and_then(|c| c.rate_mw), None);
    raw.Rate = (-9_000i32) as u32;
    assert_eq!(cell_from(raw, None).and_then(|c| c.rate_mw), Some(-9_000));
    raw.BatteryPresent = false;
    assert!(cell_from(raw, None).is_none());
    assert_eq!(
        charge_eta(70000.0, 35000.0, 80, 42000.0).as_deref(),
        Some("30m")
    );
    assert_eq!(
        charge_eta(70000.0, 7000.0, 80, 42000.0).as_deref(),
        Some("1h 10m")
    );
    assert_eq!(charge_eta(70000.0, 57000.0, 80, 42000.0), None);
    assert_eq!(charge_eta(70000.0, 35000.0, 60, 0.0), None);
    let _ = cell_from(Default::default(), None);
}
#[derive(Clone)]
pub struct Wireless {
    pub wlan: bool,
    pub internet: bool,
    pub bars: Option<u8>,
}
pub(crate) fn optional<T>(r: Result<T>) -> Result<Option<T>> {
    match r {
        Ok(v) => Ok(Some(v)),
        Err(e) if e.code().0 == 0 => Ok(None),
        Err(e) => Err(e),
    }
}
/// The default internet route may be Ethernet, or absent on a captive Wi-Fi network.
pub(crate) fn connected_wifi() -> Result<Option<Wireless>> {
    let profiles = NetworkInformation::GetConnectionProfiles()?;
    let mut local = None;
    for i in 0..profiles.Size()? {
        let p = profiles.GetAt(i)?;
        if !p.IsWlanConnectionProfile()? {
            continue;
        }
        let level = p.GetNetworkConnectivityLevel()?;
        if level == NetworkConnectivityLevel::None {
            continue;
        }
        let link = Wireless {
            wlan: true,
            internet: level == NetworkConnectivityLevel::InternetAccess,
            bars: p.GetSignalBars().and_then(|b| b.Value()).ok(),
        };
        if link.internet {
            return Ok(Some(link));
        }
        local = Some(link);
    }
    Ok(local)
}
pub fn wireless() -> Result<Option<Wireless>> {
    let Some(profile) = optional(NetworkInformation::GetInternetConnectionProfile())? else {
        return Ok(None);
    };
    Ok(Some(Wireless {
        wlan: profile.IsWlanConnectionProfile()?,
        internet: profile.GetNetworkConnectivityLevel()?
            == NetworkConnectivityLevel::InternetAccess,
        bars: profile.GetSignalBars().and_then(|b| b.Value()).ok(),
    }))
}
pub fn radios() -> Result<Vec<(RadioKind, RadioState)>> {
    let items =
        crate::controls::within(Radio::GetRadiosAsync()?, std::time::Duration::from_secs(1))?;
    (0..items.Size()?)
        .map(|i| {
            let radio = items.GetAt(i)?;
            Ok((radio.Kind()?, radio.State()?))
        })
        .collect()
}
pub fn bluetooth() -> Result<Option<bool>> {
    Ok(radios()?
        .into_iter()
        .find(|p| p.0 == RadioKind::Bluetooth)
        .and_then(|(_, state)| match state {
            RadioState::On => Some(true),
            RadioState::Off | RadioState::Disabled => Some(false),
            _ => None,
        }))
}
pub fn media() -> Result<GlobalSystemMediaTransportControlsSessionManager> {
    crate::controls::within(
        GlobalSystemMediaTransportControlsSessionManager::RequestAsync()?,
        std::time::Duration::from_secs(1),
    )
}
/// The session the island, Control Center and media commands follow. Windows' "current"
/// session can stay on a paused app while another one plays (Spotify paused, a browser
/// playing): then the playing one wins. No session: the same empty error as GetCurrentSession.
pub fn session(
    m: &GlobalSystemMediaTransportControlsSessionManager,
) -> Result<GlobalSystemMediaTransportControlsSession> {
    let all = m.GetSessions().ok();
    let count = all.as_ref().map_or(0, |v| v.Size().unwrap_or(0));
    pick(
        m.GetCurrentSession(),
        (0..count).filter_map(|i| all.as_ref()?.GetAt(i).ok()),
        |s: &GlobalSystemMediaTransportControlsSession| {
            s.GetPlaybackInfo().and_then(|p| p.PlaybackStatus()).ok()
                == Some(GlobalSystemMediaTransportControlsSessionPlaybackStatus::Playing)
        },
    )
}
fn pick<T>(
    current: Result<T>,
    all: impl Iterator<Item = T>,
    playing: impl Fn(&T) -> bool,
) -> Result<T> {
    if current.as_ref().is_ok_and(&playing) {
        return current;
    }
    all.into_iter().find(|s| playing(s)).map_or(current, Ok)
}
#[test]
fn playing_session_beats_a_paused_current_one() {
    // (app, playing): Spotify is Windows' current session but paused, the browser plays.
    let sessions = [("spotify", false), ("browser", true)];
    let on = |s: &(&str, bool)| s.1;
    assert_eq!(
        pick(Ok(sessions[0]), sessions.into_iter(), on)
            .ok()
            .map(|s| s.0),
        Some("browser")
    );
    // A playing current session stays, even when another plays too.
    let both = [("spotify", true), ("browser", true)];
    assert_eq!(
        pick(Ok(both[0]), both.into_iter(), on).ok().map(|s| s.0),
        Some("spotify")
    );
    // Nothing plays: Windows' choice; no current session: the first playing one.
    let none = [("spotify", false), ("browser", false)];
    assert_eq!(
        pick(Ok(none[0]), none.into_iter(), on).ok().map(|s| s.0),
        Some("spotify")
    );
    let empty = Err(windows::core::Error::empty());
    assert_eq!(
        pick(empty, sessions.into_iter(), on).ok().map(|s| s.0),
        Some("browser")
    );
}
pub fn now_playing(
    session: &GlobalSystemMediaTransportControlsSession,
) -> Result<GlobalSystemMediaTransportControlsSessionMediaProperties> {
    crate::controls::within(
        session.TryGetMediaPropertiesAsync()?,
        std::time::Duration::from_millis(500),
    )
}
/// Do not request permission or read notification content during discovery.
pub fn listener() -> Result<Option<UserNotificationListener>> {
    let l = UserNotificationListener::Current()?;
    Ok((l.GetAccessStatus()? == UserNotificationListenerAccessStatus::Allowed).then_some(l))
}
pub fn toast_ids(l: &UserNotificationListener) -> Result<Vec<u32>> {
    let items = crate::controls::within(
        l.GetNotificationsAsync(NotificationKinds::Toast)?,
        std::time::Duration::from_secs(1),
    )?;
    (0..items.Size()?).map(|i| items.GetAt(i)?.Id()).collect()
}
pub struct Levels {
    pub device: IMMDevice,
    pub master: f32,
    pub muted: bool,
    pub apps: Vec<(u32, f32, bool)>,
}
fn endpoint() -> Result<(IMMDevice, IAudioEndpointVolume)> {
    // SAFETY: initialized COM worker with typed endpoint interfaces.
    unsafe {
        let e: IMMDeviceEnumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)?;
        let device = e.GetDefaultAudioEndpoint(eRender, eMultimedia)?;
        let output: IAudioEndpointVolume = device.Activate(CLSCTX_ALL, None)?;
        Ok((device, output))
    }
}
/// The default output's level (0 to 1) and mute, without the apps' own (a few ms).
pub fn master_volume() -> Result<(f32, bool)> {
    let (_device, output) = endpoint()?;
    // SAFETY: read the default endpoint only. No session enumeration.
    unsafe {
        Ok((
            output.GetMasterVolumeLevelScalar()?,
            output.GetMute()?.as_bool(),
        ))
    }
}
pub fn audio() -> Result<Levels> {
    // SAFETY: initialized COM worker. Typed interfaces manage their own references.
    unsafe {
        let (device, output) = endpoint()?;
        let manager: IAudioSessionManager2 = device.Activate(CLSCTX_ALL, None)?;
        let sessions = manager.GetSessionEnumerator()?;
        let mut apps = vec![];
        for i in 0..sessions.GetCount()? {
            let read = || -> Result<_> {
                let session = sessions.GetSession(i)?;
                let volume: ISimpleAudioVolume = session.cast()?;
                Ok((
                    session.cast::<IAudioSessionControl2>()?.GetProcessId()?,
                    volume.GetMasterVolume()?,
                    volume.GetMute()?.as_bool(),
                ))
            };
            if let Ok(app) = read() {
                apps.push(app)
            }
        }
        Ok(Levels {
            device,
            master: output.GetMasterVolumeLevelScalar()?,
            muted: output.GetMute()?.as_bool(),
            apps,
        })
    }
}
fn normalized(lo: u32, value: u32, hi: u32) -> Option<f32> {
    (lo < hi && (lo..=hi).contains(&value)).then(|| (value - lo) as f32 / (hi - lo) as f32)
}

pub fn panel_brightness() -> Result<Option<f32>> {
    use windows::{
        Win32::System::{Variant::VARIANT, Wmi::*},
        core::BSTR,
    };
    // SAFETY: local query on an initialized COM worker, one output object and an owned VARIANT.
    unsafe {
        let locator: IWbemLocator = CoCreateInstance(&WbemLocator, None, CLSCTX_INPROC_SERVER)?;
        let empty = BSTR::new();
        let services = locator.ConnectServer(
            &BSTR::from(r"ROOT\WMI"),
            &empty,
            &empty,
            &empty,
            0,
            &empty,
            None,
        )?;
        // Local WMI requires client impersonation. WINNT (10), AUTHZ_NONE (0).
        CoSetProxyBlanket(
            &services,
            10,
            0,
            None,
            RPC_C_AUTHN_LEVEL_CALL,
            RPC_C_IMP_LEVEL_IMPERSONATE,
            None,
            EOAC_NONE,
        )?;
        let rows = services.ExecQuery(
            &BSTR::from("WQL"),
            &BSTR::from("SELECT * FROM WmiMonitorBrightness WHERE Active = TRUE"),
            WBEM_FLAG_FORWARD_ONLY | WBEM_FLAG_RETURN_IMMEDIATELY,
            None,
        )?;
        let mut row = [None];
        let mut count = 0;
        rows.Next(2000, &mut row, &mut count).ok()?;
        let Some(item) = row[0].as_ref() else {
            return Ok(None);
        };
        let mut value = VARIANT::default();
        item.Get(w!("CurrentBrightness"), 0, &mut value, None, None)?;
        let raw = if value.Anonymous.Anonymous.vt == windows::Win32::System::Variant::VT_UI1 {
            u32::from(value.Anonymous.Anonymous.Anonymous.bVal)
        } else {
            u32::try_from(&value)?
        };
        Ok(normalized(0, raw, 100))
    }
}
pub fn brightness() -> Result<Option<f32>> {
    if let Ok(Some(value)) = panel_brightness() {
        return Ok(Some(value));
    }
    external_brightness()
}
pub fn external_brightness() -> Result<Option<f32>> {
    // SAFETY: count obtained for the same monitor. Always release physical handles after successful enumeration.
    unsafe {
        let m = MonitorFromPoint(POINT::default(), MONITOR_DEFAULTTOPRIMARY);
        let mut count = 0;
        GetNumberOfPhysicalMonitorsFromHMONITOR(m, &mut count)?;
        if !(1..=32).contains(&count) {
            return Ok(None);
        }
        let mut displays = vec![PHYSICAL_MONITOR::default(); count as usize];
        GetPhysicalMonitorsFromHMONITOR(m, &mut displays)?;
        let value = displays.iter().find_map(|d| {
            let (mut lo, mut current, mut hi) = (0, 0, 0);
            if GetMonitorBrightness(d.hPhysicalMonitor, &mut lo, &mut current, &mut hi) == 0 {
                return None;
            }
            normalized(lo, current, hi)
        });
        DestroyPhysicalMonitors(&displays)?;
        Ok(value)
    }
}
fn temperature(raw: u32) -> Option<u8> {
    raw.checked_sub(65536)
        .filter(|n| (1..125).contains(n))
        .map(|n| n as u8)
}
/// Only the V1 temperature query. No arbitrary device IDs or write requests.
pub fn cpu_temperature() -> Result<Option<u8>> {
    let request = [0x53545344u32, 8, 0x00120094, 0];
    let mut out = [0u32; 4];
    let mut size = 0;
    // SAFETY: fixed V1 status query, synchronous 16-byte buffers, close the handle even on failure.
    unsafe {
        let h = CreateFileW(
            w!(r"\\.\ATKACPI"),
            GENERIC_READ.0 | GENERIC_WRITE.0,
            FILE_SHARE_READ | FILE_SHARE_WRITE,
            None,
            OPEN_EXISTING,
            FILE_ATTRIBUTE_NORMAL,
            None,
        )?;
        let result = DeviceIoControl(
            h,
            0x0022240c,
            Some(request.as_ptr().cast()),
            16,
            Some(out.as_mut_ptr().cast()),
            16,
            Some(&mut size),
            None,
        );
        CloseHandle(h)?;
        result?;
    }
    Ok(if size >= 4 { temperature(out[0]) } else { None })
}
#[test]
fn invalid_hardware_values() {
    assert_eq!(normalized(0, 100, 100), Some(1.));
    assert_eq!(normalized(0, 101, 100), None);
    let p = power_fields(SYSTEM_POWER_STATUS {
        BatteryLifePercent: 255,
        ACLineStatus: 255,
        BatteryLifeTime: u32::MAX,
        ..Default::default()
    });
    assert!(p.percent.is_none() && p.ac.is_none() && p.remaining_seconds.is_none());
    assert_eq!(temperature(65536 + 124), Some(124));
    assert_eq!(temperature(65536 + 125), None);
    assert_eq!(temperature(0), None);
    assert_eq!(normalized(2, 3, 4), Some(0.5));
    assert_eq!(normalized(2, 3, 2), None);
}

#[test]
fn offline() {
    assert!(matches!(
        optional::<()>(Err(windows::core::Error::empty())),
        Ok(None)
    ));
    assert!(optional::<()>(Err(E_ACCESSDENIED.into())).is_err());
}

pub struct Worker(std::marker::PhantomData<std::rc::Rc<()>>);
impl Worker {
    pub fn new() -> Result<Self> {
        // SAFETY: initialize the current worker once and balance successful calls in Drop.
        unsafe {
            CoInitializeEx(None, COINIT_MULTITHREADED).ok()?;
        }
        Ok(Self(Default::default()))
    }
}
impl Drop for Worker {
    fn drop(&mut self) {
        // SAFETY: Worker is thread-bound and only exists after successful initialization.
        unsafe { CoUninitialize() }
    }
}

#[test]
fn charging_is_independent_of_ac() {
    for (flag, present, charging) in [
        (255, None, None),
        (128, Some(false), None),
        (8, Some(true), Some(true)),
        (1, Some(true), Some(false)),
    ] {
        let p = power_fields(SYSTEM_POWER_STATUS {
            BatteryFlag: flag,
            ACLineStatus: 1,
            ..Default::default()
        });
        assert_eq!((p.present, p.charging), (present, charging));
    }
}
