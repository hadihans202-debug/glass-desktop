//! The read-only agenda uses the same private iCalendar subscriptions as V1,
//! including Google Calendar's ICS feed. No OAuth write scope, cache files or logs.
use std::{
    collections::{HashMap, HashSet, hash_map::DefaultHasher},
    ffi::c_void,
    hash::{Hash, Hasher},
    ptr::{null, null_mut},
    sync::{Arc, Mutex, Weak, mpsc},
    time::{Duration, Instant},
};
use windows::{
    Win32::{Foundation::*, Networking::WinHttp::*, Security::Credentials::*, System::Time::*},
    core::{HSTRING, PCWSTR, w},
};

const SECOND: i64 = 10_000_000;
const DAY: i64 = 86_400 * SECOND;
const FROM_DOTNET: i64 = 504_911_232_000_000_000;

#[derive(Clone, PartialEq, Eq)]
pub struct Event {
    pub id: u64,
    pub title: String,
    /// UTC 100 ns units since 1601.
    pub start: i64,
    pub end: i64,
    pub join: Option<String>,
    pub reminder: bool,
}
fn identity(value: impl Hash) -> u64 {
    let mut hash = DefaultHasher::new();
    value.hash(&mut hash);
    hash.finish()
}

struct Handle(*mut c_void);
impl Handle {
    fn new(h: *mut c_void) -> Option<Self> {
        if h.is_null() { None } else { Some(Self(h)) }
    }
}
impl Drop for Handle {
    fn drop(&mut self) {
        // SAFETY: exactly one owner per successful synchronous WinHTTP allocation.
        unsafe {
            let _ = WinHttpCloseHandle(self.0);
        }
    }
}

pub(crate) fn https_get(host: &str, path: &str) -> Option<String> {
    fetch_https(host, path, || false)
}

fn fetch_https(host: &str, path: &str, stopped: impl Fn() -> bool) -> Option<String> {
    if stopped()
        || host.is_empty()
        || !host
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b".-".contains(&b))
        || !path.starts_with('/')
        || path.contains(['\\', '#'])
        || !path.bytes().all(|b| b.is_ascii_graphic())
        || path.len() > 8192
    {
        return None;
    }
    let port = 443;
    let deadline = Instant::now() + Duration::from_secs(30);
    // SAFETY: strings stay alive through synchronous calls. Handles drop in reverse order.
    // Received bytes are bounded by the supplied slice, and no borrowed output escapes.
    unsafe {
        let session = Handle::new(WinHttpOpen(
            w!("GlassV2 Agenda"),
            WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY,
            PCWSTR::null(),
            PCWSTR::null(),
            0,
        ))?;
        WinHttpSetTimeouts(session.0, 10_000, 10_000, 10_000, 10_000).ok()?;
        let connection = Handle::new(WinHttpConnect(session.0, &HSTRING::from(host), port, 0))?;
        let request = Handle::new(WinHttpOpenRequest(
            connection.0,
            w!("GET"),
            &HSTRING::from(path),
            PCWSTR::null(),
            PCWSTR::null(),
            null(),
            WINHTTP_FLAG_SECURE,
        ))?;
        let flags =
            WINHTTP_DISABLE_AUTHENTICATION | WINHTTP_DISABLE_COOKIES | WINHTTP_DISABLE_REDIRECTS;
        WinHttpSetOption(
            Some(request.0),
            WINHTTP_OPTION_DISABLE_FEATURE,
            Some(&flags.to_ne_bytes()),
        )
        .ok()?;
        if stopped() || Instant::now() >= deadline {
            return None;
        }
        WinHttpSendRequest(request.0, None, None, 0, 0, 0).ok()?;
        if stopped() || Instant::now() >= deadline {
            return None;
        }
        WinHttpReceiveResponse(request.0, null_mut()).ok()?;
        let mut status = 0u32;
        let mut len = 4;
        WinHttpQueryHeaders(
            request.0,
            WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
            PCWSTR::null(),
            Some((&raw mut status).cast()),
            &mut len,
            null_mut(),
        )
        .ok()?;
        if status != 200 {
            return None;
        }
        let mut bytes = Vec::new();
        let mut buf = [0u8; 8192];
        while !stopped() && Instant::now() < deadline {
            let mut n = 0;
            WinHttpReadData(request.0, buf.as_mut_ptr().cast(), buf.len() as u32, &mut n).ok()?;
            if n == 0 {
                return String::from_utf8(bytes).ok();
            }
            if bytes.len() + n as usize > 16 * 1024 * 1024 {
                return None;
            }
            bytes.extend_from_slice(&buf[..n as usize]);
        }
        None
    }
}

fn subscriptions() -> Vec<String> {
    let mut record = null_mut();
    // SAFETY: one application-owned generic credential. Its API buffer is cleared and
    // released before returning. Never import a URL from plaintext settings.
    unsafe {
        if CredReadW(
            w!("Glass/calendar_ics"),
            CRED_TYPE_GENERIC,
            None,
            &mut record,
        )
        .is_err()
        {
            return vec![];
        }
        let mut urls = Vec::new();
        if !(*record).CredentialBlob.is_null() {
            let bytes = std::slice::from_raw_parts_mut(
                (*record).CredentialBlob,
                (*record).CredentialBlobSize as usize,
            );
            if let Ok(value) = std::str::from_utf8(bytes) {
                urls.extend(
                    value
                        .split_ascii_whitespace()
                        .filter_map(|url| url.strip_prefix("https://"))
                        .take(8)
                        .map(str::to_owned),
                );
            }
            for byte in bytes {
                std::ptr::write_volatile(byte, 0);
            }
        }
        CredFree(record.cast());
        urls
    }
}

