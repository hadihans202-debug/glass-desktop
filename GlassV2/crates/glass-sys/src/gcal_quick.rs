//! "lunch fri 1pm" to an event: the calendar panel's quick add, ported from Glass V1
//! (MonthMenu.cs QuickParse). Pure, in local wall time; `to_utc` is the only Windows call.
use windows::Win32::{Foundation::*, System::Time::*};

/// Local wall time: minutes since 1 January 1970.
pub type Minutes = i64;
pub(crate) const DAY: Minutes = 1440;

#[derive(Clone, PartialEq, Debug)]
pub struct Plan {
    pub title: String,
    pub start: Minutes,
    /// Exclusive; for an all-day event the midnight after its last day.
    pub end: Minutes,
    pub all_day: bool,
}

/// Days since 1 January 1970 (Howard Hinnant's algorithms, both ways).
pub fn days(y: i32, m: u32, d: u32) -> i64 {
    let y = i64::from(y) - i64::from(m <= 2);
    let era = y.div_euclid(400);
    let year = y.rem_euclid(400);
    let day = i64::from((153 * ((m + 9) % 12) + 2) / 5 + d - 1);
    era * 146_097 + year * 365 + year / 4 - year / 100 + day - 719_468
}
pub fn civil(days: i64) -> (i32, u32, u32) {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(m <= 2);
    (y as i32, m as u32, (doy - (153 * mp + 2) / 5 + 1) as u32)
}
/// Sunday 0.
fn weekday(days: i64) -> i64 {
    (days + 4).rem_euclid(7)
}
/// A real date, or None (31 February).
fn date(y: i32, m: u32, d: u32) -> Option<i64> {
    let n = days(y, m, d);
    (civil(n) == (y, m, d)).then_some(n)
}
pub(crate) fn parse_date(s: &str) -> Option<i64> {
    let b = s.as_bytes();
    if !s.is_ascii() || b.len() != 10 || b[4] != b'-' || b[7] != b'-' {
        return None;
    }
    date(
        s[..4].parse().ok()?,
        s[5..7].parse().ok().filter(|m| (1..=12).contains(m))?,
        s[8..].parse().ok()?,
    )
}
/// The local time now.
pub fn now() -> Minutes {
    let t = crate::preview::time();
    days(t.wYear.into(), t.wMonth.into(), t.wDay.into()) * DAY
        + i64::from(t.wHour) * 60
        + i64::from(t.wMinute)
}
/// Local wall time as UTC 100 ns units since 1601, with DST for that date.
pub(crate) fn to_utc(at: Minutes) -> Option<i64> {
    let (y, m, d) = civil(at.div_euclid(DAY));
    let minute = at.rem_euclid(DAY);
    let local = SYSTEMTIME {
        wYear: y.try_into().ok()?,
        wMonth: m as u16,
        wDay: d as u16,
        wHour: (minute / 60) as u16,
        wMinute: (minute % 60) as u16,
        ..Default::default()
    };
    let (mut utc, mut file) = (SYSTEMTIME::default(), FILETIME::default());
    // SAFETY: owned values, both calls are synchronous.
    unsafe {
        TzSpecificLocalTimeToSystemTimeEx(None, &local, &mut utc).ok()?;
        SystemTimeToFileTime(&utc, &mut file).ok()?;
    }
    Some((i64::from(file.dwHighDateTime) << 32) | i64::from(file.dwLowDateTime))
}

