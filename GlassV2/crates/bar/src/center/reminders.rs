//! The reminders store (V1's `reminders=text~dueTicks~told|…` in the shared V2 settings, the
//! one the island and Notification Center read) and V1's "New reminder" text parser.
use glass_sys::agenda;
use std::{io, path::Path};

const DAY: i64 = 864_000_000_000;
const UNIX: i64 = 621_355_968_000_000_000;
const MINUTE: i64 = 600_000_000;

/// Days since 1970-01-01 of a civil date.
pub fn civil_days(year: i32, month: u32, day: u32) -> i64 {
    let y = i64::from(year) - i64::from(month <= 2);
    let era = y.div_euclid(400);
    let yoe = y.rem_euclid(400);
    let m = i64::from(month);
    let doy = (153 * ((m + 9) % 12) + 2) / 5 + i64::from(day) - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}
pub fn days(l: &Local) -> i64 {
    civil_days(l.year, l.month, l.day)
}
/// Local wall-clock time, enough for "at 5pm" and "in 20 min".
#[derive(Clone, Copy)]
pub struct Local {
    pub year: i32,
    pub month: u32,
    pub day: u32,
    pub hour: i64,
    pub minute: i64,
    second: i64,
}
impl Local {
    pub fn now() -> Self {
        let t = glass_sys::preview::time();
        Self {
            year: i32::from(t.wYear),
            month: u32::from(t.wMonth),
            day: u32::from(t.wDay),
            hour: i64::from(t.wHour),
            minute: i64::from(t.wMinute),
            second: i64::from(t.wSecond),
        }
    }
    /// .NET ticks of local midnight.
    fn midnight(self) -> i64 {
        days(&self) * DAY + UNIX
    }
    fn ticks(self) -> i64 {
        self.midnight()
            + self.hour * 60 * MINUTE
            + self.minute * MINUTE
            + self.second * (MINUTE / 60)
    }
}