fn system(ticks: i64) -> Option<SYSTEMTIME> {
    let mut out = SYSTEMTIME::default();
    let file = FILETIME {
        dwLowDateTime: ticks as u32,
        dwHighDateTime: (ticks >> 32) as u32,
    };
    // SAFETY: value and output live through a synchronous conversion.
    unsafe { FileTimeToSystemTime(&file, &mut out).ok()? }
    Some(out)
}
fn ticks(time: &SYSTEMTIME) -> Option<i64> {
    let mut out = FILETIME::default();
    // SAFETY: output is owned and only inspected on success.
    unsafe { SystemTimeToFileTime(time, &mut out).ok()? }
    Some(((out.dwHighDateTime as i64) << 32) | i64::from(out.dwLowDateTime))
}
#[link(name = "icu", kind = "raw-dylib")]
unsafe extern "C" {
    fn ucal_getWindowsTimeZoneID(
        id: *const u16,
        len: i32,
        out: *mut u16,
        cap: i32,
        error: *mut i32,
    ) -> i32;
}
type Zone = DYNAMIC_TIME_ZONE_INFORMATION;
pub(crate) fn civil_offsets(name: &str, hours: &[(i64, i32, i32)], fallback: i64) -> Vec<i64> {
    let Some(zone) = named_zone(name) else {
        return vec![];
    };
    hours
        .iter()
        .map(|(time, _, _)| {
            let convert = || {
                let utc = time.checked_add(11_644_473_600)?.checked_mul(SECOND)?;
                let mut local = SYSTEMTIME::default();
                // SAFETY: zone and both owned structs remain valid throughout the call.
                unsafe {
                    SystemTimeToTzSpecificLocalTimeEx(Some(&zone), &system(utc)?, &mut local)
                        .ok()?;
                }
                Some((ticks(&local)? - utc) / SECOND)
            };
            convert().unwrap_or(fallback)
        })
        .collect()
}
fn named_zone(name: &str) -> Option<Zone> {
    if name.len() > 128 {
        return None;
    }
    let mut key = [0u16; 128];
    let id: Vec<_> = name.encode_utf16().collect();
    let mut error = 0;
    // SAFETY: ICU is supplied by Windows, both UTF-16 lengths match the allocations.
    let len = unsafe {
        ucal_getWindowsTimeZoneID(
            id.as_ptr(),
            id.len() as i32,
            key.as_mut_ptr(),
            128,
            &mut error,
        )
    };
    let wanted = if error <= 0 && len > 0 && len < 128 {
        &key[..len as usize]
    } else {
        &id[..]
    };
    for i in 0..512 {
        let mut zone = Zone::default();
        // SAFETY: one owned output per call; enumeration ends on any nonzero status.
        if unsafe { EnumDynamicTimeZoneInformation(i, &mut zone) } != 0 {
            break;
        }
        if zone.TimeZoneKeyName.split(|c| *c == 0).next() == Some(wanted) {
            return Some(zone);
        }
    }
    None
}

#[derive(Default)]
struct Zones(HashMap<String, Option<Zone>>);
impl Zones {
    fn utc(&mut self, wall: i64, name: &str) -> Option<i64> {
        if matches!(name, "Z" | "UTC" | "Etc/UTC") {
            return Some(wall);
        }
        let zone = if name.is_empty() {
            None
        } else {
            if !self.0.contains_key(name) {
                if self.0.len() >= 64 {
                    return None;
                }
                self.0.insert(name.to_owned(), named_zone(name));
            }
            // A name Windows does not know is read as local time: better than losing it.
            self.0.get(name)?.as_ref().map(|z| z as *const Zone)
        };
        let mut utc = SYSTEMTIME::default();
        let local = system(wall)?;
        // SAFETY: the optional zone borrows a stable map entry during the call.
        unsafe { TzSpecificLocalTimeToSystemTimeEx(zone, &local, &mut utc).ok()? }
        ticks(&utc)
    }
}
fn wall(s: &str) -> Option<i64> {
    let s = s.trim_end_matches('Z');
    if !s.is_ascii() || s.len() != 15 || s.as_bytes()[8] != b'T' {
        return None;
    }
    let n = |i: usize| s[i..i + 2].parse::<u16>().ok();
    ticks(&SYSTEMTIME {
        wYear: s[..4].parse().ok()?,
        wMonth: n(4)?,
        wDay: n(6)?,
        wHour: n(9)?,
        wMinute: n(11)?,
        wSecond: n(13)?,
        ..Default::default()
    })
}
fn zone<'a>(head: &'a str, value: &str) -> &'a str {
    if value.ends_with('Z') {
        "Z"
    } else {
        head.split(';')
            .find_map(|p| p.strip_prefix("TZID="))
            .unwrap_or("")
            .trim_matches('"')
    }
}
fn stamp(zones: &mut Zones, pair: (&str, &str)) -> Option<i64> {
    zones.utc(wall(pair.1)?, zone(pair.0, pair.1))
}

