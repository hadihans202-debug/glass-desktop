//! The Windows side of the extras. Reads are free; every change takes a [`Gate`], which refuses in
//! preview and in test builds (like hw.rs's `Fault::Preview`). Admin jobs go through `crate::helper`.
use super::{CLIP_DAYS, DAY, Hotkey, RtxApp, TEMP_DAYS, parse_hotkey};
use crate::planner::Panel;
use crate::planner::sys::{self, Key};
use crate::stats::{self, Os};
use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, SystemTime};
use windows::Win32::{
    Devices::{DeviceAndDriverInstallation::*, Properties::DEVPROPTYPE},
    Foundation::*,
    Graphics::Gdi::*,
    NetworkManagement::{IpHelper::*, Ndis::IfOperStatusUp},
    Storage::FileSystem::GetDiskFreeSpaceExW,
    System::{
        DataExchange::*,
        LibraryLoader::{GetProcAddress, LoadLibraryW},
        Memory::{GlobalLock, GlobalUnlock},
        Performance::*,
        Power::*,
        ProcessStatus::K32EmptyWorkingSet,
        RemoteDesktop::ProcessIdToSessionId,
        Threading::*,
    },
    UI::{Input::KeyboardAndMouse::*, Shell::*, WindowsAndMessaging::*},
};
use windows::core::{PCWSTR, s, w};

/// Changes happen only through an open gate: never in preview, never under `cargo test`.
#[derive(Clone, Copy, Debug)]
pub struct Gate {
    live: bool,
}
impl Gate {
    pub fn new(live: bool) -> Self {
        Self { live }
    }
    pub fn allow(self) -> bool {
        self.live && !cfg!(test)
    }
}

// ---- Reads ----

/// Seconds since the last key or mouse input.
pub fn idle_s() -> u64 {
    let mut i = LASTINPUTINFO {
        cbSize: size_of::<LASTINPUTINFO>() as u32,
        dwTime: 0,
    };
    // SAFETY: a sized struct for one call; GetTickCount takes nothing.
    unsafe {
        if !GetLastInputInfo(&mut i).as_bool() {
            return 0;
        }
        u64::from(windows::Win32::System::SystemInformation::GetTickCount().wrapping_sub(i.dwTime))
            / 1000
    }
}
pub fn uptime_ms() -> u64 {
    sys::uptime_ms()
}
pub fn disk_free_c() -> Option<u64> {
    let mut free = 0u64;
    // SAFETY: writes one u64.
    unsafe { GetDiskFreeSpaceExW(w!("C:\\"), Some(&mut free), None, None) }.ok()?;
    Some(free)
}
/// Windows Update is waiting for a restart (V1 CheckRestart).
pub fn reboot_required() -> bool {
    Key::open(
        false,
        r"SOFTWARE\Microsoft\Windows\CurrentVersion\WindowsUpdate\Auto Update\RebootRequired",
    )
    .is_some()
}
/// The NVIDIA driver's version (V1 Shaders.CheckDriver; HKLM, read only).
pub fn nv_driver() -> Option<String> {
    Key::each_sub(
        false,
        r"SYSTEM\CurrentControlSet\Control\Class\{4d36e968-e325-11ce-bfc1-08002be10318}",
        |k| {
            k.string("ProviderName")
                .filter(|p| p.contains("NVIDIA"))
                .and_then(|_| k.string("DriverVersion"))
        },
    )
    .into_iter()
    .next()
}
const GPU_PREFS: &str = r"Software\Microsoft\DirectX\UserGpuPreferences";

/// Bytes received on the network adapters that are up (not loopback or tunnels).
pub fn net_bytes() -> u64 {
    let mut t: *mut MIB_IF_TABLE2 = std::ptr::null_mut();
    // SAFETY: Windows allocates the table; it is read within its count, then freed once.
    unsafe {
        if GetIfTable2(&mut t).is_err() || t.is_null() {
            return 0;
        }
        let n = (*t).NumEntries as usize;
        let rows = std::slice::from_raw_parts((*t).Table.as_ptr(), n);
        let sum = rows
            .iter()
            .filter(|r| r.OperStatus == IfOperStatusUp && r.Type != 24 && r.Type != 131)
            .map(|r| r.InOctets)
            .sum();
        FreeMibTable(t.cast());
        sum
    }
}

/// Disk writes in MB/s (V1 DiskMBps: installs unpack after downloading).
pub struct DiskRate {
    query: PDH_HQUERY,
    counter: PDH_HCOUNTER,
}
impl DiskRate {
    pub fn new() -> Option<Self> {
        let (mut query, mut counter) = (PDH_HQUERY::default(), PDH_HCOUNTER::default());
        // SAFETY: out-params for one query, closed in Drop.
        unsafe {
            if PdhOpenQueryW(PCWSTR::null(), 0, &mut query) != 0 {
                return None;
            }
            let path = w!(r"\PhysicalDisk(_Total)\Disk Write Bytes/sec");
            if PdhAddEnglishCounterW(query, path, 0, &mut counter) != 0 {
                PdhCloseQuery(query);
                return None;
            }
            PdhCollectQueryData(query);
        }
        Some(Self { query, counter })
    }
    pub fn mbps(&self) -> f64 {
        let mut v = PDH_FMT_COUNTERVALUE::default();
        // SAFETY: the query and counter live as long as self.
        unsafe {
            if PdhCollectQueryData(self.query) != 0
                || PdhGetFormattedCounterValue(self.counter, PDH_FMT_DOUBLE, None, &mut v) != 0
            {
                return 0.;
            }
            v.Anonymous.doubleValue / 1_048_576.
        }
    }
}
impl Drop for DiskRate {
    fn drop(&mut self) {
        // SAFETY: the query was opened in new.
        unsafe {
            PdhCloseQuery(self.query);
        }
    }
}

