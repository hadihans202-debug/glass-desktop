//! The real reads behind `stats::Os`. Read-only: no hardware, registry or settings writes.
use super::{Battery, EngineUse, Memory, Os, Proc, Report};
use std::{
    collections::{HashMap, HashSet},
    os::windows::process::CommandExt,
    path::PathBuf,
    process::Command,
    time::{Duration, Instant},
};
use windows::{
    Win32::{
        Foundation::{CloseHandle, FILETIME, HANDLE, HWND, LPARAM},
        System::{
            Diagnostics::ToolHelp::{
                CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW,
                TH32CS_SNAPPROCESS,
            },
            Performance::{
                PDH_CSTATUS_NEW_DATA, PDH_FMT_COUNTERVALUE, PDH_FMT_COUNTERVALUE_ITEM_W,
                PDH_FMT_DOUBLE, PDH_HCOUNTER, PDH_HQUERY, PDH_RAW_COUNTER_ITEM_W,
                PdhAddEnglishCounterW, PdhCloseQuery, PdhCollectQueryData,
                PdhGetFormattedCounterArrayW, PdhGetFormattedCounterValue, PdhGetRawCounterArrayW,
                PdhOpenQueryW,
            },
            ProcessStatus::{
                GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS, PROCESS_MEMORY_COUNTERS_EX,
            },
            Registry::{
                HKEY, HKEY_LOCAL_MACHINE, KEY_READ, RRF_RT_REG_DWORD, RRF_RT_REG_QWORD,
                RegCloseKey, RegEnumKeyExW, RegGetValueW, RegOpenKeyExW,
            },
            RemoteDesktop::ProcessIdToSessionId,
            SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX},
            Threading::{
                GetCurrentProcessId, GetProcessTimes, OpenProcess, PROCESS_NAME_WIN32,
                PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW,
            },
        },
        UI::WindowsAndMessaging::{
            EnumWindows, GW_OWNER, GetWindow, GetWindowThreadProcessId, IsWindowVisible,
        },
    },
    core::{BOOL, PCWSTR, PWSTR, w},
};

/// Live OS reads. Holds the GPU memory counter between samples.
#[derive(Default)]
pub struct Windows {
    pdh: Option<(PDH_HQUERY, PDH_HCOUNTER)>,
    no_counter: bool,
    /// Windows' energy meter for the processor package.
    meter: Option<(PDH_HQUERY, PDH_HCOUNTER)>,
    no_meter: bool,
    /// How busy each GPU engine is: open only while the GPU page is.
    engines: Option<(PDH_HQUERY, PDH_HCOUNTER)>,
    adapters: Option<Adapters>,
}
/// When they were read, the NVIDIA one, the others.
type Adapters = (Instant, Option<String>, HashSet<String>);
impl Windows {
    /// V1: re-read every 5 minutes, or at once when they look stale (`self.adapters = None`).
    fn adapters(&mut self) -> &Adapters {
        let old = |a: &Adapters| a.0.elapsed() > Duration::from_secs(300);
        self.adapters = self.adapters.take().filter(|a| !old(a));
        self.adapters.get_or_insert_with(|| {
            let (n, o) = read_adapters();
            (Instant::now(), n, o)
        })
    }
}
// SAFETY: PDH handles are not tied to the creating thread; one sampler thread owns this at a time.
unsafe impl Send for Windows {}
impl Drop for Windows {
    fn drop(&mut self) {
        let open = [self.pdh.take(), self.meter.take(), self.engines.take()];
        for (q, _) in open.into_iter().flatten() {
            // SAFETY: a query this struct opened, closed once.
            unsafe { PdhCloseQuery(q) };
        }
    }
}

