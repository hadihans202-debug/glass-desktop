//! Current Windows state for the panel. Never persist or log device and app names.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct Item {
    pub id: String,
    pub name: String,
    pub connected: bool,
    pub level: Option<u8>,
    /// Bluetooth: paired with this PC (else a nearby device that can be paired).
    pub paired: bool,
    /// Bluetooth: the device's kind as a Segoe glyph ('\0': the plain Bluetooth glyph).
    pub icon: char,
    /// Wi-Fi: what the network asks for ("WPA2-Personal", "Open"; V1 SecurityName).
    pub security: &'static str,
    /// Wi-Fi, the network in use: band, link rate and live speed (V1's card line).
    pub detail: String,
}
/// A Bluetooth device's glyph from its Windows category ("Input.Gaming.Gamepad",
/// "Communication.Headset.Bluetooth") or, without one, its name.
pub fn device_icon(text: &str) -> char {
    let t = text.to_lowercase();
    let has = |words: &[&str]| words.iter().any(|w| t.contains(w));
    if has(&["headset", "headphone", "earbud", "buds", "airpods"]) {
        '\u{e7f6}'
    } else if has(&["keyboard"]) {
        '\u{e765}'
    } else if has(&["mouse", "pointing", "trackpad"]) {
        '\u{e962}'
    } else if has(&["gamepad", "gaming", "controller"]) {
        '\u{e7fc}'
    } else if has(&["speaker", "audio", "soundbar"]) {
        '\u{e7f5}'
    } else if has(&["phone"]) {
        '\u{e8ea}'
    } else if has(&["computer", "laptop"]) {
        '\u{e7f8}'
    } else {
        '\0'
    }
}
#[test]
fn bluetooth_kinds() {
    for (text, glyph) in [
        ("Communication.Headset.Bluetooth WH-1000XM4", '\u{e7f6}'),
        ("Input.Gaming.Gamepad Xbox Wireless Controller", '\u{e7fc}'),
        ("Input.Keyboard", '\u{e765}'),
        ("Input.Mouse", '\u{e962}'),
        ("Gaming Mouse", '\u{e962}'),
        ("Galaxy Buds2", '\u{e7f6}'),
        ("Pixel phone", '\u{e8ea}'),
        ("Unknown thing", '\0'),
    ] {
        assert_eq!(device_icon(text), glyph, "{text}");
    }
}
#[derive(Clone, Default, PartialEq, Eq)]
pub struct App {
    pub icon: Option<crate::pilot_data::Image>,
    pub pid: u32,
    pub name: String,
    pub volume: u8,
    pub muted: bool,
}
#[derive(Clone, Default, PartialEq, Eq)]
pub struct Plan {
    pub id: u8,
    pub name: String,
    pub active: bool,
}
#[derive(Clone, Default, PartialEq, Eq)]
pub struct Snapshot {
    pub wifi: Option<bool>,
    pub bluetooth: Option<bool>,
    pub networks: Vec<Item>,
    pub devices: Vec<Item>,
    pub outputs: Vec<Item>,
    pub apps: Vec<App>,
    pub plans: Vec<Plan>,
    pub studio: [Option<bool>; 4],
    pub brightness: Option<u8>,
    pub volume: Option<u8>,
    pub muted: Option<bool>,
    pub mic_muted: Option<bool>,
    /// Location is off: Windows hides Wi-Fi names, so the list is empty for that reason.
    pub location_off: bool,
}
use crate::{desktop, status};
use windows::{
    Devices::{
        Bluetooth::{BluetoothConnectionStatus, BluetoothDevice, BluetoothLEDevice},
        Enumeration::DeviceInformation,
        Radios::{RadioKind, RadioState},
    },
    Security::Authorization::AppCapabilityAccess::{AppCapability, AppCapabilityAccessStatus},
    Win32::{
        Devices::FunctionDiscovery::PKEY_Device_FriendlyName,
        Foundation::*,
        Media::{
            Audio::{Endpoints::*, *},
            MediaFoundation::*,
        },
        NetworkManagement::WiFi::*,
        System::{
            Com::{StructuredStorage::*, *},
            Registry::*,
        },
    },
    core::{GUID, HSTRING, PWSTR, Result, w},
};

