//! The admin helper: a fixed list of admin jobs ModePicker may ask for. `--helper` serves them on a
//! named pipe from a Task Scheduler task that runs elevated ("highest privileges", made once with
//! one UAC prompt); `--do <job>` runs one job after its own UAC prompt when the helper is off.
//! Only jobs in [`Action`] exist, each argument checked here; no command, script or free path
//! crosses the pipe (`run` takes only targets on the admin-only allow list). Any program of this
//! user can ask (it can start ModePicker), so every job is held to what it may touch. The
//! Windows side is in `win`; this part is plain so tests reach it.
mod toast;
pub mod win;

use std::net::IpAddr;
use std::path::{Path, PathBuf};

/// Windows' longest pause (Settings > Windows Update).
pub const MAX_PAUSE_DAYS: u32 = 35;
/// G-Helper's clock limit range (NvidiaGpuControl MinClockLimit / MaxClockLimit, exclusive).
pub const GPU_CLOCK: (u32, u32) = (400, 3000);
/// The longest line read from the pipe.
pub const MAX_LINE: usize = 1024;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Svc {
    Start,
    Stop,
    Restart,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fan {
    Cpu,
    Gpu,
}
/// The powercfg switches V1 offered (System tab).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Power {
    /// "Hibernate after 3 h asleep" (on battery).
    Hibernate,
    /// "Screen off after locking".
    ScreenOff,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Action {
    /// Windows Audio and its builder, the Realtek service (V1 Audio.Fix).
    RestartAudio,
    /// The Realtek HD Audio device, when no output came back.
    RestartRealtek,
    /// C:\Windows\Temp: files over 3 days, then old empty folders (V1 Optimizer).
    CleanWindowsTemp,
    Service(Svc, String),
    Device(bool, String),
    /// Winsock and TCP/IP reset (takes effect after a restart).
    NetReset,
    GlassStartup(bool),
    DnsFlush,
    WifiRenew,
    WinsockReset,
    /// An adapter (interface index) to DHCP's DNS (None) or one server.
    Dns(u32, Option<IpAddr>),
    PauseUpdates(u32),
    ResumeUpdates,
    Power(Power, bool),
    /// DISM's own component cleanup (WinSxS).
    DismCleanup,
    /// The RTX clock cap in MHz; 0 removes it.
    GpuClock(u32),
    /// A fan curve: 8 temperatures (°C) then 8 speeds (%), as the ATK device takes it.
    FanCurve(Fan, [u8; 16]),
    /// Starts an allow-listed app elevated, on the user's desktop.
    Run(PathBuf),
    AllowRemove(PathBuf),
    /// Deletes the helper's task and ends it.
    HelperRemove,
    /// `--do` only (each behind its own UAC prompt): make the task, add to the allow list.
    HelperInstall,
    AllowAdd(PathBuf),
    /// Windows' energy log as one fixed file in the helper's own folder: write it, or delete it.
    /// Nothing about it comes from the caller.
    EnergyLog(bool),
    /// End one app: its process id and that process's start time. Everything else about the
    /// target the helper reads and checks itself ([`refusal`]).
    EndTask(u32, u64),
    /// Post the close message to one window of such a process (process id, start time, window).
    CloseWindow(u32, u64, u64),
}

/// What the helper read about a process it was asked to act on (or one of that app's own).
pub struct Proc {
    pub pid: u32,
    pub started: u64,
    pub user: Option<String>,
    pub session: Option<u32>,
    pub image: Option<PathBuf>,
    /// Critical or protected (or that could not be read).
    pub critical: bool,
    /// Owns the visible top-level window the job needs.
    pub window: bool,
}
/// The helper itself and where things are.
pub struct Us {
    pub pid: u32,
    pub user: String,
    pub session: u32,
    pub windows: PathBuf,
    pub dir: PathBuf,
}
const OURS: &[&str] = &[
    "glass.exe",
    "glassv2.exe",
    "glassv2grab.exe",
    "modepicker.exe",
    "modepickerv2.exe",
];
/// Why the helper must not touch `p`; None when it may. `started` is what the caller saw,
/// `window`: the target itself needs one, its other processes do not.
pub fn refusal(p: &Proc, started: u64, window: bool, us: &Us) -> Option<&'static str> {
    if p.started != started {
        return Some("gone");
    }
    if p.pid == us.pid {
        return Some("helper");
    }
    if p.user.as_deref() != Some(us.user.as_str()) || p.session != Some(us.session) {
        return Some("other user");
    }
    if p.pid <= 4 || p.critical {
        return Some("critical");
    }
    let Some(image) = p.image.as_deref().and_then(Path::to_str) else {
        return Some("protected");
    };
    if inside(image, &us.windows.to_string_lossy()) {
        return Some("windows");
    }
    let name = image.rsplit('\\').next().unwrap_or("");
    if OURS.iter().any(|o| o.eq_ignore_ascii_case(name)) || inside(image, &us.dir.to_string_lossy())
    {
        return Some("glass");
    }
    (window && !p.window).then_some("no window")
}