fn invitation(text: &str) -> Option<String> {
    text.split(|c: char| c.is_whitespace() || "<>\"()'\\".contains(c))
        .find_map(|url| {
            let url = url.trim_end_matches(['.', ',', ';']);
            if url.len() > 2048 || !url.bytes().all(|b| b.is_ascii_graphic()) {
                return None;
            }
            let (host, path) = url.strip_prefix("https://")?.split_once('/')?;
            let host = host.to_ascii_lowercase();
            let matches = |prefix: &str| path.strip_prefix(prefix).is_some_and(|s| !s.is_empty());
            let supported = match host.as_str() {
                "meet.google.com" => {
                    let code = path.split('?').next()?;
                    let parts: Vec<_> = code.split('-').collect();
                    parts.len() == 3
                        && parts[1].len() == 4
                        && parts.iter().all(|s| {
                            (3..=4).contains(&s.len()) && s.bytes().all(|c| c.is_ascii_alphabetic())
                        })
                }
                "teams.microsoft.com" => matches("l/meetup-join/"),
                "teams.live.com" => matches("meet/"),
                h if h == "zoom.us"
                    || h.strip_suffix(".zoom.us").is_some_and(|prefix| {
                        !prefix.is_empty()
                            && prefix
                                .bytes()
                                .all(|b| b.is_ascii_alphanumeric() || b == b'-')
                    }) =>
                {
                    matches("j/") || matches("my/") || matches("w/")
                }
                _ => false,
            };
            supported.then(|| url.to_owned())
        })
}
/// Open only a validated, supported meeting invitation after an explicit Join.
pub fn join(event: &Event) -> bool {
    event.join.as_deref().is_some_and(open_invitation)
}
/// Opens a call link, if it is one we know.
pub fn open_invitation(link: &str) -> bool {
    use windows::Win32::UI::{Shell::ShellExecuteW, WindowsAndMessaging::SW_SHOWNORMAL};
    let Some(link) = invitation(link) else {
        return false;
    };
    // SAFETY: validated HTTPS URL borrowed during this synchronous call.
    unsafe {
        ShellExecuteW(
            None,
            w!("open"),
            &HSTRING::from(link),
            None,
            None,
            SW_SHOWNORMAL,
        )
        .0 as usize
            > 32
    }
}
fn duration(value: &str) -> Option<i64> {
    let mut seconds = 0i64;
    let mut n = 0i64;
    for b in value.strip_prefix('P')?.bytes() {
        if b.is_ascii_digit() {
            n = n * 10 + i64::from(b - b'0');
            if n > 604800 {
                return None;
            }
            continue;
        }
        let unit = match b {
            b'W' => 604800,
            b'D' => 86400,
            b'T' => 0,
            b'H' => 3600,
            b'M' => 60,
            b'S' => 1,
            _ => return None,
        };
        seconds += unit * n;
        n = 0;
        if seconds > 604800 {
            return None;
        }
    }
    Some(seconds * SECOND)
}
fn daily_hit(rule: &HashMap<&str, &str>, date: i64, first: i64) -> bool {
    let Some(d) = system(date) else { return false };
    let Some(s) = system(first) else { return false };
    let day = (date - first) / DAY;
    let interval = rule
        .get("INTERVAL")
        .and_then(|n| n.parse::<i64>().ok())
        .unwrap_or(1)
        .max(1);
    let days = ["SU", "MO", "TU", "WE", "TH", "FR", "SA"];
    let dow = days[d.wDayOfWeek as usize];
    let weekday = rule
        .get("BYDAY")
        .is_none_or(|v| v.split(',').any(|w| w == dow));
    match rule.get("FREQ").copied() {
        Some("DAILY") => day % interval == 0 && weekday,
        Some("WEEKLY") => {
            let start = days
                .iter()
                .position(|w| Some(w) == rule.get("WKST"))
                .unwrap_or(1);
            let offset = (s.wDayOfWeek as usize + 7 - start) % 7;
            (day + offset as i64) / 7 % interval == 0
                && if rule.contains_key("BYDAY") {
                    weekday
                } else {
                    d.wDayOfWeek == s.wDayOfWeek
                }
        }
        Some(freq @ ("MONTHLY" | "YEARLY")) => {
            let yearly = freq == "YEARLY";
            let years = i64::from(d.wYear - s.wYear);
            let elapsed = if yearly {
                years
            } else {
                years * 12 + i64::from(d.wMonth) - i64::from(s.wMonth)
            };
            if elapsed % interval != 0 {
                return false;
            }
            if let Some(values) = rule.get("BYMONTH") {
                if !values.split(',').any(|n| n.parse::<u16>() == Ok(d.wMonth)) {
                    return false;
                }
            } else if yearly
                && !rule.contains_key("BYDAY")
                && !rule.contains_key("BYMONTHDAY")
                && d.wMonth != s.wMonth
            {
                return false;
            }
            let last = (28..=31)
                .rev()
                .find(|&n| ticks(&SYSTEMTIME { wDay: n, ..d }).is_some())
                .unwrap_or(28);
            let year_day = yearly && !rule.contains_key("BYMONTH") && rule.contains_key("BYDAY");
            let (index, year_len) = if year_day {
                let jan1 = ticks(&SYSTEMTIME {
                    wMonth: 1,
                    wDay: 1,
                    ..d
                })
                .unwrap_or(date);
                let leap = ticks(&SYSTEMTIME {
                    wMonth: 2,
                    wDay: 29,
                    ..d
                })
                .is_some();
                (
                    ((date - jan1) / DAY) as i32 + 1,
                    if leap { 366 } else { 365 },
                )
            } else {
                (0, 0)
            };
            let accepts = |n: u16| {
                if let Some(values) = rule.get("BYMONTHDAY")
                    && !values
                        .split(',')
                        .filter_map(|v| v.parse::<i32>().ok())
                        .any(|v| v == i32::from(n) || v == i32::from(n) - i32::from(last) - 1)
                {
                    return false;
                }
                if let Some(values) = rule.get("BYDAY") {
                    let shift = i32::from(n) - i32::from(d.wDay);
                    let name = days[(i32::from(d.wDayOfWeek) + shift).rem_euclid(7) as usize];
                    let (pos, count) = if year_day {
                        (index + shift, year_len)
                    } else {
                        (i32::from(n), i32::from(last))
                    };
                    values
                        .split(',')
                        .filter_map(|s| s.strip_suffix(name))
                        .any(|ord| {
                            ord.is_empty()
                                || ord.parse::<i32>().is_ok_and(|v| {
                                    v == (pos - 1) / 7 + 1 || v == -(count - pos) / 7 - 1
                                })
                        })
                } else {
                    rule.contains_key("BYMONTHDAY") || n == s.wDay
                }
            };
            if !accepts(d.wDay) {
                return false;
            }
            if !yearly && let Some(positions) = rule.get("BYSETPOS") {
                // Rank within the whole month, including days before the query's first day.
                let rank = (1..=d.wDay).filter(|&n| accepts(n)).count() as i32;
                let reverse = (d.wDay..=last).filter(|&n| accepts(n)).count() as i32;
                return positions
                    .split(',')
                    .filter_map(|n| n.parse::<i32>().ok())
                    .any(|p| p == rank || p == -reverse);
            }
            true
        }
        _ => day == 0,
    }
}