/// V1's `Enc`: every byte but RFC 3986 unreserved ones, and `~`, as `%XX`.
pub fn encode(text: &str) -> String {
    let mut out = String::new();
    for b in text.bytes() {
        if b.is_ascii_alphanumeric() || b"-._".contains(&b) {
            out.push(b as char)
        } else {
            out.push_str(&format!("%{b:02X}"))
        }
    }
    out
}
fn minutes_of(unit: &str) -> Option<i64> {
    match unit.to_ascii_lowercase().as_str() {
        "m" | "min" | "mins" | "minute" | "minutes" => Some(1),
        "h" | "hr" | "hrs" | "hour" | "hours" => Some(60),
        _ => None,
    }
}
fn number(s: &str) -> Option<i64> {
    (1..=6)
        .contains(&s.len())
        .then(|| s.bytes().all(|b| b.is_ascii_digit()))
        .filter(|ok| *ok)
        .and_then(|_| s.parse().ok())
}
/// "5", "5:30", "5pm", "17:05", "5:30am" as (hour, minute, has a colon or am/pm).
fn clock(token: &str, meridiem: Option<&str>) -> Option<(i64, i64, bool)> {
    let lower = token.to_ascii_lowercase();
    let (body, suffix) = match lower.strip_suffix("am") {
        Some(b) => (b, Some("am")),
        None => match lower.strip_suffix("pm") {
            Some(b) => (b, Some("pm")),
            None => (lower.as_str(), None),
        },
    };
    let suffix = match (suffix, meridiem.map(str::to_ascii_lowercase).as_deref()) {
        (Some(s), None) => Some(s),
        (None, Some("am")) => Some("am"),
        (None, Some("pm")) => Some("pm"),
        (None, None) => None,
        _ => return None,
    };
    let (h, m, colon) = match body.split_once(':') {
        Some((h, m)) if m.len() == 2 => (h, m.parse::<i64>().ok()?, true),
        Some(_) => return None,
        None => (body, 0, false),
    };
    if !(1..=2).contains(&h.len()) || !h.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let mut h: i64 = h.parse().ok()?;
    match suffix {
        Some("pm") if h < 12 => h += 12,
        Some("am") if h == 12 => h = 0,
        _ => {}
    }
    (h < 24 && m < 60).then_some((h, m, colon || suffix.is_some()))
}
/// "… in 20 min" / "… in 20min": how many words are the text, and the minutes from now.
fn in_from_now(words: &[&str]) -> Option<(usize, i64)> {
    let n = words.len();
    let last = *words.last()?;
    let split = last.find(|c: char| !c.is_ascii_digit())?;
    let (count, unit, word) = if split > 0 {
        (Some(&last[..split]), &last[split..], n.checked_sub(2))
    } else {
        (
            words.get(n.wrapping_sub(2)).copied(),
            last,
            n.checked_sub(3),
        )
    };
    let word = word.filter(|w| *w >= 1 && words[*w].eq_ignore_ascii_case("in"))?;
    Some((word, count.and_then(number)? * minutes_of(unit)?))
}
/// "text [in N min|hours]", "text [tomorrow] [at] H[:MM][am|pm]" or "text tomorrow" as the text and
/// its due time in .NET ticks (0: no time). A time already past today means tomorrow.
pub fn parse(input: &str, now: Local) -> (String, i64) {
    let s = input.trim();
    let words: Vec<&str> = s.split_whitespace().collect();
    let n = words.len();
    let text = |end: usize| words[..end].join(" ");
    if let Some((end, minutes)) = in_from_now(&words) {
        return (text(end), now.ticks() + minutes * MINUTE);
    }
    if n >= 2 {
        // "… [tomorrow] [at] 5[:30][pm]", the time as one word or "5 pm"
        for spaced in [true, false] {
            let used = if spaced { 2 } else { 1 };
            if n < used + 1 {
                continue;
            }
            let (token, meridiem) = if spaced {
                (words[n - 2], Some(words[n - 1]))
            } else {
                (words[n - 1], None)
            };
            let Some((h, m, marked)) = clock(token, meridiem) else {
                continue;
            };
            let mut at = n - used;
            let word = at.checked_sub(1).map(|i| words[i]);
            let has_at = word.is_some_and(|w| w.eq_ignore_ascii_case("at")) && at > 1;
            if has_at {
                at -= 1;
            }
            let word = at.checked_sub(1).map(|i| words[i]);
            let tomorrow = word.is_some_and(|w| w.eq_ignore_ascii_case("tomorrow")) && at > 1;
            if tomorrow {
                at -= 1;
            }
            if at == 0 || !(has_at || marked) {
                continue;
            }
            let mut due = now.midnight() + h * 60 * MINUTE + m * MINUTE;
            if tomorrow || due <= now.ticks() {
                due += DAY;
            }
            return (text(at), due);
        }
        if words[n - 1].eq_ignore_ascii_case("tomorrow") {
            let rest = text(n - 1);
            // "call Sam at 5pm tomorrow": the clock time before "tomorrow" is tomorrow's.
            if in_from_now(&words[..n - 1]).is_none() {
                let (shorter, due) = parse(&rest, now);
                if due != 0 {
                    let of_day = (due - now.midnight()) % DAY;
                    return (shorter, now.midnight() + DAY + of_day);
                }
            }
            return (rest, now.midnight() + DAY + 9 * 60 * MINUTE);
        }
    }
    (s.to_owned(), 0)
}