/// Cloudflare, Google, Quad9, OpenDNS and AdGuard (IPv4 and IPv6).
pub const PUBLIC_DNS: &[&str] = &[
    "1.1.1.1",
    "1.0.0.1",
    "8.8.8.8",
    "8.8.4.4",
    "9.9.9.9",
    "149.112.112.112",
    "208.67.222.222",
    "208.67.220.220",
    "94.140.14.14",
    "94.140.15.15",
    "2606:4700:4700::1111",
    "2606:4700:4700::1001",
    "2001:4860:4860::8888",
    "2001:4860:4860::8844",
    "2620:fe::fe",
    "2620:fe::9",
];
/// The only services the helper starts or stops (`true`: restart only). User-mode services
/// whose restart fixes something; checked again on the PC to be no driver (`svc_type_ok`).
/// shortcut: a fixed list; add a service here when a ModePicker feature needs it.
pub const SERVICES: &[(&str, bool)] = &[
    ("Audiosrv", false),
    ("AudioEndpointBuilder", false),
    ("RtkAudioUniversalService", false),
    ("Spooler", false),
    ("WSearch", false),
    ("BITS", false),
    ("wuauserv", true),
    ("BthServ", false),
    ("WlanSvc", false),
    ("Dnscache", true),
    ("NVDisplay.ContainerLocalSystem", false),
];
/// Buses whose devices people switch off (sound, USB, Bluetooth, the RTX). Storage, chipset,
/// ACPI and input devices are never offered; the class is checked again on the PC.
const DEVICE_BUSES: &[&str] = &[
    "USB\\",
    "HDAUDIO\\",
    "BTHENUM\\",
    "BTHLE\\",
    "BTHLEDEVICE\\",
    "SWD\\MMDEVAPI\\",
    "DISPLAY\\",
    "PCI\\VEN_10DE&",
];
/// Display adapters: allowed only while they drive no screen.
pub const DISPLAY_CLASS: &str = "{4d36e968-e325-11ce-bfc1-08002be10318}";
/// Device classes that may be switched (Bluetooth, camera, imaging, audio endpoint, sound,
/// display). Keyboards, mice, touchpads (HID), USB hubs, system devices and network are not.
const DEVICE_CLASSES: &[&str] = &[
    "{e0cbf06c-cd8b-4647-bb8a-263b43f0f974}",
    "{ca3e7ab9-b4c3-4ae6-8251-579ef933890f}",
    "{6bdd1fc6-810f-11d0-bec7-08002be2092f}",
    "{c166523c-fe0c-4a94-a586-f1a80cfbbf3e}",
    "{4d36e96c-e325-11ce-bfc1-08002be10318}",
    DISPLAY_CLASS,
];
pub fn device_class_ok(class_guid: &str) -> bool {
    DEVICE_CLASSES
        .iter()
        .any(|c| c.eq_ignore_ascii_case(class_guid.trim()))
}
/// A service's registry `Type`: a user-mode service, never a kernel or file-system driver.
pub fn svc_type_ok(t: u32) -> bool {
    t & 0x3 == 0 && t & 0x30 != 0
}