/// Pids with a visible top-level window that has no owner (.NET's MainWindowHandle).
fn windowed_pids() -> HashSet<u32> {
    unsafe extern "system" fn visit(h: HWND, l: LPARAM) -> BOOL {
        // SAFETY: l is the &mut HashSet passed to EnumWindows below, alive for the whole call.
        unsafe {
            if IsWindowVisible(h).as_bool() && GetWindow(h, GW_OWNER).is_err() {
                let mut pid = 0;
                GetWindowThreadProcessId(h, Some(&mut pid));
                (*(l.0 as *mut HashSet<u32>)).insert(pid);
            }
        }
        true.into()
    }
    let mut pids = HashSet::new();
    // SAFETY: synchronous enumeration; the set outlives the call.
    let _ = unsafe { EnumWindows(Some(visit), LPARAM((&raw mut pids) as isize)) };
    pids
}

fn ticks(t: FILETIME) -> u64 {
    (u64::from(t.dwHighDateTime) << 32) | u64::from(t.dwLowDateTime)
}

/// CPU time and private bytes; None when the process can't be opened (protected).
fn usage(pid: u32) -> Option<(Duration, u64)> {
    // SAFETY: query-only handle closed before return; out structs are local and sized.
    unsafe {
        let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
        let (mut c, mut e, mut k, mut u) = Default::default();
        let times = GetProcessTimes(h, &mut c, &mut e, &mut k, &mut u);
        let mut mem = PROCESS_MEMORY_COUNTERS_EX {
            cb: size_of::<PROCESS_MEMORY_COUNTERS_EX>() as u32,
            ..Default::default()
        };
        let bytes =
            GetProcessMemoryInfo(h, (&raw mut mem).cast::<PROCESS_MEMORY_COUNTERS>(), mem.cb)
                .map_or(0, |()| mem.PrivateUsage as u64);
        let _ = CloseHandle(h);
        times.ok()?;
        Some((Duration::from_nanos((ticks(k) + ticks(u)) * 100), bytes))
    }
}

fn session(pid: u32) -> Option<u32> {
    let mut s = 0;
    // SAFETY: writes one local u32.
    unsafe { ProcessIdToSessionId(pid, &mut s) }
        .ok()
        .map(|()| s)
}

fn image_path(pid: u32) -> Option<PathBuf> {
    // SAFETY: query-only handle closed before return; bounded output buffer.
    unsafe {
        let h: HANDLE = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
        let mut buf = [0u16; 1024];
        let mut len = buf.len() as u32;
        let ok =
            QueryFullProcessImageNameW(h, PROCESS_NAME_WIN32, PWSTR(buf.as_mut_ptr()), &mut len);
        let _ = CloseHandle(h);
        ok.ok()?;
        Some(String::from_utf16_lossy(&buf[..len as usize]).into())
    }
}

/// Adapter LUIDs as in the GPU counter names ("0x00000000_0x00014e98", lower case): the NVIDIA
/// one and the others. From the registry, so the RTX is never woken to ask.
fn read_adapters() -> (Option<String>, HashSet<String>) {
    let (mut nvidia, mut others) = (None, HashSet::new());
    // SAFETY: the key is closed before return; names and values use bounded local buffers.
    unsafe {
        let mut dx = HKEY::default();
        if RegOpenKeyExW(
            HKEY_LOCAL_MACHINE,
            w!(r"SOFTWARE\Microsoft\DirectX"),
            None,
            KEY_READ,
            &mut dx,
        )
        .is_err()
        {
            return (nvidia, others);
        }
        for i in 0.. {
            let mut name = [0u16; 256];
            let mut n = name.len() as u32;
            if RegEnumKeyExW(
                dx,
                i,
                Some(PWSTR(name.as_mut_ptr())),
                &mut n,
                None,
                None,
                None,
                None,
            )
            .is_err()
            {
                break;
            }
            let sub = PCWSTR(name.as_ptr());
            let (mut vendor, mut luid) = (0u32, 0u64);
            let (mut vs, mut ls) = (4u32, 8u32);
            let ok = RegGetValueW(
                dx,
                sub,
                w!("VendorId"),
                RRF_RT_REG_DWORD,
                None,
                Some((&raw mut vendor).cast()),
                Some(&mut vs),
            )
            .is_ok()
                && RegGetValueW(
                    dx,
                    sub,
                    w!("AdapterLuid"),
                    RRF_RT_REG_QWORD,
                    None,
                    Some((&raw mut luid).cast()),
                    Some(&mut ls),
                )
                .is_ok();
            if !ok || luid == 0 {
                continue;
            }
            let id = format!("0x{:08x}_0x{:08x}", luid >> 32, luid & 0xFFFF_FFFF);
            if vendor == 0x10DE {
                nvidia = Some(id);
            } else {
                others.insert(id);
            }
        }
        let _ = RegCloseKey(dx);
    }
    (nvidia, others)
}