/// Connected Bluetooth devices with a battery level (V1 Bluetooth.Read): ("WH-1000XM5", 80).
pub fn bt_batteries() -> Vec<(String, u8)> {
    let battery = DEVPROPKEY {
        fmtid: windows::core::GUID::from_u128(0x104ea319_6ee2_4701_bd47_8ddbf425bbe5),
        pid: 2,
    };
    let name_key = DEVPROPKEY {
        fmtid: windows::core::GUID::from_u128(0xa45c254e_df1c_4efd_8020_67d146a850e0),
        pid: 14,
    };
    let mut out: Vec<(String, u8)> = Vec::new();
    for bus in [w!("BTHENUM"), w!("BTHLE")] {
        // SAFETY: the set is destroyed below; buffers are sized and passed with their lengths.
        unsafe {
            let Ok(set) = SetupDiGetClassDevsW(None, bus, None, DIGCF_PRESENT | DIGCF_ALLCLASSES)
            else {
                continue;
            };
            let mut info = SP_DEVINFO_DATA {
                cbSize: size_of::<SP_DEVINFO_DATA>() as u32,
                ..Default::default()
            };
            let mut i = 0;
            while SetupDiEnumDeviceInfo(set, i, &mut info).is_ok() {
                i += 1;
                let (mut ty, mut b, mut n) = (DEVPROPTYPE::default(), [0u8; 4], 0u32);
                let got = SetupDiGetDevicePropertyW(
                    set,
                    &info,
                    &battery,
                    &mut ty,
                    Some(&mut b),
                    Some(&mut n),
                    0,
                );
                if got.is_err() || n < 1 || b[0] > 100 {
                    continue;
                }
                let mut nb = [0u8; 512];
                let mut nn = 0u32;
                let name = SetupDiGetDevicePropertyW(
                    set,
                    &info,
                    &name_key,
                    &mut ty,
                    Some(&mut nb),
                    Some(&mut nn),
                    0,
                )
                .ok()
                .filter(|_| nn > 2)
                .map(|_| {
                    let units: Vec<u16> = nb[..nn as usize - 2]
                        .as_chunks::<2>()
                        .0
                        .iter()
                        .map(|c| u16::from_le_bytes(*c))
                        .collect();
                    String::from_utf16_lossy(&units)
                });
                if let Some(short) = name.as_deref().and_then(super::bt_short)
                    && !out.iter().any(|(n, _)| n.eq_ignore_ascii_case(&short))
                {
                    out.push((short, b[0]));
                }
            }
            let _ = SetupDiDestroyDeviceInfoList(set);
        }
    }
    out
}

fn devmode() -> DEVMODEW {
    DEVMODEW {
        dmSize: size_of::<DEVMODEW>() as u16,
        ..Default::default()
    }
}
/// The primary screen's rate and the rates it offers at this resolution (V1 RefreshRate/Rates;
/// device "" is the primary screen, as V1's Low-power charging used).
pub fn panel() -> Option<Panel> {
    let mut cur = devmode();
    // SAFETY: sized DEVMODEW out-params, one call each.
    unsafe {
        if !EnumDisplaySettingsW(PCWSTR::null(), ENUM_CURRENT_SETTINGS, &mut cur).as_bool() {
            return None;
        }
        let mut rates = Vec::new();
        let mut dm = devmode();
        let mut i = 0;
        while EnumDisplaySettingsW(PCWSTR::null(), ENUM_DISPLAY_SETTINGS_MODE(i), &mut dm).as_bool()
        {
            i += 1;
            let hz = dm.dmDisplayFrequency as i32;
            if dm.dmPelsWidth == cur.dmPelsWidth
                && dm.dmPelsHeight == cur.dmPelsHeight
                && dm.dmBitsPerPel == cur.dmBitsPerPel
                && !rates.contains(&hz)
            {
                rates.push(hz);
            }
        }
        rates.sort_unstable();
        // Bind a temporary rate to the display that actually received it.
        let mut monitor = DISPLAY_DEVICEW {
            cb: std::mem::size_of::<DISPLAY_DEVICEW>() as u32,
            ..Default::default()
        };
        use std::hash::{Hash, Hasher};
        let mut device = std::hash::DefaultHasher::new();
        if EnumDisplayDevicesW(PCWSTR(cur.dmDeviceName.as_ptr()), 0, &mut monitor, 0).as_bool() {
            monitor.DeviceID.hash(&mut device);
        } else {
            cur.dmDeviceName.hash(&mut device);
        }
        Some(Panel {
            device: device.finish().to_string(),
            hz: cur.dmDisplayFrequency as i32,
            rates,
        })
    }
}

/// The apps on the RTX for the watcher (V1 GpuWatch.Find's reads). Slow: a background thread.
pub fn rtx_apps() -> Vec<RtxApp> {
    // One reader for the whole run: building the GPU counter query each minute costs more.
    static READER: std::sync::Mutex<Option<stats::Windows>> = std::sync::Mutex::new(None);
    let mut reader = READER
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let os = reader.get_or_insert_with(Default::default);
    let (Some(bytes), Some(procs)) = (os.gpu_bytes(), os.processes()) else {
        return Vec::new();
    };
    let prefs = Key::open(true, GPU_PREFS)
        .map(|k| k.value_names())
        .unwrap_or_default();
    let mut seen: HashMap<String, ()> = HashMap::new();
    let mut out = Vec::new();
    for p in procs {
        let name = p.name.trim_end_matches(".exe").to_owned();
        if p.service
            || !bytes.contains_key(&p.pid)
            || seen.insert(name.to_lowercase(), ()).is_some()
        {
            continue;
        }
        let (path, desc) = os.describe(p.pid);
        let preference = path.as_ref().is_some_and(|x| {
            let x = x.to_string_lossy();
            prefs.iter().any(|n| n.eq_ignore_ascii_case(&x))
        });
        out.push(RtxApp {
            label: desc
                .filter(|d| !d.trim().is_empty())
                .unwrap_or_else(|| name.clone()),
            name,
            path,
            preference,
        });
    }
    out
}