/// The text after "remind me to", "remind me" or "remind"; None for anything else.
pub fn command(q: &str) -> Option<&str> {
    let q = q.trim();
    let rest = ["remind me to ", "remind me ", "remind "]
        .iter()
        .find_map(|p| {
            q.get(..p.len())
                .filter(|s| s.eq_ignore_ascii_case(p))
                .map(|_| q[p.len()..].trim())
        })?;
    // Half-typed commands save nothing.
    (!["", "me", "me to", "to"]
        .iter()
        .any(|e| rest.eq_ignore_ascii_case(e)))
    .then_some(rest)
}
/// The due time (ticks) as Spotlight shows it before Enter.
pub fn when(due: i64, now: Local, hour24: bool) -> String {
    if due == 0 {
        return "No time set".into();
    }
    let since = due - now.midnight();
    let minutes = since.rem_euclid(DAY) / MINUTE;
    let (h, m) = (minutes / 60, minutes % 60);
    let time = if hour24 {
        format!("{h:02}:{m:02}")
    } else {
        let half = if h < 12 { "AM" } else { "PM" };
        format!("{}:{m:02} {half}", (h + 11) % 12 + 1)
    };
    match since.div_euclid(DAY) {
        ..=0 => format!("Today {time}"),
        1 => format!("Tomorrow {time}"),
        days @ 2..=999 => format!("In {days} days, {time}"),
        _ => "In 999+ days".into(),
    }
}

