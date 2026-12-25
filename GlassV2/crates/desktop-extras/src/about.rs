//! About This Laptop facts. Read on a worker; nothing personal (no serials, account
//! or device name) is read, logged or drawn.
use windows::{
    Win32::{
        Graphics::Gdi::*,
        Storage::FileSystem::GetDiskFreeSpaceExW,
        System::{Registry::*, SystemInformation::*},
    },
    core::{HSTRING, PCWSTR, w},
};

#[derive(Clone, Default, Debug)]
pub struct Specs {
    pub model: String,
    /// The laptop our 3D model is drawn after (2024 Zephyrus G14).
    pub g14: bool,
    /// e.g. "Windows 11 Pro 25H2 (26300)".
    pub windows: String,
    pub version: String,
    pub build: String,
    pub firmware: String,
    pub system_type: &'static str,
    pub touch: &'static str,
    pub installed: u64,
    pub chip: String,
    pub threads: usize,
    /// (name, dedicated memory bytes), Microsoft's basic adapters left out.
    pub graphics: Vec<(String, u64)>,
    /// (total, in use) bytes.
    pub memory: (u64, u64),
    /// "2880 × 1800 · 120 Hz".
    pub display: String,
    /// System drive (total, free) bytes.
    pub storage: (u64, u64),
    /// (percent, charging).
    pub battery: Option<(u8, bool)>,
    /// Windows has an update staged that installs on restart or shut down.
    pub update_pending: bool,
}
impl Specs {
    pub fn fixture() -> Self {
        Self {
            model: "ROG Zephyrus G14".into(),
            g14: true,
            windows: "Windows 11 Pro 25H2 (26300)".into(),
            version: "25H2".into(),
            build: "26300".into(),
            firmware: "UEFI".into(),
            system_type: "64-bit Windows, x64 processor",
            touch: "No pen or touch input",
            installed: 32 << 30,
            chip: "AMD Ryzen 9 8945HS w/ Radeon 780M Graphics".into(),
            threads: 16,
            graphics: vec![
                ("NVIDIA GeForce RTX 4070 Laptop GPU".into(), 8 << 30),
                ("AMD Radeon 780M Graphics".into(), 512 << 20),
            ],
            memory: (32 << 30, 13 * (1 << 30) + (4 << 26)),
            display: "2880 × 1800 · 120 Hz".into(),
            storage: (1 << 40, 412 << 30),
            battery: Some((84, true)),
            update_pending: false,
        }
    }
    /// "Windows 11 Pro" without version and build.
    pub fn windows_short(&self) -> String {
        self.windows
            .split(" (")
            .next()
            .map_or("", |s| {
                s.rsplit_once(' ')
                    .filter(|(_, v)| v.len() == 4 && v.as_bytes()[0].is_ascii_digit())
                    .map_or(s, |(name, _)| name)
            })
            .to_owned()
    }
    /// Blocking reads; call from `spawn`.
    pub fn read() -> Self {
        let bios = r"HARDWARE\DESCRIPTION\System\BIOS";
        let family = reg(bios, "SystemFamily").filter(|v| real(v));
        let product = reg(bios, "SystemProductName").filter(|v| real(v));
        let nt = r"SOFTWARE\Microsoft\Windows NT\CurrentVersion";
        let build = reg(nt, "CurrentBuildNumber").unwrap_or_default();
        let version = reg(nt, "DisplayVersion").unwrap_or_default();
        let mut info = SYSTEM_INFO::default();
        let mut installed_kib = 0;
        // SAFETY: stack outputs, system info initializes the architecture union.
        let arch = unsafe {
            GetNativeSystemInfo(&mut info);
            info.Anonymous.Anonymous.wProcessorArchitecture
        };
        // SAFETY: valid stack output. Do not mistake usable memory for installed RAM.
        let installed = if unsafe { GetPhysicallyInstalledSystemMemory(&mut installed_kib) }.is_ok()
        {
            installed_kib.saturating_mul(1024)
        } else {
            0
        };
        use windows::Win32::UI::WindowsAndMessaging::{GetSystemMetrics, SM_DIGITIZER};
        // SAFETY: read-only system metric. NID_INTEGRATED/EXTERNAL_TOUCH, then PEN.
        let input = unsafe { GetSystemMetrics(SM_DIGITIZER) };
        let mut s = Self {
            system_type: match arch {
                PROCESSOR_ARCHITECTURE_AMD64 => "64-bit Windows, x64 processor",
                PROCESSOR_ARCHITECTURE_ARM64 => "64-bit Windows, ARM64 processor",
                PROCESSOR_ARCHITECTURE_INTEL => "32-bit Windows, x86 processor",
                _ => "Unknown architecture",
            },
            touch: match (input & 3 != 0, input & 12 != 0) {
                (true, true) => "Pen and touch input",
                (true, false) => "Touch input",
                (false, true) => "Pen input",
                _ => "No pen or touch input",
            },
            installed,
            firmware: reg(bios, "BIOSVersion")
                .filter(|v| real(v))
                .unwrap_or_default(),
            build: match revision(nt) {
                Some(rev) if !build.is_empty() => format!("{build}.{rev}"),
                _ => build.clone(),
            },
            g14: product.as_ref().is_some_and(|p| p.contains("GA403")),
            model: family.or(product).unwrap_or_else(|| "This laptop".into()),
            windows: windows_name(
                &reg(nt, "ProductName").unwrap_or_else(|| "Windows".into()),
                &build,
                &version,
            ),
            version,
            chip: reg(
                r"HARDWARE\DESCRIPTION\System\CentralProcessor\0",
                "ProcessorNameString",
            )
            .unwrap_or_default(),
            threads: std::thread::available_parallelism().map_or(0, |n| n.get()),
            graphics: gpus(),
            update_pending: update_pending(),
            display: display(),
            battery: glass_sys::status::power()
                .ok()
                .filter(|p| p.present == Some(true))
                .and_then(|p| Some((p.percent?, p.charging.unwrap_or(false)))),
            ..Default::default()
        };
        let mut m = MEMORYSTATUSEX {
            dwLength: size_of::<MEMORYSTATUSEX>() as u32,
            ..Default::default()
        };
        // SAFETY: size-tagged output structure on the stack.
        if unsafe { GlobalMemoryStatusEx(&mut m) }.is_ok() {
            s.memory = (m.ullTotalPhys, m.ullTotalPhys - m.ullAvailPhys)
        }
        let (mut free, mut total) = (0u64, 0u64);
        let drive = std::env::var("SystemDrive").unwrap_or_else(|_| "C:".into()) + "\\";
        // SAFETY: drive root string and two stack outputs.
        if unsafe {
            GetDiskFreeSpaceExW(
                &HSTRING::from(drive),
                None,
                Some(&mut total),
                Some(&mut free),
            )
        }
        .is_ok()
        {
            s.storage = (total, free)
        }
        s
    }
    /// Read once at start on a worker, then refreshed every minute (update state included);
    /// readers take whatever is cached, never waiting.
    pub fn live() -> std::sync::Arc<std::sync::Mutex<Self>> {
        let cache = std::sync::Arc::new(std::sync::Mutex::new(Self::default()));
        let out = cache.clone();
        std::thread::spawn(move || {
            loop {
                let fresh = Self::read();
                match cache.lock() {
                    Ok(mut c) => *c = fresh,
                    Err(_) => return,
                }
                // Stop when the last reader is gone.
                if std::sync::Arc::strong_count(&cache) == 1 {
                    return;
                }
                std::thread::sleep(std::time::Duration::from_secs(60));
            }
        });
        out
    }
    pub fn spawn() -> std::sync::mpsc::Receiver<Self> {
        let (tx, rx) = std::sync::mpsc::channel();
        let wake = glass_sys::preview::wake();
        std::thread::spawn(move || {
            let _ = tx.send(Self::read());
            wake()
        });
        rx
    }
}
/// Read-only: the servicing stack's own "reboot needed" markers.
pub fn update_pending() -> bool {
    [
        r"SOFTWARE\Microsoft\Windows\CurrentVersion\WindowsUpdate\Auto Update\RebootRequired",
        r"SOFTWARE\Microsoft\Windows\CurrentVersion\Component Based Servicing\RebootPending",
    ]
    .iter()
    .any(|k| {
        let mut h = HKEY::default();
        // SAFETY: read-only open of a fixed key; closed right away.
        unsafe {
            let ok = RegOpenKeyExW(
                HKEY_LOCAL_MACHINE,
                &HSTRING::from(*k),
                None,
                KEY_READ,
                &mut h,
            )
            .is_ok();
            if ok {
                let _ = RegCloseKey(h);
            }
            ok
        }
    })
}
fn real(v: &str) -> bool {
    let v = v.trim();
    !v.is_empty()
        && !v.eq_ignore_ascii_case("To be filled by O.E.M.")
        && !v.eq_ignore_ascii_case("System Product Name")
}
fn revision(nt: &str) -> Option<u32> {
    let mut value = 0u32;
    let mut bytes = size_of_val(&value) as u32;
    // SAFETY: read only the DWORD update build revision into a sized output.
    unsafe {
        RegGetValueW(
            HKEY_LOCAL_MACHINE,
            &HSTRING::from(nt),
            w!("UBR"),
            RRF_RT_REG_DWORD,
            None,
            Some((&raw mut value).cast()),
            Some(&mut bytes),
        )
        .ok()
        .ok()?;
    }
    Some(value)
}
fn reg(key: &str, value: &str) -> Option<String> {
    let mut buf = [0u16; 256];
    let mut bytes = size_of_val(&buf) as u32;
    // SAFETY: fixed HKLM key, typed bounded string destination.
    unsafe {
        RegGetValueW(
            HKEY_LOCAL_MACHINE,
            &HSTRING::from(key),
            &HSTRING::from(value),
            RRF_RT_REG_SZ,
            None,
            Some(buf.as_mut_ptr().cast()),
            Some(&mut bytes),
        )
        .ok()
        .ok()?;
    }
    let s = String::from_utf16_lossy(&buf[..(bytes as usize / 2).saturating_sub(1)]);
    Some(s.trim().to_owned()).filter(|s| !s.is_empty())
}
fn gpus() -> Vec<(String, u64)> {
    let class = r"SYSTEM\CurrentControlSet\Control\Class\{4d36e968-e325-11ce-bfc1-08002be10318}";
    let mut out: Vec<(String, u64)> = vec![];
    for i in 0..8 {
        let key = format!("{class}\\{i:04}");
        let Some(name) = reg(&key, "DriverDesc") else {
            continue;
        };
        if name.starts_with("Microsoft") || out.iter().any(|g| g.0 == name) {
            continue;
        }
        let mut mem = 0u64;
        let mut bytes = 8u32;
        // SAFETY: typed 8-byte destination; absent values leave zero.
        unsafe {
            let _ = RegGetValueW(
                HKEY_LOCAL_MACHINE,
                &HSTRING::from(key.as_str()),
                w!("HardwareInformation.qwMemorySize"),
                RRF_RT_REG_QWORD | RRF_RT_REG_BINARY,
                None,
                Some((&raw mut mem).cast()),
                Some(&mut bytes),
            );
        }
        out.push((name, mem));
    }
    out.sort_by_key(|g| std::cmp::Reverse(g.1));
    out
}
fn display() -> String {
    let mut dm = DEVMODEW {
        dmSize: size_of::<DEVMODEW>() as u16,
        ..Default::default()
    };
    // SAFETY: primary display, size-tagged output.
    if !unsafe { EnumDisplaySettingsW(PCWSTR::null(), ENUM_CURRENT_SETTINGS, &mut dm) }.as_bool() {
        return "–".into();
    }
    let hz = dm.dmDisplayFrequency;
    format!(
        "{} × {}{}",
        dm.dmPelsWidth,
        dm.dmPelsHeight,
        if hz > 1 {
            format!(" · {hz} Hz")
        } else {
            String::new()
        }
    )
}
/// Windows 11 still reports "Windows 10" in ProductName; the build decides.
pub fn windows_name(product: &str, build: &str, version: &str) -> String {
    let mut name = product.trim().to_owned();
    if build.parse::<u32>().is_ok_and(|b| b >= 22000) {
        name = name.replacen("Windows 10", "Windows 11", 1)
    }
    match (version.is_empty(), build.is_empty()) {
        (false, false) => format!("{name} {version} ({build})"),
        (true, false) => format!("{name} ({build})"),
        _ => name,
    }
}
fn clean(s: &str) -> String {
    s.replace("(R)", "").replace("(TM)", "").replace("(tm)", "")
}
/// "Ryzen 9 8945HS" from "AMD Ryzen 9 8945HS w/ Radeon 780M Graphics".
pub fn short_chip(full: &str) -> String {
    let s = clean(full);
    let s = s.split(" w/").next().unwrap_or("");
    let s = s.split(" with ").next().unwrap_or("");
    let s = s.split(" @").next().unwrap_or("");
    let s = s
        .trim()
        .trim_end_matches(" CPU")
        .trim_end_matches(" Processor");
    let s = ["AMD ", "Intel ", "Qualcomm "]
        .iter()
        .find_map(|p| s.strip_prefix(p))
        .unwrap_or(s);
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}
/// "RTX 4070 Laptop" from "NVIDIA GeForce RTX 4070 Laptop GPU".
pub fn short_gpu(full: &str) -> String {
    let mut s = clean(full).trim().to_owned();
    for p in ["NVIDIA GeForce ", "NVIDIA ", "GeForce ", "AMD ", "Intel "] {
        if let Some(rest) = s.strip_prefix(p) {
            s = rest.to_owned();
            break;
        }
    }
    for t in [" GPU", " Graphics"] {
        if let Some(rest) = s.strip_suffix(t) {
            s = rest.to_owned()
        }
    }
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}
pub fn gb(bytes: u64, whole: bool) -> String {
    let gb = bytes as f64 / (1u64 << 30) as f64;
    if gb >= 1000. {
        format!("{:.1} TB", gb / 1024.).replace(".0 TB", " TB")
    } else if whole || gb >= 100. {
        format!("{gb:.0} GB")
    } else {
        format!("{gb:.1} GB")
    }
}