// ---- Settings › System (V1 Tweaks): each reads the live value ----

const GAMECFG: &str = r"System\GameConfigStore";
const GAMEDVR: &str = r"Software\Microsoft\Windows\CurrentVersion\GameDVR";
const PERSONALIZE: &str = r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize";
const SWAP: &str = "SwapEffectUpgradeEnable=";

fn dword(path: &str, name: &str) -> Option<u32> {
    Key::open(true, path)?.dword(name)
}
/// "Current DC Power Setting Index: 0x..." from `powercfg /q` (V1 HibernateAfter).
fn power_index(sub: &str, setting: &str, dc: bool) -> Option<u32> {
    let text = sys::tool_text(
        "powercfg.exe",
        &["/q", "SCHEME_CURRENT", sub, setting],
        8000,
    );
    let tag = if dc {
        "DC Power Setting Index:"
    } else {
        "AC Power Setting Index:"
    };
    let line = text.lines().find(|l| l.contains(tag))?;
    u32::from_str_radix(line.rsplit("0x").next()?.trim(), 16).ok()
}
fn mouse_accel() -> bool {
    let mut m = [0i32; 3];
    // SAFETY: SPI_GETMOUSE fills three ints.
    unsafe {
        SystemParametersInfoW(
            SPI_GETMOUSE,
            0,
            Some(m.as_mut_ptr().cast()),
            Default::default(),
        )
    }
    .is_ok()
        && m[2] != 0
}
fn taskbar_hidden() -> bool {
    let mut d = APPBARDATA {
        cbSize: size_of::<APPBARDATA>() as u32,
        ..Default::default()
    };
    // SAFETY: a sized struct for one call.
    unsafe { SHAppBarMessage(ABM_GETSTATE, &mut d) & ABS_AUTOHIDE as usize != 0 }
}
/// Every System switch's live value. Slow (powercfg): a background thread. The taskbar switch is
/// left out while Glass runs (Glass has its own bar).
pub fn read_tweaks() -> BTreeMap<&'static str, bool> {
    let mut m = BTreeMap::new();
    m.insert(
        "gamebar",
        dword(GAMECFG, "GameDVR_Enabled").unwrap_or(1) == 0,
    );
    let gpu = Key::open(true, GPU_PREFS).and_then(|k| k.string("DirectXUserGlobalSettings"));
    m.insert(
        "windowed",
        gpu.is_some_and(|s| s.contains(&format!("{SWAP}1;"))),
    );
    m.insert("mouse", !mouse_accel());
    m.insert(
        "transparency",
        dword(PERSONALIZE, "EnableTransparency") == Some(0),
    );
    m.insert(
        "hibernate",
        power_index("SUB_SLEEP", "HIBERNATEIDLE", true).is_some_and(|v| v > 0 && v < 0x7fff_ffff),
    );
    if !glass_sys::desktop::glass_running().unwrap_or(false) {
        m.insert("taskbar", taskbar_hidden());
    }
    m.insert(
        "screenoff",
        power_index("SUB_VIDEO", "VIDEOCONLOCK", true).unwrap_or(60) <= 60
            && power_index("SUB_VIDEO", "VIDEOCONLOCK", true).unwrap_or(60) > 0,
    );
    m.insert("dark", dword(PERSONALIZE, "AppsUseLightTheme") == Some(0));
    m.insert("helper", crate::helper::win::running());
    m
}
fn broadcast_theme() {
    // SAFETY: a static string for a broadcast with a 1 s timeout per window.
    unsafe {
        SendMessageTimeoutW(
            HWND_BROADCAST,
            WM_SETTINGCHANGE,
            WPARAM(0),
            LPARAM(w!("ImmersiveColorSet").as_ptr() as isize),
            SMTO_ABORTIFHUNG,
            1000,
            None,
        );
    }
}
fn powercfg(args: &[&str]) -> bool {
    sys::tool("powercfg.exe", args, 8000).is_some()
}
/// Turns one System switch on or off, as V1 did (HKCU values, SPI, the app bar, powercfg).
pub fn set_tweak(gate: Gate, key: &str, on: bool) -> bool {
    if !gate.allow() {
        return false;
    }
    let flag = |v: bool| u32::from(v);
    match key {
        "gamebar" => {
            let a = Key::create(true, GAMECFG)
                .is_some_and(|k| k.set_dword("GameDVR_Enabled", flag(!on)));
            let b = Key::create(true, GAMEDVR)
                .is_some_and(|k| k.set_dword("AppCaptureEnabled", flag(!on)));
            a && b
        }
        "windowed" => Key::create(true, GPU_PREFS).is_some_and(|k| {
            let old = k.string("DirectXUserGlobalSettings").unwrap_or_default();
            let kept: String = old
                .split_inclusive(';')
                .filter(|p| !p.starts_with(SWAP))
                .collect();
            k.set_string(
                "DirectXUserGlobalSettings",
                &format!("{kept}{SWAP}{};", flag(on)),
            )
        }),
        "mouse" => {
            let mut m: [i32; 3] = if on { [0, 0, 0] } else { [6, 10, 1] };
            // SAFETY: SPI_SETMOUSE reads three ints.
            unsafe {
                SystemParametersInfoW(
                    SPI_SETMOUSE,
                    0,
                    Some(m.as_mut_ptr().cast()),
                    SPIF_UPDATEINIFILE | SPIF_SENDCHANGE,
                )
            }
            .is_ok()
        }
        "transparency" | "dark" => {
            let ok = Key::create(true, PERSONALIZE).is_some_and(|k| {
                if key == "dark" {
                    k.set_dword("AppsUseLightTheme", flag(!on))
                        && k.set_dword("SystemUsesLightTheme", flag(!on))
                } else {
                    k.set_dword("EnableTransparency", flag(!on))
                }
            });
            broadcast_theme();
            ok
        }
        "hibernate" => {
            let secs = if on { "10800" } else { "0" };
            powercfg(&[
                "/setdcvalueindex",
                "SCHEME_CURRENT",
                "SUB_SLEEP",
                "HIBERNATEIDLE",
                secs,
            ]) && powercfg(&["/setactive", "SCHEME_CURRENT"])
        }
        "screenoff" => {
            let (ac, dc) = if on { ("60", "60") } else { ("600", "300") };
            powercfg(&[
                "/setacvalueindex",
                "SCHEME_CURRENT",
                "SUB_VIDEO",
                "VIDEOCONLOCK",
                ac,
            ]) && powercfg(&[
                "/setdcvalueindex",
                "SCHEME_CURRENT",
                "SUB_VIDEO",
                "VIDEOCONLOCK",
                dc,
            ]) && powercfg(&["/setactive", "SCHEME_CURRENT"])
        }
        "taskbar" => {
            // SAFETY: a sized struct for one call; the tray window may be missing (then nothing).
            unsafe {
                let Ok(tray) = FindWindowW(w!("Shell_TrayWnd"), PCWSTR::null()) else {
                    return false;
                };
                let mut d = APPBARDATA {
                    cbSize: size_of::<APPBARDATA>() as u32,
                    hWnd: tray,
                    lParam: LPARAM(if on { 1 } else { 2 }),
                    ..Default::default()
                };
                SHAppBarMessage(ABM_SETSTATE, &mut d);
            }
            true
        }
        _ => false,
    }
}