/// "pid_1234_luid_0x00000000_0x0000d1a4_phys_0" -> (1234, "0x00000000_0x0000d1a4")
fn counter_instance(name: &str) -> Option<(u32, String)> {
    let (pid, rest) = name.strip_prefix("pid_")?.split_once("_luid_")?;
    let mut parts = rest.splitn(3, '_');
    let luid = format!("{}_{}", parts.next()?, parts.next()?).to_lowercase();
    luid.starts_with("0x").then_some(())?;
    Some((pid.parse().ok()?, luid))
}

/// "pid_1_luid_0x0_0x1_phys_0_eng_3_engtype_3D" -> "phys_0_eng_3"
fn engine_of(name: &str) -> Option<&str> {
    let at = name.find("phys_")?;
    name[at..].split_once("_engtype").map(|e| e.0)
}

/// Pick the NVIDIA adapter's pids (V1 GpuWatch.ReadPids). None when the registry's adapter list
/// looks out of date (none of its adapters appear in the counters): never guess.
fn nvidia_pids(
    items: &[(u32, String, i64)],
    nvidia: Option<&str>,
    others: &HashSet<String>,
) -> Option<HashMap<u32, u64>> {
    let present: HashSet<&str> = items.iter().map(|i| i.1.as_str()).collect();
    let known = nvidia.is_some_and(|n| present.contains(n));
    if !known && !others.iter().any(|o| present.contains(o.as_str())) {
        return None;
    }
    let mut out = HashMap::new();
    for (pid, luid, used) in items.iter().filter(|i| i.2 > 0) {
        let on = if known {
            Some(luid.as_str()) == nvidia
        } else {
            !others.contains(luid) && luid != "0x00000000_0x00000000"
        };
        if on {
            *out.entry(*pid).or_default() += *used as u64;
        }
    }
    Some(out)
}

pub(super) fn parse_report(xml: &str) -> Option<Report> {
    let tag = |t: &str| -> Option<u32> {
        let start = xml.find(&format!("<{t}>"))? + t.len() + 2;
        xml[start..].split('<').next()?.trim().parse().ok()
    };
    let design_mwh = tag("DesignCapacity").filter(|&d| d > 0)?;
    Some(Report {
        design_mwh,
        // Firmware that doesn't count cycles reports 0.
        cycles: tag("CycleCount").filter(|&c| c > 0),
    })
}

/// A query with this one counter; None when Windows does not have it.
fn open_counter(path: PCWSTR) -> Option<(PDH_HQUERY, PDH_HCOUNTER)> {
    let (mut q, mut c) = (PDH_HQUERY::default(), PDH_HCOUNTER::default());
    // SAFETY: a static path and local out handles; a half-opened query is closed.
    unsafe {
        if PdhOpenQueryW(None, 0, &mut q) == 0 && PdhAddEnglishCounterW(q, path, 0, &mut c) == 0 {
            return Some((q, c));
        }
        if !q.is_invalid() {
            PdhCloseQuery(q);
        }
    }
    None
}