#[derive(Clone, Default, PartialEq, Eq)]
pub(crate) struct Targets {
    pub output: Option<String>,
    pub connected: Option<String>,
    pub mic: Option<String>,
    pub media: Option<(HSTRING, HSTRING)>,
    pub mode_names: [Option<String>; 2],
}
// The panel reader runs on one worker. Reuse logos across refreshes while bounding
// memory and checking the executable path in case Windows recycles a process ID.
type AudioLook = (Option<String>, Option<crate::pilot_data::Image>);
fn audio_look(pid: u32, path: &str) -> AudioLook {
    thread_local! {
        static CACHE: std::cell::RefCell<std::collections::HashMap<u32, (String, AudioLook)>> = Default::default();
    }
    if path.is_empty() {
        return (crate::app_names::of_process(pid), None);
    }
    CACHE.with_borrow_mut(|cache| {
        if let Some((exe, look)) = cache.get(&pid)
            && exe == path
        {
            return look.clone();
        }
        let look = crate::app_names::app_look(pid);
        if cache.len() >= 64 {
            cache.clear();
        }
        cache.insert(pid, (path.into(), look.clone()));
        look
    })
}
/// Sound sessions of one program share a row and its slider (V1 AppVolume): Discord has two
/// processes that play. Unknown (one we may not look into): only the process itself.
pub(crate) fn same_program(a: (u32, &str), b: (u32, &str)) -> bool {
    a.0 == b.0 || !a.1.is_empty() && a.1.eq_ignore_ascii_case(b.1)
}
/// What [`same_program`] compares: the package's app, else the exe.
pub(crate) fn program(pid: u32) -> String {
    crate::app_names::app_id(pid)
        .or_else(|| desktop::process_file(pid).ok())
        .unwrap_or_default()
}
#[test]
fn one_program_has_one_sound_row() {
    let app = (7, r"C:\x\app.exe");
    assert!(same_program(app, (8, r"c:\X\App.exe")) && same_program(app, (7, "")));
    assert!(!same_program(app, (8, r"C:\y\app.exe")));
    assert!(!same_program((7, ""), (8, "")), "two unknown ones");
    let source = include_str!("controls.rs");
    assert!(source.contains(concat!("panel_data::same_", "program(")));
}
pub(crate) fn read() -> (Snapshot, Targets) {
    let mut targets = Targets::default();
    let mut s = Snapshot::default();
    if let Ok(radios) = status::radios() {
        let enabled = |kind| {
            radios.iter().find(|r| r.0 == kind).and_then(|r| match r.1 {
                RadioState::On => Some(true),
                RadioState::Off | RadioState::Disabled => Some(false),
                _ => None,
            })
        };
        s.wifi = enabled(RadioKind::WiFi);
        s.bluetooth = enabled(RadioKind::Bluetooth);
    }
    if let Ok(levels) = status::audio() {
        targets.output = device_id(&levels.device).ok();
        s.volume = percent(levels.master);
        s.muted = Some(levels.muted);
        let mut programs: Vec<String> = Vec::new();
        for (pid, level, muted) in levels.apps {
            if s.apps.len() >= 64 {
                break;
            }
            let Some(volume) = percent(level) else {
                continue;
            };
            let program = program(pid);
            let mut listed = s.apps.iter().zip(&programs);
            if listed.any(|(a, p)| same_program((a.pid, p), (pid, &program))) {
                continue;
            }
            let path = desktop::process_file(pid).unwrap_or_default();
            let (label, icon) = audio_look(pid, &path);
            let name = label
                .or_else(|| {
                    std::path::Path::new(&path)
                        .file_stem()
                        .map(|s| s.to_string_lossy().into_owned())
                })
                .unwrap_or_else(|| {
                    if pid == 0 {
                        "System sounds".into()
                    } else {
                        "App".into()
                    }
                });
            s.apps.push(App {
                icon,
                pid,
                name,
                volume,
                muted,
            });
            programs.push(program);
        }
    }
    let _ = audio_devices(&mut s, &mut targets);
    s.brightness = status::panel_brightness().ok().flatten().and_then(percent);
    s.plans = plans().unwrap_or_default();
    targets.bind_modes(&s.plans);
    if s.wifi == Some(true) {
        match Wlan::open() {
            Err(e) if e.code() == E_ACCESSDENIED => s.location_off = true,
            w => s.networks = w.and_then(|v| v.networks()).unwrap_or_default(),
        }
    }
    if s.bluetooth == Some(true) {
        s.devices = bluetooth()
    }
    targets.connected = s
        .networks
        .iter()
        .find(|n| n.connected)
        .map(|v| v.name.clone());
    s.studio = cached_studio();
    targets.media = status::media()
        .and_then(|m| {
            let session = status::session(&m)?;
            Ok((
                session.SourceAppUserModelId()?,
                status::now_playing(&session)?.Title()?,
            ))
        })
        .ok();
    (s, targets)
}
fn percent(x: f32) -> Option<u8> {
    (0.0..=1.).contains(&x).then(|| (100. * x).round() as u8)
}
fn utf16(s: &[u16]) -> String {
    String::from_utf16_lossy(&s[..s.iter().position(|c| *c == 0).unwrap_or(s.len())])
}

