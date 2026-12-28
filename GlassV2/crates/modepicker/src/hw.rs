//! The real [`Backend`]: G-Helper's config and direct hotkeys, the ASUS ATKACPI device, the
//! battery, games, displays and apps on the RTX. Reads are always allowed; writes only from
//! [`Hw::live`] outside preview, never in a test build.

use crate::core::{Backend, Battery, Fault, Picker, Reading, Requests, State, ULTIMATE};
use crate::core::{ECO, STANDARD, parse_config};
use crate::lid::{Host, Look};
use crate::stats::{self, Os};
use glass_core::lid_look;
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;
use windows::Win32::{
    Foundation::*,
    Graphics::Gdi::*,
    Storage::FileSystem::*,
    System::{Diagnostics::ToolHelp::*, IO::DeviceIoControl},
    UI::Input::KeyboardAndMouse::*,
};
use windows::core::{PCWSTR, w};

pub struct Hw {
    writes: bool,
}

/// `--preview` or `MODEPICKER_PREVIEW`: show everything, change nothing.
pub fn preview_requested() -> bool {
    std::env::args().any(|a| a == "--preview") || std::env::var_os("MODEPICKER_PREVIEW").is_some()
}

/// `%LOCALAPPDATA%\GlassV2\ModePicker`: V2's own state, separate from V1's.
pub fn state_dir() -> Option<PathBuf> {
    Some(PathBuf::from(std::env::var_os("LOCALAPPDATA")?).join(r"GlassV2\ModePicker"))
}

/// A game (or anything fullscreen) holds the screen. Window queries only: cheap enough for the UI.
pub fn game_screen() -> bool {
    glass_sys::desktop::Fullscreen::default()
        .active(&glass_sys::desktop::owner_games())
        .unwrap_or(false)
        || glass_sys::desktop::game_foreground()
}

/// Grab is open: it listens for its name as long as it runs (`glass_sys::companion::start` asks
/// it to close that way). Only looks, never signals.
pub fn grab_open() -> bool {
    listened("grab")
}
/// Grab is open, or a Glass window (Spotlight) has the keyboard: a card would lie on what the
/// owner does there.
pub fn screen_taken() -> bool {
    grab_open() || glass_sys::desktop::glass_has_keys()
}
fn listened(name: &str) -> bool {
    use windows::Win32::{Foundation::CloseHandle, System::Threading::*};
    let id = windows::core::HSTRING::from(format!(r"Local\GlassV2.Surface.route-{name}.false"));
    // SAFETY: an existence check of a named event, closed before returning.
    unsafe {
        OpenEventW(SYNCHRONIZATION_SYNCHRONIZE, false, &id)
            .and_then(|h| CloseHandle(h))
            .is_ok()
    }
}

pub fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as u64)
}

/// The app's picker on real hardware, with V2's state file (read-only in preview).
pub fn picker(queue: Arc<Requests>) -> Picker<Hw> {
    let hw = Hw::live();
    let state = state_dir().map_or_else(State::memory, |d| State::open(&d, !hw.writes));
    Picker::new(hw, state, queue, now_ms())
}

impl Hw {
    pub fn preview() -> Self {
        Self { writes: false }
    }
    /// For a real start; still read-only under `--preview` or `MODEPICKER_PREVIEW`.
    pub fn live() -> Self {
        Self {
            writes: !preview_requested(),
        }
    }
    fn allow(&self) -> Result<(), Fault> {
        if self.writes && !cfg!(test) {
            Ok(())
        } else {
            Err(Fault::Preview)
        }
    }
}

fn config_path() -> Option<PathBuf> {
    Some(PathBuf::from(std::env::var_os("APPDATA")?).join(r"GHelper\config.json"))
}
/// One value of G-Helper's config as text (numbers too).
pub fn config_value(key: &str) -> Option<String> {
    let text = std::fs::read_to_string(config_path()?).ok()?;
    let v: serde_json::Value = serde_json::from_str(&text).ok()?;
    match v.get(key)? {
        serde_json::Value::String(s) => Some(s.clone()),
        other => Some(other.to_string()),
    }
}

/// Ctrl+Shift+Alt+F16..F20 for slots 0-4 (G-Helper's direct mode hotkeys).
fn mode_key(mode: i32) -> Option<u8> {
    Some(match mode {
        0 => 0x80, // F17 Balanced
        1 => 0x81, // F18 Turbo
        2 => 0x7F, // F16 Silent
        3 => 0x82,
        4 => 0x83,
        _ => return None,
    })
}
const KEY_ECO: u8 = 0x7D; // F14
const KEY_STANDARD: u8 = 0x7E; // F15

/// One SendInput batch, so keys typed at the same moment can't land inside the chord.
fn hotkey(key: u8) {
    let chord = [0x11, 0x10, 0x12, key]; // Ctrl, Shift, Alt, key
    let input = |vk: u8, flags| INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: VIRTUAL_KEY(vk.into()),
                dwFlags: flags,
                ..Default::default()
            },
        },
    };
    let inputs: Vec<INPUT> = chord
        .iter()
        .map(|k| input(*k, KEYBD_EVENT_FLAGS(0)))
        .chain(chord.iter().rev().map(|k| input(*k, KEYEVENTF_KEYUP)))
        .collect();
    // SAFETY: a local, fully initialised INPUT slice and its element size.
    unsafe { SendInput(&inputs, size_of::<INPUT>() as i32) };
}

