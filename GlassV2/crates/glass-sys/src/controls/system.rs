//! The logo menu's and Control Center's system actions (V1 LogoMenu.cs, PowerSheet.cs, Toggles.cs).
//! Reads are cheap and run on the controls' system worker. Every write comes through the controls
//! queue and its live gate, so previews and tests never change anything.
use super::Permit;
use crate::pilot_data::Image;
use std::{
    os::windows::process::CommandExt,
    path::Path,
    sync::atomic::{AtomicBool, Ordering::Relaxed},
    time::{Duration, Instant},
};
use windows::{
    Devices::Radios::{RadioKind, RadioState},
    Networking::{
        Connectivity::NetworkInformation,
        NetworkOperators::{
            NetworkOperatorTetheringManager, TetheringOperationStatus, TetheringOperationalState,
        },
    },
    Win32::{
        Foundation::*,
        Security::*,
        Storage::FileSystem::*,
        System::{Com::*, Power::*, Registry::*, Shutdown::*, SystemInformation::*, Threading::*},
        UI::{Input::KeyboardAndMouse::*, Shell::*, WindowsAndMessaging::*},
    },
    core::{GUID, HSTRING, Interface, PCWSTR, w},
};

/// Control Center switches that change a Windows setting. Focus is Glass's own (a setting the
/// notification filter reads), so it lives with the bar.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Toggle {
    Airplane,
    Hotspot,
    NightLight,
    Saver,
    Nearby,
    Awake,
    Captions,
    Camera,
}
pub const TOGGLES: [Toggle; 8] = [
    Toggle::Airplane,
    Toggle::Hotspot,
    Toggle::NightLight,
    Toggle::Saver,
    Toggle::Nearby,
    Toggle::Awake,
    Toggle::Captions,
    Toggle::Camera,
];
impl Toggle {
    /// Radio and process work waits on Windows: the slow worker. Keep awake must stay on the one
    /// long-lived fast worker, because Windows ties that request to the thread that made it.
    pub fn slow(self) -> bool {
        matches!(
            self,
            Self::Airplane | Self::Hotspot | Self::Captions | Self::Saver
        )
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Power {
    Sleep,
    Lock,
    LogOut,
    Restart,
    ShutDown,
    UpdateRestart,
    UpdateShutDown,
}
impl Power {
    /// Asked once more before it runs (V1: held 0.6 s, then the confirm sheet).
    pub fn confirms(self) -> bool {
        !matches!(self, Self::Sleep | Self::Lock)
    }
    /// The plain variant of an update one (V1's right-click "without the update").
    pub fn plain(self) -> Self {
        match self {
            Self::UpdateRestart => Self::Restart,
            Self::UpdateShutDown => Self::ShutDown,
            p => p,
        }
    }
    pub fn verb(self) -> &'static str {
        match self {
            Self::Sleep => "Sleep",
            Self::Lock => "Lock Screen",
            Self::LogOut => "Log Out",
            Self::Restart => "Restart",
            Self::ShutDown => "Shut Down",
            Self::UpdateRestart => "Update and Restart",
            Self::UpdateShutDown => "Update and Shut Down",
        }
    }
    pub fn question(self) -> &'static str {
        match self {
            Self::LogOut => "Log out now?",
            Self::Restart => "Restart now?",
            Self::ShutDown => "Shut down now?",
            Self::UpdateRestart => "Update and restart now?",
            Self::UpdateShutDown => "Update and shut down now?",
            Self::Sleep => "Sleep now?",
            Self::Lock => "",
        }
    }
    pub fn what(self) -> &'static str {
        match self {
            Self::LogOut => "You'll be logged out. Open apps close.",
            Self::Restart => "Your PC will restart. Open apps close.",
            Self::ShutDown => "Your PC will shut down. Open apps close.",
            Self::UpdateRestart => "Your PC will install updates and restart.",
            Self::UpdateShutDown => "Your PC will install updates and shut down.",
            Self::Sleep => "Keep apps open and put the laptop to sleep.",
            Self::Lock => "",
        }
    }
    /// With an update staged, Restart and Shut Down offer the update variant first (V1 PowerSheet).
    pub fn with_update(self, staged: bool) -> Self {
        match self {
            Self::Restart if staged => Self::UpdateRestart,
            Self::ShutDown if staged => Self::UpdateShutDown,
            p => p,
        }
    }
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Open {
    /// Where Windows' warmth slider is, when the Display page cannot offer its own.
    NightLightSettings,
    Settings,
    WifiSettings,
    BluetoothSettings,
    BatterySettings,
    SoundSettings,
    DisplaySettings,
    CameraSettings,
    FocusSettings,
    Store,
    Updates,
    Tasks,
    About,
    GlassSettings,
    ForceQuit,
    /// A recent item's own path (from [`Status::recent`]).
    File(String),
    RevealFile(String),
    CopyPath(String),
    Storage,
}
#[derive(Clone, Default)]
pub struct Meter {
    pub fraction: Option<f32>,
    pub detail: String,
}
#[derive(Clone)]
pub struct Recent {
    pub when: String,
    pub name: String,
    pub path: String,
    pub icon: Option<Image>,
}
// A deliberate click can reapply the already-saved mode after the Windows
// theme changed independently. Wait for the shell to see the matching save.
type ThemeReply = std::sync::mpsc::Sender<bool>;
static EXPLICIT_THEME: std::sync::Mutex<Option<(usize, ThemeReply)>> = std::sync::Mutex::new(None);
pub fn request_appearance(mode: usize, reply: ThemeReply) {
    if let Ok(mut pending) = EXPLICIT_THEME.lock() {
        *pending = Some((mode, reply));
    }
}
pub fn take_appearance(mode: &str) -> Option<ThemeReply> {
    let mut pending = EXPLICIT_THEME.lock().ok()?;
    if crate::quick::APPEARANCE.get(pending.as_ref()?.0).copied() == Some(mode) {
        pending.take().map(|(_, reply)| reply)
    } else {
        None
    }
}
#[test]
fn explicit_mode_waits_for_save_and_applies_once() {
    request_appearance(0, std::sync::mpsc::channel().0);
    assert!(take_appearance("auto").is_none());
    assert!(take_appearance("dark").is_some());
    assert!(take_appearance("dark").is_none());
}
#[derive(Clone, Default)]
pub struct Status {
    pub picker: Option<String>,
    pub awake_mode: usize,
    pub appearance: usize,
    pub keyboard: Option<u8>,
    /// By [`Toggle`]; None: not on this PC (or unreadable).
    pub toggles: [Option<bool>; 8],
    /// Windows has an update waiting for a restart.
    pub staged: bool,
    pub device: String,
    /// "Windows 11 Pro · up 3 h · Glass V2"
    pub line: String,
    /// Disk, Memory, Battery.
    pub meters: [Meter; 3],
    pub recent: Vec<Recent>,
    /// Window titles that look unsaved ('*' or '●' first), at most 5. Shown, never logged.
    pub unsaved: Vec<String>,
    /// The Display page's values; read only when this snapshot is asked for.
    pub display: Option<crate::display::Display>,
}
impl Status {
    pub fn get(&self, t: Toggle) -> Option<bool> {
        self.toggles[t as usize]
    }
}