/// The microphones (V1's input list): `connected` is the default for calls, `level` its own.
/// Call on a COM worker.
pub fn inputs() -> Result<Vec<Item>> {
    let mut s = Vec::new();
    // SAFETY: COM initialized by the caller; property values are cleared after each read.
    unsafe {
        let devices: IMMDeviceEnumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)?;
        let active = devices
            .GetDefaultAudioEndpoint(eCapture, eCommunications)
            .and_then(|d| device_id(&d))
            .ok();
        endpoints(&devices, eCapture, active.as_deref(), &mut s)?;
    }
    Ok(s)
}
pub(crate) fn device_id(device: &IMMDevice) -> Result<String> {
    // SAFETY: GetId returns a COM-allocated, nul-terminated string.
    unsafe {
        let p = device.GetId()?;
        let id = p.to_string();
        CoTaskMemFree(Some(p.0.cast()));
        Ok(id?)
    }
}
fn audio_devices(s: &mut Snapshot, targets: &mut Targets) -> Result<()> {
    // SAFETY: COM initialized by worker. Each property value is cleared
    // before processing the next endpoint, including failed conversions.
    unsafe {
        let devices: IMMDeviceEnumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)?;
        s.mic_muted = devices
            .GetDefaultAudioEndpoint(eCapture, eCommunications)
            .and_then(|d| {
                targets.mic = Some(device_id(&d)?);
                d.Activate::<IAudioEndpointVolume>(CLSCTX_ALL, None)
            })
            .and_then(|v| v.GetMute())
            .ok()
            .map(|b| b.as_bool());
        let active = devices
            .GetDefaultAudioEndpoint(eRender, eMultimedia)
            .and_then(|d| device_id(&d))
            .ok();
        endpoints(&devices, eRender, active.as_deref(), &mut s.outputs)?;
    }
    Ok(())
}
/// One row per active endpoint of `flow`.
///
/// # Safety
/// COM is initialized on this thread.
unsafe fn endpoints(
    devices: &IMMDeviceEnumerator,
    flow: EDataFlow,
    active: Option<&str>,
    into: &mut Vec<Item>,
) -> Result<()> {
    // SAFETY: the caller initialized COM. Each property value is cleared before processing
    // the next endpoint, including failed conversions.
    unsafe {
        let all = devices.EnumAudioEndpoints(flow, DEVICE_STATE_ACTIVE)?;
        for i in 0..all.GetCount()?.min(32) {
            let item = || -> Result<Item> {
                let d = all.Item(i)?;
                let id = device_id(&d)?;
                let mut value = d
                    .OpenPropertyStore(STGM_READ)?
                    .GetValue(&PKEY_Device_FriendlyName)?;
                let mut name = [0u16; 512];
                let converted = PropVariantToString(&value, &mut name);
                PropVariantClear(&mut value)?;
                converted?;
                let level = d
                    .Activate::<IAudioEndpointVolume>(CLSCTX_ALL, None)
                    .and_then(|v| v.GetMasterVolumeLevelScalar())
                    .ok()
                    .and_then(percent);
                Ok(Item {
                    connected: active == Some(id.as_str()),
                    id,
                    name: utf16(&name),
                    level,
                    ..Default::default()
                })
            };
            if let Ok(v) = item() {
                into.push(v)
            }
        }
    }
    Ok(())
}