/// By exe name from a plain snapshot: unlike `stats` it needs no handle, so a game whose
/// anti-cheat refuses one is still seen.
fn running(exe: &str) -> bool {
    let mut found = false;
    // SAFETY: snapshot owned and closed here; entry sized for the W variant.
    unsafe {
        let Ok(snap) = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) else {
            return false;
        };
        let mut e = PROCESSENTRY32W {
            dwSize: size_of::<PROCESSENTRY32W>() as u32,
            ..Default::default()
        };
        let mut more = Process32FirstW(snap, &mut e).is_ok();
        while more && !found {
            let n = e.szExeFile.iter().position(|&c| c == 0).unwrap_or(260);
            found = String::from_utf16_lossy(&e.szExeFile[..n]).eq_ignore_ascii_case(exe);
            more = Process32NextW(snap, &mut e).is_ok();
        }
        let _ = CloseHandle(snap);
    }
    found
}

const DEVS: u32 = 0x5356_4544;
const BATTERY_LIMIT: u32 = 0x0012_0057;
const GPU_MUX: u32 = 0x0009_0016; // 0 = Ultimate (RTX drives the screen), 1 = hybrid
const GPU_ECO: u32 = 0x0009_0020; // 1 = RTX off

/// One ATKACPI call, the same device ids G-Helper uses.
fn atk(method: u32, device: u32, value: u32) -> Result<u32, Fault> {
    let mut args = device.to_le_bytes().to_vec();
    args.extend(value.to_le_bytes());
    atk_raw(method, &args).map(|o| o[0])
}

/// An ATKACPI call with any argument bytes (a fan curve takes 4 + 16); the first 16 bytes come back.
/// The output buffer is 64 bytes: fan-curve reads fail with ERROR_INSUFFICIENT_BUFFER on 16.
fn atk_raw(method: u32, args: &[u8]) -> Result<[u32; 4], Fault> {
    let mut input = method.to_le_bytes().to_vec();
    input.extend((args.len() as u32).to_le_bytes());
    input.extend(args);
    let mut out = [0u32; 16];
    let mut size = 0;
    // SAFETY: an owned input buffer and a fixed 64-byte output for one synchronous call; the
    // handle is closed either way.
    unsafe {
        let h = CreateFileW(
            w!(r"\\.\ATKACPI"),
            GENERIC_READ.0 | GENERIC_WRITE.0,
            FILE_SHARE_READ | FILE_SHARE_WRITE,
            None,
            OPEN_EXISTING,
            FILE_ATTRIBUTE_NORMAL,
            None,
        )
        .map_err(|e| {
            if e.code() == ERROR_ACCESS_DENIED.to_hresult() {
                Fault::Denied
            } else {
                Fault::Unsupported
            }
        })?;
        let result = DeviceIoControl(
            h,
            0x0022_240C,
            Some(input.as_ptr().cast()),
            input.len() as u32,
            Some(out.as_mut_ptr().cast()),
            size_of_val(&out) as u32,
            Some(&mut size),
            None,
        );
        let _ = CloseHandle(h);
        result.map_err(|_| Fault::Unavailable)?;
    }
    Ok([out[0], out[1], out[2], out[3]])
}

fn devs(device: u32, value: u32) -> Result<(), Fault> {
    (atk(DEVS, device, value)? == 1)
        .then_some(())
        .ok_or(Fault::Rejected)
}

// ---- Fans (facts from G-Helper's AsusACPI: device ids, mode swap, rpm units) ----

const DSTS: u32 = 0x5354_5344;
const FAN_RPM: [u32; 2] = [0x0011_0013, 0x0011_0014]; // CPU, GPU
const FAN_CURVE: [u32; 2] = [0x0011_0024, 0x0011_0025];

fn fan_index(f: crate::helper::Fan) -> usize {
    usize::from(f == crate::helper::Fan::Gpu)
}
/// A fan's speed in rpm (the device reports hundreds); None when the fan is unreadable.
pub fn fan_rpm(f: crate::helper::Fan) -> Option<u32> {
    let raw = atk(DSTS, FAN_RPM[fan_index(f)], 0).ok()? as i32 - 65536;
    let v = raw & 0xFFFF;
    (v <= 120 && !(v == 0 && raw < 0)).then_some(v as u32 * 100)
}
/// The firmware's curve for a G-Helper mode (0 Balanced, 1 Turbo, 2 Silent): 8 °C then 8 %.
pub fn fan_curve(f: crate::helper::Fan, mode: i32) -> Option<[u8; 16]> {
    // The firmware numbers Turbo and Silent the other way round.
    let fw: u32 = match mode {
        1 => 2,
        2 => 1,
        _ => 0,
    };
    let mut args = FAN_CURVE[fan_index(f)].to_le_bytes().to_vec();
    args.extend(fw.to_le_bytes());
    let out = atk_raw(DSTS, &args).ok()?;
    let mut c = [0u8; 16];
    for (i, w) in out.iter().enumerate() {
        c[i * 4..i * 4 + 4].copy_from_slice(&w.to_le_bytes());
    }
    crate::helper::curve_shape(&c).then_some(c)
}
/// Writes a curve already checked by [`crate::helper::curve_ok`]. Ungated: the caller gates it
/// (the elevated helper, or [`set_fan_curve`]).
pub(crate) fn write_fan_curve(f: crate::helper::Fan, c: &[u8; 16]) -> Result<(), Fault> {
    if !crate::helper::curve_ok(c) {
        return Err(Fault::Rejected);
    }
    let mut args = FAN_CURVE[fan_index(f)].to_le_bytes().to_vec();
    args.extend(c);
    (atk_raw(DEVS, &args)?[0] == 1)
        .then_some(())
        .ok_or(Fault::Rejected)
}
pub fn set_fan_curve(
    gate: crate::extras::os::Gate,
    f: crate::helper::Fan,
    c: &[u8; 16],
) -> Result<(), Fault> {
    if !gate.allow() {
        return Err(Fault::Preview);
    }
    write_fan_curve(f, c)
}

// ---- ASUS HID: keyboard light and the Slash strip (facts from G-Helper's AsusHid / SlashDevice) ----