// ---- Actions ----

/// Keeps the laptop awake (not the screen) until turned off (V1 Downloads.Start/Stop).
pub fn keep_awake(gate: Gate, on: bool) -> bool {
    if on && !gate.allow() {
        return false;
    }
    let flags = if on {
        ES_CONTINUOUS | ES_SYSTEM_REQUIRED
    } else {
        ES_CONTINUOUS
    };
    // SAFETY: flags only; this thread's request.
    unsafe { SetThreadExecutionState(flags) }.0 != 0
}
pub fn hibernate(gate: Gate) -> bool {
    // SAFETY: no pointers.
    gate.allow() && unsafe { SetSuspendState(true, false, false) }
}
fn flush_dns() {
    // SAFETY: dnsapi's DnsFlushResolverCache takes nothing and returns a BOOL.
    unsafe {
        if let Ok(m) = LoadLibraryW(w!("dnsapi.dll"))
            && let Some(f) = GetProcAddress(m, s!("DnsFlushResolverCache"))
        {
            let f: unsafe extern "system" fn() -> i32 = std::mem::transmute(f);
            f();
        }
    }
}
fn days_ago(days: u64) -> SystemTime {
    SystemTime::now() - Duration::from_millis(days * DAY)
}
/// Deletes files in %TEMP% over 3 days old (not the clips or claude folders) and clips over 5
/// days, skipping files in use; flushes the DNS cache. Bytes freed (V1 Optimizer.Run).
/// C:\Windows\Temp (and its old empty folders) go through the admin helper when it runs.
pub fn optimize(gate: Gate) -> u64 {
    if !gate.allow() {
        return 0;
    }
    let temp = std::env::temp_dir();
    let cut = days_ago(TEMP_DAYS);
    let mut freed = 0;
    for p in super::temp_targets(&temp) {
        let Ok(m) = std::fs::symlink_metadata(&p) else {
            continue;
        };
        if m.is_dir() {
            freed += sys::clean_tree(&p, cut);
        } else if m.is_file()
            && let (Ok(c), Ok(w)) = (m.created(), m.modified())
            && super::is_old(c, w, Some(cut))
            && std::fs::remove_file(&p).is_ok()
        {
            freed += m.len();
        }
    }
    freed += clean_clips(gate);
    flush_dns();
    // C:\Windows\Temp needs admin: only when the helper runs (a background job never prompts).
    if let Ok(r) =
        crate::helper::win::request(gate, &crate::helper::Action::CleanWindowsTemp, false)
    {
        freed += r
            .strip_prefix("ok ")
            .and_then(|n| n.parse::<u64>().ok())
            .unwrap_or(0);
    }
    freed
}
/// Game clips over 5 days (V1 CleanClips, daily).
pub fn clean_clips(gate: Gate) -> u64 {
    if !gate.allow() {
        return 0;
    }
    sys::clean_tree(
        &super::clips_dir(&std::env::temp_dir()),
        days_ago(CLIP_DAYS),
    )
}
pub fn local() -> Option<PathBuf> {
    std::env::var_os("LOCALAPPDATA").map(PathBuf::from)
}
pub fn shader_dirs() -> Vec<PathBuf> {
    local().map(|l| super::shader_dirs(&l)).unwrap_or_default()
}
/// Every file in the shader caches (V1 Shaders.Clear).
pub fn clear_shaders(gate: Gate) -> u64 {
    if !gate.allow() {
        return 0;
    }
    let all = SystemTime::now() + Duration::from_secs(60);
    shader_dirs().iter().map(|d| sys::clean_tree(d, all)).sum()
}
/// Sets the primary screen's rate if it offers it (V1 SetRefresh).
pub fn set_refresh(gate: Gate, hz: i32) -> bool {
    let Some(p) = panel() else { return false };
    if !gate.allow() || p.hz == hz || !p.rates.contains(&hz) {
        return p.hz == hz;
    }
    let mut cur = devmode();
    // SAFETY: sized DEVMODEW; CDS_UPDATEREGISTRY like V1 (flag 1).
    unsafe {
        if !EnumDisplaySettingsW(PCWSTR::null(), ENUM_CURRENT_SETTINGS, &mut cur).as_bool() {
            return false;
        }
        cur.dmDisplayFrequency = hz as u32;
        cur.dmFields = DM_DISPLAYFREQUENCY;
        ChangeDisplaySettingsExW(PCWSTR::null(), Some(&cur), None, CDS_UPDATEREGISTRY, None)
            == DISP_CHANGE_SUCCESSFUL
    }
}
/// "Use integrated GPU": Windows' per-app choice, power saving (V1 GpuWatch.UseIntegrated).
pub fn use_igpu(gate: Gate, path: &Path) -> bool {
    gate.allow()
        && Key::create(true, GPU_PREFS)
            .is_some_and(|k| k.set_string(&path.to_string_lossy(), "GpuPreference=1;"))
}