impl Targets {
    fn bind_modes(&mut self, modes: &[Plan]) {
        for (slot, entry) in self.mode_names.iter_mut().enumerate() {
            *entry = modes
                .iter()
                .find(|p| p.id == 3 + slot as u8)
                .map(|p| p.name.clone());
        }
    }
    pub(crate) fn matches_mode(&self, plan: &Plan) -> bool {
        plan.id <= 2
            || self
                .mode_names
                .get(usize::from(plan.id - 3))
                .and_then(Option::as_deref)
                == Some(plan.name.as_str())
    }
}
/// Read only the supported mode choices and the active marker. Never return raw custom labels.
pub fn plans() -> Result<Vec<Plan>> {
    let config = crate::system_toasts::config().ok_or(E_FAIL)?;
    let active = config["performance_mode"].as_f64().ok_or(E_FAIL)?;
    if active.fract() != 0. || !(0.0..=255.).contains(&active) {
        return Err(E_FAIL.into());
    }
    let name = |key: &str| config[key].as_str().unwrap_or_default();
    Ok(mode_list(
        active as u8,
        [name("mode_name_3"), name("mode_name_4")],
    ))
}
fn mode_list(active: u8, custom: [&str; 2]) -> Vec<Plan> {
    let plan = |id, name: &str| Plan {
        id,
        name: name.into(),
        active: active == id,
    };
    let mut modes = vec![plan(2, "Silent"), plan(0, "Gaming"), plan(1, "Turbo")];
    for (i, name) in custom.into_iter().enumerate() {
        let title = match name {
            "Plugged In" => "Work",
            "Max Battery" => "Max Battery",
            _ => continue,
        };
        modes.push(plan(3 + i as u8, title));
    }
    modes
}
#[test]
fn modepicker_order_and_custom_slot_identity() {
    let plans = mode_list(3, ["Max Battery", "Plugged In"]);
    assert_eq!(
        plans
            .iter()
            .map(|p| (p.id, p.name.as_str()))
            .collect::<Vec<_>>(),
        [
            (2, "Silent"),
            (0, "Gaming"),
            (1, "Turbo"),
            (3, "Max Battery"),
            (4, "Work")
        ]
    );
    assert_eq!(plans.iter().find(|p| p.active).map(|p| p.id), Some(3));
    let mut targets = Targets::default();
    assert!(!targets.matches_mode(&plans[3]));
    targets.bind_modes(&plans);
    assert!(targets.matches_mode(&plans[3]));
    let switched = mode_list(3, ["Plugged In", "Max Battery"]);
    assert!(!targets.matches_mode(&switched[3]));
    assert!(!targets.matches_mode(&switched[4]));
    let absent = mode_list(5, ["", "other"]);
    assert_eq!(absent.len(), 3);
    assert!(!absent.iter().any(|p| p.active));
}