impl Os for Windows {
    fn battery(&mut self) -> Option<Battery> {
        let p = glass_sys::status::power().ok()?;
        if p.present == Some(false) {
            return None;
        }
        let cell = glass_sys::status::cell();
        Some(Battery {
            percent: p.percent,
            ac: p.ac,
            charging: p.charging,
            rate_mw: cell.and_then(|c| c.rate_mw),
            remaining_mwh: cell.map(|c| c.now_mwh),
            full_mwh: cell.map(|c| c.full_mwh),
            chip_mw: None,
        })
    }

    fn cpu_ticks(&mut self) -> Option<(u64, u64)> {
        glass_sys::widget_data::cpu_ticks()
    }

    fn cpu_temp(&mut self) -> Option<u8> {
        glass_sys::status::cpu_temperature().ok().flatten()
    }

    fn chip_mw(&mut self) -> Option<u32> {
        if self.no_meter {
            return None;
        }
        if self.meter.is_none() {
            self.meter = open_counter(w!(r"\Energy Meter(RAPL_Package0_PKG)\Power"));
            self.no_meter = self.meter.is_none();
        }
        let (q, c) = self.meter?;
        let mut v = PDH_FMT_COUNTERVALUE::default();
        // SAFETY: our open query and its counter; the value is a local of the format asked for.
        let mw = unsafe {
            if PdhCollectQueryData(q) != 0
                || PdhGetFormattedCounterValue(c, PDH_FMT_DOUBLE, None, &mut v) != 0
                || v.CStatus > PDH_CSTATUS_NEW_DATA
            {
                return None;
            }
            v.Anonymous.doubleValue
        };
        // A driver that lists the meter but does not fill it says 0.
        (1. ..1e6).contains(&mw).then_some(mw as u32)
    }

    fn memory(&mut self) -> Option<Memory> {
        let mut m = MEMORYSTATUSEX {
            dwLength: size_of::<MEMORYSTATUSEX>() as u32,
            ..Default::default()
        };
        // SAFETY: the local buffer advertises its full size.
        unsafe { GlobalMemoryStatusEx(&mut m) }.ok()?;
        Some(Memory {
            load_pct: m.dwMemoryLoad as u8,
            avail_bytes: m.ullAvailPhys,
            total_bytes: m.ullTotalPhys,
        })
    }