fn session(pid: u32) -> Option<u32> {
    let mut s = 0;
    // SAFETY: writes one u32.
    unsafe { ProcessIdToSessionId(pid, &mut s) }.ok().map(|_| s)
}
/// Ends a process at once (V1 EndTask): only in this session, never a protected one, never this
/// app or the app in front.
pub fn end_task(gate: Gate, pid: u32, name: &str, front: &str) -> bool {
    // SAFETY: no arguments.
    let me = unsafe { GetCurrentProcessId() };
    if !gate.allow()
        || pid <= 4
        || pid == me
        || stats::is_protected(name)
        || name.eq_ignore_ascii_case(front)
        || session(pid).is_none()
        || session(pid) != session(me)
    {
        return false;
    }
    // SAFETY: the handle is closed after one call.
    unsafe {
        let Ok(h) = OpenProcess(PROCESS_TERMINATE, false, pid) else {
            return false;
        };
        let ok = TerminateProcess(h, 1).is_ok();
        let _ = CloseHandle(h);
        ok
    }
}
/// Pids by exe name (no ".exe"), this session only.
pub fn pids_named(name: &str) -> Vec<u32> {
    named(&running(), name)
}
/// The ones of `running` with this exe name.
pub fn named(all: &[(u32, String)], name: &str) -> Vec<u32> {
    let own = all.iter().filter(|p| p.1.eq_ignore_ascii_case(name));
    own.map(|p| p.0).collect()
}
/// (pid, exe name without ".exe") of every process of this session.
pub fn running() -> Vec<(u32, String)> {
    // SAFETY: no arguments.
    let mine = session(unsafe { GetCurrentProcessId() });
    let mut os = stats::Windows::default();
    os.processes()
        .unwrap_or_default()
        .into_iter()
        .filter(|p| session(p.pid) == mine)
        .map(|p| (p.pid, p.name.trim_end_matches(".exe").to_owned()))
        .collect()
}
/// Pages out every app's memory but the one in front (V1 Ram.Trim); (available MB before, after).
/// Windows pages it back in as each app needs it.
pub fn trim_memory(gate: Gate, keep: Option<u32>) -> Option<(u64, u64)> {
    if !gate.allow() {
        return None;
    }
    let before = sys::memory_mb()?.1;
    let mut os = stats::Windows::default();
    for p in os.processes().unwrap_or_default() {
        if p.pid <= 4 || Some(p.pid) == keep || p.service {
            continue;
        }
        // SAFETY: the handle is closed after one call.
        unsafe {
            if let Ok(h) = OpenProcess(PROCESS_SET_QUOTA | PROCESS_QUERY_INFORMATION, false, p.pid)
            {
                let _ = K32EmptyWorkingSet(h);
                let _ = CloseHandle(h);
            }
        }
    }
    Some((before, sys::memory_mb()?.1))
}
/// This process's own working set back to Windows (V1's TrimMemory between popups). Not gated:
/// it changes nothing but where our pages sit; they fault back from the standby list.
pub fn trim_self() {
    // SAFETY: the pseudo-handle of this process needs no closing.
    let _ = unsafe { K32EmptyWorkingSet(GetCurrentProcess()) };
}
/// The foreground app window (not the desktop or taskbar, not this app): (window, pid).
pub fn front_window() -> Option<(HWND, u32)> {
    // SAFETY: plain window queries.
    unsafe {
        let h = GetForegroundWindow();
        if h.is_invalid() {
            return None;
        }
        let mut class = [0u16; 64];
        let n = GetClassNameW(h, &mut class) as usize;
        let class = String::from_utf16_lossy(&class[..n]);
        if [
            "Progman",
            "WorkerW",
            "Shell_TrayWnd",
            "Shell_SecondaryTrayWnd",
        ]
        .contains(&class.as_str())
        {
            return None;
        }
        let mut pid = 0;
        GetWindowThreadProcessId(h, Some(&mut pid));
        (pid != 0 && pid != GetCurrentProcessId()).then_some((h, pid))
    }
}
/// Keeps a window above the others, or lets it go (V1 Ctrl+Alt+T); its new state.
pub fn pin(gate: Gate, h: HWND, on: bool) -> bool {
    let after = if on { HWND_TOPMOST } else { HWND_NOTOPMOST };
    // SAFETY: a window handle from GetForegroundWindow; no size or move.
    gate.allow()
        && unsafe {
            SetWindowPos(
                h,
                Some(after),
                0,
                0,
                0,
                0,
                SWP_NOSIZE | SWP_NOMOVE | SWP_NOACTIVATE,
            )
        }
        .is_ok()
}
pub fn window_alive(h: HWND) -> bool {
    // SAFETY: a handle check only.
    unsafe { IsWindow(Some(h)).as_bool() }
}
pub fn hung(h: HWND) -> bool {
    // SAFETY: a handle check only.
    unsafe { IsHungAppWindow(h).as_bool() }
}
fn class_of(h: HWND) -> String {
    let mut class = [0u16; 64];
    // SAFETY: the buffer's length is passed.
    let n = unsafe { GetClassNameW(h, &mut class) } as usize;
    String::from_utf16_lossy(&class[..n])
}
pub(crate) fn clipboard_text() -> Option<String> {
    // SAFETY: the clipboard is opened, read under its lock and closed.
    unsafe {
        OpenClipboard(None).ok()?;
        let text = GetClipboardData(13).ok().and_then(|h| {
            let g = HGLOBAL(h.0);
            let p = GlobalLock(g) as *const u16;
            let s = (!p.is_null()).then(|| {
                let n = (0..).take_while(|&i| *p.add(i) != 0).count();
                String::from_utf16_lossy(std::slice::from_raw_parts(p, n))
            });
            let _ = GlobalUnlock(g);
            s
        });
        let _ = CloseClipboard();
        text
    }
}
fn set_clipboard_text(text: Option<&str>) {
    // SAFETY: the clipboard is opened, emptied, given a moved global and closed.
    unsafe {
        if OpenClipboard(None).is_err() {
            return;
        }
        let _ = EmptyClipboard();
        if let Some(t) = text {
            let w: Vec<u16> = t.encode_utf16().chain([0]).collect();
            if let Ok(g) = windows::Win32::System::Memory::GlobalAlloc(
                windows::Win32::System::Memory::GMEM_MOVEABLE,
                w.len() * 2,
            ) {
                let p = GlobalLock(g) as *mut u16;
                if !p.is_null() {
                    std::ptr::copy_nonoverlapping(w.as_ptr(), p, w.len());
                    let _ = GlobalUnlock(g);
                    let _ = SetClipboardData(13, Some(HANDLE(g.0)));
                }
            }
        }
        let _ = CloseClipboard();
    }
}
pub(crate) fn key_input(vk: u16, up: bool) -> INPUT {
    INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: VIRTUAL_KEY(vk),
                dwFlags: if up {
                    KEYEVENTF_KEYUP
                } else {
                    Default::default()
                },
                ..Default::default()
            },
        },
    }
}
pub(crate) fn char_input(ch: u16, up: bool) -> INPUT {
    let mut i = key_input(0, up);
    // SAFETY: ki is the variant set by key_input.
    unsafe {
        i.Anonymous.ki.wScan = ch;
        i.Anonymous.ki.dwFlags |= KEYEVENTF_UNICODE;
    }
    i
}
pub(crate) fn send(inputs: &[INPUT]) {
    // SAFETY: a slice of initialized inputs with their size.
    unsafe {
        SendInput(inputs, size_of::<INPUT>() as i32);
    }
}
/// The clipboard holds something a text-only put-back would destroy (a picture, files).
pub(crate) fn non_text(formats: &[u32]) -> bool {
    // CF_HDROP (files), or anything without CF_UNICODETEXT (Windows makes it from other text).
    !formats.is_empty() && (formats.contains(&15) || !formats.contains(&13))
}
/// `non_text` of the real clipboard; one that can't be read counts, so it is never emptied.
pub fn clipboard_holds_non_text() -> bool {
    let mut formats = Vec::new();
    // SAFETY: the clipboard is opened, its format list read and closed.
    unsafe {
        if OpenClipboard(None).is_err() {
            return true;
        }
        let mut f = EnumClipboardFormats(0);
        while f != 0 {
            formats.push(f);
            f = EnumClipboardFormats(f);
        }
        let _ = CloseClipboard();
    }
    non_text(&formats)
}
#[test]
fn a_copied_picture_or_file_is_not_text() {
    // CF_BITMAP and CF_DIB; CF_HDROP; files with a text form; plain text; empty.
    assert!(non_text(&[2, 8]) && non_text(&[15]) && non_text(&[15, 13]));
    assert!(!non_text(&[13, 1, 7, 16]) && !non_text(&[]));
}
/// The selected text in the app in front (V1 WindowTools.SelectedText): Ctrl+C with the clipboard
/// put back after (text only). In a terminal, what is already copied. Blocks ~1 s: a thread.
pub fn selected_text(gate: Gate) -> Option<String> {
    if !gate.allow() {
        return None;
    }
    let (h, _) = front_window()?;
    if matches!(
        class_of(h).as_str(),
        "ConsoleWindowClass" | "CASCADIA_HOSTING_WINDOW_CLASS"
    ) {
        return clipboard_text().filter(|t| !t.trim().is_empty());
    }
    // The hotkey's own Ctrl and Alt must be up first, or the app sees Ctrl+Alt+C.
    for _ in 0..20 {
        // SAFETY: key state reads.
        let down = [VK_CONTROL, VK_MENU, VK_SHIFT]
            .iter()
            .any(|k| unsafe { GetAsyncKeyState(k.0 as i32) } < 0);
        if !down {
            break;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    let saved = clipboard_text();
    set_clipboard_text(None);
    send(&[
        key_input(VK_CONTROL.0, false),
        key_input(0x43, false),
        key_input(0x43, true),
        key_input(VK_CONTROL.0, true),
    ]);
    std::thread::sleep(Duration::from_millis(250));
    let text = clipboard_text();
    set_clipboard_text(saved.as_deref());
    text.filter(|t| !t.trim().is_empty())
}
/// Restarts now (V1 restart reminder, after its 30 s card).
pub fn restart(gate: Gate) -> bool {
    gate.allow() && sys::tool("shutdown.exe", &["/r", "/t", "0"], 10_000).is_some()
}
/// Windows' sleep study as a web page (V1 SleepReport); the file to open.
pub fn sleep_report(gate: Gate) -> Option<PathBuf> {
    if !gate.allow() {
        return None;
    }
    let out = std::env::temp_dir().join(format!("sleep-report-{}.html", crate::hw::now_ms()));
    let o = out.to_string_lossy().into_owned();
    sys::tool(
        "powercfg.exe",
        &["/sleepstudy", "/duration", "3", "/output", &o],
        60_000,
    );
    out.exists().then_some(out)
}
/// The Wi-Fi's name, for "Connected to …" (V1 Wifi.Ssid). Read in process: no netsh.
pub fn wifi_ssid() -> Option<String> {
    use windows::Networking::Connectivity::{NetworkConnectivityLevel, NetworkInformation};
    NetworkInformation::GetConnectionProfiles()
        .ok()?
        .into_iter()
        .filter(|p| {
            p.IsWlanConnectionProfile().is_ok_and(|w| w)
                && p.GetNetworkConnectivityLevel()
                    .is_ok_and(|l| l != NetworkConnectivityLevel::None)
        })
        .find_map(|p| {
            let name = p
                .WlanConnectionProfileDetails()
                .ok()?
                .GetConnectedSsid()
                .ok()?;
            Some(name.to_string()).filter(|s| !s.is_empty())
        })
}
/// The app in front is a terminal (Ctrl+C there stops programs, so search uses what's copied).
pub fn front_is_terminal() -> bool {
    front_window().is_some_and(|(h, _)| {
        matches!(
            class_of(h).as_str(),
            "ConsoleWindowClass" | "CASCADIA_HOSTING_WINDOW_CLASS"
        )
    })
}
pub fn clipboard_empty() -> bool {
    clipboard_text().is_none_or(|t| t.trim().is_empty())
}
/// Writes a whole file through a temporary one, so a crash never leaves it half written.
pub fn save_atomic(gate: Gate, path: &Path, text: &str) -> bool {
    if !gate.allow() {
        return false;
    }
    let tmp = path.with_extension("tmp");
    let ok = (|| {
        use std::io::Write;
        std::fs::create_dir_all(path.parent()?).ok()?;
        let mut f = std::fs::File::create(&tmp).ok()?;
        f.write_all(text.as_bytes()).ok()?;
        f.sync_all().ok()?;
        drop(f);
        std::fs::rename(&tmp, path).ok()
    })();
    ok.is_some()
}
pub fn flush_dns_cache(gate: Gate) {
    if gate.allow() {
        flush_dns();
    }
}
pub fn open(path: &Path) {
    sys::open(path);
}

// ---- Hotkeys ----

/// Registers the hotkeys (combo text, as set on the Hotkeys page) on `hwnd`; each with whether
/// Windows gave it to us (false: another app holds it, or the text isn't a combo).
pub fn register_hotkeys(gate: Gate, hwnd: HWND, keys: &[(Hotkey, String)]) -> Vec<(Hotkey, bool)> {
    if !gate.allow() {
        return Vec::new();
    }
    keys.iter()
        .map(|(h, text)| {
            let ok = parse_hotkey(text).is_some_and(|(mods, vk)| {
                // SAFETY: our window, our ids.
                unsafe {
                    RegisterHotKey(
                        Some(hwnd),
                        h.id(),
                        HOT_KEY_MODIFIERS(mods) | MOD_NOREPEAT,
                        vk,
                    )
                }
                .is_ok()
            });
            (*h, ok)
        })
        .collect()
}
pub fn unregister_hotkeys(hwnd: HWND, keys: &[(Hotkey, bool)]) {
    for (h, _) in keys.iter().filter(|k| k.1) {
        // SAFETY: ids we registered on this window.
        unsafe {
            let _ = UnregisterHotKey(Some(hwnd), h.id());
        }
    }
}

// ---- Sound, controller, dimmer, accent (V1 Audio.Playing, Native.PadUsed, Dimmer, WindowsAccent) ----

/// Sound is coming out of the default output right now (its peak meter). Call on a thread.
pub fn playing() -> bool {
    use windows::Win32::Media::Audio::{Endpoints::IAudioMeterInformation, *};
    use windows::Win32::System::Com::*;
    // SAFETY: COM for this thread, typed interfaces that release themselves.
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        let read = || -> windows::core::Result<f32> {
            let e: IMMDeviceEnumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)?;
            let d = e.GetDefaultAudioEndpoint(eRender, eConsole)?;
            let m: IAudioMeterInformation = d.Activate(CLSCTX_ALL, None)?;
            m.GetPeakValue()
        };
        read().is_ok_and(|p| p > 0.001)
    }
}