impl Action {
    /// May come over the pipe (the rest need their own UAC prompt).
    pub fn pipe_ok(&self) -> bool {
        !matches!(self, Self::HelperInstall | Self::AllowAdd(_))
    }
    /// Runs for minutes: the helper answers "ok started" and runs it beside the pipe.
    pub fn long(&self) -> bool {
        matches!(self, Self::DismCleanup)
    }
    /// The job's name alone: what the log keeps (never paths or arguments).
    pub fn kind(&self) -> &'static str {
        match self {
            Self::RestartAudio => "restart-audio",
            Self::RestartRealtek => "restart-realtek",
            Self::CleanWindowsTemp => "clean-windows-temp",
            Self::Service(..) => "service",
            Self::Device(..) => "device",
            Self::NetReset => "net-reset",
            Self::GlassStartup(true) => "glass-start-on",
            Self::GlassStartup(false) => "glass-start-off",
            Self::DnsFlush => "dns-flush",
            Self::WifiRenew => "wifi-renew",
            Self::WinsockReset => "winsock-reset",
            Self::Dns(..) => "dns",
            Self::PauseUpdates(_) => "updates-pause",
            Self::ResumeUpdates => "updates-resume",
            Self::Power(..) => "power",
            Self::DismCleanup => "dism-cleanup",
            Self::GpuClock(_) => "gpu-clock",
            Self::FanCurve(..) => "fan",
            Self::Run(_) => "run",
            Self::AllowRemove(_) => "allow-remove",
            Self::HelperRemove => "helper-remove",
            Self::HelperInstall => "helper-install",
            Self::AllowAdd(_) => "allow-add",
            Self::EnergyLog(true) => "energy-log-on",
            Self::EnergyLog(false) => "energy-log-off",
            Self::EndTask(..) => "end-task",
            Self::CloseWindow(..) => "close-window",
        }
    }
    /// The wire form; [`parse`] reads it back.
    pub fn line(&self) -> String {
        let k = self.kind();
        match self {
            Self::Service(op, name) => {
                let op = match op {
                    Svc::Start => "start",
                    Svc::Stop => "stop",
                    Svc::Restart => "restart",
                };
                format!("{k} {op} {name}")
            }
            Self::Device(on, id) => format!("{k} {} {id}", if *on { "enable" } else { "disable" }),
            Self::Dns(i, ip) => format!("{k} {i} {}", ip.map_or("dhcp".into(), |a| a.to_string())),
            Self::PauseUpdates(d) => format!("{k} {d}"),
            Self::Power(p, on) => format!(
                "{k} {} {}",
                if *p == Power::Hibernate {
                    "hibernate"
                } else {
                    "screenoff"
                },
                if *on { "on" } else { "off" }
            ),
            Self::GpuClock(c) => format!("{k} {c}"),
            Self::FanCurve(f, c) => format!(
                "{k} {} {}",
                if *f == Fan::Cpu { "cpu" } else { "gpu" },
                c.iter().map(|b| format!("{b:02X}")).collect::<String>()
            ),
            Self::Run(p) | Self::AllowRemove(p) | Self::AllowAdd(p) => {
                format!("{k} {}", p.display())
            }
            Self::EndTask(pid, start) => format!("{k} {pid} {start}"),
            Self::CloseWindow(pid, start, w) => format!("{k} {pid} {start} {w}"),
            _ => k.to_owned(),
        }
    }
}

/// The only jobs Glass may ask for (besides its popup's two words): the energy log, which has
/// nothing to choose, and ending or closing one app, checked by [`refusal`].
pub fn for_glass(line: &str) -> Option<Action> {
    parse(line).ok().filter(|a| {
        a.line() == line
            && matches!(
                a,
                Action::EnergyLog(_) | Action::EndTask(..) | Action::CloseWindow(..)
            )
    })
}