fn bluetooth() -> Vec<Item> {
    let mut items: Vec<Item> = vec![];
    let connected = BluetoothConnectionStatus::Connected;
    for (filter, on) in [
        (
            BluetoothDevice::GetDeviceSelectorFromConnectionStatus(connected),
            true,
        ),
        (
            BluetoothLEDevice::GetDeviceSelectorFromConnectionStatus(connected),
            true,
        ),
        (
            BluetoothDevice::GetDeviceSelectorFromPairingState(true),
            false,
        ),
        (
            BluetoothLEDevice::GetDeviceSelectorFromPairingState(true),
            false,
        ),
    ] {
        let Ok(devices) = filter.and_then(|f| DeviceInformation::FindAllAsyncAqsFilter(&f)?.join())
        else {
            continue;
        };
        for index in 0..devices.Size().unwrap_or(0).min(64) {
            let Ok(d) = devices.GetAt(index) else {
                continue;
            };
            let (Ok(name), Ok(id)) = (d.Name(), d.Id()) else {
                continue;
            };
            let (id, name) = (id.to_string_lossy(), name.to_string_lossy());
            if !name.is_empty() && !items.iter().any(|v| v.id == id) {
                items.push(Item {
                    icon: device_icon(&name),
                    id,
                    name,
                    connected: on,
                    level: None,
                    paired: true,
                    ..Default::default()
                });
            }
        }
    }
    // As in the live list, or a row would leave each time the page opens.
    crate::bluetooth::one_row_each(&mut items);
    items
}