// ---- reading (system worker) ----

/// `full`: also the logo menu's card, meters, recent items and unsaved windows.
pub fn read(full: bool) -> Status {
    // File reads belong on the system worker, never on a popup's first frame.
    let mut s = Status {
        picker: super::tray::icons()
            .into_iter()
            .find(|icon| {
                Path::new(&icon.exe)
                    .file_name()
                    .and_then(|v| v.to_str())
                    .is_some_and(|exe| {
                        exe.eq_ignore_ascii_case("ModePickerV2.exe")
                            || exe.eq_ignore_ascii_case("ModePicker.exe")
                    })
            })
            .map(|icon| icon.key),
        appearance: crate::quick::appearance(&crate::settings_text()),
        keyboard: crate::status::power()
            .ok()
            .and_then(|p| p.ac)
            .and_then(crate::quick::keyboard_light),
        ..Status::default()
    };
    for t in TOGGLES {
        s.toggles[t as usize] = state(t);
    }
    s.staged = update_staged();
    s.display = crate::display::read();
    if full {
        let (device, line) = card();
        s.device = device;
        s.line = line;
        s.meters = meters();
        s.recent = recent_items(20);
        s.unsaved = unsaved();
    }
    s
}
fn state(t: Toggle) -> Option<bool> {
    match t {
        Toggle::Airplane => {
            let radios = crate::status::radios().ok()?;
            (!radios.is_empty()).then(|| radios.iter().all(|r| r.1 != RadioState::On))
        }
        Toggle::Hotspot => Some(
            tethering().ok()?.TetheringOperationalState().ok()? == TetheringOperationalState::On,
        ),
        Toggle::NightLight => night_data().map(|d| d.get(18) == Some(&0x15)),
        Toggle::Saver => {
            let p = crate::status::power().ok()?;
            p.percent?;
            Some(p.saver || saver_threshold() == Some(100))
        }
        Toggle::Nearby => Some(
            dword(
                HKEY_CURRENT_USER,
                CDP,
                w!("NearShareChannelUserAuthzPolicy"),
            )
            .unwrap_or(0)
                != 0,
        ),
        Toggle::Awake => Some(AWAKE.load(Relaxed)),
        Toggle::Captions => crate::desktop::process_running("LiveCaptions.exe").ok(),
        Toggle::Camera => Some(camera_allowed()),
    }
}
fn dword(root: HKEY, key: PCWSTR, name: PCWSTR) -> Option<u32> {
    let (mut v, mut n) = (0u32, 4u32);
    // SAFETY: a 4-byte output for a DWORD value.
    unsafe {
        RegGetValueW(
            root,
            key,
            name,
            RRF_RT_REG_DWORD,
            None,
            Some((&raw mut v).cast()),
            Some(&mut n),
        )
        .ok()
        .ok()?;
    }
    Some(v)
}
fn text(root: HKEY, key: PCWSTR, name: PCWSTR) -> Option<String> {
    let mut buf = [0u16; 256];
    let mut n = size_of_val(&buf) as u32;
    // SAFETY: bounded UTF-16 output; RegGetValueW terminates it.
    unsafe {
        RegGetValueW(
            root,
            key,
            name,
            RRF_RT_REG_SZ,
            None,
            Some(buf.as_mut_ptr().cast()),
            Some(&mut n),
        )
        .ok()
        .ok()?;
    }
    let len = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    Some(String::from_utf16_lossy(&buf[..len]))
}
fn set_dword(key: PCWSTR, name: PCWSTR, v: u32) -> windows::core::Result<()> {
    // SAFETY: one DWORD value in a key of our own user (created if missing).
    unsafe {
        RegSetKeyValueW(
            HKEY_CURRENT_USER,
            key,
            name,
            REG_DWORD.0,
            Some((&raw const v).cast()),
            4,
        )
        .ok()
    }
}