const DAYS: [&str; 7] = [
    "sunday",
    "monday",
    "tuesday",
    "wednesday",
    "thursday",
    "friday",
    "saturday",
];
const MONTHS: [&str; 12] = [
    "january",
    "february",
    "march",
    "april",
    "may",
    "june",
    "july",
    "august",
    "september",
    "october",
    "november",
    "december",
];
fn named(names: &[&str], w: &str) -> Option<usize> {
    (w.len() >= 3)
        .then(|| names.iter().position(|n| n.starts_with(w)))
        .flatten()
}
fn number(s: &str, digits: usize) -> Option<i64> {
    ((1..=digits).contains(&s.len()) && s.bytes().all(|b| b.is_ascii_digit()))
        .then(|| s.parse().ok())
        .flatten()
}
/// "25", "25th": a day of the month.
fn day_number(w: &str) -> Option<u32> {
    let bare = ["st", "nd", "rd", "th"]
        .iter()
        .find_map(|s| w.strip_suffix(s))
        .unwrap_or(w);
    number(bare, 2)
        .filter(|n| (1..=31).contains(n))
        .map(|n| n as u32)
}
/// "20min", "2h": a length in minutes.
fn length(w: &str) -> Option<i64> {
    let at = w.find(|c: char| !c.is_ascii_digit())?;
    let n = number(&w[..at], 3).filter(|n| *n > 0)?;
    match &w[at..] {
        "m" | "min" | "mins" => Some(n),
        "h" | "hr" | "hrs" => Some(n * 60),
        _ => None,
    }
}
/// "3", "3:30", "3pm": hour, minute, 'a' / 'p' (its own or `half`), and whether it says more
/// than a bare number.
fn clock(s: &str, half: Option<u8>) -> Option<(i64, Option<u8>, bool)> {
    let (digits, own) = ["am", "pm", "a", "p"]
        .iter()
        .find_map(|e| Some((s.strip_suffix(e)?, Some(e.as_bytes()[0]))))
        .unwrap_or((s, None));
    let (h, m) = digits.split_once(':').unwrap_or((digits, "00"));
    if m.len() != 2 {
        return None;
    }
    let (h, m) = (number(h, 2)?, number(m, 2).filter(|m| *m < 60)?);
    let h = match own.or(half) {
        Some(ap) if (1..=12).contains(&h) => h % 12 + if ap == b'p' { 12 } else { 0 },
        None if h < 24 => h,
        _ => return None,
    };
    Some((h * 60 + m, own, own.is_some() || digits.contains(':')))
}
/// "3pm", "15:00", "3-4pm", "11pm-1am": minutes after midnight and the length (1 hour unless
/// an end is given).
fn time(s: &str) -> Option<(i64, i64)> {
    let parts: Vec<_> = s.split(['-', '\u{2013}']).collect();
    match parts[..] {
        [a] => clock(a, None).filter(|c| c.2).map(|c| (c.0, 60)),
        [a, b] => {
            let (end, half, _) = clock(b, None)?;
            // "3-4pm": the start takes the end's pm, but "11-1pm" is 11 am to 1 pm.
            let mut start = clock(a, half)?.0;
            if half == Some(b'p') && start > end {
                start = clock(a, Some(b'a'))?.0;
            }
            let end = if end <= start { end + DAY } else { end };
            Some((start, end - start))
        }
        _ => None,
    }
}