mod hid {
    use windows::Win32::{
        Devices::{DeviceAndDriverInstallation::*, HumanInterfaceDevice::*},
        Foundation::*,
        Storage::FileSystem::*,
    };
    use windows::core::PCWSTR;

    /// Every present HID interface path of ASUS (VID 0B05) with one of these product ids.
    fn paths(pids: &[u16]) -> Vec<String> {
        let mut out = Vec::new();
        // SAFETY: SetupAPI enumeration; the detail buffer is sized from the first call and its
        // cbSize set as the API requires; the list is destroyed at the end.
        unsafe {
            let hid = HidD_GetHidGuid();
            let Ok(set) = SetupDiGetClassDevsW(
                Some(&hid),
                PCWSTR::null(),
                None,
                DIGCF_PRESENT | DIGCF_DEVICEINTERFACE,
            ) else {
                return out;
            };
            let mut data = SP_DEVICE_INTERFACE_DATA {
                cbSize: size_of::<SP_DEVICE_INTERFACE_DATA>() as u32,
                ..Default::default()
            };
            let mut i = 0;
            while SetupDiEnumDeviceInterfaces(set, None, &hid, i, &mut data).is_ok() {
                i += 1;
                let mut need = 0;
                let _ =
                    SetupDiGetDeviceInterfaceDetailW(set, &data, None, 0, Some(&mut need), None);
                if need < 8 {
                    continue;
                }
                let mut buf = vec![0u64; (need as usize).div_ceil(8)];
                let detail = buf.as_mut_ptr().cast::<SP_DEVICE_INTERFACE_DETAIL_DATA_W>();
                (*detail).cbSize = size_of::<SP_DEVICE_INTERFACE_DETAIL_DATA_W>() as u32;
                if SetupDiGetDeviceInterfaceDetailW(set, &data, Some(detail), need, None, None)
                    .is_ok()
                {
                    let p = PCWSTR((*detail).DevicePath.as_ptr())
                        .to_string()
                        .unwrap_or_default();
                    let low = p.to_ascii_lowercase();
                    if low.contains("vid_0b05&")
                        && pids
                            .iter()
                            .any(|pid| low.contains(&format!("pid_{pid:04x}")))
                    {
                        out.push(p);
                    }
                }
            }
            let _ = SetupDiDestroyDeviceInfoList(set);
        }
        out
    }

    pub struct Dev {
        h: HANDLE,
        pub len: usize,
        pub id: u8,
    }
    impl Drop for Dev {
        fn drop(&mut self) {
            // SAFETY: our own handle, closed once.
            unsafe {
                let _ = CloseHandle(self.h);
            }
        }
    }
    /// Every verified interface that has feature report `id` and holds at least `min` bytes.
    pub fn open(pids: &[u16], id: u8, min: usize) -> Vec<Dev> {
        reports(pids, id, min, false)
    }
    pub fn reports(pids: &[u16], id: u8, min: usize, output: bool) -> Vec<Dev> {
        let mut out = Vec::new();
        for p in paths(pids) {
            // SAFETY: opens a device path from SetupAPI; the handle moves into Dev (closed on
            // drop) or is closed here; the preparsed data is freed after reading its caps.
            unsafe {
                let Ok(h) = CreateFileW(
                    &windows::core::HSTRING::from(p),
                    (GENERIC_READ | GENERIC_WRITE).0,
                    FILE_SHARE_READ | FILE_SHARE_WRITE,
                    None,
                    OPEN_EXISTING,
                    FILE_FLAGS_AND_ATTRIBUTES(0),
                    None,
                ) else {
                    continue;
                };
                // Revalidate the actual handle, not just a substring of the device path.
                let mut attrs = HIDD_ATTRIBUTES {
                    Size: size_of::<HIDD_ATTRIBUTES>() as u32,
                    ..Default::default()
                };
                if !HidD_GetAttributes(h, &mut attrs)
                    || attrs.VendorID != 0x0b05
                    || !pids.contains(&attrs.ProductID)
                {
                    let _ = CloseHandle(h);
                    continue;
                }
                let mut pre = PHIDP_PREPARSED_DATA::default();
                let mut len = 0;
                if HidD_GetPreparsedData(h, &mut pre) {
                    let mut caps = HIDP_CAPS::default();
                    if HidP_GetCaps(pre, &mut caps) == HIDP_STATUS_SUCCESS
                        && has_report(pre, &caps, id, output)
                    {
                        len = usize::from(if output {
                            caps.OutputReportByteLength
                        } else {
                            caps.FeatureReportByteLength
                        });
                    }
                    let _ = HidD_FreePreparsedData(pre);
                }
                if len >= min {
                    out.push(Dev { h, len, id });
                } else {
                    let _ = CloseHandle(h);
                }
            }
        }
        out
    }
    /// SAFETY: `pre` is live preparsed data and `caps` came from it.
    unsafe fn has_report(
        pre: PHIDP_PREPARSED_DATA,
        caps: &HIDP_CAPS,
        id: u8,
        output: bool,
    ) -> bool {
        let (kind, values, buttons) = if output {
            (
                HidP_Output,
                caps.NumberOutputValueCaps,
                caps.NumberOutputButtonCaps,
            )
        } else {
            (
                HidP_Feature,
                caps.NumberFeatureValueCaps,
                caps.NumberFeatureButtonCaps,
            )
        };
        // SAFETY: buffers sized by the counts the caps report.
        unsafe {
            let mut n = values;
            let mut v = vec![HIDP_VALUE_CAPS::default(); usize::from(n)];
            if n > 0
                && HidP_GetValueCaps(kind, v.as_mut_ptr(), &mut n, pre) == HIDP_STATUS_SUCCESS
                && v[..usize::from(n)].iter().any(|c| c.ReportID == id)
            {
                return true;
            }
            let mut n = buttons;
            let mut b = vec![HIDP_BUTTON_CAPS::default(); usize::from(n)];
            n > 0
                && HidP_GetButtonCaps(kind, b.as_mut_ptr(), &mut n, pre) == HIDP_STATUS_SUCCESS
                && b[..usize::from(n)].iter().any(|c| c.ReportID == id)
        }
    }
    impl Dev {
        // G-Helper AsusHid.Write uses output reports for hardware Aura modes.
        pub fn output(&self, cmd: &[u8]) -> bool {
            if cmd.len() >= self.len {
                return false;
            }
            let mut data = vec![0u8; self.len];
            data[0] = self.id;
            data[1..=cmd.len()].copy_from_slice(cmd);
            let mut n = 0;
            // SAFETY: synchronous handle and descriptor-sized buffer live for this call.
            unsafe {
                WriteFile(self.h, Some(&data), Some(&mut n), None).is_ok() && n as usize == self.len
            }
        }
        /// One feature report: the id, the command, zero padding to the report's length.
        pub fn send(&self, cmd: &[u8]) -> bool {
            let mut buf = vec![0u8; self.len];
            buf[0] = self.id;
            let n = cmd.len().min(self.len - 1);
            buf[1..=n].copy_from_slice(&cmd[..n]);
            self.set(&buf)
        }
        pub fn set(&self, buf: &[u8]) -> bool {
            // SAFETY: a buffer of the report's own length.
            unsafe { HidD_SetFeature(self.h, buf.as_ptr().cast(), buf.len() as u32) }
        }
        pub fn get(&self) -> Option<Vec<u8>> {
            let mut buf = vec![0u8; self.len];
            buf[0] = self.id;
            // SAFETY: as set.
            unsafe { HidD_GetFeature(self.h, buf.as_mut_ptr().cast(), buf.len() as u32) }
                .then_some(buf)
        }
    }
}