/// "Zephyrus G14" from the BIOS family ("ROG Zephyrus G14"), else the product without its model code.
pub fn device_name(family: Option<&str>, product: Option<&str>) -> String {
    let real = |s: &&str| {
        let s = s.trim();
        !s.is_empty() && !s.contains("To be filled") && !s.contains("System Product")
    };
    let Some(n) = family.filter(real).or(product.filter(real)) else {
        return "This laptop".into();
    };
    let mut n = n.trim();
    for brand in ["ROG", "TUF", "ASUS", "HP", "Dell", "Lenovo"] {
        if let Some(rest) = n
            .strip_prefix(brand)
            .filter(|r| r.starts_with(char::is_whitespace))
        {
            n = rest.trim_start();
            break;
        }
    }
    // A trailing model code: two capitals, three digits, then anything ("GA403UI_GA403UI").
    if let Some((head, last)) = n.rsplit_once(char::is_whitespace) {
        let b = last.as_bytes();
        if b.len() >= 5
            && b[..2].iter().all(u8::is_ascii_uppercase)
            && b[2..5].iter().all(u8::is_ascii_digit)
        {
            n = head.trim_end();
        }
    }
    n.into()
}
/// "Windows 11 Pro": the registry still says "Windows 10" on 11; the build tells.
pub fn windows_name(build: u32, edition: Option<&str>) -> String {
    let n = match build {
        22000.. => "Windows 11",
        1.. => "Windows 10",
        0 => "Windows",
    };
    let ed = edition.and_then(|e| {
        [
            ("Professional", "Pro"),
            ("Core", "Home"),
            ("Enterprise", "Enterprise"),
            ("Education", "Education"),
        ]
        .into_iter()
        .find(|(k, _)| e.starts_with(k))
        .map(|p| p.1)
    });
    ed.map_or_else(|| n.into(), |e| format!("{n} {e}"))
}
pub fn short_uptime(secs: u64) -> String {
    match secs {
        86_400.. => format!("{} d", secs / 86_400),
        3600.. => format!("{} h", secs / 3600),
        _ => format!("{} min", (secs / 60).max(1)),
    }
}
/// "4 h left", "35 min left", "charging", "plugged in".
pub fn battery_line(plugged: bool, charging: bool, left: Option<u32>) -> String {
    if charging {
        return "charging".into();
    }
    if plugged {
        return "plugged in".into();
    }
    match left.filter(|s| *s > 0) {
        None => "on battery".into(),
        Some(s) if s >= 3600 => {
            let m = s % 3600 / 60;
            format!(
                "{} h{} left",
                s / 3600,
                if m >= 10 {
                    format!(" {m} m")
                } else {
                    String::new()
                }
            )
        }
        Some(s) => format!("{} min left", (s / 60).max(1)),
    }
}
/// The laptop's model name in the BIOS keys, like "ROG Zephyrus G14 GA403UI_GA403UI".
pub(crate) fn product() -> Option<String> {
    let bios = w!(r"HARDWARE\DESCRIPTION\System\BIOS");
    text(HKEY_LOCAL_MACHINE, bios, w!("SystemProductName"))
}
fn gb(bytes: u64) -> String {
    let gb = bytes as f64 / f64::from(1u32 << 30);
    if gb >= 100. {
        format!("{gb:.0} GB")
    } else {
        format!("{:.1} GB", gb).replace(".0 ", " ")
    }
}
fn card() -> (String, String) {
    let bios = w!(r"HARDWARE\DESCRIPTION\System\BIOS");
    let nt = w!(r"SOFTWARE\Microsoft\Windows NT\CurrentVersion");
    let device = device_name(
        text(HKEY_LOCAL_MACHINE, bios, w!("SystemFamily")).as_deref(),
        text(HKEY_LOCAL_MACHINE, bios, w!("SystemProductName")).as_deref(),
    );
    let build = text(HKEY_LOCAL_MACHINE, nt, w!("CurrentBuild")).and_then(|b| b.parse().ok());
    let windows = windows_name(
        build.unwrap_or(0),
        text(HKEY_LOCAL_MACHINE, nt, w!("EditionID")).as_deref(),
    );
    // SAFETY: no arguments.
    let up = unsafe { GetTickCount64() } / 1000;
    (
        device,
        format!("{windows} \u{b7} up {} \u{b7} Glass V2", short_uptime(up)),
    )
}
/// The three quick meters alone, without the slow parts of `read`.
pub fn meters() -> [Meter; 3] {
    let mut m: [Meter; 3] = Default::default();
    let drive = std::env::var("SystemDrive").unwrap_or_else(|_| "C:".into()) + "\\";
    let (mut free, mut total) = (0u64, 0u64);
    // SAFETY: plain out-parameters for one local drive.
    if unsafe {
        GetDiskFreeSpaceExW(
            &HSTRING::from(drive),
            Some(&mut free),
            Some(&mut total),
            None,
        )
    }
    .is_ok()
        && total > 0
    {
        m[0] = Meter {
            fraction: Some(1. - free as f32 / total as f32),
            detail: format!("{} free", gb(free)),
        };
    }
    let mut mem = MEMORYSTATUSEX {
        dwLength: size_of::<MEMORYSTATUSEX>() as u32,
        ..Default::default()
    };
    // SAFETY: a sized MEMORYSTATUSEX.
    if unsafe { GlobalMemoryStatusEx(&mut mem) }.is_ok() {
        m[1] = Meter {
            fraction: Some(mem.dwMemoryLoad as f32 / 100.),
            detail: format!(
                "{} of {}",
                gb(mem.ullTotalPhys - mem.ullAvailPhys),
                gb(mem.ullTotalPhys)
            ),
        };
    }
    if let Ok(p) = crate::status::power()
        && let Some(pct) = p.percent
    {
        m[2] = Meter {
            fraction: Some(f32::from(pct) / 100.),
            detail: battery_line(
                p.ac == Some(true),
                p.charging == Some(true),
                p.remaining_seconds,
            ),
        };
    }
    m
}
/// Windows has an update installed and waiting for a restart (V1 PowerSheet.UpdateStaged).
pub fn staged(reboot_required: bool, flyout: u32, enhanced: u32) -> bool {
    reboot_required || (enhanced == 1 && flyout != 0)
}
fn update_staged() -> bool {
    let mut key = HKEY::default();
    // SAFETY: read-only open of a fixed key, closed at once.
    let required = unsafe {
        let ok = RegOpenKeyExW(
            HKEY_LOCAL_MACHINE,
            w!(r"SOFTWARE\Microsoft\Windows\CurrentVersion\WindowsUpdate\Auto Update\RebootRequired"),
            None,
            KEY_READ,
            &mut key,
        )
        .is_ok();
        if ok {
            let _ = RegCloseKey(key);
        }
        ok
    };
    let orch = w!(r"SOFTWARE\Microsoft\WindowsUpdate\Orchestrator");
    staged(
        required,
        dword(HKEY_LOCAL_MACHINE, orch, w!("ShutdownFlyoutOptions")).unwrap_or(0),
        dword(HKEY_LOCAL_MACHINE, orch, w!("EnhancedShutdownEnabled")).unwrap_or(0),
    )
}
/// (shortcut name, its target) newest first → up to `n` items. Dropped: no target (a URI or a
/// virtual item), anything but a local drive path, a missing one, a repeat (V1 PickRecent).
pub fn pick_recent(
    links: impl IntoIterator<Item = Option<String>>,
    exists: impl Fn(&str) -> bool,
    n: usize,
) -> Vec<(String, String)> {
    let mut seen: Vec<String> = Vec::new();
    let mut list = Vec::new();
    for t in links.into_iter().flatten() {
        let b = t.as_bytes();
        if b.len() < 3 || !b[0].is_ascii_alphabetic() || b[1] != b':' || b[2] != b'\\' {
            continue;
        }
        let t = if t.len() > 3 {
            t.trim_end_matches('\\').to_owned()
        } else {
            t
        };
        let lower = t.to_lowercase();
        if seen.contains(&lower) || !exists(&t) {
            continue;
        }
        seen.push(lower);
        let name = Path::new(&t)
            .file_name()
            .map_or_else(|| t.clone(), |f| f.to_string_lossy().into_owned());
        list.push((name, t));
        if list.len() == n {
            break;
        }
    }
    list
}
fn recent_items(n: usize) -> Vec<Recent> {
    let Some(dir) =
        std::env::var_os("APPDATA").map(|a| Path::new(&a).join(r"Microsoft\Windows\Recent"))
    else {
        return vec![];
    };
    let mut links: Vec<_> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| {
            e.path()
                .extension()
                .is_some_and(|x| x.eq_ignore_ascii_case("lnk"))
        })
        .filter_map(|e| Some((e.metadata().ok()?.modified().ok()?, e.path())))
        .collect();
    links.sort_by_key(|l| std::cmp::Reverse(l.0));
    // shortcut: network drives are skipped before touching them (an offline NAS stalled V1's check
    // ~20 s); allow them with a timeout if the owner wants NAS files here.
    let local = |p: &str| {
        let root = HSTRING::from(&p[..3]);
        // SAFETY: a drive root string.
        (unsafe { GetDriveTypeW(&root) }) != 4 // DRIVE_REMOTE
    };
    let h24 = crate::preview::clock_24h();
    // Recency is the Shell link's last-use time, not the document edit time.
    let mut stamps = std::collections::HashMap::new();
    let picked = pick_recent(
        links.iter().take(80).map(|(time, link)| {
            let target = link_target(link)?;
            stamps
                .entry(target.trim_end_matches('\\').to_owned())
                .or_insert(*time);
            Some(target)
        }),
        |p| local(p) && Path::new(p).exists(),
        n,
    );
    picked
        .into_iter()
        .enumerate()
        .map(|(i, (name, path))| Recent {
            when: if Path::new(&path).is_dir() {
                "Folder".into()
            } else {
                stamps
                    .get(path.trim_end_matches('\\'))
                    .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                    .and_then(|d| {
                        let text = crate::widget_data::local_time(
                            (d.as_nanos() / 100) as i64 + 116444736000000000,
                        );
                        let (hour, minute) = text.split_once(':')?;
                        let (hour, minute) = (hour.parse().ok()?, minute.parse().ok()?);
                        Some(crate::widget_data::clock_text(hour, minute, h24))
                    })
                    .unwrap_or_default()
            },
            icon: (i < 12)
                .then(|| crate::pilot_data::icon(&path).ok())
                .flatten(),
            name,
            path,
        })
        .collect()
}
fn link_target(lnk: &Path) -> Option<String> {
    // SAFETY: a local ShellLink object on this COM worker; the path buffer is bounded.
    unsafe {
        let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER).ok()?;
        link.cast::<IPersistFile>()
            .ok()?
            .Load(&HSTRING::from(lnk.as_os_str()), STGM_READ)
            .ok()?;
        let mut buf = [0u16; 1024];
        link.GetPath(&mut buf, std::ptr::null_mut(), 0).ok()?;
        let len = buf.iter().position(|&c| c == 0).unwrap_or(0);
        (len > 0).then(|| String::from_utf16_lossy(&buf[..len]))
    }
}
/// '*' (Notepad, Office, most editors) or '●' (VS Code) first: may have unsaved work.
pub fn looks_unsaved(title: &str) -> bool {
    title.starts_with('*') || title.starts_with('\u{25cf}')
}
fn unsaved() -> Vec<String> {
    unsafe extern "system" fn each(h: HWND, out: LPARAM) -> windows::core::BOOL {
        // SAFETY: `out` is the caller's Vec for the length of the enumeration.
        unsafe {
            let list = &mut *(out.0 as *mut Vec<String>);
            if IsWindowVisible(h).as_bool() {
                let mut buf = [0u16; 256];
                let n = GetWindowTextW(h, &mut buf).max(0) as usize;
                let title = String::from_utf16_lossy(&buf[..n]);
                if looks_unsaved(&title) && list.len() < 5 {
                    list.push(title);
                }
            }
        }
        true.into()
    }
    let mut list: Vec<String> = Vec::new();
    // SAFETY: the callback only touches the local list, which outlives the call.
    let _ = unsafe { EnumWindows(Some(each), LPARAM(&raw mut list as isize)) };
    list
}