static PADS: Mutex<Option<([u32; 4], std::time::Instant)>> = Mutex::new(None);
/// Seconds since a game controller was last used (seen between two calls).
pub fn pad_idle_s() -> u64 {
    use windows::Win32::UI::Input::XboxController::{XINPUT_STATE, XInputGetState};
    let mut now = [0u32; 4];
    for (i, n) in now.iter_mut().enumerate() {
        let mut s = XINPUT_STATE::default();
        // SAFETY: writes one sized struct.
        if unsafe { XInputGetState(i as u32, &mut s) } == 0 {
            *n = s.dwPacketNumber;
        }
    }
    let Ok(mut g) = PADS.lock() else {
        return u64::MAX;
    };
    let at = match *g {
        Some((old, at)) if old == now => at,
        Some(_) => std::time::Instant::now(),
        // First look: nothing known yet, count from long ago.
        None => std::time::Instant::now() - Duration::from_secs(3600),
    };
    *g = Some((now, at));
    at.elapsed().as_secs()
}

unsafe extern "system" fn dim_proc(h: HWND, m: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    // SAFETY: default handling for our own window.
    unsafe { DefWindowProcW(h, m, w, l) }
}
/// Any topmost window can knock an exclusive D3D game out of fullscreen (the HUD's rule,
/// hud/src/osd.rs `exclusive`).
fn may_dim(state: Option<QUERY_USER_NOTIFICATION_STATE>) -> bool {
    state != Some(QUNS_RUNNING_D3D_FULL_SCREEN)
}
/// A click-through black veil over one screen (V1 Dimmer); dropped = gone.
pub struct Dimmer(HWND);
impl Dimmer {
    pub fn show(gate: Gate) -> Option<Self> {
        // SAFETY: a plain state query.
        if !gate.allow() || !may_dim(unsafe { SHQueryUserNotificationState() }.ok()) {
            return None;
        }
        // SAFETY: registers a class (again is harmless), makes and shows our own window.
        unsafe {
            let inst = windows::Win32::System::LibraryLoader::GetModuleHandleW(None).ok()?;
            let class = w!("GlassV2.ModePicker.Dim");
            let wc = WNDCLASSEXW {
                cbSize: size_of::<WNDCLASSEXW>() as u32,
                lpfnWndProc: Some(dim_proc),
                hInstance: inst.into(),
                lpszClassName: class,
                hbrBackground: HBRUSH(GetStockObject(BLACK_BRUSH).0),
                ..Default::default()
            };
            RegisterClassExW(&wc);
            let mon = MonitorFromWindow(GetForegroundWindow(), MONITOR_DEFAULTTOPRIMARY);
            let mut mi = MONITORINFO {
                cbSize: size_of::<MONITORINFO>() as u32,
                ..Default::default()
            };
            let _ = GetMonitorInfoW(mon, &mut mi);
            let r = mi.rcMonitor;
            let h = CreateWindowExW(
                WS_EX_LAYERED
                    | WS_EX_TRANSPARENT
                    | WS_EX_TOPMOST
                    | WS_EX_TOOLWINDOW
                    | WS_EX_NOACTIVATE,
                class,
                PCWSTR::null(),
                WS_POPUP,
                r.left,
                r.top,
                r.right - r.left,
                r.bottom - r.top,
                None,
                None,
                Some(inst.into()),
                None,
            )
            .ok()?;
            let _ = SetLayeredWindowAttributes(h, COLORREF(0), 170, LWA_ALPHA);
            let _ = ShowWindow(h, SW_SHOWNOACTIVATE);
            Some(Self(h))
        }
    }
}
impl Drop for Dimmer {
    fn drop(&mut self) {
        // SAFETY: our own window, destroyed once on the thread that made it.
        unsafe {
            let _ = DestroyWindow(self.0);
        }
    }
}