// G-Helper ddece35 USB/Aura.cs AuraMessage and ApplyAura. Only the
// single-zone GA403UI path. No streaming, ACPI, Slash, or config writes.
fn saved_aura() -> Option<[u8; 16]> {
    let bytes = std::fs::read(config_path()?).ok()?;
    let cfg: serde_json::Value = serde_json::from_slice(&bytes).ok()?;
    let read = |key: &str| match cfg.get(key) {
        None => Some(-1i32),
        Some(v) => v
            .as_i64()
            .and_then(|x| i32::try_from(x).ok())
            .or_else(|| v.as_str()?.parse::<i32>().ok()),
    };
    if read("backlight_type")? != 4 || read("no_rgb")? == 1 || read("lighting_init")? == 1 {
        return None;
    }
    // G-Helper AppConfig.Get defaults absent numbers to -1, which maps
    // to white ARGB, Static mode and Normal speed in Aura.ApplyAura.
    let mode = match read("aura_mode")? {
        -1 | 0 => 0,
        1 => 1,
        2 => 2,
        10 => 10,
        _ => return None,
    };
    let speed = match read("aura_speed")? {
        -1 | 1 => 0xeb,
        0 => 0xe1,
        2 => 0xf5,
        _ => return None,
    };
    Some(aura_message(
        mode,
        read("aura_color")?,
        read("aura_color2")?,
        speed,
    ))
}
fn aura_message(mode: u8, first: i32, second: i32, speed: u8) -> [u8; 16] {
    let [_, r, g, b] = first.to_be_bytes();
    let [_, r2, g2, b2] = second.to_be_bytes();
    let random = if (r | g | b) == 0 {
        255
    } else {
        u8::from(mode == 1)
    };
    [
        0xb3, 0, mode, r, g, b, speed, 0, random, r2, g2, b2, 0, 0, 0, 0,
    ]
}
pub fn keyboard_color(gate: crate::extras::os::Gate, arg: &str) -> bool {
    if !gate.allow()
        || game_screen()
        || !running("GHelper.exe")
        || crate::planner::sys::Key::open(false, r"HARDWARE\DESCRIPTION\System\BIOS")
            .and_then(|key| key.string("SystemProductName"))
            .as_deref()
            != Some("ROG Zephyrus G14 GA403UI_GA403UI")
    {
        return false;
    }
    let Some(saved) = saved_aura() else {
        return false;
    };
    let target = if arg == "restore" {
        saved
    } else {
        if arg.len() != 6 || !arg.bytes().all(|b| b.is_ascii_hexdigit()) {
            return false;
        }
        let Ok(color) = i32::from_str_radix(arg, 16) else {
            return false;
        };
        if color == 0 {
            return false;
        }
        aura_message(0, color, color, 0xeb)
    };
    let devices = hid::reports(&[0x19b6], 0x5d, 17, true);
    let [dev] = devices.as_slice() else {
        return false;
    };
    let apply = |msg: &[u8]| dev.output(msg) && dev.output(&[0xb5, 0, 0, 0]) && dev.output(&[0xb4]);
    if saved_aura() != Some(saved) {
        return false;
    }
    let sent = apply(&target);
    let latest = saved_aura();
    if !sent || latest != Some(saved) {
        if let Some(restore) = latest {
            let _ = apply(&restore);
        }
        return false;
    }
    true
}

/// ASUS keyboard (Aura) controllers that take the backlight command (G-Helper's main list).
const AURA_PIDS: &[u16] = &[
    0x1a30, 0x1854, 0x1869, 0x1866, 0x19b6, 0x1822, 0x1837, 0x184a, 0x183d, 0x8502, 0x1807, 0x17e0,
    0x1abe, 0x1b4c, 0x1b6e, 0x1b2c, 0x8854, 0x1ce7, 0x1ce6, 0x1bf2, 0x1bf3, 0x1cd7, 0x1cd8, 0x4b42,
    0x18c6,
];
/// Keyboard light 0 off .. 3 high: report 0x5A `BA C5 C4 level` to every ASUS keyboard
/// interface that has it (how G-Helper sets it on ROG models; TUF ones use ATK 0x00050021).
pub fn set_keyboard_light(gate: crate::extras::os::Gate, level: u8) -> Result<(), Fault> {
    if !gate.allow() {
        return Err(Fault::Preview);
    }
    let devs = hid::open(AURA_PIDS, 0x5A, 8);
    if devs.is_empty() {
        return Err(Fault::Unsupported);
    }
    let ok = devs
        .iter()
        .filter(|d| d.send(&[0xBA, 0xC5, 0xC4, level.min(3)]))
        .count();
    (ok > 0).then_some(()).ok_or(Fault::Rejected)
}