// ---- small saved state (airplane radios, energy saver levels): V1 kept these in its settings ----

fn state_file() -> Option<std::path::PathBuf> {
    Some(Path::new(&std::env::var_os("LOCALAPPDATA")?).join(r"GlassV2\system-state.txt"))
}
fn saved(key: &str) -> Option<String> {
    let text = std::fs::read_to_string(state_file()?).ok()?;
    text.lines()
        .find_map(|l| l.strip_prefix(key)?.strip_prefix('=').map(str::to_owned))
}
fn save(key: &str, value: &str) -> windows::core::Result<()> {
    let path = state_file().ok_or(E_FAIL)?;
    save_in(&path, key, value).map_err(|_| E_FAIL.into())
}
fn save_in(path: &Path, key: &str, value: &str) -> std::io::Result<()> {
    // Airplane and battery saver write from different workers.
    static WRITE: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let _lock = WRITE
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let text = match std::fs::read_to_string(path) {
        Ok(text) => text,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => String::new(),
        Err(e) => return Err(e),
    };
    let mut lines: Vec<String> = text
        .lines()
        .filter(|l| !l.starts_with(&format!("{key}=")))
        .map(str::to_owned)
        .collect();
    if !value.is_empty() {
        lines.push(format!("{key}={value}"));
    }
    std::fs::create_dir_all(path.parent().unwrap_or(path))?;
    // Whole or not at all: this is the only copy of the old values.
    let temp = path.with_extension("tmp");
    std::fs::write(&temp, lines.join("\r\n"))?;
    std::fs::rename(&temp, path)
}
/// The radios to turn back on: those on now, plus, after a failed attempt, those it already
/// turned off.
fn restore_list(were: &[String], saved: Option<&str>, failed: bool) -> String {
    let mut list = were.to_vec();
    if failed {
        for kind in saved.unwrap_or_default().split('|') {
            if !kind.is_empty() && !list.iter().any(|k| k == kind) {
                list.push(kind.to_owned());
            }
        }
    }
    list.join("|")
}
#[test]
fn a_retried_airplane_mode_still_remembers_wifi() {
    let on = ["3".to_string()];
    assert_eq!(restore_list(&on, Some("1|3"), true), "3|1");
    assert_eq!(restore_list(&on, Some("1|3"), false), "3");
    assert_eq!(restore_list(&on, None, true), "3");
}
#[test]
fn the_restore_record_survives_a_failed_read() {
    let dir = std::env::temp_dir().join(format!("glass-state-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let path = dir.join("system-state.txt");
    save_in(&path, "a", "1").expect("first");
    save_in(&path, "b", "2").expect("second");
    save_in(&path, "a", "").expect("clear");
    assert_eq!(std::fs::read_to_string(&path).expect("record"), "b=2");
    // Not readable as text: never rewritten from nothing.
    std::fs::write(&path, [b'b', b'=', 0xff]).expect("damage");
    assert!(save_in(&path, "a", "1").is_err());
    assert_eq!(std::fs::read(&path).expect("kept"), [b'b', b'=', 0xff]);
    std::fs::remove_dir_all(&dir).expect("own temp folder");
}

// ---- the switches (controls workers) ----

static AWAKE: AtomicBool = AtomicBool::new(false);
/// Windows drops a thread's keep-awake request when the thread ends; so does the switch.
struct Holder;
impl Drop for Holder {
    fn drop(&mut self) {
        AWAKE.store(false, Relaxed);
    }
}
thread_local!(static HOLDER: Holder = const { Holder });

const CDP: PCWSTR = w!(r"Software\Microsoft\Windows\CurrentVersion\CDP");
const NIGHT: PCWSTR = w!(
    r"Software\Microsoft\Windows\CurrentVersion\CloudStore\Store\DefaultAccount\Current\default$windows.data.bluelightreduction.bluelightreductionstate\windows.data.bluelightreduction.bluelightreductionstate"
);
const CAMERA: PCWSTR =
    w!(r"SOFTWARE\Microsoft\Windows\CurrentVersion\CapabilityAccessManager\ConsentStore\webcam");

pub(super) fn apply(t: Toggle, on: bool, permit: &Permit) -> windows::core::Result<()> {
    if state(t) == Some(on) {
        return Ok(());
    }
    match t {
        Toggle::Airplane => airplane(on, permit),
        Toggle::Hotspot => {
            let m = tethering()?;
            permit.check()?;
            let op = if on {
                m.StartTetheringAsync()?
            } else {
                m.StopTetheringAsync()?
            };
            let result = super::within(op, Duration::from_secs(20))?;
            if result.Status()? == TetheringOperationStatus::Success {
                Ok(())
            } else {
                Err(E_ACCESSDENIED.into())
            }
        }
        Toggle::NightLight => {
            let d = night_data().ok_or(E_NOTIMPL)?;
            if (d.get(18) == Some(&0x15)) == on {
                return Ok(());
            }
            let n = night_flipped(&d).ok_or(E_NOTIMPL)?;
            write_blob(NIGHT, &d, &n, &|| permit.check())?;
            if state(t) == Some(on) {
                Ok(())
            } else {
                Err(E_FAIL.into())
            }
        }
        Toggle::Saver => saver(on, permit),
        Toggle::Nearby => {
            permit.check()?;
            set_dword(CDP, w!("NearShareChannelUserAuthzPolicy"), u32::from(on))?;
            if on {
                set_dword(CDP, w!("CdpSessionUserAuthzPolicy"), 1)?;
            }
            Ok(())
        }
        Toggle::Awake => {
            permit.check()?;
            HOLDER.with(|_| ());
            let flags = if on {
                ES_CONTINUOUS | ES_SYSTEM_REQUIRED | ES_DISPLAY_REQUIRED
            } else {
                ES_CONTINUOUS
            };
            // SAFETY: no pointers; held by this (long-lived) worker thread.
            if unsafe { SetThreadExecutionState(flags) }.0 == 0 {
                return Err(E_FAIL.into());
            }
            AWAKE.store(on, Relaxed);
            Ok(())
        }
        Toggle::Captions => {
            permit.check()?;
            // Windows' own shortcut starts or closes Live Captions (V1 FlipCaptions).
            keys(&[0x5B, 0x11, 0x4C]);
            settle(
                || state(Toggle::Captions) == Some(on),
                Duration::from_secs(4),
            )
        }
        Toggle::Camera => {
            permit.check()?;
            let value = HSTRING::from(if on { "Allow" } else { "Deny" });
            let bytes = (value.len() + 1) as u32 * 2;
            // The machine-wide switch (V1) needs admin rights; Glass V2 runs without them, so the
            // user's own "let apps use the camera" switch is used too. Both must allow.
            for root in [HKEY_LOCAL_MACHINE, HKEY_CURRENT_USER] {
                let current = text(root, CAMERA, w!("Value"));
                if on == (current.as_deref() != Some("Deny")) {
                    continue;
                }
                // SAFETY: one string value, sized with its terminator.
                let r = unsafe {
                    RegSetKeyValueW(
                        root,
                        CAMERA,
                        w!("Value"),
                        REG_SZ.0,
                        Some(value.as_ptr().cast()),
                        bytes,
                    )
                };
                if r.is_err() && (on || root == HKEY_CURRENT_USER) {
                    return Err(E_ACCESSDENIED.into());
                }
            }
            if camera_allowed() == on {
                Ok(())
            } else {
                Err(E_ACCESSDENIED.into())
            }
        }
    }
}
fn settle(done: impl Fn() -> bool, limit: Duration) -> windows::core::Result<()> {
    let end = Instant::now() + limit;
    while !done() {
        if Instant::now() > end {
            return Err(ERROR_TIMEOUT.to_hresult().into());
        }
        std::thread::sleep(Duration::from_millis(150));
    }
    Ok(())
}
fn camera_allowed() -> bool {
    [HKEY_LOCAL_MACHINE, HKEY_CURRENT_USER]
        .into_iter()
        .all(|root| text(root, CAMERA, w!("Value")).as_deref() != Some("Deny"))
}
fn tethering() -> windows::core::Result<NetworkOperatorTetheringManager> {
    let profile = NetworkInformation::GetInternetConnectionProfile()?;
    NetworkOperatorTetheringManager::CreateFromConnectionProfile(&profile)
}
/// Every radio off; turning it off again brings back the ones that were on (V1 FlipAirplane).
fn airplane(on: bool, permit: &Permit) -> windows::core::Result<()> {
    let radios = crate::status::radios()?;
    if on {
        let were: Vec<String> = radios
            .iter()
            .filter(|r| r.1 == RadioState::On)
            .map(|r| r.0.0.to_string())
            .collect();
        let failed = saved("airplane_partial").is_some();
        let list = restore_list(&were, saved("airplane_restore").as_deref(), failed);
        save("airplane_restore", &list)?;
        // Cleared only when every radio went off.
        save("airplane_partial", "1")?;
        for (kind, state) in &radios {
            if *state == RadioState::On {
                super::radio(*kind, false, permit)?;
            }
        }
        save("airplane_partial", "")?;
    } else {
        let kinds = saved("airplane_restore")
            .filter(|k| !k.is_empty())
            .unwrap_or_else(|| "1|3".into()); // WiFi|Bluetooth
        for k in kinds.split('|').filter_map(|k| k.parse().ok()) {
            if radios.iter().any(|r| r.0.0 == k) {
                super::radio(RadioKind(k), true, permit)?;
            }
        }
        save("airplane_partial", "")?;
    }
    Ok(())
}
fn night_data() -> Option<Vec<u8>> {
    blob(NIGHT)
}
fn blob(key: PCWSTR) -> Option<Vec<u8>> {
    let mut buf = [0u8; 512];
    let mut n = buf.len() as u32;
    // SAFETY: bounded binary output.
    unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            key,
            w!("Data"),
            RRF_RT_REG_BINARY,
            None,
            Some(buf.as_mut_ptr().cast()),
            Some(&mut n),
        )
        .ok()
        .ok()?;
    }
    Some(buf[..n as usize].to_vec())
}
/// Writes a night light record, unless it changed since it was read (never overwrite a newer
/// schedule or state).
fn write_blob(
    key: PCWSTR,
    old: &[u8],
    new: &[u8],
    check: &dyn Fn() -> windows::core::Result<()>,
) -> windows::core::Result<()> {
    if blob(key).as_deref() != Some(old) {
        return Err(E_FAIL.into());
    }
    check()?;
    // SAFETY: our own user's value, the same format it was read in.
    unsafe {
        RegSetKeyValueW(
            HKEY_CURRENT_USER,
            key,
            w!("Data"),
            REG_BINARY.0,
            Some(new.as_ptr().cast()),
            new.len() as u32,
        )
        .ok()
    }
}
const WARM: PCWSTR = w!(
    r"Software\Microsoft\Windows\CurrentVersion\CloudStore\Store\DefaultAccount\Current\default$windows.data.bluelightreduction.settings\windows.data.bluelightreduction.settings"
);
/// Where the warmth sits in the settings record: a Bond record inside a record, field 40 (header
/// `CF 28`), kelvin times two as two 7-bit bytes, low part first. Found only when the header is
/// there exactly once and the number is a real one (1200 to 6500 K); never guessed.
fn warmth_at(d: &[u8]) -> Option<(usize, u32)> {
    const START: [u8; 4] = [0x43, 0x42, 0x01, 0x00];
    let inner = d
        .windows(4)
        .enumerate()
        .filter(|(_, w)| *w == START)
        .nth(1)?
        .0
        + 4;
    let mut found = d
        .get(inner..)?
        .windows(2)
        .enumerate()
        .filter(|(_, w)| *w == [0xCF, 0x28]);
    let at = inner + found.next()?.0 + 2;
    if found.next().is_some() {
        return None;
    }
    let (&low, &high) = (d.get(at)?, d.get(at + 1)?);
    if low < 0x80 || high >= 0x80 {
        return None;
    }
    let kelvin = (u32::from(low & 0x7f) | u32::from(high) << 7) / 2;
    (1200..=6500).contains(&kelvin).then_some((at, kelvin))
}
/// 0 (6500 K) to 100 (1200 K).
pub fn night_warmth(d: &[u8]) -> Option<u8> {
    Some(((6500 - warmth_at(d)?.1 + 26) / 53) as u8)
}
/// The record with another warmth: two bytes changed in place, and the time stamp (bytes 10 to
/// 14) moved on by at least 2 s, which Windows wants before it reads it.
pub fn night_warmed(d: &[u8], percent: u8, now: u64) -> Option<Vec<u8>> {
    let at = warmth_at(d)?.0;
    let number = (6500 - 53 * u32::from(percent.min(100))) * 2;
    let stamp = d.get(10..15)?;
    if stamp[..4].iter().any(|b| *b < 0x80) || stamp[4] >= 0x80 {
        return None;
    }
    let old = stamp
        .iter()
        .enumerate()
        .fold(0u64, |v, (i, b)| v | u64::from(b & 0x7f) << (7 * i));
    let new = now.max(old + 2);
    let mut n = d.to_vec();
    n[at] = (number & 0x7f) as u8 | 0x80;
    n[at + 1] = (number >> 7) as u8;
    for (i, b) in n[10..15].iter_mut().enumerate() {
        *b = (new >> (7 * i)) as u8 & 0x7f | if i < 4 { 0x80 } else { 0 };
    }
    Some(n)
}
pub(crate) fn warmth() -> Option<u8> {
    night_warmth(&blob(WARM)?)
}
pub(crate) fn set_warmth(
    percent: u8,
    check: &dyn Fn() -> windows::core::Result<()>,
) -> windows::core::Result<()> {
    let d = blob(WARM).ok_or(E_NOTIMPL)?;
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |t| t.as_secs());
    let n = night_warmed(&d, percent, now).ok_or(E_NOTIMPL)?;
    write_blob(WARM, &d, &n, check)
}
/// Night light's saved state flipped (format from nightlight-cli, MIT; V1 NightFlipped).
/// shortcut: undocumented format; if a Windows update changes it, the switch reports failure and
/// Windows Settings still works.
pub fn night_flipped(d: &[u8]) -> Option<Vec<u8>> {
    let mut n = match (d.len(), d.get(18)) {
        // on -> off: drop the 2 bytes at 23-24
        (43, Some(0x15)) => {
            let mut n = [&d[..23], &d[25..]].concat();
            n[18] = 0x13;
            n
        }
        // off -> on: insert 0x10 0x00 at 23
        (41, Some(0x13)) => {
            let mut n = [&d[..23], &[0x10, 0x00], &d[23..]].concat();
            n[18] = 0x15;
            n
        }
        _ => return None,
    };
    // The change counter Windows watches.
    if let Some(b) = n[10..15].iter_mut().find(|b| **b != 0xff) {
        *b += 1;
    }
    Some(n)
}
/// What a click on Battery saver does, from (switched on here, running now) (V1 SaverPlan).
#[derive(Debug, PartialEq, Eq)]
pub enum SaverPlan {
    Restore,
    Pause,
    Force,
}
pub fn saver_plan(wanted: bool, running: bool) -> SaverPlan {
    if wanted {
        SaverPlan::Restore
    } else if running {
        SaverPlan::Pause
    } else {
        SaverPlan::Force
    }
}
const SAVER_GROUP: GUID = GUID::from_u128(0xde830923_a562_41af_a086_e3a2c6bad2da);
const SAVER_LEVEL: GUID = GUID::from_u128(0xe69653ca_cf7f_4f05_aa73_cb833fa90ad4);
fn active_scheme() -> Option<GUID> {
    let mut p: *mut GUID = std::ptr::null_mut();
    // SAFETY: Windows allocates the GUID; copied, then freed with LocalFree.
    unsafe {
        PowerGetActiveScheme(None, &mut p).ok().ok()?;
        let g = *p;
        let _ = LocalFree(Some(HLOCAL(p.cast())));
        Some(g)
    }
}
fn saver_threshold() -> Option<u32> {
    let scheme = active_scheme()?;
    let mut v = 0;
    // SAFETY: GUIDs live on the stack for the call.
    let r = unsafe {
        PowerReadDCValueIndex(
            None,
            Some(&scheme),
            Some(&SAVER_GROUP),
            Some(&SAVER_LEVEL),
            &mut v,
        )
    };
    (r == 0).then_some(v)
}
static SAVER_WRITE: std::sync::Mutex<()> = std::sync::Mutex::new(());
fn set_saver_threshold(scheme: GUID, before: u32, level: u32) -> windows::core::Result<()> {
    if level > 100 || active_scheme() != Some(scheme) || saver_threshold() != Some(before) {
        return Err(E_FAIL.into());
    }
    // SAFETY: as above; the scheme is re-applied so Windows reads the new level.
    unsafe {
        if PowerWriteDCValueIndex(None, &scheme, Some(&SAVER_GROUP), Some(&SAVER_LEVEL), level) != 0
        {
            return Err(E_ACCESSDENIED.into());
        }
        if active_scheme() != Some(scheme) {
            return Err(E_FAIL.into());
        }
        PowerSetActiveScheme(None, Some(&scheme)).ok()?;
    }
    if active_scheme() == Some(scheme) && saver_threshold() == Some(level) {
        Ok(())
    } else {
        Err(E_FAIL.into())
    }
}
/// Windows turns saver on below a battery level; 100 = always on (on battery). Off puts the old
/// level back; switched off while Windows ran it, the old level returns once plugged in.
fn saver(on: bool, permit: &Permit) -> windows::core::Result<()> {
    let _lock = SAVER_WRITE.lock().map_err(|_| E_FAIL)?;
    let scheme = active_scheme().ok_or(E_FAIL)?;
    let level = saver_threshold().ok_or(E_NOTIMPL)?;
    let power = crate::status::power()?;
    if (level == 100 || power.saver) == on {
        return Ok(());
    }
    let restore = saved("saver_restore")
        .and_then(|v| v.parse::<u32>().ok())
        .filter(|v| *v < 100);
    permit.check()?;
    // External 100% thresholds have no restore record. Off must disable
    // them on AC too, even when Windows isn't actively saving power.
    match saver_plan(level == 100 && restore.is_some(), !on) {
        SaverPlan::Restore => {
            let old = restore.ok_or(E_FAIL)?;
            let still_active =
                power.ac == Some(false) && power.percent.is_some_and(|p| u32::from(p) <= old);
            // Old values are recorded before Windows is changed, and cleared after.
            if still_active {
                save("saver_paused", &old.to_string())?;
            }
            set_saver_threshold(scheme, level, if still_active { 0 } else { old })?;
            save("saver_restore", "")?;
        }
        SaverPlan::Pause => {
            if level != 100 && level != 0 {
                save("saver_paused", &level.to_string())?;
            }
            set_saver_threshold(scheme, level, 0)?;
            if level == 100 {
                save("saver_paused", "")?;
                save("saver_restore", "")?;
            }
        }
        SaverPlan::Force => {
            let old = saved("saver_paused")
                .and_then(|v| v.parse::<u32>().ok())
                .filter(|v| level == 0 && *v < 100)
                .unwrap_or(level);
            save("saver_restore", &old.to_string())?;
            set_saver_threshold(scheme, level, 100)?;
            save("saver_paused", "")?;
        }
    }
    Ok(())
}
/// Plugged in after saver was switched off at low battery: Windows' own level comes back.
pub(super) fn resume_saver() {
    let Ok(_lock) = SAVER_WRITE.lock() else {
        return;
    };
    if let Some(level) = saved("saver_paused").and_then(|v| v.parse::<u32>().ok())
        && level < 100
        && crate::status::power().is_ok_and(|p| p.ac == Some(true))
        && let Some(scheme) = active_scheme()
        && set_saver_threshold(scheme, 0, level).is_ok()
    {
        // A record left behind is retried and changes nothing.
        let _ = save("saver_paused", "");
    }
}
/// One SendInput batch (all down, then all up), so typed keys can't land inside the chord.
pub(crate) fn keys(chord: &[u8]) {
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
/// G-Helper's direct mode hotkeys: Ctrl+Shift+Alt+F16..F20 for slots 0-4 (the keys ModePicker V2
/// sends, hw.rs `mode_key`). Only while G-Helper runs, or the keys would land in the focused app.
pub fn ghelper_mode_key(slot: u8) -> Option<u8> {
    Some(match slot {
        0 => 0x80, // F17 Balanced
        1 => 0x81, // F18 Turbo
        2 => 0x7F, // F16 Silent
        3 => 0x82,
        4 => 0x83,
        _ => return None,
    })
}
pub(super) fn ghelper_mode(slot: u8) -> bool {
    let Some(key) = ghelper_mode_key(slot) else {
        return false;
    };
    if !crate::desktop::process_running("GHelper.exe").unwrap_or(false) {
        return false;
    }
    keys(&[0x11, 0x10, 0x12, key]);
    true
}

// ---- power and opening things ----

pub(super) fn power(p: Power, permit: &Permit) -> windows::core::Result<()> {
    if cfg!(test) {
        return Err(E_ACCESSDENIED.into());
    }
    permit.check()?;
    // SAFETY: documented calls with no borrowed memory beyond the call.
    unsafe {
        match p {
            Power::Lock => LockWorkStation(),
            // shortcut: apps can't start Modern Standby directly, so the screen goes off and
            // Windows goes to standby on its own as with its screen-off timeout (V1 Sleep).
            Power::Sleep => PostMessageW(
                Some(HWND_BROADCAST),
                WM_SYSCOMMAND,
                WPARAM(SC_MONITORPOWER as usize),
                LPARAM(2),
            ),
            Power::LogOut => {
                ExitWindowsEx(EWX_LOGOFF, SHTDN_REASON_FLAG_PLANNED).or_else(|_| shutdown_exe("/l"))
            }
            _ => {
                privilege(w!("SeShutdownPrivilege"));
                let restart = matches!(p, Power::Restart | Power::UpdateRestart);
                let mut flags = if restart {
                    SHUTDOWN_RESTART
                } else {
                    SHUTDOWN_POWEROFF
                };
                if matches!(p, Power::UpdateRestart | Power::UpdateShutDown) {
                    flags |= SHUTDOWN_INSTALL_UPDATES;
                }
                if InitiateShutdownW(
                    PCWSTR::null(),
                    PCWSTR::null(),
                    0,
                    flags,
                    SHTDN_REASON_FLAG_PLANNED,
                ) == 0
                {
                    Ok(())
                } else {
                    shutdown_exe(if restart { "/r /t 0" } else { "/s /t 0" })
                }
            }
        }
    }
}
fn shutdown_exe(args: &str) -> windows::core::Result<()> {
    let ok = std::process::Command::new(r"C:\Windows\System32\shutdown.exe")
        .raw_arg(args)
        .creation_flags(CREATE_NO_WINDOW.0)
        .status()
        .is_ok_and(|s| s.success());
    if ok { Ok(()) } else { Err(E_FAIL.into()) }
}
fn privilege(name: PCWSTR) {
    // SAFETY: our own process token, closed here; one privilege adjusted.
    unsafe {
        let mut token = HANDLE::default();
        if OpenProcessToken(
            GetCurrentProcess(),
            TOKEN_ADJUST_PRIVILEGES | TOKEN_QUERY,
            &mut token,
        )
        .is_err()
        {
            return;
        }
        let mut tp = TOKEN_PRIVILEGES {
            PrivilegeCount: 1,
            ..Default::default()
        };
        tp.Privileges[0].Attributes = SE_PRIVILEGE_ENABLED;
        if LookupPrivilegeValueW(PCWSTR::null(), name, &mut tp.Privileges[0].Luid).is_ok() {
            let _ = AdjustTokenPrivileges(token, false, Some(&tp), 0, None, None);
        }
        let _ = CloseHandle(token);
    }
}
pub(super) fn open(o: &Open, permit: &Permit) -> windows::core::Result<()> {
    if cfg!(test) {
        return Err(E_ACCESSDENIED.into());
    }
    let target = match o {
        Open::Storage => "ms-settings:storagesense",
        Open::CopyPath(path) | Open::RevealFile(path) => {
            permit.check()?;
            if !Path::new(path).is_absolute() {
                return Err(E_INVALIDARG.into());
            }
            let ok = if matches!(o, Open::CopyPath(_)) {
                crate::app_actions::copy_text(path)
            } else {
                crate::search::reveal(Path::new(path))
            };
            return if ok {
                Ok(())
            } else {
                Err(windows::Win32::Foundation::E_FAIL.into())
            };
        }
        Open::Settings => "ms-settings:",
        Open::WifiSettings => "ms-settings:network-wifi",
        Open::BluetoothSettings => "ms-settings:bluetooth",
        Open::BatterySettings => "ms-settings:batterysaver",
        Open::SoundSettings => "ms-settings:sound",
        Open::DisplaySettings => "ms-settings:display",
        Open::CameraSettings => "ms-settings:camera",
        Open::NightLightSettings => "ms-settings:nightlight",
        Open::FocusSettings => "ms-settings:quiethours",
        Open::Store => "ms-windows-store:",
        Open::Updates => "ms-settings:windowsupdate",
        Open::Tasks => "taskmgr.exe",
        // Glass's own windows, each in its own GlassV2.exe process (`--settings`, `--force-quit`,
        // `--about`: About This Laptop, V1 AboutWindow), single-instance there.
        Open::GlassSettings | Open::ForceQuit | Open::About => {
            permit.check()?;
            let name = match o {
                Open::ForceQuit => "force-quit",
                Open::About => "about",
                _ => "settings",
            };
            return crate::preview::launch_surface(name);
        }
        Open::File(path) => {
            if !Path::new(path).is_absolute() || !Path::new(path).exists() {
                return Err(E_INVALIDARG.into());
            }
            path
        }
    };
    permit.check()?;
    // SAFETY: a verb and a target string that live for the call.
    let r = unsafe {
        ShellExecuteW(
            None,
            w!("open"),
            &HSTRING::from(target),
            PCWSTR::null(),
            PCWSTR::null(),
            SW_SHOWNORMAL,
        )
    };
    if r.0 as isize > 32 {
        Ok(())
    } else {
        Err(E_FAIL.into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn card_words() {
        assert_eq!(
            device_name(
                Some("ROG Zephyrus G14"),
                Some("ROG Zephyrus G14 GA403UI_GA403UI")
            ),
            "Zephyrus G14"
        );
        assert_eq!(
            device_name(None, Some("ROG Zephyrus G14 GA403UI_GA403UI")),
            "Zephyrus G14"
        );
        assert_eq!(
            device_name(Some("To be filled by O.E.M."), None),
            "This laptop"
        );
        assert_eq!(
            device_name(Some("ThinkPad X1 Carbon Gen 11"), None),
            "ThinkPad X1 Carbon Gen 11"
        );
        assert_eq!(windows_name(26300, Some("Professional")), "Windows 11 Pro");
        assert_eq!(windows_name(19045, Some("Core")), "Windows 10 Home");
        assert_eq!(windows_name(26100, None), "Windows 11");
        assert_eq!(short_uptime(200 * 60), "3 h");
        assert_eq!(short_uptime(20), "1 min");
        assert_eq!(short_uptime(52 * 3600), "2 d");
        assert_eq!(battery_line(false, false, Some(4 * 3600 + 300)), "4 h left");
        assert_eq!(
            battery_line(false, false, Some(4 * 3600 + 900)),
            "4 h 15 m left"
        );
        assert_eq!(battery_line(false, false, Some(2100)), "35 min left");
        assert_eq!(battery_line(true, true, None), "charging");
        assert_eq!(battery_line(true, false, None), "plugged in");
        assert_eq!(gb(3 << 30), "3 GB");
        assert_eq!(gb(1536 << 20), "1.5 GB");
    }
    #[test]
    fn recent_filter_and_staged_update() {
        let have = ["C:\\Docs\\Report.docx", "C:\\Pics"];
        let got = pick_recent(
            [
                Some("C:\\Docs\\Report.docx".into()),
                Some("ms-screenclip:".into()),
                None,
                Some(String::new()),
                Some("C:\\Old\\gone.txt".into()),
                Some("c:\\docs\\report.docx".into()),
                Some("C:\\Pics\\".into()),
                Some("\\\\nas\\movie.mkv".into()),
            ],
            |p| have.iter().any(|h| h.eq_ignore_ascii_case(p)),
            5,
        );
        assert_eq!(
            got,
            [
                ("Report.docx".into(), "C:\\Docs\\Report.docx".into()),
                ("Pics".into(), "C:\\Pics".into())
            ]
        );
        assert!(staged(true, 0, 0) && staged(false, 10, 1));
        assert!(!staged(false, 10, 0) && !staged(false, 0, 1));
        assert!(
            looks_unsaved("*notes.txt - Notepad") && looks_unsaved("\u{25cf} main.rs - VS Code")
        );
        assert!(!looks_unsaved("Inbox") && !looks_unsaved(""));
    }
    #[test]
    fn warmth_changes_two_bytes_and_the_time() {
        // Outer header, a 5-byte stamp at 10, the inner record with field 40 = 4000 K.
        let mut d = vec![0x43, 0x42, 0x01, 0x00, 0x0a, 0x02, 0x01, 0x00, 0x2a, 0x06];
        d.extend([0x80 | 100, 0x80, 0x80, 0x80, 0x01]);
        d.extend([0x43, 0x42, 0x01, 0x00, 0x0a, 0xCF, 0x28]);
        d.extend([0x80 | (8000 & 0x7f) as u8, (8000 >> 7) as u8, 0x00]);
        assert_eq!(night_warmth(&d), Some(47));
        for percent in [0u8, 50, 100] {
            let n = night_warmed(&d, percent, 0).expect("patched");
            assert_eq!((night_warmth(&n), n.len()), (Some(percent), d.len()));
            // The stamp goes up even when the clock is behind it.
            assert_eq!(n[10], 0x80 | 102);
        }
        let later = night_warmed(&d, 10, 1_800_000_000).expect("patched");
        let stamp = (0..5).fold(0u64, |v, i| v | u64::from(later[10 + i] & 0x7f) << (7 * i));
        assert_eq!(stamp, 1_800_000_000);
        let none = |bytes: &[u8]| {
            assert_eq!(night_warmth(bytes), None);
            assert_eq!(night_warmed(bytes, 5, 0), None);
        };
        let mut missing = d.clone();
        missing[20] = 0;
        none(&missing);
        none(&[d.clone(), vec![0xCF, 0x28]].concat());
        let mut hot = d.clone();
        (hot[22], hot[23]) = (0x80, 0x01);
        none(&hot);
        none(&[]);
    }
    #[test]
    fn switches_round_trip_and_plans() {
        // Night light: flipping twice gives the same bytes back, apart from the change counter.
        let mut off = vec![0u8; 41];
        off[18] = 0x13;
        off.iter_mut()
            .enumerate()
            .skip(19)
            .for_each(|(i, b)| *b = i as u8);
        let on = night_flipped(&off).expect("on");
        assert_eq!((on.len(), on[18], on[23], on[24]), (43, 0x15, 0x10, 0));
        let back = night_flipped(&on).expect("off");
        assert_eq!(back.len(), 41);
        assert!((0..41).all(|i| (10..15).contains(&i) || back[i] == off[i]));
        assert_eq!(back[10], 2);
        assert!(night_flipped(&[0; 40]).is_none());
        assert_eq!(saver_plan(true, true), SaverPlan::Restore);
        assert_eq!(saver_plan(true, false), SaverPlan::Restore);
        assert_eq!(saver_plan(false, true), SaverPlan::Pause);
        assert_eq!(saver_plan(false, false), SaverPlan::Force);
        assert_eq!(ghelper_mode_key(2), Some(0x7F));
        assert_eq!(ghelper_mode_key(5), None);
        assert!(TOGGLES.iter().enumerate().all(|(i, t)| *t as usize == i));
        assert!(!Toggle::Awake.slow() && Toggle::Hotspot.slow());
        for p in [Power::Restart, Power::ShutDown] {
            assert_eq!(p.with_update(true).plain(), p);
            assert_eq!(p.with_update(false), p);
            assert!(p.confirms() && !p.question().is_empty());
        }
        assert!(!Power::Sleep.confirms() && !Power::Lock.confirms() && Power::LogOut.confirms());
    }
}
