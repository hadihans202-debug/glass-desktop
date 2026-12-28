//! What used one run on battery: the biggest apps between two times, from Windows' own energy log
//! (SRUM, read like `energy`), counting only what Windows logged on battery. The shares are
//! Windows' estimate and its time slots are rough. A read takes about 8 s and a 17 MB temporary
//! file, so only on a worker and only when asked. Names go to the caller and nowhere else.
use crate::energy::{self, Missing, Use};
use crate::pilot_data::Image;

/// Apps shown on their own; the rest is "Other".
pub const APPS: usize = 4;
/// Below this an app is part of "Other".
const LEAST: f32 = 0.03;

#[derive(Clone, Debug, PartialEq)]
pub struct Part {
    pub name: String,
    /// 0..=1 of everything Windows counted on battery.
    pub share: f32,
    pub icon: Option<Image>,
}
#[derive(Clone, Debug, PartialEq)]
pub enum Found {
    /// The biggest apps, biggest first; what is missing to 1 is everything else.
    Apps(Vec<Part>),
    /// The log has nothing for that time.
    TooLittle,
    /// Windows did not hand out its log.
    Refused,
    /// Only the admin helper can read it, and it is off.
    NeedsHelper,
}

/// Unix seconds as the log writes them, UTC: "2026-12-05T12:30:00".
fn stamp(unix: i64) -> String {
    use windows::Win32::{
        Foundation::{FILETIME, SYSTEMTIME},
        System::Time::FileTimeToSystemTime,
    };
    let t = ((unix + 11_644_473_600) * 10_000_000) as u64;
    let t = FILETIME {
        dwLowDateTime: t as u32,
        dwHighDateTime: (t >> 32) as u32,
    };
    let mut s = SYSTEMTIME::default();
    // SAFETY: both point at this frame; a time it refuses leaves year 0, which matches nothing.
    let _ = unsafe { FileTimeToSystemTime(&t, &mut s) };
    format!(
        "{:04}-{:02}-{:02}T{:02}:{:02}:{:02}",
        s.wYear, s.wMonth, s.wDay, s.wHour, s.wMinute, s.wSecond
    )
}

/// The log's rows on battery up to `to`, under its header. App paths can hold commas, so columns
/// are counted from the right.
fn on_battery(text: &str, to: i64) -> impl Iterator<Item = &str> {
    let to = stamp(to);
    let header: Vec<&str> = text.lines().next().unwrap_or("").split(',').collect();
    let column = |name: &str| header.iter().rev().position(|c| c.trim() == name);
    let (time, battery) = (column("TimeStamp"), column("OnBattery"));
    text.lines().enumerate().filter_map(move |(i, line)| {
        let cell = |at: Option<usize>| Some(line.rsplit(',').nth(at?)?.trim());
        let kept = cell(battery).is_some_and(|b| b.eq_ignore_ascii_case("true"))
            && cell(time).is_some_and(|t| t.get(..to.len()).is_some_and(|t| t <= to.as_str()));
        (i == 0 || kept).then_some(line)
    })
}

/// The biggest apps of the log between `from` and `to` (unix seconds). Programs of one name are
/// one app.
fn biggest(
    text: &str,
    [from, to]: [i64; 2],
    dos: impl Fn(&str) -> Option<String>,
    windows: &str,
    look: impl Fn(&Use) -> Option<(String, Option<Image>)>,
) -> Found {
    // `parse` takes the hour before its `now`: here, everything after `from`.
    let uses = energy::parse(on_battery(text, to), from + 3600, dos, windows);
    let mut parts: Vec<Part> = Vec::new();
    for u in uses {
        let Some((name, icon)) = look(&u) else {
            continue;
        };
        match parts.iter_mut().find(|p| p.name == name) {
            Some(p) => p.share += u.share,
            None => parts.push(Part {
                name,
                share: u.share,
                icon,
            }),
        }
    }
    parts.sort_by(|a, b| b.share.total_cmp(&a.share));
    parts.truncate(APPS);
    parts.retain(|p| p.share >= LEAST);
    if parts.is_empty() {
        Found::TooLittle
    } else {
        Found::Apps(parts)
    }
}

/// The app's name and icon as this PC shows them. Needs COM.
fn look(u: &Use) -> Option<(String, Option<Image>)> {
    if let Some(exe) = &u.exe {
        let stem = || Some(std::path::Path::new(exe).file_stem()?.to_str()?.to_owned());
        let name = crate::app_names::of_exe(exe).or_else(stem)?;
        return Some((name, crate::pilot_data::icon(exe).ok()));
    }
    let family = u.family.as_ref()?;
    let name = crate::app_names::of_app(&format!("{family}!App"));
    let short = || family.split('_').next().map(str::to_owned);
    Some((name.or_else(short)?, crate::app_names::package_icon(family)))
}

/// `\Device\HarddiskVolume3\...` as a path: the system drive by its letter, any other volume by
/// the name every file call takes.
fn path(id: &str, device: &str, drive: &str) -> String {
    match id.split_at_checked(device.len()) {
        Some((d, rest)) if d.eq_ignore_ascii_case(device) && rest.starts_with('\\') => {
            format!("{drive}{rest}")
        }
        _ => format!(r"\\?\GLOBALROOT{id}"),
    }
}
fn device_of(drive: &str) -> String {
    use windows::{Win32::Storage::FileSystem::QueryDosDeviceW, core::HSTRING};
    let mut buf = [0u16; 260];
    // SAFETY: a stack buffer of the length passed.
    let n = unsafe { QueryDosDeviceW(&HSTRING::from(drive), Some(&mut buf)) } as usize;
    let end = buf[..n.min(260)].iter().position(|&c| c == 0).unwrap_or(0);
    String::from_utf16_lossy(&buf[..end])
}