/// Reads one job; anything not exactly a listed job with good arguments is refused.
pub fn parse(line: &str) -> Result<Action, &'static str> {
    let line = line.trim_end_matches(['\r', '\n']);
    if line.len() > MAX_LINE || line.chars().any(char::is_control) {
        return Err("bad line");
    }
    let (kind, rest) = line.split_once(' ').unwrap_or((line, ""));
    let words: Vec<&str> = rest.split(' ').filter(|w| !w.is_empty()).collect();
    let none = |a: Action| {
        if rest.is_empty() {
            Ok(a)
        } else {
            Err("extra arguments")
        }
    };
    match kind {
        "restart-audio" => none(Action::RestartAudio),
        "restart-realtek" => none(Action::RestartRealtek),
        "clean-windows-temp" => none(Action::CleanWindowsTemp),
        "net-reset" => none(Action::NetReset),
        "glass-start-on" => none(Action::GlassStartup(true)),
        "glass-start-off" => none(Action::GlassStartup(false)),
        "dns-flush" => none(Action::DnsFlush),
        "wifi-renew" => none(Action::WifiRenew),
        "winsock-reset" => none(Action::WinsockReset),
        "updates-resume" => none(Action::ResumeUpdates),
        "dism-cleanup" => none(Action::DismCleanup),
        "helper-remove" => none(Action::HelperRemove),
        "helper-install" => none(Action::HelperInstall),
        "energy-log-on" => none(Action::EnergyLog(true)),
        "energy-log-off" => none(Action::EnergyLog(false)),
        "end-task" => match words[..] {
            [pid, start] => Ok(Action::EndTask(
                pid.parse().map_err(|_| "bad process")?,
                start.parse().map_err(|_| "bad time")?,
            )),
            _ => Err("end-task: process and start time"),
        },
        "close-window" => match words[..] {
            [pid, start, window] => Ok(Action::CloseWindow(
                pid.parse().map_err(|_| "bad process")?,
                start.parse().map_err(|_| "bad time")?,
                window.parse().map_err(|_| "bad window")?,
            )),
            _ => Err("close-window: process, start time and window"),
        },
        "service" => match words[..] {
            [op, name] => {
                let op = match op {
                    "start" => Svc::Start,
                    "stop" => Svc::Stop,
                    "restart" => Svc::Restart,
                    _ => return Err("bad service step"),
                };
                service_ok(op, name)
                    .then(|| Action::Service(op, name.to_owned()))
                    .ok_or("service refused")
            }
            _ => Err("service: step and name"),
        },
        "device" => match words[..] {
            [op @ ("enable" | "disable"), id] => device_ok(id)
                .then(|| Action::Device(op == "enable", id.to_owned()))
                .ok_or("device refused"),
            _ => Err("device: enable|disable and id"),
        },
        "dns" => match words[..] {
            [i, server] => {
                let i: u32 = i.parse().map_err(|_| "bad adapter")?;
                let ip = match server {
                    "dhcp" => None,
                    s => Some(s.parse::<IpAddr>().map_err(|_| "bad address")?),
                };
                // Only well-known public resolvers: a program that took over ModePicker can't
                // point this PC at its own DNS.
                if i == 0 || ip.is_some_and(|a| !PUBLIC_DNS.contains(&a.to_string().as_str())) {
                    return Err("bad address");
                }
                Ok(Action::Dns(i, ip))
            }
            _ => Err("dns: adapter and server"),
        },
        "updates-pause" => match words[..] {
            [d] => match d.parse::<u32>() {
                Ok(d) if (1..=MAX_PAUSE_DAYS).contains(&d) => Ok(Action::PauseUpdates(d)),
                _ => Err("1-35 days"),
            },
            _ => Err("updates-pause: days"),
        },
        "power" => match words[..] {
            [p, on @ ("on" | "off")] => {
                let p = match p {
                    "hibernate" => Power::Hibernate,
                    "screenoff" => Power::ScreenOff,
                    _ => return Err("bad power switch"),
                };
                Ok(Action::Power(p, on == "on"))
            }
            _ => Err("power: switch and on|off"),
        },
        "gpu-clock" => match words[..] {
            [c] => match c.parse::<u32>() {
                Ok(0) => Ok(Action::GpuClock(0)),
                Ok(c) if (GPU_CLOCK.0..GPU_CLOCK.1).contains(&c) => Ok(Action::GpuClock(c)),
                _ => Err("0 or 400-2999 MHz"),
            },
            _ => Err("gpu-clock: MHz"),
        },
        "fan" => match words[..] {
            [f, hex] => {
                let f = match f {
                    "cpu" => Fan::Cpu,
                    "gpu" => Fan::Gpu,
                    _ => return Err("cpu or gpu"),
                };
                let curve = hex16(hex).ok_or("bad curve")?;
                curve_ok(&curve)
                    .then_some(Action::FanCurve(f, curve))
                    .ok_or("unsafe curve")
            }
            _ => Err("fan: cpu|gpu and curve"),
        },
        "run" | "allow-remove" | "allow-add" => {
            let p = target(rest).ok_or("bad path")?;
            Ok(match kind {
                "run" => Action::Run(p),
                "allow-remove" => Action::AllowRemove(p),
                _ => Action::AllowAdd(p),
            })
        }
        _ => Err("unknown job"),
    }
}

fn service_ok(op: Svc, name: &str) -> bool {
    SERVICES
        .iter()
        .any(|(s, restart_only)| s == &name && (op == Svc::Restart || !restart_only))
}
fn device_ok(id: &str) -> bool {
    let up = id.to_ascii_uppercase();
    id.len() <= 200
        && id.contains('\\')
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"\\&_.#{}-".contains(&b))
        && DEVICE_BUSES.iter().any(|b| up.starts_with(b))
        && !up.starts_with(r"USB\ROOT_HUB")
        && !id.contains("..")
}
fn hex16(s: &str) -> Option<[u8; 16]> {
    let b = s.as_bytes();
    if b.len() != 32 {
        return None;
    }
    let mut out = [0u8; 16];
    for (i, o) in out.iter_mut().enumerate() {
        *o = u8::from_str_radix(std::str::from_utf8(&b[i * 2..i * 2 + 2]).ok()?, 16).ok()?;
    }
    Some(out)
}
/// G-Helper's limits for a curve (AsusACPI.SetFanCurve / FixFanCurve): 16 bytes, not all zero,
/// speeds 0-100 %; temperatures rising 20-110 °C, speeds never falling as it heats up, and the
/// two hottest points at 40 % or more (a curve can't park the fans when the chip is hot).
pub fn curve_ok(c: &[u8; 16]) -> bool {
    curve_shape(c) && c[..8].windows(2).all(|w| w[0] < w[1]) && c[14] >= 40 && c[15] >= 40
}
/// A well-formed curve, as read back from the firmware or G-Helper (no 40 % floor: stock curves may
/// sit lower; temperatures may repeat: the firmware's own Silent curves have flat steps).
pub fn curve_shape(c: &[u8; 16]) -> bool {
    let (t, s) = c.split_at(8);
    t.windows(2).all(|w| w[0] <= w[1])
        && t.iter().all(|x| (20..=110).contains(x))
        && s.iter().all(|x| *x <= 100)
        && s.windows(2).all(|w| w[0] <= w[1])
        && s.iter().any(|x| *x > 0)
}
/// An absolute path to an existing-looking .exe or .lnk (checked again on disk by `win`).
fn target(rest: &str) -> Option<PathBuf> {
    let p = Path::new(rest);
    let ext = p.extension()?.to_str()?.to_ascii_lowercase();
    (p.is_absolute()
        && rest.len() <= 520
        && !rest.contains('"')
        && !rest.starts_with(r"\\")
        && (ext == "exe" || ext == "lnk"))
        .then(|| p.to_path_buf())
}