pub(crate) struct Wlan {
    pub(crate) handle: HANDLE,
    pub(crate) interface: GUID,
    /// Its notification listener in `wifi`, 0 for none.
    pub(crate) key: usize,
}
impl Drop for Wlan {
    fn drop(&mut self) {
        // SAFETY: one successful WlanOpenHandle, on this worker.
        unsafe {
            WlanCloseHandle(self.handle, None);
        }
        self.forget();
    }
}
impl Wlan {
    pub(crate) fn open() -> Result<Self> {
        // No RequestAccess or scan. Never trigger consent on behalf of a preview.
        if AppCapability::Create(&HSTRING::from("location"))?.CheckAccess()?
            != AppCapabilityAccessStatus::Allowed
        {
            return Err(E_ACCESSDENIED.into());
        }
        // SAFETY: WlanEnumInterfaces supplies the count and entries together.
        // Use only its first interface and free the allocation before return.
        unsafe {
            let mut handle = HANDLE::default();
            WIN32_ERROR(WlanOpenHandle(
                WLAN_API_VERSION_2_0,
                None,
                &mut 0,
                &mut handle,
            ))
            .ok()?;
            let mut this = Self {
                handle,
                interface: GUID::default(),
                key: 0,
            };
            let mut list = std::ptr::null_mut();
            WIN32_ERROR(WlanEnumInterfaces(handle, None, &mut list)).ok()?;
            if list.is_null() {
                return Err(E_FAIL.into());
            }
            let first =
                ((*list).dwNumberOfItems != 0).then(|| (*list).InterfaceInfo[0].InterfaceGuid);
            WlanFreeMemory(list.cast());
            this.interface = first.ok_or(E_NOTIMPL)?;
            Ok(this)
        }
    }
    pub(crate) fn networks(&self) -> Result<Vec<Item>> {
        let mut networks = Vec::new();
        self.available(|row| {
            let len = row.dot11Ssid.uSSIDLength as usize;
            if !(1..=32).contains(&len) {
                return;
            }
            let name = String::from_utf8_lossy(&row.dot11Ssid.ucSSID[..len]).into_owned();
            let id = if row.dwFlags & WLAN_AVAILABLE_NETWORK_HAS_PROFILE != 0
                && row.bNetworkConnectable.as_bool()
            {
                utf16(&row.strProfileName)
            } else {
                String::new()
            };
            networks.push(Item {
                id,
                name,
                connected: row.dwFlags & WLAN_AVAILABLE_NETWORK_CONNECTED != 0,
                level: Some(row.wlanSignalQuality.min(100) as u8),
                security: crate::wifi::security(
                    row.dot11DefaultAuthAlgorithm,
                    row.bSecurityEnabled.as_bool(),
                ),
                ..Default::default()
            });
        })?;
        networks.sort_by_key(|n| (!n.connected, n.id.is_empty(), std::cmp::Reverse(n.level)));
        // One row per name: Windows lists a saved and an unsaved entry for the same network.
        let mut seen = std::collections::HashSet::new();
        networks.retain(|n| seen.insert(n.name.clone()));
        Ok(networks)
    }
}
/// Leave the network in use, if it still is the one the click meant.
pub(crate) fn disconnect(
    expected: Option<&String>,
    permit: &crate::controls::Permit,
) -> Result<()> {
    let wlan = Wlan::open()?;
    let available = wlan.networks()?;
    let used = available.iter().find(|n| n.connected).map(|n| &n.name);
    if used != expected {
        return Err(E_INVALIDARG.into());
    }
    permit.check()?;
    if used.is_none() {
        return Err(E_NOTIMPL.into());
    }
    // SAFETY: live client handle and interface from Wlan::open.
    WIN32_ERROR(unsafe { WlanDisconnect(wlan.handle, &wlan.interface, None) }).ok()
}
// V1 StudioEffects.cs maps these filter-scoped defaults to blur, gaze,
// auto-framing and portrait light. Access the defaults store, never a stream.
use windows::Win32::Media::KernelStreaming::{
    KSPROPERTY_CAMERACONTROL_EXTENDED_BACKGROUNDSEGMENTATION as BACKGROUND,
    KSPROPERTY_CAMERACONTROL_EXTENDED_DIGITALWINDOW as FRAMING,
    KSPROPERTY_CAMERACONTROL_EXTENDED_EYEGAZECORRECTION as EYE,
    KSPROPERTYSETID_ExtendedCameraControl as EXTENDED,
};
const EFFECTS: [(GUID, u32, u32); 4] = [
    (EXTENDED, BACKGROUND.0 as u32, 40),
    (EXTENDED, EYE.0 as u32, 40),
    (EXTENDED, FRAMING.0 as u32, 64),
    (
        GUID::from_u128(0x1666d655_21a6_4982_9728_52c39e869f90),
        1,
        40,
    ),
];
fn camera_link() -> Result<HSTRING> {
    // SAFETY: read a fixed interface-class key, and only the opt-in DWORD
    // of each device. Close the key on every path after enumeration.
    unsafe {
        let mut key = HKEY::default();
        RegOpenKeyExW(HKEY_LOCAL_MACHINE,w!(r"SYSTEM\CurrentControlSet\Control\DeviceClasses\{e5323777-f976-4f5b-9b55-b94699c46e44}"),None,KEY_READ,&mut key).ok()?;
        let mut link = None;
        for i in 0..128 {
            let mut buf = [0u16; 256];
            let mut len = buf.len() as u32;
            if RegEnumKeyExW(
                key,
                i,
                Some(PWSTR(buf.as_mut_ptr())),
                &mut len,
                None,
                None,
                None,
                None,
            )
            .is_err()
            {
                break;
            }
            let name = utf16(&buf);
            let Some(device) = name.strip_prefix("##?#") else {
                continue;
            };
            let path = HSTRING::from(format!(r"{name}\#GLOBAL\Device Parameters"));
            let mut enabled = 0u32;
            if RegGetValueW(
                key,
                &path,
                w!("FSMEnableMsEffects"),
                RRF_RT_REG_DWORD,
                None,
                Some((&raw mut enabled).cast()),
                Some(&mut 4),
            )
            .is_ok()
                && enabled == 1
            {
                link = Some(HSTRING::from(format!(r"\\?\{device}\GLOBAL")));
                break;
            }
        }
        let _ = RegCloseKey(key);
        link.ok_or(E_NOTIMPL.into())
    }
}
fn locked<T>(
    control: &IMFCameraControlDefaults,
    run: impl FnOnce(&mut [u8], &mut [u8]) -> Result<T>,
) -> Result<T> {
    let (mut key, mut data) = (std::ptr::null_mut(), std::ptr::null_mut());
    let (mut a, mut b) = (0, 0);
    // SAFETY: MF guarantees distinct writable property and payload buffers
    // until UnlockControlData. Check both sizes and pointers before slicing.
    unsafe {
        control.LockControlData(&mut key, &mut a, Some(&mut data), Some(&mut b))?;
        let result = if key.is_null() || data.is_null() || a < 24 || !(40..=4096).contains(&b) {
            Err(E_INVALIDARG.into())
        } else {
            run(
                std::slice::from_raw_parts_mut(key.cast(), 24),
                std::slice::from_raw_parts_mut(data.cast(), b as usize),
            )
        };
        control.UnlockControlData()?;
        result
    }
}
fn effect_index(key: &[u8]) -> Option<usize> {
    let set = u128::from_le_bytes(key.get(..16)?.try_into().ok()?);
    // A native GUID stores its first three fields in little-endian order.
    let native = GUID::from_values(
        set as u32,
        (set >> 32) as u16,
        (set >> 48) as u16,
        ((set >> 64) as u64).to_le_bytes(),
    );
    let id = u32::from_le_bytes(key.get(16..20)?.try_into().ok()?);
    EFFECTS.iter().position(|&(g, k, _)| g == native && k == id)
}
fn set_default(index: usize, flags: u64, key: &mut [u8], payload: &mut [u8]) -> Result<()> {
    let &(set, id, size) = EFFECTS.get(index).ok_or(E_INVALIDARG)?;
    if key.len() < 24 || payload.len() < size as usize {
        return Err(E_INVALIDARG.into());
    }
    let version = u32::from_le_bytes(payload[..4].try_into().map_err(|_| E_INVALIDARG)?);
    if version > 1 {
        return Err(E_NOTIMPL.into());
    }
    if version == 0 {
        payload.fill(0);
        payload[..4].copy_from_slice(&1u32.to_le_bytes());
        payload[4..8].copy_from_slice(&u32::MAX.to_le_bytes());
        payload[8..12].copy_from_slice(&size.to_le_bytes());
        if index == 2 {
            payload[48..56].copy_from_slice(&1f64.to_le_bytes());
        }
    }
    payload[16..24].copy_from_slice(&flags.to_le_bytes());
    key[..4].copy_from_slice(&set.data1.to_le_bytes());
    key[4..6].copy_from_slice(&set.data2.to_le_bytes());
    key[6..8].copy_from_slice(&set.data3.to_le_bytes());
    key[8..16].copy_from_slice(&set.data4);
    key[16..20].copy_from_slice(&id.to_le_bytes());
    key[20..24].copy_from_slice(&2u32.to_le_bytes());
    Ok(())
}