type Props<'a> = Vec<(&'a str, &'a str)>;
fn get<'a>(row: &Props<'a>, name: &str) -> Option<(&'a str, &'a str)> {
    row.iter().copied().find(|(k, _)| {
        k.split(';')
            .next()
            .is_some_and(|key| key.eq_ignore_ascii_case(name))
    })
}
fn value<'a>(row: &Props<'a>, name: &str) -> &'a str {
    get(row, name).map_or("", |p| p.1)
}
fn text(value: &str) -> String {
    value
        .replace("\\n", "\n")
        .replace("\\N", "\n")
        .replace("\\,", ",")
        .replace("\\;", ";")
        .replace("\\\\", "\\")
}
fn length(props: &Props<'_>, zones: &mut Zones, origin: i64) -> i64 {
    get(props, "DTEND")
        .and_then(|p| stamp(zones, p))
        .map(|end| end - origin)
        .or_else(|| duration(value(props, "DURATION")))
        .filter(|n| *n > 0)
        .unwrap_or(900 * SECOND)
        .min(7 * DAY)
}
fn relevant(head: &str) -> bool {
    let key = head.split(';').next().unwrap_or_default();
    [
        "UID",
        "STATUS",
        "DTSTART",
        "DTEND",
        "DURATION",
        "RECURRENCE-ID",
        "SUMMARY",
        "RRULE",
        "EXDATE",
        "X-GOOGLE-CONFERENCE",
        "LOCATION",
        "DESCRIPTION",
        "URL",
    ]
    .iter()
    .any(|name| key.eq_ignore_ascii_case(name))
}
/// A line's name (with its parameters) and value: split at the first ':' outside quotes.
fn split_line(line: &str) -> Option<(&str, &str)> {
    let mut quoted = false;
    let at = line.find(|c| {
        quoted ^= c == '"';
        c == ':' && !quoted
    })?;
    Some((&line[..at], &line[at + 1..]))
}
fn parse(ics: &str, now: i64) -> Vec<Event> {
    let from = now - 40 * DAY;
    let to = now + 70 * DAY;
    let mut zones = Zones::default();
    let mut edited = HashSet::new();
    let mut cancelled = HashSet::new();
    let unfolded = ics
        .replace("\r\n", "\n")
        .replace("\n ", "")
        .replace("\n\t", "");
    let mut events = Vec::new();
    let mut row = vec![];
    let mut inside = false;
    for line in unfolded.lines() {
        if line.eq_ignore_ascii_case("BEGIN:VEVENT") {
            row.clear();
            inside = true;
        } else if inside && line.eq_ignore_ascii_case("END:VEVENT") {
            let uid = value(&row, "UID");
            if let Some(rid) = get(&row, "RECURRENCE-ID").and_then(|p| stamp(&mut zones, p)) {
                edited.insert((uid, rid));
            } else if value(&row, "STATUS").eq_ignore_ascii_case("CANCELLED") && !uid.is_empty() {
                cancelled.insert(uid);
            }
            inside = false;
            // Record edits/cancellations even when the replacement is out of range.
            // Historical one-offs must never consume the retained-event budget.
            if !value(&row, "STATUS").eq_ignore_ascii_case("CANCELLED")
                && (get(&row, "RRULE").is_some()
                    || get(&row, "DTSTART")
                        .and_then(|p| stamp(&mut zones, p))
                        .is_some_and(|start| {
                            start < to && start + length(&row, &mut zones, start) > from
                        }))
                && events.len() < 8192
            {
                events.push(std::mem::take(&mut row));
            }
        } else if inside
            && let Some(pair) = split_line(line)
            && relevant(pair.0)
        {
            row.push(pair);
        }
    }
    let mut result = vec![];
    // A long series cannot starve today's one-off meetings.
    events.sort_by_key(|row| get(row, "RRULE").is_some());
    let mut budget = 200_000;
    for props in events {
        if result.len() >= 4096 || budget == 0 {
            break;
        }
        let uid = value(&props, "UID");
        if value(&props, "STATUS").eq_ignore_ascii_case("CANCELLED") || cancelled.contains(uid) {
            continue;
        }
        let Some(start) = get(&props, "DTSTART") else {
            continue;
        };
        let Some(first) = wall(start.1) else { continue }; // all-day entries aren't meetings
        let name = zone(start.0, start.1);
        let Some(origin) = zones.utc(first, name) else {
            continue;
        };
        let len = length(&props, &mut zones, origin);
        let title = text(value(&props, "SUMMARY"))
            .trim()
            .chars()
            .take(512)
            .collect::<String>();
        let title = if title.is_empty() {
            "Untitled meeting".into()
        } else {
            title
        };
        let link = ["X-GOOGLE-CONFERENCE", "LOCATION", "DESCRIPTION", "URL"]
            .iter()
            .find_map(|k| invitation(&text(value(&props, k))));
        let rule: HashMap<_, _> = value(&props, "RRULE")
            .split(';')
            .filter_map(|p| p.split_once('='))
            .collect();
        let repeating = !rule.is_empty() && get(&props, "RECURRENCE-ID").is_none();
        let count = rule.get("COUNT").and_then(|n| n.parse::<u32>().ok());
        let until = rule
            .get("UNTIL")
            .and_then(|v| {
                if v.len() == 8 {
                    zones.utc(wall(&format!("{v}T235959"))?, name)
                } else {
                    zones.utc(wall(v)?, if v.ends_with('Z') { "Z" } else { name })
                }
            })
            .unwrap_or(to);
        let mut excluded = HashSet::new();
        for (key, values) in &props {
            if key.split(';').next() == Some("EXDATE") {
                for v in values.split(',') {
                    if let Some(t) = stamp(&mut zones, (key, v)) {
                        excluded.insert(t);
                    }
                }
            }
        }
        let skip = if repeating && count.is_none() {
            ((from - len - first) / DAY - 1).max(0)
        } else {
            0
        };
        // Counted weekly/daily rules with no weekday filter have exactly
        // one candidate per period. Still count only valid local wall times.
        let step = if count.is_some() && !rule.contains_key("BYDAY") {
            let interval = rule
                .get("INTERVAL")
                .and_then(|n| n.parse::<i64>().ok())
                .unwrap_or(1)
                .clamp(1, 3650000);
            match rule.get("FREQ").copied() {
                Some("WEEKLY") => interval.saturating_mul(7 * DAY),
                Some("DAILY") => interval * DAY,
                _ => DAY,
            }
        } else {
            DAY
        };
        let mut date = first + skip * DAY;
        let mut hits = 0;
        while date <= to + DAY && date <= until + DAY && budget > 0 && result.len() < 4096 {
            budget -= 1;
            if (!repeating || daily_hit(&rule, date, first))
                && let Some(start) = zones.utc(date, name)
            {
                hits += 1;
                if count.is_some_and(|limit| hits > limit) || start > until {
                    break;
                }
                if start < to
                    && start + len > from
                    && !excluded.contains(&start)
                    && (!repeating || !edited.contains(&(uid, start)))
                {
                    result.push(Event {
                        id: identity((if uid.is_empty() { &title } else { uid }, start)),
                        title: title.clone(),
                        start,
                        end: start + len,
                        join: link.clone(),
                        reminder: false,
                    });
                }
            }
            if !repeating {
                break;
            }
            date = date.saturating_add(step);
        }
    }
    result
}
fn decode(value: &str) -> Option<String> {
    let mut decoded = Vec::new();
    let mut b = value.bytes();
    while let Some(c) = b.next() {
        decoded.push(if c == b'%' {
            let mut digit = || char::from(b.next()?).to_digit(16);
            (digit()? * 16 + digit()?) as u8
        } else {
            c
        });
    }
    String::from_utf8(decoded).ok()
}
/// The events of a stored `reminders=` value (`text~dueTicks~told|…`, V1's format).
pub fn reminders(value: &str) -> Vec<Event> {
    reminder_rows(value).into_iter().map(|r| r.1).collect()
}
/// Each stored row with the event it makes, so one can be removed by event id.
pub fn reminder_rows(value: &str) -> Vec<(String, Event)> {
    // Legacy rows have no source id. Only identical reminders need an occurrence number.
    let mut copies = HashMap::new();
    let mut zones = Zones::default();
    value
        .split('|')
        .take(1024)
        .filter_map(|row| {
            let mut f = row.rsplitn(3, '~');
            let told = f.next()? == "1";
            let due = f.next()?.parse::<i64>().ok()?;
            let title: String = decode(f.next()?)?.chars().take(512).collect();
            let start = if due == 0 || told {
                0
            } else {
                zones.utc(due.checked_sub(FROM_DOTNET)?, "")?
            };
            let key = identity((&title, due, true));
            let copy = copies.entry(key).or_insert(0u32);
            *copy += 1;
            Some((
                row.to_owned(),
                Event {
                    id: identity((key, *copy)),
                    title,
                    start,
                    end: if start == 0 { 0 } else { start + 600 * SECOND },
                    join: None,
                    reminder: true,
                },
            ))
        })
        .collect()
}
fn local_reminders() -> Vec<Event> {
    crate::settings_text()
        .trim_start_matches('\u{feff}')
        .lines()
        .find_map(|line| line.strip_prefix("reminders=").map(reminders))
        .unwrap_or_default()
}