/// `--keyboard <level>` (Glass's Control Center chips): 0 off ..= 3 high; anything else is refused.
pub fn keyboard_arg(arg: Option<&str>) -> Option<u8> {
    arg?.trim().parse().ok().filter(|l| *l <= 3)
}

/// Slash animation codes in G-Helper's order: its `matrix_running` setting indexes this list.
pub const SLASH_MODES: [u8; 19] = [
    0x10, 0x12, 0x13, 0x1D, 0x1A, 0x19, 0x25, 0x24, 0x26, 0x32, 0x33, 0x34, 0x42, 0x43, 0x44, 0x06,
    0x60, 0x61, 0x62,
];
/// The lid strip: the Aura interface (0x19B6, report 0x5D) first, then 0x193B with 0x5E.
fn slash() -> Option<hid::Dev> {
    hid::open(&[0x19b6], 0x5D, 128)
        .into_iter()
        .next()
        .or_else(|| hid::open(&[0x193b], 0x5E, 128).into_iter().next())
}
/// The strip's feature reports (a fake one in tests).
trait Strip {
    fn send(&self, cmd: &[u8]) -> bool;
    fn set(&self, buf: &[u8]) -> bool;
    fn get(&self) -> Option<Vec<u8>>;
}
impl Strip for hid::Dev {
    fn send(&self, cmd: &[u8]) -> bool {
        hid::Dev::send(self, cmd)
    }
    fn set(&self, buf: &[u8]) -> bool {
        hid::Dev::set(self, buf)
    }
    fn get(&self) -> Option<Vec<u8>> {
        hid::Dev::get(self)
    }
}
fn slash_mode(d: &impl Strip, mode: u8) -> bool {
    d.send(&[0xD7, 0x00, 0x00, 0x01, 0xAC]);
    d.send(&[0xD2, 0x02, 0x01, 0x08, 0xAB]);
    d.send(&[0xD2, 0x03, 0x00, 0x0C]);
    match d.get().filter(|r| r.len() > 6 && r[5] == 0x01) {
        Some(mut r) => {
            (r[1], r[2], r[6]) = (0xD3, 0x04, mode);
            d.set(&r)
        }
        None => d.send(&[
            0xD3, 0x04, 0x00, 0x0C, 0x01, mode, 0x02, 0x42, 0x03, 0x13, 0x04, 0x11, 0x05, 0x12,
            0x06, 0x13,
        ]),
    }
}
fn slash_options(d: &impl Strip, brightness: u8, interval: u8) -> bool {
    let b = (f32::from(brightness.min(3)) * 85.333) as u8;
    d.send(&[
        0xD3, 0x03, 0x01, 0x08, 0xAB, 0xFF, 0x01, 0x01, 0x06, b, 0xFF, interval,
    ])
}
/// The strip as a bar: on, the pattern that takes our own light, then seven segments. `setup`:
/// it does not show our bar yet; after that only the segments go.
fn slash_bar(d: &impl Strip, level: u8, brightness: u8, setup: bool) -> bool {
    let mut frame = [0xD3, 0, 0, 7, 0, 0, 0, 0, 0, 0, 0];
    frame[4..].copy_from_slice(&crate::lid::segments(level, brightness));
    // (G-Helper also sends D4 00 00 01 AC here. What that saves is not known, so it stays out.)
    (!setup
        || d.send(&[0xD8, 0x02, 0x00, 0x01, 0x00])
            && d.send(&[0xD2, 0x02, 0x01, 0x08, 0xAC])
            && d.send(&[
                0xD3, 0x03, 0x01, 0x08, 0xAC, 0xFF, 0xFF, 0x01, 0x05, 0xFF, 0xFF,
            ]))
        && d.send(&frame)
}
/// One look on the strip, in G-Helper's order: off, or on, pattern, options. Never saved in the
/// strip (its 0xD4), so a restart is G-Helper's look again.
fn slash_show(d: &impl Strip, look: Look, setup: bool) -> bool {
    match look {
        Look::Bar { level, brightness } => slash_bar(d, level, brightness, setup),
        Look::Off => d.send(&[0xD8, 0x02, 0x00, 0x01, 0x80]),
        Look::Show {
            pattern,
            brightness,
            pause,
        } => {
            d.send(&[0xD8, 0x02, 0x00, 0x01, 0x00])
                && slash_mode(d, SLASH_MODES[usize::from(pattern)])
                && slash_options(d, brightness, pause)
        }
    }
}
/// What G-Helper's settings say about the strip.
fn slash_host(cfg: &serde_json::Value, present: bool) -> Host {
    let get = |k: &str| cfg.get(k).and_then(serde_json::Value::as_i64).unwrap_or(0);
    let running = get("matrix_running");
    let base = if get("matrix_brightness") <= 0 {
        Some(Look::Off)
    } else if running == 15 && cfg.get("slash_custom").is_some() {
        None
    } else {
        (u8::try_from(running).ok())
            .filter(|r| usize::from(*r) < SLASH_MODES.len())
            .map(|pattern| Look::Show {
                pattern,
                brightness: get("matrix_brightness").min(3) as u8,
                pause: get("matrix_interval").clamp(0, 5) as u8,
            })
    };
    Host {
        present,
        base,
        battery_off: get("matrix_auto") == 1,
        closed_off: get("matrix_lid") == 1,
    }
}
fn config() -> Option<serde_json::Value> {
    serde_json::from_str(&std::fs::read_to_string(config_path()?).ok()?).ok()
}
/// The strip and G-Helper's settings for it. `present`: looked for before (it does not come and
/// go). Settings that can't be read leave the strip alone.
pub fn slash_read(present: Option<bool>) -> Host {
    let present = present.unwrap_or_else(|| slash().is_some());
    match config() {
        Some(c) => slash_host(&c, present),
        None => Host {
            present,
            ..Host::default()
        },
    }
}
/// One look at a time: the reports of two would mix.
static STRIP: std::sync::Mutex<()> = std::sync::Mutex::new(());
/// The one way to the strip: `look`, or G-Helper's own (None). `setup` as in [`slash_bar`].
/// Call it on a thread.
pub fn slash_write(
    gate: crate::extras::os::Gate,
    look: Option<Look>,
    setup: bool,
) -> Result<(), Fault> {
    if !gate.allow() {
        return Err(Fault::Preview);
    }
    let _one = STRIP.lock().unwrap_or_else(|e| e.into_inner());
    let base = slash_read(Some(true)).base.ok_or(Fault::Unsupported)?;
    let d = slash().ok_or(Fault::Unavailable)?;
    let file = lid_look::now_path();
    slash_put(&d, look.unwrap_or(base), setup, file.as_deref())
        .then_some(())
        .ok_or(Fault::Rejected)
}
/// Shows a look and, when the strip took it, says so in `file` (the About laptop reads it).
fn slash_put(d: &impl Strip, look: Look, setup: bool, file: Option<&std::path::Path>) -> bool {
    let ok = slash_show(d, look, setup);
    if let Some(file) = file.filter(|_| ok) {
        let _ = lid_look::save_now(file, look);
    }
    ok
}
/// What the strip shows while nothing of ours is on it (None: not known, so the file goes).
/// Call it on a thread.
pub fn slash_rests(gate: crate::extras::os::Gate, look: Option<Look>) {
    let Some(file) = lid_look::now_path().filter(|_| gate.allow()) else {
        return;
    };
    let _one = STRIP.lock().unwrap_or_else(|e| e.into_inner());
    let _ = match look {
        Some(look) => lid_look::save_now(&file, look),
        None => std::fs::remove_file(&file),
    };
}