// Loading MF camera defaults can power up the device. General snapshots,
// including music transport and startup, only consume previous results.
static STUDIO_CACHE: std::sync::Mutex<[Option<bool>; 4]> = std::sync::Mutex::new([None; 4]);
fn cached_studio() -> [Option<bool>; 4] {
    STUDIO_CACHE.lock().map(|v| *v).unwrap_or_default()
}
pub(crate) fn studio(
    // (effect, on, a chosen level of it instead of the remembered one, the permit)
    change: Option<(u8, bool, Option<u64>, &crate::controls::Permit)>,
) -> Result<[Option<bool>; 4]> {
    static REMEMBERED: std::sync::Mutex<[u64; 4]> = std::sync::Mutex::new([1; 4]);
    let mut remembered = REMEMBERED.lock().map_err(|_| E_FAIL)?;
    let link = camera_link()?;
    // SAFETY: typed MF interfaces on an initialized MTA. Shutdown balances
    // startup even on error. Only explicit gated commands save defaults.
    unsafe {
        MFStartup(MF_VERSION, MFSTARTUP_LITE)?;
        let result = (|| {
            let manager: IMFCameraConfigurationManager = CoCreateInstance(
                &CLSID_CameraConfigurationManager,
                None,
                CLSCTX_INPROC_SERVER,
            )?;
            let values = (|| {
                let mut attributes = None;
                MFCreateAttributes(&mut attributes, 1)?;
                let attributes = attributes.ok_or(E_FAIL)?;
                attributes.SetString(
                    &MF_DEVSOURCE_ATTRIBUTE_SOURCE_TYPE_VIDCAP_SYMBOLIC_LINK,
                    &link,
                )?;
                let defaults = manager.LoadDefaults(&attributes)?;
                let mut states = [Some(false); 4];
                // (capability, flags) for the sub-options.
                let mut levels = [(0u64, 0u64); 4];
                for i in 0..defaults.GetControlCount().min(256) {
                    let entry = defaults.GetControl(i)?;
                    if entry.GetType() != MF_CAMERA_CONTROL_CONFIGURATION_TYPE_POSTSTART {
                        continue;
                    }
                    let _ = locked(&entry, |key, data| {
                        if let Some(n) = effect_index(key) {
                            let flags = u64::from_le_bytes(
                                data[16..24].try_into().map_err(|_| E_INVALIDARG)?,
                            );
                            if flags != 0 {
                                remembered[n] = flags;
                            }
                            states[n] = Some(flags != 0);
                            let capability = data
                                .get(24..32)
                                .and_then(|b| b.try_into().ok())
                                .map_or(0, u64::from_le_bytes);
                            levels[n] = (capability, flags);
                        }
                        Ok(())
                    });
                }
                if let Some((index, on, pick, permit)) = change {
                    let i = usize::from(index);
                    let &(set, id, size) = EFFECTS.get(i).ok_or(E_INVALIDARG)?;
                    if let Some(flags) = pick {
                        remembered[i] = flags;
                    }
                    let phase = MF_CAMERA_CONTROL_CONFIGURATION_TYPE_POSTSTART;
                    let entry = if set == EXTENDED {
                        defaults.GetOrAddExtendedControl(phase, id, u32::MAX, size)?
                    } else {
                        defaults.GetOrAddControl(phase, &set, id, 24, size)?
                    };
                    locked(&entry, |key, data| {
                        set_default(i, if on { remembered[i] } else { 0 }, key, data)
                    })?;
                    permit.check()?;
                    manager.SaveDefaults(&defaults)?;
                    states[i] = Some(on);
                    levels[i].1 = if on { remembered[i] } else { 0 };
                }
                crate::controls::studio_levels::note(levels);
                Ok(states)
            })();
            manager.Shutdown();
            values
        })();
        MFShutdown()?;
        if let Ok(mut cache) = STUDIO_CACHE.lock() {
            *cache = result.as_ref().copied().unwrap_or_default();
        }
        result
    }
}

/// Makes an output the default for every role (Windows' own "set as default"). Call on a thread.
pub fn set_default_output(id: &str) -> bool {
    // SAFETY: COM for this thread, as `set_default` asks.
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        crate::controls::set_default(id).is_ok()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn studio_payloads() {
        for (i, (_, _, size)) in EFFECTS.iter().enumerate() {
            let mut header = [0u8; 24];
            let mut bytes = vec![0u8; *size as usize];
            assert!(set_default(i, 5, &mut header, &mut bytes).is_ok());
            assert_eq!(effect_index(&header), Some(i));
            assert_eq!(bytes[16], 5);
            bytes[32] = 17;
            assert!(set_default(i, 0, &mut header, &mut bytes).is_ok());
            assert_eq!(bytes[32], 17);
            assert_eq!(bytes[16], 0);
            assert!(set_default(i, 1, &mut header, &mut bytes[..39]).is_err());
        }
    }
    #[test]
    fn bounded_levels_and_names() {
        assert_eq!(percent(1.), Some(100));
        assert_eq!(percent(f32::NAN), None);
        assert_eq!(percent(-0.1), None);
        assert_eq!(utf16(&[65, 66, 0, 67]), "AB");
    }
}