/// Plain words to an event. `base`: the day picked in the calendar (a time with no day goes
/// there; with today picked, today or tomorrow, whichever is still ahead). No day and no time:
/// all day. A bare hour after a day or "at": 1-6 is pm, 7-11 am unless dinner or evening is
/// said (the preview shows it). None: no title left.
pub fn parse(text: &str, now: Minutes, base: i64) -> Option<Plan> {
    let words: Vec<&str> = text.split_whitespace().collect();
    let low: Vec<String> = words
        .iter()
        .map(|w| w.trim_matches([',', '.', ';']).to_lowercase())
        .collect();
    let n = words.len();
    let today = now.div_euclid(DAY);
    let mut used = vec![false; n];
    let (mut day, mut soon) = (None, None);
    // Today's weekday named plainly ("fri" on a Friday): today if its time is still ahead.
    let mut this_weekday = false;
    for i in 0..n {
        if used[i] {
            continue;
        }
        let w = low[i].as_str();
        let next = i > 0 && low[i - 1] == "next";
        if w == "today" {
            day = Some(today);
        } else if matches!(w, "tomorrow" | "tmrw" | "tmr") {
            day = Some(today + 1);
        } else if let Some(want) = named(&DAYS, w) {
            let ahead = (want as i64 - weekday(today)).rem_euclid(7);
            let mut d = today + if ahead == 0 { 7 } else { ahead };
            this_weekday = ahead == 0 && !next;
            if next {
                used[i - 1] = true;
                // ("next": not one still in this Monday to Sunday week)
                if d < today + 7 - (weekday(today) + 6) % 7 {
                    d += 7;
                }
            }
            day = Some(d);
        } else if w == "in"
            && i + 2 < n
            && let Some(num) = number(&low[i + 1], 3).filter(|n| *n > 0)
        {
            let unit = low[i + 2].as_str();
            if unit.starts_with("day") {
                day = Some(today + num);
            } else if unit.starts_with("week") {
                day = Some(today + 7 * num);
            } else if unit.starts_with("hour") || matches!(unit, "hr" | "hrs") {
                soon = Some(now + 60 * num);
            } else if unit.starts_with("min") {
                soon = Some(now + num);
            } else {
                continue;
            }
            (used[i + 1], used[i + 2]) = (true, true);
        } else if let Some(month) = named(&MONTHS, w)
            && let Some((at, d)) = [i + 1, i.wrapping_sub(1)]
                .into_iter()
                .filter(|&k| k < n && !used[k])
                .find_map(|k| Some((k, day_number(&low[k])?)))
        {
            let (year, month) = (civil(today).0, month as u32 + 1);
            let Some(found) = (year..=year + 1)
                .filter_map(|y| date(y, month, d))
                .find(|x| *x >= today)
            else {
                continue;
            };
            day = Some(found);
            used[at] = true;
        } else if soon.is_none()
            && let Some(m) = length(w)
        {
            soon = Some(now + m);
        } else if let Some(d) = parse_date(w) {
            day = Some(d);
        } else {
            continue;
        }
        used[i] = true;
    }
    let evening = low.iter().any(|w| {
        matches!(
            &w[..],
            "dinner" | "supper" | "evening" | "tonight" | "night"
        )
    });
    let mut at = None;
    for i in 0..n {
        if used[i] {
            continue;
        }
        let w = low[i].as_str();
        let after = i > 0
            && (matches!(&low[i - 1][..], "at" | "@")
                || used[i - 1] && (day.is_some() || soon.is_some()));
        at = if w == "noon" {
            Some((720, 60))
        } else if let Some(t) = time(w) {
            Some(t)
        } else {
            // 7-11 stay am unless evening is said; 12 is noon, 13-23 are 24-hour.
            number(w, 2).filter(|h| after && *h < 24).map(|h| {
                let pm = (1..=6).contains(&h) || evening && (7..=11).contains(&h);
                ((h + if pm { 12 } else { 0 }) * 60, 60)
            })
        };
        if at.is_some() {
            used[i] = true;
            break;
        }
    }
    if let Some((m, _)) = at
        && this_weekday
        && day == Some(today + 7)
        && today * DAY + m > now
    {
        day = Some(today);
    }
    // "at", "on" or "@" right before a day or a time belongs to it.
    for i in 1..n {
        if used[i] && matches!(&low[i - 1][..], "at" | "on" | "@") {
            used[i - 1] = true;
        }
    }
    let title = (0..n)
        .filter(|&i| !used[i])
        .map(|i| words[i])
        .collect::<Vec<_>>()
        .join(" ");
    let mut letters = title.chars();
    let title = letters.next()?.to_uppercase().collect::<String>() + letters.as_str();
    let plan = |start, end, all_day| Plan {
        title,
        start,
        end,
        all_day,
    };
    if let Some(start) = soon {
        return Some(plan(start, start + 60, false));
    }
    let Some((minute, long)) = at else {
        let start = day.unwrap_or(base) * DAY;
        return Some(plan(start, start + DAY, true));
    };
    let day = day.unwrap_or(if base != today {
        base
    } else {
        // (7am said at 10am: tomorrow's)
        today + i64::from(today * DAY + minute <= now)
    });
    let start = day * DAY + minute;
    Some(plan(start, start + long, false))
}