/// What used the battery between two unix times. Blocks for about 8 s: call it on a worker with
/// COM. `stop` ends it early (the page closed), but for a log the helper is already writing.
pub fn read(times: [i64; 2], stop: &dyn Fn() -> bool) -> Found {
    let text = match energy::log(stop) {
        Ok(text) => text,
        Err(Missing::NeedsHelper) => return Found::NeedsHelper,
        Err(_) => return Found::Refused,
    };
    let drive = std::env::var("SystemDrive").unwrap_or_else(|_| "C:".into());
    let windows = std::env::var("SystemRoot").unwrap_or_else(|_| r"C:\Windows".into()) + "\\";
    let device = device_of(&drive);
    let dos = |id: &str| Some(path(id, &device, &drive));
    biggest(&text, times, dos, &windows, look)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 2026-12-05 12:00:00 UTC.
    const NOON: i64 = 1_796_472_000;
    const HEAD: &str = "AppId, UserId, TimeStamp, OnBattery, TotalEnergyConsumption";

    fn row(app: &str, time: &str, battery: bool, energy: u32) -> String {
        let battery = if battery { "TRUE" } else { "FALSE" };
        format!("{app}, S-1, 2026-12-05T{time}.0000, {battery}, {energy}")
    }
    fn exe(name: &str) -> String {
        format!(r"\Device\V3\Apps\{name}.exe")
    }
    fn found(rows: &[String], times: [i64; 2]) -> Found {
        let text = format!("{HEAD}\r\n{}", rows.join("\r\n"));
        let dos = |id: &str| Some(path(id, r"\Device\V3", "C:"));
        biggest(&text, times, dos, r"C:\Windows\", |u| {
            let of = u.exe.as_deref().or(u.family.as_deref())?;
            let name = of.rsplit('\\').next()?;
            // Two programs of one app.
            let name = name.trim_end_matches(".exe").trim_end_matches("-helper");
            Some((name.to_owned(), None))
        })
    }
    fn shares(f: &Found) -> Vec<(&str, u32)> {
        match f {
            Found::Apps(a) => a
                .iter()
                .map(|p| (p.name.as_str(), (p.share * 100.).round() as u32))
                .collect(),
            _ => Vec::new(),
        }
    }

    #[test]
    fn only_the_run_counts_and_only_on_battery() {
        let rows = [
            row(&exe("Paint, Two"), "12:10:00", true, 500),
            row(&exe("Paint, Two"), "11:59:00", true, 9000), // before it
            row(&exe("Paint, Two"), "13:00:01", true, 9000), // after it
            row(&exe("Charger"), "12:20:00", false, 9000),
            row("Mail_1.2.3.4_x64__abcdefghijklm", "12:20:00", true, 300),
            row(
                r"\Device\V3\Windows\System32\sys.exe",
                "12:20:00",
                true,
                100,
            ),
            row("System", "12:30:00", true, 100),
            row("EMI_Socket", "12:30:00", true, 9000),
        ];
        let f = found(&rows, [NOON, NOON + 3600]);
        // Of everything on battery, Windows itself included: that is "Other".
        assert_eq!(shares(&f), [("Paint, Two", 50), ("Mail_abcdefghijklm", 30)]);
    }

    #[test]
    fn one_app_is_one_part_and_the_small_ones_are_other() {
        let mut rows: Vec<String> = ["A", "B", "C", "D", "E"]
            .iter()
            .zip([300, 200, 150, 140, 130])
            .map(|(n, e)| row(&exe(n), "12:10:00", true, e))
            .collect();
        rows.push(row(&exe("E-helper"), "12:10:00", true, 80));
        let f = found(&rows, [NOON, NOON + 3600]);
        assert_eq!(shares(&f), [("A", 30), ("E", 21), ("B", 20), ("C", 15)]);
        let rows = [
            row(&exe("Big"), "12:10:00", true, 980),
            row(&exe("Tiny"), "12:10:00", true, 20),
        ];
        assert_eq!(shares(&found(&rows, [NOON, NOON + 3600])), [("Big", 98)]);
    }

    #[test]
    fn a_run_with_nothing_logged_says_so() {
        let little = |rows: &[String]| matches!(found(rows, [NOON, NOON + 3600]), Found::TooLittle);
        assert!(little(&[]));
        assert!(
            little(&[row(&exe("A"), "12:10:00", false, 500)]),
            "charging"
        );
        assert!(little(&[row("System", "12:10:00", true, 500)]), "no app");
        assert!(little(&["cut off".into()]));
    }

    #[test]
    fn paths_keep_the_drive_or_the_volume() {
        let at = |id| path(id, r"\Device\HarddiskVolume3", "C:");
        assert_eq!(at(r"\device\harddiskvolume3\a.exe"), r"C:\a.exe");
        // Volume 30 is not volume 3.
        assert_eq!(
            at(r"\Device\HarddiskVolume30\a.exe"),
            r"\\?\GLOBALROOT\Device\HarddiskVolume30\a.exe"
        );
        assert_eq!(at("é"), r"\\?\GLOBALROOTé");
    }

    #[test]
    fn stamps_are_utc() {
        assert_eq!(stamp(NOON), "2026-12-05T12:00:00");
        assert_eq!(stamp(951_782_400), "2000-02-29T00:00:00");
    }
}

#[test]
fn a_packaged_app_is_asked_for_its_icon() {
    let source = include_str!("battery_use.rs");
    assert!(source.contains(concat!("app_names::package_icon", "(family)")));
}