/// Shells and script hosts: started as admin with no arguments they still run what the user's
/// own profile, AutoRun or settings files say, so they are never "always admin".
const SHELLS: &[&str] = &[
    "cmd",
    "powershell",
    "pwsh",
    "powershell_ise",
    "wt",
    "windowsterminal",
    "mmc",
    "wscript",
    "cscript",
    "mshta",
    "rundll32",
    "regsvr32",
    "msiexec",
    "conhost",
    "bash",
    "wsl",
];
pub fn shell(exe: &Path) -> bool {
    exe.file_stem()
        .and_then(|s| s.to_str())
        .is_some_and(|s| SHELLS.iter().any(|x| x.eq_ignore_ascii_case(s)))
}
/// Variables that load code into a .NET, Java, Node or Python app: dropped before an app starts
/// as admin (the helper's environment is the user's).
pub fn risky_env(name: &str) -> bool {
    let n = name.to_ascii_uppercase();
    // Every DOTNET_ and COMPLUS_ name: the runtime reads its GC, hooks and install root from them.
    ["COR_", "CORECLR_", "COMPLUS_", "DOTNET_", "PYTHON"]
        .iter()
        .any(|p| n.starts_with(p))
        || [
            "JAVA_TOOL_OPTIONS",
            "_JAVA_OPTIONS",
            "JDK_JAVA_OPTIONS",
            "NODE_OPTIONS",
            "ELECTRON_RUN_AS_NODE",
        ]
        .contains(&n.as_str())
}

const FILE_WRITE: u32 = 0x2 | 0x4; // FILE_WRITE_DATA/ADD_FILE, FILE_APPEND_DATA/ADD_SUBDIRECTORY
const DELETE_CHILD: u32 = 0x40;
const OWNERSHIP: u32 = 0x1_0000 | 0x4_0000 | 0x8_0000; // DELETE, WRITE_DAC, WRITE_OWNER
/// Rights that let the signed-in user (not elevated) change what an admin runs: at `depth` 0 the
/// file, 1 its folder (planting a DLL next to it), 2+ each folder above (renaming the way there).
pub fn write_mask(depth: usize) -> u32 {
    match depth {
        0 => FILE_WRITE | OWNERSHIP,
        1 => FILE_WRITE | OWNERSHIP | DELETE_CHILD,
        _ => OWNERSHIP | DELETE_CHILD,
    }
}

/// Owners other users can't be: Administrators, SYSTEM, TrustedInstaller.
pub fn admin_owner(sid: &str) -> bool {
    [
        "S-1-5-32-544",
        "S-1-5-18",
        "S-1-5-80-956008885-3418522649-1831038044-1853292631-2271478464",
    ]
    .contains(&sid)
}
/// `path` lies strictly below `root` (both final paths from the handle).
pub fn inside(path: &str, root: &str) -> bool {
    let (p, r) = (
        path.to_lowercase(),
        root.trim_end_matches('\\').to_lowercase() + "\\",
    );
    p.len() > r.len() && p.starts_with(&r)
}
/// A Windows Update pause still runs (its expiry, ISO UTC, is later than now): no renewals.
pub fn pause_active(expiry: Option<&str>, now_iso: &str) -> bool {
    expiry.is_some_and(|e| e.get(..19).unwrap_or(e) > now_iso.get(..19).unwrap_or(now_iso))
}

/// Per-minute request cap for the pipe.
pub const RATE: usize = 20;
#[derive(Default)]
pub struct Rate(Vec<u64>);
impl Rate {
    pub fn take(&mut self, now_ms: u64) -> bool {
        self.0.retain(|t| now_ms.saturating_sub(*t) < 60_000);
        if self.0.len() >= RATE {
            return false;
        }
        self.0.push(now_ms);
        true
    }
}