/// What was understood, shown before it is saved.
pub fn preview(plan: &Plan) -> String {
    let day = plan.start.div_euclid(DAY);
    let (_, m, d) = civil(day);
    let cut = |name: &str| name[..1].to_uppercase() + &name[1..3];
    let clock = |at: Minutes| {
        let at = at.rem_euclid(DAY);
        format!("{:02}:{:02}", at / 60, at % 60)
    };
    let when = if plan.all_day {
        "all day".into()
    } else {
        format!("{} \u{2013} {}", clock(plan.start), clock(plan.end))
    };
    format!(
        "{} \u{b7} {} {d} {} \u{b7} {when}",
        plan.title,
        cut(DAYS[weekday(day) as usize]),
        cut(MONTHS[m as usize - 1]),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dates_go_both_ways() {
        assert_eq!(
            (days(1970, 1, 1), days(2000, 3, 1), days(2026, 12, 25)),
            (0, 11_017, 20_812)
        );
        for d in (-200_000..200_000).step_by(37) {
            let (y, m, n) = civil(d);
            assert_eq!(days(y, m, n), d);
        }
        assert_eq!(weekday(days(2026, 12, 25)), 5, "a Friday");
        for bad in ["2026-02-30", "2026-13-01", "2026-1-01", "26-12-2025", "é"] {
            assert_eq!(parse_date(bad), None, "{bad}");
        }
    }
    /// V1's own table (MonthMenu.cs Check), said on Saturday 12 December 2026 at 10:00.
    #[test]
    fn plain_words_become_the_event_v1_made() {
        let at = |d: u32, h: i64, m: i64| days(2026, 12, d) * DAY + h * 60 + m;
        let now = at(12, 10, 0);
        let today = days(2026, 12, 12);
        for (text, title, start, end, all_day) in [
            (
                "lunch fri 1pm",
                "Lunch",
                at(18, 13, 0),
                at(18, 14, 0),
                false,
            ),
            (
                "call mom tomorrow 6",
                "Call mom",
                at(13, 18, 0),
                at(13, 19, 0),
                false,
            ),
            (
                "dentist 25 dec",
                "Dentist",
                at(25, 0, 0),
                at(26, 0, 0),
                true,
            ),
            (
                "standup next mon 9:30am",
                "Standup",
                at(14, 9, 30),
                at(14, 10, 30),
                false,
            ),
            (
                "meeting in 2 days 3pm",
                "Meeting",
                at(14, 15, 0),
                at(14, 16, 0),
                false,
            ),
            ("gym 7am", "Gym", at(13, 7, 0), at(13, 8, 0), false),
            (
                "party dec 31 8pm",
                "Party",
                at(31, 20, 0),
                at(31, 21, 0),
                false,
            ),
            (
                "movie sat 3-5pm",
                "Movie",
                at(12, 15, 0),
                at(12, 17, 0),
                false,
            ),
            ("plan", "Plan", at(12, 0, 0), at(13, 0, 0), true),
            (
                "lunch with sam friday 12:30",
                "Lunch with sam",
                at(18, 12, 30),
                at(18, 13, 30),
                false,
            ),
            (
                "ping sam in 20 min",
                "Ping sam",
                at(12, 10, 20),
                at(12, 11, 20),
                false,
            ),
            (
                "dinner tomorrow 8",
                "Dinner",
                at(13, 20, 0),
                at(13, 21, 0),
                false,
            ),
            (
                "brunch 11-1pm",
                "Brunch",
                at(12, 11, 0),
                at(12, 13, 0),
                false,
            ),
            (
                "night shift 11pm-1am",
                "Night shift",
                at(12, 23, 0),
                at(13, 1, 0),
                false,
            ),
            ("trip 2026-12-20", "Trip", at(20, 0, 0), at(21, 0, 0), true),
            (
                "tea on friday at noon",
                "Tea",
                at(18, 12, 0),
                at(18, 13, 0),
                false,
            ),
        ] {
            let want = Plan {
                title: title.into(),
                start,
                end,
                all_day,
            };
            assert_eq!(parse(text, now, today), Some(want), "{text}");
        }
        // Another day picked: a time with no day goes there.
        let picked = parse("plan 2pm", now, days(2026, 12, 20)).expect("plan");
        assert_eq!(picked.start, at(20, 14, 0));
        // A day already gone this year is next year's.
        let gone = parse("trip 3 jan", now, today).expect("trip");
        assert_eq!(civil(gone.start / DAY), (2027, 1, 3));
        for none in ["", "   ", "tomorrow 3pm"] {
            assert_eq!(parse(none, now, today), None, "{none:?}");
        }
        assert_eq!(
            preview(&parse("lunch fri 1pm", now, today).expect("lunch")),
            "Lunch \u{b7} Fri 18 Dec \u{b7} 13:00 \u{2013} 14:00"
        );
    }
    #[test]
    fn local_time_and_utc_agree() {
        let at = days(2026, 7, 4) * DAY + 9 * 60 + 30;
        let utc = to_utc(at).expect("a real time");
        assert_eq!(crate::widget_data::local_date(utc), Some((2026, 7, 4)));
        assert_eq!(crate::widget_data::local_time(utc), "09:30");
    }
}