    fn processes(&mut self) -> Option<Vec<Proc>> {
        // SAFETY: no arguments; the current process id.
        let own = session(unsafe { GetCurrentProcessId() });
        let windowed = windowed_pids();
        let mut out = Vec::new();
        // SAFETY: an owned snapshot closed before return; the entry is sized before use.
        unsafe {
            let snap = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0).ok()?;
            let mut e = PROCESSENTRY32W {
                dwSize: size_of::<PROCESSENTRY32W>() as u32,
                ..Default::default()
            };
            let mut more = Process32FirstW(snap, &mut e).is_ok();
            while more {
                let pid = e.th32ProcessID;
                if pid != 0
                    && let Some((cpu, private_bytes)) = usage(pid)
                {
                    let end = e
                        .szExeFile
                        .iter()
                        .position(|&c| c == 0)
                        .unwrap_or(e.szExeFile.len());
                    let exe = PathBuf::from(String::from_utf16_lossy(&e.szExeFile[..end]));
                    let s = session(pid);
                    out.push(Proc {
                        pid,
                        name: exe
                            .file_stem()
                            .map(|n| n.to_string_lossy().into_owned())
                            .unwrap_or_default(),
                        cpu,
                        private_bytes,
                        mine: s.is_some() && s == own,
                        service: s.is_none_or(|s| s == 0),
                        windowed: windowed.contains(&pid),
                    });
                }
                more = Process32NextW(snap, &mut e).is_ok();
            }
            let _ = CloseHandle(snap);
        }
        Some(out)
    }

    fn gpu_bytes(&mut self) -> Option<HashMap<u32, u64>> {
        if self.no_counter {
            return None;
        }
        if self.pdh.is_none() {
            self.pdh = open_counter(w!(r"\GPU Process Memory(*)\Dedicated Usage"));
            // shortcut: not retried; a counter that appears later (new driver) is seen after a restart.
            self.no_counter = self.pdh.is_none();
        }
        let (q, c) = self.pdh?;
        let mut items = Vec::new();
        // SAFETY: the buffer is sized by PDH's first call, 8-byte aligned, and outlives every name
        // pointer PDH writes into it; only `count` items are read.
        unsafe {
            if PdhCollectQueryData(q) != 0 {
                return None;
            }
            let (mut size, mut count) = (0u32, 0u32);
            let _ = PdhGetRawCounterArrayW(c, &mut size, &mut count, None);
            if size == 0 {
                return Some(HashMap::new());
            }
            let mut buf = vec![0u64; (size as usize).div_ceil(8)];
            let first = buf.as_mut_ptr().cast::<PDH_RAW_COUNTER_ITEM_W>();
            if PdhGetRawCounterArrayW(c, &mut size, &mut count, Some(first)) != 0 {
                return None;
            }
            for i in std::slice::from_raw_parts(first, count as usize) {
                if let Ok(name) = i.szName.to_string()
                    && let Some((pid, luid)) = counter_instance(&name)
                {
                    items.push((pid, luid, i.RawValue.FirstValue));
                }
            }
        }
        let (_, nvidia, others) = self.adapters();
        let found = nvidia_pids(&items, nvidia.as_deref(), others);
        if found.is_none() {
            self.adapters = None;
        }
        found
    }

    fn gpu_engines(&mut self, on: bool) -> Option<Vec<EngineUse>> {
        if !on {
            if let Some((q, _)) = self.engines.take() {
                // SAFETY: a query this struct opened, closed once.
                unsafe { PdhCloseQuery(q) };
            }
            return None;
        }
        // Windows works the load out from two reads: the first one only starts it.
        let first = self.engines.is_none();
        if first {
            self.engines = open_counter(w!(r"\GPU Engine(*)\Utilization Percentage"));
        }
        let (q, c) = self.engines?;
        let mut items = Vec::new();
        // SAFETY: as in `gpu_bytes`: PDH sizes the aligned buffer, which outlives every name
        // pointer in it; only `count` items are read, each in the format asked for.
        unsafe {
            if PdhCollectQueryData(q) != 0 || first {
                return None;
            }
            let format = PDH_FMT_DOUBLE;
            let (mut size, mut count) = (0u32, 0u32);
            let _ = PdhGetFormattedCounterArrayW(c, format, &mut size, &mut count, None);
            if size == 0 {
                return Some(Vec::new());
            }
            let mut buf = vec![0u64; (size as usize).div_ceil(8)];
            let at = buf.as_mut_ptr().cast::<PDH_FMT_COUNTERVALUE_ITEM_W>();
            if PdhGetFormattedCounterArrayW(c, format, &mut size, &mut count, Some(at)) != 0 {
                return None;
            }
            for i in std::slice::from_raw_parts(at, count as usize) {
                let percent = i.FmtValue.Anonymous.doubleValue;
                if i.FmtValue.CStatus <= PDH_CSTATUS_NEW_DATA
                    && percent >= 0.
                    && let Ok(name) = i.szName.to_string()
                    && let Some((pid, luid)) = counter_instance(&name)
                    && let Some(engine) = engine_of(&name)
                {
                    items.push((pid, luid, engine.to_owned(), percent));
                }
            }
        }
        let (_, nvidia, others) = self.adapters();
        let known =
            |i: &(u32, String, String, f64)| Some(&i.1) == nvidia.as_ref() || others.contains(&i.1);
        let stale = !items.is_empty() && !items.iter().any(known);
        let out = (items.iter())
            .filter(|i| known(i))
            .map(|(pid, luid, engine, percent)| EngineUse {
                pid: *pid,
                rtx: Some(luid) == nvidia.as_ref(),
                engine: engine.clone(),
                percent: *percent,
            })
            .collect();
        if stale {
            self.adapters = None;
            return None;
        }
        Some(out)
    }

    fn describe(&mut self, pid: u32) -> (Option<PathBuf>, Option<String>) {
        let path = image_path(pid);
        let label =
            (path.as_deref()).and_then(|p| glass_sys::app_names::of_exe(&p.to_string_lossy()));
        (path, label)
    }

    fn battery_report(&mut self) -> Option<Report> {
        let tool = PathBuf::from(std::env::var_os("SystemRoot")?).join(r"System32\powercfg.exe");
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .ok()?
            .as_nanos();
        let xml = std::env::temp_dir().join(format!(
            "modepicker-battery-{}-{nanos}.xml",
            std::process::id()
        ));
        // Reserve a fresh file so nothing planted there can be written through.
        drop(std::fs::File::create_new(&xml).ok()?);
        let read = (|| {
            const CREATE_NO_WINDOW: u32 = 0x0800_0000;
            let mut child = Command::new(tool)
                .args(["/batteryreport", "/xml", "/output"])
                .arg(&xml)
                .creation_flags(CREATE_NO_WINDOW)
                .stdout(std::process::Stdio::null())
                .spawn()
                .ok()?;
            let until = Instant::now() + Duration::from_secs(15);
            while child.try_wait().ok()?.is_none() {
                if Instant::now() > until {
                    let _ = child.kill();
                    return None;
                }
                std::thread::sleep(Duration::from_millis(100));
            }
            parse_report(&std::fs::read_to_string(&xml).ok()?)
        })();
        let _ = std::fs::remove_file(&xml);
        read
    }
}