/// Retain only event values. A successful empty snapshot immediately removes cancellations.
/// A lost connection keeps the last good in-memory snapshot for one refresh interval.
#[derive(Default)]
struct Cache(HashMap<u64, (i64, Vec<Event>)>);
impl Cache {
    fn update(
        &mut self,
        now: i64,
        urls: &[String],
        mut fetch: impl FnMut(&str, &str) -> Option<String>,
    ) -> Vec<Event> {
        self.0.retain(|id, (seen, _)| {
            now - *seen <= 330 * SECOND && urls.iter().any(|u| identity(u) == *id)
        });
        for url in urls {
            let Some(i) = url.find('/') else { continue };
            if let Some(body) = fetch(&url[..i], &url[i..])
                && body.contains("BEGIN:VCALENDAR")
                && body.contains("END:VCALENDAR")
            {
                self.0.insert(identity(url), (now, parse(&body, now)));
            }
        }
        let mut out = self
            .0
            .values()
            .flat_map(|(_, v)| v.iter().cloned())
            .collect::<Vec<_>>();
        out.sort_by_key(|e| (e.start, e.id));
        out.dedup_by_key(|e| e.id);
        out
    }
}

// Both shell threads share one reader. Each has a single replaceable
// pending snapshot, so a parked panel cannot block its sibling.
struct Listener {
    next: Mutex<Option<Arc<Vec<Event>>>>,
    wake: Box<dyn Fn() + Send + Sync>,
}
#[derive(Default)]
struct Listeners {
    last: Option<Arc<Vec<Event>>>,
    sinks: Vec<Weak<Listener>>,
}
struct Reader {
    listeners: Mutex<Listeners>,
    _stop: mpsc::Sender<()>,
}
impl Reader {
    fn subscribe(self: &Arc<Self>, wake: impl Fn() + Send + Sync + 'static) -> Feed {
        let mut state = self.listeners.lock().unwrap_or_else(|e| e.into_inner());
        let sink = Arc::new(Listener {
            next: Mutex::new(state.last.clone()),
            wake: Box::new(wake),
        });
        state.sinks.retain(|v| v.strong_count() > 0);
        state.sinks.push(Arc::downgrade(&sink));
        Feed {
            sink,
            _reader: self.clone(),
        }
    }
    fn publish(&self, items: Vec<Event>) {
        let items = Arc::new(items);
        let sinks = {
            let mut state = self.listeners.lock().unwrap_or_else(|e| e.into_inner());
            state.last = Some(items.clone());
            state
                .sinks
                .iter()
                .filter_map(Weak::upgrade)
                .collect::<Vec<_>>()
        };
        for sink in sinks {
            *sink.next.lock().unwrap_or_else(|e| e.into_inner()) = Some(items.clone());
            (sink.wake)();
        }
    }
}
pub struct Feed {
    sink: Arc<Listener>,
    _reader: Arc<Reader>,
}
impl Feed {
    pub fn try_recv(&self) -> Result<Vec<Event>, mpsc::TryRecvError> {
        self.sink
            .next
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .take()
            .map(Arc::unwrap_or_clone)
            .ok_or(mpsc::TryRecvError::Empty)
    }
}
#[test]
fn one_feed_independent_subscribers() {
    let (signal, stop) = mpsc::channel();
    let reader = Arc::new(Reader {
        listeners: Mutex::default(),
        _stop: signal,
    });
    let a = reader.subscribe(|| {});
    reader.publish(Vec::new());
    let b = reader.subscribe(|| {});
    assert!(b.try_recv().is_ok());
    reader.publish(Vec::new());
    assert!(a.try_recv().is_ok() && a.try_recv().is_err());
    drop(reader);
    drop(a);
    assert!(!stopped(&stop) && b.try_recv().is_ok());
    drop(b);
    assert!(stopped(&stop));
}
fn stopped(stop: &mpsc::Receiver<()>) -> bool {
    !matches!(stop.try_recv(), Err(mpsc::TryRecvError::Empty))
}
pub fn start(wake: impl Fn() + Send + Sync + 'static) -> Feed {
    static SHARED: Mutex<Weak<Reader>> = Mutex::new(Weak::new());
    let mut shared = SHARED.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(reader) = shared.upgrade() {
        return reader.subscribe(wake);
    }
    let (signal, stop) = mpsc::channel();
    let reader = Arc::new(Reader {
        listeners: Mutex::default(),
        _stop: signal,
    });
    let feed = reader.subscribe(wake);
    *shared = Arc::downgrade(&reader);
    let weak = shared.clone();
    crate::named("agenda", move || {
        let mut cache = Cache::default();
        while !stopped(&stop) {
            let next = Instant::now() + Duration::from_secs(300);
            let mut items = cache.update(
                crate::notifications::now(),
                &subscriptions(),
                |host, path| fetch_https(host, path, || stopped(&stop)),
            );
            if stopped(&stop) {
                break;
            }
            items.extend(local_reminders());
            items.sort_by_key(|e| e.start);
            if let Some(reader) = weak.upgrade() {
                reader.publish(items);
            } else {
                break;
            }
            if !matches!(
                stop.recv_timeout(next.saturating_duration_since(Instant::now())),
                Err(mpsc::RecvTimeoutError::Timeout)
            ) {
                break;
            }
        }
    });
    feed
}
#[cfg(test)]
mod tests {
    use super::*;
    fn at(raw: &str) -> i64 {
        wall(raw).expect("valid UTC date")
    }
    #[test]
    fn counted_weekly_history_keeps_late_meeting() {
        let mut body = String::new();
        for i in 0..60 {
            body.push_str(&format!("BEGIN:VEVENT\nUID:{i}\nDTSTART:20160104T080000Z\nRRULE:FREQ=WEEKLY;COUNT=1000\nEND:VEVENT\n"));
        }
        body.push_str(
            "BEGIN:VEVENT\nUID:last\nSUMMARY:today\nDTSTART:20260105T110000Z\nEND:VEVENT\n",
        );
        let rows = parse(&body, at("20260105T080000Z"));
        assert!(rows.iter().any(|r| r.title == "today"));
        assert_eq!(
            rows.iter()
                .filter(|e| e.start == at("20260105T080000Z"))
                .count(),
            60
        );
    }
    #[test]
    fn large_feed_and_invitation() {
        let now = at("20261217T000000Z");
        let history = "BEGIN:VEVENT\nDTSTART:20100101T100000Z\nEND:VEVENT\n".repeat(8300);
        let guests = "ATTENDEE:guest\n".repeat(350);
        let fixture = format!(
            "{history}BEGIN:VEVENT\nUID:one\nDTSTART:20261217T090000Z\n{guests}SUMMARY:Group\nLOCATION:https://example.zoom.us/j/123\nEND:VEVENT\nBEGIN:VEVENT\nUID:two\nDTSTART:20261217T100000Z\n{guests}STATUS:CANCELLED\nEND:VEVENT"
        );
        let events = parse(&fixture, now);
        assert_eq!(events.len(), 1);
        assert_eq!(events[0].title, "Group");
        assert!(events[0].join.is_some());
    }
    #[test]
    fn unknown_and_quoted_time_zones_keep_the_event() {
        let now = at("20261217T000000Z");
        for head in [
            "DTSTART;TZID=Nowhere/Special",
            "DTSTART;TZID=\"(UTC+01:00) Somewhere: North\"",
        ] {
            let body = format!("BEGIN:VEVENT\n{head}:20261218T100000\nEND:VEVENT\n");
            assert_eq!(parse(&body, now).len(), 1, "{head}");
        }
    }
    #[test]
    fn recurrence_positions() {
        let now = at("20261201T000000Z");
        let starts = |rule: &str| {
            parse(
                &format!("BEGIN:VEVENT\nDTSTART:20250101T100000Z\nRRULE:{rule}\nEND:VEVENT"),
                now,
            )
            .into_iter()
            .map(|event| event.start)
            .collect::<Vec<_>>()
        };
        assert_eq!(
            starts("FREQ=YEARLY;BYMONTH=11,12;BYDAY=4TH"),
            [at("20261126T100000Z"), at("20261224T100000Z")]
        );
        assert_eq!(starts("FREQ=YEARLY;BYDAY=-1FR"), [at("20261225T100000Z")]);
        assert_eq!(
            starts("FREQ=MONTHLY;BYDAY=MO,TU,WE,TH,FR;BYSETPOS=-1"),
            [
                at("20261030T100000Z"),
                at("20261130T100000Z"),
                at("20261231T100000Z"),
                at("20270129T100000Z")
            ]
        );
        assert_eq!(
            starts("FREQ=MONTHLY;BYMONTH=12;BYDAY=FR;BYSETPOS=1,3"),
            [at("20261204T100000Z"), at("20261218T100000Z")]
        );
    }
    #[test]
    fn shutdown_disconnects_and_blocks_fetch() {
        let (signal, stop) = mpsc::channel();
        let feed = Arc::new(Reader {
            listeners: Mutex::default(),
            _stop: signal,
        })
        .subscribe(|| {});
        assert!(!stopped(&stop));
        drop(feed);
        assert!(stopped(&stop));
        assert!(fetch_https("fixture.invalid", "/", || stopped(&stop)).is_none());
    }
    #[test]
    fn midnight_and_boundaries() {
        let now = at("20261217T235000Z");
        let rows = parse(
            "BEGIN:VEVENT\nUID:a\nDTSTART:20261218T000000Z\nDURATION:PT1H\nSUMMARY:Syn\r\n thetic\nEND:VEVENT\nBEGIN:VEVENT\nDTSTART:20300101T100000Z\nEND:VEVENT\nBEGIN:VEVENT\nDTSTART:20261217\nEND:VEVENT",
            now,
        );
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].start - now, 600 * SECOND);
        assert_eq!(rows[0].end - rows[0].start, 3600 * SECOND);
        assert_eq!(rows[0].title, "Synthetic");
        assert!(rows[0].join.is_none());
    }
    #[test]
    fn daylight_saving_and_cancellation() {
        let rows = parse(
            "BEGIN:VEVENT\nUID:demo\nDTSTART;TZID=America/New_York:20260307T090000\nRRULE:FREQ=DAILY;COUNT=4\nEXDATE;TZID=America/New_York:20260309T090000\nEND:VEVENT\nBEGIN:VEVENT\nUID:demo\nRECURRENCE-ID;TZID=America/New_York:20260310T090000\nSTATUS:CANCELLED\nEND:VEVENT",
            at("20260307T060000Z"),
        );
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].start, at("20260307T140000Z"));
        assert_eq!(rows[1].start - rows[0].start, 23 * 3600 * SECOND);
    }
    #[test]
    fn join_and_reminder_scope() {
        for link in [
            "https://teams.live.com/meet/1",
            "https://meet.google.com/abc-defg-hij",
            "https://example.zoom.us/j/1",
        ] {
            assert_eq!(invitation(link).as_deref(), Some(link));
        }
        for link in [
            "https://zoom.us.invalid/j/1",
            "https://z@evil.zoom.us/j/1",
            "http://teams.live.com/meet/1",
            "https://meet.google.com/",
            "",
        ] {
            assert!(invitation(link).is_none());
        }
        let twins = reminders("Buy%20milk~0~0|Buy%20milk~0~0");
        assert_eq!(reminders("a~0~0|b~0~0")[1].id, reminders("b~0~0")[0].id);
        assert_eq!(twins.len(), 2);
        assert_ne!(twins[0].id, twins[1].id);
        let messages = reminders("test%20task~0~0|bad~x~1");
        assert_eq!(messages.len(), 1);
        assert_eq!(messages[0].title, "test task");
        assert_eq!(messages[0].start, 0);
    }
    #[test]
    fn moved_instance_and_week_start() {
        let rows = parse(
            "BEGIN:VEVENT\nUID:demo\nDTSTART:20261214T100000Z\nRRULE:FREQ=WEEKLY;BYDAY=MO,WE;COUNT=3\nEND:VEVENT\nBEGIN:VEVENT\nUID:demo\nRECURRENCE-ID:20261216T100000Z\nDTSTART:20261216T103000Z\nEND:VEVENT",
            at("20261213T000000Z"),
        );
        let mut starts = rows.iter().map(|e| e.start).collect::<Vec<_>>();
        starts.sort_unstable();
        assert_eq!(
            starts,
            [
                at("20261214T100000Z"),
                at("20261216T103000Z"),
                at("20261221T100000Z")
            ]
        );
    }
    #[test]
    fn permission_denial_expiry_and_removal() {
        let now = at("20261217T000000Z");
        let mut cache = Cache::default();
        let urls = vec!["fixture.invalid/item".into()];
        let feed = |_: &str, _: &str| {
            Some("BEGIN:VCALENDAR\nBEGIN:VEVENT\nDTSTART:20261217T090000Z\nEND:VEVENT\nEND:VCALENDAR".to_owned())
        };
        assert!(cache.update(now, &urls, |_, _| None).is_empty());
        assert_eq!(cache.update(now, &urls, feed).len(), 1);
        assert_eq!(
            cache.update(now + 300 * SECOND, &urls, |_, _| None).len(),
            1
        );
        assert!(
            cache
                .update(now + 900 * SECOND, &urls, |_, _| None)
                .is_empty()
        );
        cache.update(now, &urls, feed);
        assert!(cache.update(now, &[], feed).is_empty());
    }
}