/// `2026-12-19T10:00:00Z` for a Unix time in ms (Windows Update's pause values).
pub fn iso_utc(ms: u64) -> String {
    let s = ms / 1000;
    let (days, rem) = (s / 86_400, s % 86_400);
    // Howard Hinnant's days-to-civil.
    let z = days as i64 + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(m <= 2);
    format!(
        "{y:04}-{m:02}-{d:02}T{:02}:{:02}:{:02}Z",
        rem / 3600,
        rem % 3600 / 60,
        rem % 60
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The firmware's own Silent curve has flat steps: it reads, but a write stays strictly rising.
    #[test]
    fn flat_stock_curves_read_but_never_write() {
        let silent = [45, 50, 55, 60, 65, 70, 78, 78, 0, 0, 10, 20, 30, 40, 50, 50];
        assert!(curve_shape(&silent) && !curve_ok(&silent));
        let gpu = [70, 70, 70, 70, 70, 75, 80, 85, 0, 0, 0, 0, 0, 20, 40, 45];
        assert!(curve_shape(&gpu) && !curve_ok(&gpu));
        let falling = [
            30, 40, 35, 60, 70, 80, 90, 100, 0, 10, 20, 30, 45, 60, 80, 100,
        ];
        assert!(!curve_shape(&falling));
        let ok = [
            30, 40, 50, 60, 70, 80, 90, 100, 0, 10, 20, 30, 45, 60, 80, 100,
        ];
        assert!(curve_ok(&ok));
    }

    #[test]
    fn every_job_round_trips() {
        let curve = [
            30, 40, 50, 60, 70, 80, 90, 100, 0, 10, 20, 30, 45, 60, 80, 100,
        ];
        let all = [
            Action::RestartAudio,
            Action::RestartRealtek,
            Action::CleanWindowsTemp,
            Action::Service(Svc::Restart, "Spooler".into()),
            Action::Device(false, r"USB\VID_0B05&PID_19B6\5&1A2B3C&0&2".into()),
            Action::NetReset,
            Action::GlassStartup(true),
            Action::GlassStartup(false),
            Action::DnsFlush,
            Action::WifiRenew,
            Action::WinsockReset,
            Action::Dns(12, Some(IpAddr::from([1, 1, 1, 1]))),
            Action::Dns(12, None),
            Action::PauseUpdates(7),
            Action::ResumeUpdates,
            Action::Power(Power::Hibernate, true),
            Action::Power(Power::ScreenOff, false),
            Action::DismCleanup,
            Action::GpuClock(0),
            Action::GpuClock(2100),
            Action::FanCurve(Fan::Gpu, curve),
            Action::Run(r"C:\Program Files\App\app.exe".into()),
            Action::AllowRemove(r"C:\Program Files\App\app.lnk".into()),
            Action::HelperRemove,
            Action::HelperInstall,
            Action::AllowAdd(r"C:\Program Files\App\app.exe".into()),
            Action::EnergyLog(true),
            Action::EnergyLog(false),
            Action::EndTask(1234, 133_800_000_000_000_000),
            Action::CloseWindow(1234, 133_800_000_000_000_000, 0x2_0A4C),
        ];
        for a in all {
            assert_eq!(parse(&a.line()), Ok(a.clone()), "{}", a.line());
        }
    }

    #[test]
    fn arguments_are_checked() {
        // Nothing sends a charge limit, so the elevated helper takes none.
        assert!(parse("charge 80").is_err());
        for name in ["glass-start-on", "glass-start-off"] {
            assert!(parse(name).is_ok_and(|action| action.pipe_ok()));
            assert!(parse(&format!("{name} other-task")).is_err());
        }
        for bad in [
            "",
            "rm -rf",
            "restart-audio now",
            "service stop WinDefend",
            "service stop windefend",
            "service stop EventLog",
            "service stop a&b",
            "service stop a b c",
            "service pause Spooler",
            r"device disable ACPI\PNP0C0A\1",
            r"device disable PCI\VEN_144D&DEV_A80A\4&1",
            r"device disable USB\..\x",
            "device disable USB",
            "dns 0 1.1.1.1",
            "dns 3 0.0.0.0",
            "dns 3 not-an-ip",
            "dns 3 6.6.6.6",
            "dns 3 192.168.1.1",
            "updates-pause 0",
            "updates-pause 36",
            "power sleep on",
            "gpu-clock 399",
            "gpu-clock 3000",
            "charge 39",
            "charge 101",
            "fan cpu 00",
            "fan cpu 1E323C41464B5055000000000000000",
            // falling temperatures, a speed over 100, all zero, falling speeds
            "fan cpu 3C1E414650555A5F00000C1219233264",
            "fan cpu 1E28323C46505A64000C12192332FF64",
            "fan gpu 1E28323C46505A640000000000000000",
            "fan gpu 1E28323C46505A64320C121923324B64",
            // the two hottest points under 40 %
            "fan cpu 1E28323C46505A640000000000001E27",
            "service stop Spooler2",
            "service stop wuauserv",
            "service start Dnscache",
            "service stop TrustedInstaller",
            r"device disable HID\VID_0B05&PID_19B6\1",
            r"device disable USB\ROOT_HUB30\4&1A2B&0&0",
            r"device disable MONITOR\AUO1234\1",
            "run app.exe",
            r"run C:\x\script.ps1",
            r#"run C:\x\"a".exe"#,
            r"run \\server\share\a.exe",
            "run C:\\a.exe\nhelper-remove",
        ] {
            assert!(parse(bad).is_err(), "{bad:?} was accepted");
        }
        assert!(parse(r"run C:\Program Files\My App\a b.exe").is_ok());
        assert!(parse("service restart wuauserv").is_ok() && parse("service stop BITS").is_ok());
        let pipe = |l: &str| parse(l).is_ok_and(|a| a.pipe_ok());
        assert!(!pipe("helper-install") && !pipe(r"allow-add C:\Program Files\a.exe"));
        assert!(pipe("helper-remove") && pipe(r"run C:\Program Files\a.exe"));
    }

    /// The energy log's jobs take nothing from the caller, and are all Glass can ask for.
    #[test]
    fn the_energy_log_has_nothing_to_choose() {
        for on in [true, false] {
            let a = Action::EnergyLog(on);
            assert_eq!(a.line(), glass_sys::energy::log_job(on));
            assert!(a.pipe_ok() && !a.long());
            assert_eq!(for_glass(&a.line()), Some(a.clone()));
            for bad in [
                format!("{} C:\\x.csv", a.line()),
                format!(" {}", a.line()),
                a.line().to_uppercase(),
                format!("{}\nhelper-remove", a.line()),
            ] {
                assert!(parse(&bad).is_err() && for_glass(&bad).is_none(), "{bad:?}");
            }
        }
        for bad in ["energy-log", "energy-log on", "energy-log-write"] {
            assert!(parse(bad).is_err(), "{bad}");
        }
        for other in ["", "helper-remove", "restart-audio", "clean-windows-temp"] {
            assert!(for_glass(other).is_none(), "{other}");
        }
    }

    /// Glass may ask to end or close an app; the line is glass-sys's, with nothing extra.
    #[test]
    fn end_task_jobs_are_two_numbers_and_a_window() {
        use glass_sys::mission::force::{close_job, end_job};
        for (line, a) in [
            (end_job(42, 7), Action::EndTask(42, 7)),
            (close_job(42, 7, 9), Action::CloseWindow(42, 7, 9)),
        ] {
            assert_eq!(a.line(), line);
            assert!(a.pipe_ok() && !a.long());
            assert_eq!(for_glass(&line), Some(a));
            for bad in [
                format!("{line} x"),
                format!(" {line}"),
                format!("{line}\nhelper-remove"),
            ] {
                assert!(for_glass(&bad).is_none(), "{bad:?}");
            }
        }
        for bad in [
            "end-task",
            "end-task 42",
            "end-task -1 7",
            "end-task app.exe 7",
            "end-task 42 7 9",
            "close-window 42 7",
            "close-window 42 7 x",
        ] {
            assert!(parse(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn the_helper_refuses_every_wrong_target() {
        let us = Us {
            pid: 500,
            user: "S-1-5-21-1".into(),
            session: 1,
            windows: r"C:\Windows".into(),
            dir: r"C:\Program Files\Glass".into(),
        };
        let ok = || Proc {
            pid: 900,
            started: 7,
            user: Some("S-1-5-21-1".into()),
            session: Some(1),
            image: Some(r"C:\Program Files\TeamViewer\TeamViewer.exe".into()),
            critical: false,
            window: true,
        };
        assert_eq!(refusal(&ok(), 7, true, &us), None);
        assert_eq!(refusal(&ok(), 8, true, &us), Some("gone"), "id reused");
        let mut cases: Vec<(&str, Proc)> = Vec::new();
        let mut case = |why, change: &dyn Fn(&mut Proc)| {
            let mut p = ok();
            change(&mut p);
            cases.push((why, p));
        };
        case("helper", &|p| p.pid = 500);
        case("other user", &|p| p.user = Some("S-1-5-18".into()));
        case("other user", &|p| p.user = None);
        case("other user", &|p| p.session = Some(0));
        case("other user", &|p| p.session = None);
        case("critical", &|p| p.critical = true);
        case("critical", &|p| p.pid = 4);
        case("protected", &|p| p.image = None);
        case("windows", &|p| {
            p.image = Some(r"c:\windows\System32\cmd.exe".into())
        });
        case("glass", &|p| p.image = Some(r"D:\x\GlassV2.exe".into()));
        case("glass", &|p| {
            p.image = Some(r"D:\x\ModePickerV2.exe".into())
        });
        case("glass", &|p| {
            p.image = Some(r"C:\Program Files\Glass\other.exe".into())
        });
        case("no window", &|p| p.window = false);
        for (why, p) in &cases {
            assert_eq!(refusal(p, 7, true, &us), Some(*why), "{why}");
        }
        // The app's other processes pass every check but the window one.
        let mut child = ok();
        child.window = false;
        assert_eq!(refusal(&child, 7, false, &us), None);
    }

    #[test]
    fn shells_env_and_rights() {
        for s in [
            r"C:\Windows\System32\cmd.exe",
            r"C:\Windows\System32\WindowsPowerShell\v1.0\PowerShell.exe",
            r"C:\Program Files\PowerShell\7\pwsh.exe",
            r"C:\Windows\System32\mshta.EXE",
            r"C:\Program Files\WindowsApps\x\WindowsTerminal.exe",
        ] {
            assert!(shell(Path::new(s)), "{s}");
        }
        assert!(!shell(Path::new(r"C:\Program Files\App\cmdr.exe")));
        assert!(risky_env("Cor_Enable_Profiling") && risky_env("DOTNET_STARTUP_HOOKS"));
        assert!(risky_env("CORECLR_PROFILER_PATH") && risky_env("NODE_OPTIONS"));
        assert!(!risky_env("PATH") && !risky_env("APPDATA") && !risky_env("DOTNETX"));
        for v in [
            "DOTNET_GCPath",
            "COMPlus_GCPath",
            "COMPlus_InstallRoot",
            "COMPLUS_Version",
        ] {
            assert!(risky_env(v), "{v}");
        }
        for v in [
            "DOTNET_ROOT",
            "Dotnet_Root(x86)",
            "DOTNET_ROOT_X64",
            "DOTNET_BUNDLE_EXTRACT_BASE_DIR",
            "DOTNET_SHARED_STORE",
        ] {
            assert!(risky_env(v), "{v}");
        }
        // The folder may not take new files; folders above may not be renamed or re-permitted.
        assert!(write_mask(1) & 0x2 != 0 && write_mask(1) & 0x40 != 0);
        assert!(write_mask(0) & 0x1_0000 != 0 && write_mask(2) & 0x4 == 0);
    }

    #[test]
    fn temp_owners_paths_and_pause() {
        assert!(admin_owner("S-1-5-32-544") && admin_owner("S-1-5-18"));
        assert!(!admin_owner("S-1-5-21-1-2-3-1001") && !admin_owner("S-1-1-0"));
        let root = r"\\?\C:\Windows\Temp";
        assert!(inside(r"\\?\c:\windows\temp\a\b.tmp", root));
        assert!(!inside(r"\\?\C:\Windows\Temp", root));
        assert!(!inside(r"\\?\C:\Windows\TempX\a", root));
        assert!(!inside(r"\\?\C:\Windows\System32\a.dll", root));
        let now = "2026-12-19T10:00:00Z";
        assert!(pause_active(Some("2026-12-26T10:00:00Z"), now));
        assert!(pause_active(Some("2026-12-26T10:00:00.000Z"), now));
        assert!(!pause_active(Some("2026-12-01T10:00:00Z"), now) && !pause_active(None, now));
        assert!(svc_type_ok(0x10) && svc_type_ok(0x20) && svc_type_ok(0x60));
        assert!(!svc_type_ok(0x1) && !svc_type_ok(0x2));
        assert!(device_class_ok("{C166523C-FE0C-4A94-A586-F1A80CFBBF3E}"));
        // keyboard, mouse, HID (touchpads), USB hubs, network
        for c in [
            "{4d36e96b-e325-11ce-bfc1-08002be10318}",
            "{4d36e96f-e325-11ce-bfc1-08002be10318}",
            "{745a17a0-74d3-11d0-b6fe-00a0c90f57da}",
            "{36fc9e60-c465-11cf-8056-444553540000}",
            "{4d36e972-e325-11ce-bfc1-08002be10318}",
        ] {
            assert!(!device_class_ok(c), "{c}");
        }
        assert!(Action::DismCleanup.long() && !Action::DnsFlush.long());
    }

    #[test]
    fn rate_limit_and_dates() {
        let mut r = Rate::default();
        assert!((0..RATE).all(|i| r.take(i as u64)));
        assert!(!r.take(100));
        assert!(r.take(60_001));
        assert_eq!(iso_utc(0), "1970-01-01T00:00:00Z");
        assert_eq!(
            iso_utc(1_798_329_600_000 + 3_723_000),
            "2026-12-27T01:02:03Z"
        );
    }
}