#[test]
fn report_and_counter_parsing() {
    let xml = "<Batteries><Battery><Id>X</Id><DesignCapacity>90000</DesignCapacity>\
               <FullChargeCapacity>80000</FullChargeCapacity><CycleCount>123</CycleCount></Battery></Batteries>";
    assert_eq!(
        parse_report(xml),
        Some(Report {
            design_mwh: 90000,
            cycles: Some(123)
        })
    );
    assert_eq!(parse_report("<DesignCapacity>0</DesignCapacity>"), None);
    assert_eq!(
        parse_report("<DesignCapacity> 5 </DesignCapacity><CycleCount></CycleCount>"),
        Some(Report {
            design_mwh: 5,
            cycles: None
        })
    );
    assert_eq!(
        counter_instance("pid_1234_luid_0x00000000_0x0000D1A4_phys_0"),
        Some((1234, "0x00000000_0x0000d1a4".into()))
    );
    assert_eq!(counter_instance("_Total"), None);
    let engine = "pid_7_luid_0x00000000_0x0000D1A4_phys_0_eng_3_engtype_VideoDecode";
    assert_eq!(engine_of(engine), Some("phys_0_eng_3"));
    assert_eq!(counter_instance(engine).map(|c| c.0), Some(7));
    assert_eq!(engine_of("pid_7_luid_0x0_0x1_phys_0"), None);
    let items = vec![
        (1, "0x0_0xa".to_owned(), 10),
        (2, "0x0_0xb".to_owned(), 20),
        (2, "0x0_0xa".to_owned(), 5),
        (3, "0x0_0xa".to_owned(), 0),
    ];
    let others: HashSet<String> = ["0x0_0xb".to_owned()].into();
    let on = nvidia_pids(&items, Some("0x0_0xa"), &others).expect("known");
    assert_eq!(
        (on.get(&1), on.get(&2), on.get(&3)),
        (Some(&10), Some(&5), None)
    );
    let guessed = nvidia_pids(&items, None, &others).expect("others current");
    assert_eq!(guessed.get(&2), Some(&5));
    assert!(
        nvidia_pids(&items, None, &["0x0_0xc".to_owned()].into()).is_none(),
        "stale"
    );
}