pub fn city_offset(name: &str, utc: i64) -> Option<i64> {
    thread_local! { static CACHE:std::cell::RefCell<Zones>=std::cell::RefCell::new(Zones::default()); }
    let zone = if name.is_empty() {
        None
    } else {
        Some(CACHE.with_borrow_mut(|cache| {
            if cache.0.len() >= 96 {
                cache.0.clear()
            }
            *cache
                .0
                .entry(name.to_owned())
                .or_insert_with(|| named_zone(name))
        })?)
    };
    let time = utc.checked_add(11_644_473_600)?.checked_mul(SECOND)?;
    let mut local = SYSTEMTIME::default();
    // SAFETY: the cached zone is copied. None requests the system time zone.
    unsafe {
        SystemTimeToTzSpecificLocalTimeEx(
            zone.as_ref().map(std::ptr::from_ref),
            &system(time)?,
            &mut local,
        )
        .ok()?;
    }
    Some((ticks(&local)? - time) / SECOND)
}
/// Fixed request, independent of any query. Use the publisher's timestamp.
pub fn daily_rates() -> Option<String> {
    use std::fmt::Write;
    let body = https_get("open.er-api.com", "/v6/latest/USD")?;
    let data: serde_json::Value = serde_json::from_str(&body).ok()?;
    if data["result"] != "success"
        || data["base_code"] != "USD"
        || data["rates"]["USD"].as_f64() != Some(1.)
    {
        return None;
    }
    let mut text = format!(
        "{}\n",
        data["time_last_update_unix"].as_i64()?.div_euclid(86400)
    );
    let rates = data["rates"].as_object()?;
    if rates.len() < 10 {
        return None;
    }
    for (code, rate) in rates {
        write!(text, "{code} {} ", rate.as_f64()?).ok()?;
    }
    Some(text)
}
#[test]
fn tokyo_clock() {
    assert_eq!(city_offset("Asia/Tokyo", 1_800_000_000), Some(32400));
}