/// The RTX's clock now and its cap, from nvidia-smi (no admin needed to read).
pub fn gpu_clocks() -> Option<(u32, u32)> {
    let out = crate::planner::sys::tool_text(
        "nvidia-smi.exe",
        &[
            "--query-gpu=clocks.gr,clocks.max.gr",
            "--format=csv,noheader,nounits",
        ],
        5000,
    );
    let mut it = out
        .lines()
        .next()?
        .split(',')
        .map(|s| s.trim().parse().ok());
    Some((it.next()??, it.next()??))
}

impl Backend for Hw {
    fn read(&mut self) -> Result<Reading, Fault> {
        let path = config_path().ok_or(Fault::Unavailable)?;
        // G-Helper may be rewriting it: a cut-off file is read again, never taken as defaults
        for _ in 0..3 {
            match std::fs::read_to_string(&path) {
                Ok(text) => {
                    if let Some(r) = parse_config(&text) {
                        return Ok(r);
                    }
                }
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                    return Err(Fault::Unavailable);
                }
                Err(e) if e.kind() == std::io::ErrorKind::PermissionDenied => {
                    return Err(Fault::Denied);
                }
                Err(_) => {}
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        Err(Fault::Unavailable)
    }

    fn battery(&mut self) -> Battery {
        let p = glass_sys::status::power().ok();
        let cell = glass_sys::status::cell();
        Battery {
            percent: p.as_ref().and_then(|p| p.percent).map(i32::from),
            ac: p.and_then(|p| p.ac),
            charging: cell.is_some_and(|c| c.charging),
            remaining_mwh: cell.map(|c| c.now_mwh),
            full_mwh: cell.map(|c| c.full_mwh),
            rate_mw: cell.and_then(|c| c.rate_mw),
        }
    }

    fn send_mode(&mut self, mode: i32) -> Result<(), Fault> {
        self.allow()?;
        let key = mode_key(mode).ok_or(Fault::Unsupported)?;
        // Nobody listening: the keys would land in whatever app has focus
        if !running("GHelper.exe") {
            return Err(Fault::Unavailable);
        }
        hotkey(key);
        Ok(())
    }

    fn send_gpu(&mut self, target: i32, current: i32) -> Result<(), Fault> {
        self.allow()?;
        if target == ULTIMATE {
            if current != STANDARD {
                devs(GPU_ECO, 0)?; // Eco off first (unknown mode too)
            }
            return devs(GPU_MUX, 0);
        }
        if current == ULTIMATE {
            return devs(GPU_MUX, 1);
        }
        if !running("GHelper.exe") {
            return Err(Fault::Unavailable);
        }
        match target {
            ECO => hotkey(KEY_ECO),
            STANDARD => hotkey(KEY_STANDARD),
            _ => return Err(Fault::Unsupported),
        }
        Ok(())
    }

    fn set_charge(&mut self, percent: i32) -> Result<(), Fault> {
        self.allow()?;
        devs(BATTERY_LIMIT, percent as u32)
    }

    fn game_running(&mut self) -> bool {
        game_screen() || running("FortniteClient-Win64-Shipping.exe")
    }

    fn screen_on_rtx(&mut self) -> bool {
        let new = || DISPLAY_DEVICEW {
            cb: size_of::<DISPLAY_DEVICEW>() as u32,
            ..Default::default()
        };
        // SAFETY: read-only display enumeration into correctly sized structures.
        unsafe {
            for i in 0.. {
                let mut a = new();
                if !EnumDisplayDevicesW(PCWSTR::null(), i, &mut a, 0).as_bool() {
                    return false;
                }
                let n = a.DeviceString.iter().position(|&c| c == 0).unwrap_or(128);
                if a.StateFlags & DISPLAY_DEVICE_ATTACHED_TO_DESKTOP
                    == DISPLAY_DEVICE_STATE_FLAGS(0)
                    || !String::from_utf16_lossy(&a.DeviceString[..n])
                        .to_ascii_uppercase()
                        .contains("NVIDIA")
                {
                    continue;
                }
                for j in 0.. {
                    let mut m = new();
                    if !EnumDisplayDevicesW(PCWSTR(a.DeviceName.as_ptr()), j, &mut m, 0).as_bool() {
                        break;
                    }
                    if m.StateFlags & DISPLAY_DEVICE_ACTIVE != DISPLAY_DEVICE_STATE_FLAGS(0) {
                        return true;
                    }
                }
            }
        }
        false
    }

    fn rtx_apps(&mut self) -> Option<Vec<(String, u64)>> {
        let mut os = stats::Windows::default();
        let memory = os.gpu_bytes()?;
        let mut by_name: HashMap<String, u64> = HashMap::new();
        for p in os.processes()? {
            if let Some(&bytes) = memory.get(&p.pid)
                && !p.service
                && !stats::is_protected(&p.name)
            {
                *by_name.entry(p.name).or_insert(0) += bytes;
            }
        }
        let mut apps: Vec<_> = by_name.into_iter().collect();
        apps.sort_by_key(|a| std::cmp::Reverse(a.1));
        apps.truncate(8);
        Some(apps)
    }

    fn wait(&mut self, ms: u64) {
        std::thread::sleep(Duration::from_millis(ms));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_program_is_open_while_it_listens() -> windows::core::Result<()> {
        let name = format!("mp-test-{}", std::process::id());
        assert!(!listened(&name));
        let open = glass_sys::preview::listen(&name)?;
        assert!(listened(&name));
        assert!(
            open.is_some_and(|o| !o.requested()),
            "it was only looked at"
        );
        assert!(!listened(&name), "closed");
        Ok(())
    }

    /// A windowed game the owner added by hand counts too.
    #[test]
    fn the_game_check_knows_hand_added_games() {
        let src = include_str!("hw.rs");
        let gate = &src[src.find("pub fn game_screen").expect("gate")..];
        let gate = &gate[..gate.find("\n}").expect("end")];
        assert!(gate.contains(".active(&glass_sys::desktop::owner_games())"));
    }

    #[test]
    fn keyboard_arg_takes_0_to_3_only() {
        assert_eq!(keyboard_arg(Some("0")), Some(0));
        assert_eq!(keyboard_arg(Some("3")), Some(3));
        for bad in [Some("4"), Some("-1"), Some("high"), Some(""), None] {
            assert_eq!(keyboard_arg(bad), None, "{bad:?}");
        }
        // Refused in preview and tests: the gate is shut, nothing reaches the keyboard.
        let shut = crate::extras::os::Gate::new(false);
        assert!(matches!(set_keyboard_light(shut, 2), Err(Fault::Preview)));
    }

    #[test]
    fn writes_refused_in_tests_and_preview() {
        assert_eq!(Hw::live().allow(), Err(Fault::Preview));
        assert_eq!(Hw::preview().allow(), Err(Fault::Preview));
    }

    #[test]
    fn hardware_writes_refused_in_tests() {
        let g = crate::extras::os::Gate::new(true);
        let c = [
            30, 40, 50, 60, 70, 80, 90, 100, 0, 10, 20, 30, 45, 60, 80, 100,
        ];
        assert_eq!(
            set_fan_curve(g, crate::helper::Fan::Cpu, &c),
            Err(Fault::Preview)
        );
        assert_eq!(set_keyboard_light(g, 2), Err(Fault::Preview));
        assert_eq!(
            slash_write(g, Some(Look::new(9)), true),
            Err(Fault::Preview)
        );
    }

    #[test]
    fn slash_puts_back_only_what_it_can() {
        let host = |s: &str| slash_host(&serde_json::from_str(s).unwrap_or_default(), true);
        let on = host(r#"{"matrix_brightness":2,"matrix_running":12,"matrix_interval":1}"#);
        let look = Look::Show {
            pattern: 12,
            brightness: 2,
            pause: 1,
        };
        assert_eq!(on.base, Some(look));
        assert!(on.on() && on.blocked(false).is_none());
        // Off in G-Helper: off is what goes back.
        let off = host(r#"{"matrix_brightness":0,"matrix_running":19}"#);
        assert_eq!((off.base, off.on()), (Some(Look::Off), false));
        let auto = host(r#"{"matrix_brightness":2,"matrix_auto":1,"matrix_lid":1}"#);
        assert!(auto.blocked(false).is_some() && auto.blocked(true).is_none());
        assert!(auto.hides(crate::lid::Moment::Closed).is_some());
        for theirs in [
            r#"{"matrix_brightness":1,"matrix_running":19}"#,
            r#"{"matrix_brightness":1,"matrix_running":15,"slash_custom":"x"}"#,
        ] {
            assert!(host(theirs).blocked(true).is_some());
        }
    }

    /// A strip that keeps the reports it was sent.
    #[derive(Default)]
    struct Fake {
        sent: std::cell::RefCell<Vec<Vec<u8>>>,
        answer: Option<Vec<u8>>,
        broken: bool,
    }
    impl Strip for Fake {
        fn send(&self, cmd: &[u8]) -> bool {
            self.sent.borrow_mut().push(cmd.to_vec());
            !self.broken
        }
        fn set(&self, buf: &[u8]) -> bool {
            self.send(&buf[1..])
        }
        fn get(&self) -> Option<Vec<u8>> {
            self.answer.clone()
        }
    }
    #[test]
    fn every_look_sends_ghelpers_reports() {
        assert_eq!(crate::lid::NAMES.len(), SLASH_MODES.len());
        let f = Fake::default();
        assert!(slash_show(&f, Look::Off, true));
        assert_eq!(*f.sent.borrow(), [[0xD8, 2, 0, 1, 0x80]]);
        for (i, code) in SLASH_MODES.into_iter().enumerate() {
            let look = Look::Show {
                pattern: i as u8,
                brightness: 1,
                pause: 4,
            };
            // The strip hands out its record, and without one.
            for answer in [None, Some(vec![0x5D, 0xD2, 3, 0, 0x0C, 1, 0xEE, 2, 0x42])] {
                let f = Fake {
                    answer,
                    ..Fake::default()
                };
                assert!(slash_show(&f, look, true));
                let sent = f.sent.borrow();
                assert_eq!(sent.len(), 6);
                assert_eq!(sent[0], [0xD8, 2, 0, 1, 0]);
                assert_eq!((sent[4][0], sent[4][1], sent[4][5]), (0xD3, 4, code));
                assert_eq!(sent[5], [0xD3, 3, 1, 8, 0xAB, 0xFF, 1, 1, 6, 85, 0xFF, 4]);
                assert!(sent.iter().all(|r| r[0] != 0xD4), "never saved");
            }
        }
        let f = Fake {
            broken: true,
            ..Fake::default()
        };
        assert!(!slash_show(&f, Look::Off, true) && !slash_show(&f, Look::new(3), true));
    }
    #[test]
    fn a_bar_is_set_up_once_and_then_only_its_segments_go() {
        let bar = |level, brightness| Look::Bar { level, brightness };
        let f = Fake::default();
        assert!(slash_show(&f, bar(5, 3), true) && slash_show(&f, bar(6, 3), false));
        let sent = f.sent.borrow();
        assert_eq!(sent.len(), 5);
        assert_eq!(sent[0], [0xD8, 2, 0, 1, 0]);
        assert_eq!(sent[1], [0xD2, 2, 1, 8, 0xAC]);
        assert_eq!(sent[2], [0xD3, 3, 1, 8, 0xAC, 0xFF, 0xFF, 1, 5, 0xFF, 0xFF]);
        assert_eq!(sent[3], [0xD3, 0, 0, 7, 0, 0, 0, 0, 0, 63, 255]);
        assert_eq!(sent[4], [0xD3, 0, 0, 7, 0, 0, 0, 0, 0, 127, 255]);
        assert!(sent.iter().all(|r| r[0] != 0xD4), "never saved");
    }
    #[test]
    fn what_the_strip_took_is_what_the_file_says() {
        let file = std::env::temp_dir().join(format!("picker-lid-{}.txt", std::process::id()));
        let bar = Look::Bar {
            level: 9,
            brightness: 2,
        };
        let mut f = Fake::default();
        for look in [Look::new(4), bar, Look::Off] {
            assert!(slash_put(&f, look, true, Some(&file)));
            assert_eq!(lid_look::read_now(&file), Some(look));
        }
        // A strip that did not answer: the last thing it took stays.
        f.broken = true;
        assert!(!slash_put(&f, bar, true, Some(&file)));
        assert_eq!(lid_look::read_now(&file), Some(Look::Off));
        let _ = std::fs::remove_file(file);
        // Tests and previews never touch the real one.
        slash_rests(crate::extras::os::Gate::new(true), None);
    }

    /// The real strip, by hand only: another pattern for 3 s, then the saved one back.
    #[test]
    #[ignore = "live: writes to the lid light"]
    fn live_lid_light_shows_one_pattern_and_puts_the_saved_one_back() {
        let mut watch = Hw::preview();
        assert!(!watch.game_running() && !game_screen(), "not in a game");
        let host = slash_read(None);
        println!("{host:?}");
        assert!(host.present, "no lid light");
        let ac = watch.battery().ac.unwrap_or(false);
        assert_eq!(host.blocked(ac), None);
        let base = host.base.expect("a look to put back");
        let other = Look::new(if base == Look::new(5) { 8 } else { 5 });
        let mut lid = crate::lid::Lid::default();
        let picks = [None; crate::lid::COUNT];
        let start = std::time::Instant::now();
        lid.try_out(0, other, 0);
        while start.elapsed() < Duration::from_secs(5) {
            let now = start.elapsed().as_millis() as u64;
            if let Some(look) = lid.next(now, &picks, true, false) {
                let ok = slash().is_some_and(|d| slash_show(&d, look.unwrap_or(base), true));
                println!("{now} ms: {:?} -> {ok}", look.unwrap_or(base));
                lid.wrote(ok, start.elapsed().as_millis() as u64);
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        assert!(!lid.ours(), "the saved look is back");
    }

    #[test]
    fn mode_keys() {
        assert_eq!(
            (mode_key(2), mode_key(4), mode_key(5)),
            (Some(0x7F), Some(0x83), None)
        );
    }

    // Real reads only, run by hand: cargo test -p modepicker -- --ignored --nocapture
    #[test]
    #[ignore]
    fn reads_this_pc() {
        let mut hw = Hw::preview();
        let r = hw.read();
        let b = hw.battery();
        println!(
            "mode {:?} gpu {:?} limit {:?}",
            r.as_ref().map(|r| r.mode),
            r.as_ref().map(|r| r.gpu),
            r.as_ref().map(|r| r.charge_limit)
        );
        println!("ac {:?} pct {:?} rate {:?}", b.ac, b.percent, b.rate_mw);
        println!(
            "game {} screen on rtx {} apps on rtx {:?}",
            hw.game_running(),
            hw.screen_on_rtx(),
            hw.rtx_apps().map(|a| a.len())
        );
    }
}