const ACCENT: &str = r"Software\Microsoft\Windows\CurrentVersion\Explorer\Accent";
const DWM: &str = r"Software\Microsoft\Windows\DWM";
fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}
fn unhex(s: &str) -> Option<Vec<u8>> {
    (0..s.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(s.get(i..i + 2)?, 16).ok())
        .collect()
}
/// The accent as it is now, to put back later: (name, value) pairs for the store.
pub fn accent_saved() -> Option<Vec<(String, String)>> {
    let a = Key::open(true, ACCENT)?;
    let d = Key::open(true, DWM);
    let mut out = vec![(
        "orig_accent_palette".to_owned(),
        hex(&a.binary("AccentPalette")?),
    )];
    for n in ["AccentColorMenu", "StartColorMenu"] {
        out.push((
            format!("orig_accent_{n}"),
            a.dword(n).unwrap_or(0).to_string(),
        ));
    }
    for n in ["AccentColor", "ColorizationColor", "ColorPrevalence"] {
        let v = d.as_ref().and_then(|k| k.dword(n)).unwrap_or(0);
        out.push((format!("orig_dwm_{n}"), v.to_string()));
    }
    Some(out)
}
/// Windows' accent in the mode's colour; title bars stay plain. Blocks up to a few seconds
/// (the change is broadcast): call on a thread.
pub fn accent_follow(gate: Gate, argb: u32) -> bool {
    if !gate.allow() {
        return false;
    }
    let p = super::accent_palette(argb);
    let rgb = |i: usize| [p[i * 4], p[i * 4 + 1], p[i * 4 + 2]];
    let c = super::abgr(rgb(3));
    let ok = Key::create(true, ACCENT).is_some_and(|k| {
        k.set_binary("AccentPalette", &p)
            & k.set_dword("AccentColorMenu", c)
            & k.set_dword("StartColorMenu", super::abgr(rgb(4)))
    }) && Key::create(true, DWM).is_some_and(|k| {
        k.set_dword("AccentColor", c)
            & k.set_dword("ColorizationColor", 0xC400_0000 | (argb & 0xff_ffff))
            & k.set_dword("ColorPrevalence", 0)
    });
    broadcast_theme();
    ok
}
/// Puts back what [`accent_saved`] read (`get` reads the store).
pub fn accent_restore(gate: Gate, get: impl Fn(&str) -> Option<String>) -> bool {
    if !gate.allow() {
        return false;
    }
    let Some(pal) = get("orig_accent_palette")
        .and_then(|h| unhex(&h))
        .filter(|p| p.len() == 32)
    else {
        return false;
    };
    let n = |k: &str| get(k).and_then(|v| v.parse::<u32>().ok()).unwrap_or(0);
    let ok = Key::create(true, ACCENT).is_some_and(|k| {
        k.set_binary("AccentPalette", &pal)
            & k.set_dword("AccentColorMenu", n("orig_accent_AccentColorMenu"))
            & k.set_dword("StartColorMenu", n("orig_accent_StartColorMenu"))
    }) && Key::create(true, DWM).is_some_and(|k| {
        ["AccentColor", "ColorizationColor", "ColorPrevalence"]
            .iter()
            .all(|d| k.set_dword(d, n(&format!("orig_dwm_{d}"))))
    });
    broadcast_theme();
    ok
}
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_dimmer_stays_off_an_exclusive_game() {
        assert!(!may_dim(Some(QUNS_RUNNING_D3D_FULL_SCREEN)));
        // Borderless games and video read as busy or ordinary: dimmed as before.
        assert!(may_dim(Some(QUNS_BUSY)));
        assert!(may_dim(Some(QUNS_ACCEPTS_NOTIFICATIONS)));
        assert!(may_dim(None));
    }

    #[test]
    fn the_gate_is_shut_in_tests_and_changes_refuse() {
        let g = Gate::new(true);
        assert!(!g.allow());
        assert_eq!(optimize(g), 0);
        assert_eq!(clear_shaders(g), 0);
        assert_eq!(clean_clips(g), 0);
        assert!(!set_tweak(g, "dark", true));
        assert!(!end_task(g, 1234, "notepad", ""));
        assert!(trim_memory(g, None).is_none());
        assert!(!keep_awake(g, true));
        assert!(!hibernate(g));
        assert!(!restart(g));
        assert!(!use_igpu(g, Path::new(r"C:\x.exe")));
        assert!(selected_text(g).is_none());
        assert!(
            register_hotkeys(g, HWND::default(), &[(Hotkey::Note, "Ctrl+Alt+N".into())]).is_empty()
        );
    }
}