#[test]
fn names_and_sizes() {
    assert_eq!(
        short_chip("AMD Ryzen 9 8945HS w/ Radeon 780M Graphics"),
        "Ryzen 9 8945HS"
    );
    assert_eq!(short_chip("Intel(R) Core(TM) i7-1360P"), "Core i7-1360P");
    assert_eq!(
        short_chip("11th Gen Intel(R) Core(TM) i5-1135G7 @ 2.40GHz"),
        "11th Gen Intel Core i5-1135G7"
    );
    assert_eq!(
        short_gpu("NVIDIA GeForce RTX 4070 Laptop GPU"),
        "RTX 4070 Laptop"
    );
    assert_eq!(short_gpu("AMD Radeon 780M Graphics"), "Radeon 780M");
    assert_eq!(gb(1 << 40, true), "1 TB");
    assert_eq!(gb(412 << 30, false), "412 GB");
    assert_eq!(gb(13 << 30 | 1 << 29, false), "13.5 GB");
    assert_eq!(
        windows_name("Windows 10 Pro", "26300", "25H2"),
        "Windows 11 Pro 25H2 (26300)"
    );
    assert_eq!(
        windows_name("Windows 10 Home", "19045", ""),
        "Windows 10 Home (19045)"
    );
    assert_eq!(Specs::fixture().windows_short(), "Windows 11 Pro");
}

#[test]
fn live_read_is_bounded() {
    let s = Specs::read();
    assert!(s.model.len() < 256 && s.memory.0 >= s.memory.1 && s.storage.0 >= s.storage.1);
    assert!(s.windows.starts_with("Windows"));
}