fn load(dir: &Path) -> io::Result<(glass_core::Settings, String)> {
    let settings = glass_core::Settings::open(dir, None)?;
    let value = settings.get("reminders").unwrap_or_default().to_owned();
    Ok((settings, value))
}
/// The stored reminders as events.
pub fn list(dir: &Path) -> io::Result<Vec<agenda::Event>> {
    Ok(agenda::reminders(&load(dir)?.1))
}
/// Add a reminder (due: .NET ticks, 0 for none). Returns the new events.
pub fn add(dir: &Path, title: &str, due: i64) -> io::Result<Vec<agenda::Event>> {
    let title = title.trim();
    if title.is_empty() || title.chars().count() > 512 {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    append(dir, title, due, |settings, next| {
        settings.set_if_current("reminders", next)
    })
}
// A due notification can mark a row as told between our read and the
// compare-and-swap. Rebase an append once. Never blindly replay a removal.
fn append(
    dir: &Path,
    title: &str,
    due: i64,
    mut save: impl FnMut(&mut glass_core::Settings, &str) -> io::Result<()>,
) -> io::Result<Vec<agenda::Event>> {
    let row = format!("{}~{due}~0", encode(title));
    let mut retried = false;
    loop {
        let (mut settings, value) = load(dir)?;
        let next = if value.is_empty() {
            row.clone()
        } else {
            format!("{value}|{row}")
        };
        // The reader bounds both the title and number of entries. Never acknowledge
        // an addition that would not survive the next read.
        let items = agenda::reminders(&next);
        if items.len() != agenda::reminders(&value).len() + 1 {
            return Err(io::ErrorKind::InvalidData.into());
        }
        match save(&mut settings, &next) {
            Err(e) if !retried && e.kind() == io::ErrorKind::WouldBlock => retried = true,
            result => return result.map(|_| items),
        }
    }
}
/// Persist V1's told flag only for reminders actually presented. Preserve
/// malformed rows and the full order of otherwise identical occurrences.
pub fn acknowledge(dir: &Path, keys: &[(u64, i64)]) -> io::Result<()> {
    let (mut settings, value) = load(dir)?;
    let rows = agenda::reminder_rows(&value);
    let mut parsed = rows.iter().peekable();
    let mut next = Vec::new();
    for raw in value.split('|') {
        if let Some((_, event)) = parsed.next_if(|(row, _)| row == raw)
            && keys.contains(&(event.id, event.start))
            && let Some(prefix) = raw.strip_suffix("~0")
        {
            next.push(format!("{prefix}~1"));
        } else {
            next.push(raw.to_owned());
        }
    }
    let next = next.join("|");
    if next != value {
        settings.set_if_current("reminders", &next)?;
    }
    Ok(())
}
/// Tick one off (V1 `Drop`): it leaves the list for good. Returns the events left.
pub fn complete(dir: &Path, id: u64) -> io::Result<Vec<agenda::Event>> {
    let (mut settings, value) = load(dir)?;
    let rows = agenda::reminder_rows(&value);
    let Some(i) = rows.iter().position(|(_, e)| e.id == id) else {
        return Ok(rows.into_iter().map(|r| r.1).collect());
    };
    // A row the current reader cannot parse must survive completion of another.
    let target = &rows[i].0;
    let mut copies = rows[..i].iter().filter(|r| r.0 == *target).count();
    let mut removed = false;
    let next = value
        .split('|')
        .filter(|row| {
            if !removed && *row == target {
                if copies == 0 {
                    removed = true;
                    return false;
                }
                copies -= 1;
            }
            true
        })
        .collect::<Vec<_>>()
        .join("|");
    settings.set_if_current("reminders", &next)?;
    Ok(agenda::reminders(&next))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn completion_preserves_unreadable_rows_and_add_rejects_truncation() -> io::Result<()> {
        let dir = std::env::temp_dir().join(format!(
            "glass-raw-{}-{}",
            std::process::id(),
            Local::now().ticks()
        ));
        let (mut settings, _) = load(&dir)?;
        settings.set("reminders", "unknown|keep~0~0|done~0~0|bad~time~0")?;
        let id = list(&dir)?[1].id;
        complete(&dir, id)?;
        assert!(add(&dir, &"x".repeat(513), 0).is_err());
        assert_eq!(load(&dir)?.1, "unknown|keep~0~0|bad~time~0");
        std::fs::remove_dir_all(dir)
    }
    fn at(h: i64, m: i64) -> Local {
        Local {
            year: 2026,
            month: 12,
            day: 3,
            hour: h,
            minute: m,
            second: 0,
        }
    }
    #[test]
    fn relative_time_preserves_seconds_across_midnight() {
        let now = Local {
            second: 59,
            ..at(23, 59)
        };
        assert_eq!(parse("test in 1 min", now).1, now.ticks() + MINUTE);
        assert_eq!(parse("test at 00:01", now).1, now.midnight() + DAY + MINUTE);
    }
    #[test]
    fn a_time_before_tomorrow_is_tomorrows() {
        let now = at(20, 0);
        let day = |d: u32, h: i64, m: i64| Local { day: d, ..at(h, m) }.ticks();
        for (input, text, due) in [
            ("call Sam at 5pm tomorrow", "call Sam", day(4, 17, 0)),
            ("call Sam at 11pm tomorrow", "call Sam", day(4, 23, 0)),
            ("gym 9am tomorrow", "gym", day(4, 9, 0)),
            ("walk tomorrow", "walk", day(4, 9, 0)),
            ("walk in 5 min tomorrow", "walk in 5 min", day(4, 9, 0)),
        ] {
            assert_eq!(parse(input, now), (text.into(), due), "{input}");
        }
    }
    #[test]
    fn remind_prefixes() {
        for (q, rest) in [
            ("remind me to call Sam", Some("call Sam")),
            ("Remind Me call Sam", Some("call Sam")),
            ("  remind call Sam", Some("call Sam")),
            ("remind me", None),
            ("remind me to", None),
            ("remind me to ", None),
            ("remind to", None),
            ("remind ", None),
            ("remind", None),
            ("reminder app", None),
            ("remindé x", None),
            ("é", None),
        ] {
            assert_eq!(command(q), rest, "{q}");
        }
    }
    #[test]
    fn shown_due_times() {
        let now = at(20, 0);
        let due = |d: u32, h: i64, m: i64| Local { day: d, ..at(h, m) }.ticks();
        assert_eq!(when(0, now, false), "No time set");
        assert_eq!(when(due(3, 21, 5), now, false), "Today 9:05 PM");
        assert_eq!(when(due(4, 0, 0), now, false), "Tomorrow 12:00 AM");
        assert_eq!(when(due(4, 17, 0), now, true), "Tomorrow 17:00");
        assert_eq!(when(due(6, 14, 0), now, true), "In 3 days, 14:00");
        assert_eq!(when(due(3, 14, 0) + 5000 * DAY, now, true), "In 999+ days");
    }
    #[test]
    fn v1_parse_cases() {
        let now = at(20, 0);
        let day = |d: u32, h: i64, m: i64| Local { day: d, ..at(h, m) }.ticks();
        assert_eq!(
            parse("call mom at 5pm", now),
            ("call mom".into(), day(4, 17, 0))
        );
        assert_eq!(
            parse("stretch in 20 min", now),
            ("stretch".into(), now.ticks() + 20 * MINUTE)
        );
        assert_eq!(
            parse("stretch in 2 hours", now).1,
            now.ticks() + 120 * MINUTE
        );
        assert_eq!(parse("buy 2", now), ("buy 2".into(), 0));
        assert_eq!(parse("gym tomorrow 9am", now), ("gym".into(), day(4, 9, 0)));
        assert_eq!(
            parse("pay rent 21:30", now),
            ("pay rent".into(), day(3, 21, 30))
        );
        assert_eq!(parse("walk tomorrow", now), ("walk".into(), day(4, 9, 0)));
        assert_eq!(parse("tea at 5 pm", now), ("tea".into(), day(4, 17, 0)));
        assert_eq!(
            parse("x in 99999999999 min", now),
            ("x in 99999999999 min".into(), 0)
        );
        assert_eq!(parse("call in ٥ min", now).1, 0);
        assert_eq!(parse("  ", now), (String::new(), 0));
    }
    #[test]
    fn dotnet_ticks_match_known_date() {
        // 2026-12-03 00:00 = 639_007_... : cross-check against the unix epoch day count.
        assert_eq!(
            Local {
                year: 1970,
                month: 1,
                day: 1,
                ..at(0, 0)
            }
            .midnight(),
            UNIX
        );
        assert_eq!(at(0, 0).midnight() - UNIX, 20_790 * DAY);
    }
    #[test]
    fn concurrent_add_rebases_once_without_losing_the_other_row() -> io::Result<()> {
        let dir = std::env::temp_dir().join(format!(
            "glass-rebase-{}-{}",
            std::process::id(),
            glass_core::unix_ms()
        ));
        std::fs::create_dir(&dir)?;
        let mut attempts = 0;
        let rows = append(&dir, "second", 0, |settings, next| {
            attempts += 1;
            if attempts == 1 {
                add(&dir, "first", 0)?;
            }
            settings.set_if_current("reminders", next)
        })?;
        assert_eq!(attempts, 2);
        assert_eq!(rows.len(), 2);
        assert_eq!(list(&dir)?.len(), 2);
        let mut failed = 0;
        let result = append(&dir, "third", 0, |_, _| {
            failed += 1;
            Err(io::ErrorKind::WouldBlock.into())
        });
        assert!(result.is_err());
        assert_eq!(failed, 2);
        assert_eq!(list(&dir)?.len(), 2);
        std::fs::remove_dir_all(dir)
    }
    #[test]
    fn store_round_trip_in_a_temp_dir() {
        let dir = std::env::temp_dir().join(format!("glass-reminders-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        assert!(add(&dir, "   ", 0).is_err());
        add(&dir, "Buy milk ~2L | eggs", 0).expect("add");
        let two = add(&dir, "Call mom", 0).expect("add");
        assert_eq!(two.len(), 2);
        assert_eq!(two[0].title, "Buy milk ~2L | eggs");
        assert!(!encode("a~b|c d").contains(['~', '|', ' ']));
        // A second reader (the island, the widget after a restart) sees the same rows.
        let again = glass_core::Settings::open(&dir, None).expect("reopen");
        assert_eq!(
            agenda::reminders(again.get("reminders").unwrap_or("")).len(),
            2
        );
        let left = complete(&dir, two[0].id).expect("tick");
        assert_eq!(left.len(), 1);
        assert_eq!(left[0].title, "Call mom");
        assert_eq!(complete(&dir, 12345).expect("unknown id").len(), 1);
        assert!(complete(&dir, left[0].id).expect("last").is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
