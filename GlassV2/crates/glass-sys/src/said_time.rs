//! A day and time said in a message ("meet Friday at 6"), for its "Remind me" button. English
//! only, and pure but for the Windows time zone. The text is only read: never kept, logged or
//! written. Anything unsure gives nothing.
use crate::gcal_quick::{civil, days};
use windows::Win32::{Foundation::*, System::Time::*};

/// `days` after the day the message came, at `minute` of that day.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Said {
    pub days: u32,
    pub minute: u32,
}
/// When the message came, on this PC's clock.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
struct Moment {
    year: i32,
    month: u32,
    day: u32,
    minute: u32,
}
impl Moment {
    fn number(self) -> i64 {
        days(self.year, self.month, self.day)
    }
}
/// A message's button is only offered this far ahead: its words do not survive longer.
const AHEAD: i64 = 7;
/// Only the start of a message is read.
const READ: usize = 600;

/// The first day and time `text` names, seen from `said_at` (FILETIME ticks) when it came.
pub fn find(text: &str, said_at: i64, month_first: bool) -> Option<Said> {
    find_at(text, moment(said_at)?, month_first)
}
/// The moment `said` means for a message that came at `said_at`, in FILETIME ticks; None when
/// that is not after it.
pub fn due(said_at: i64, said: Said) -> Option<i64> {
    let (year, month, day) = civil(moment(said_at)?.number() + i64::from(said.days));
    let local = SYSTEMTIME {
        wYear: u16::try_from(year).ok()?,
        wMonth: month as u16,
        wDay: day as u16,
        wHour: (said.minute / 60) as u16,
        wMinute: (said.minute % 60) as u16,
        ..Default::default()
    };
    let (mut utc, mut file) = (SYSTEMTIME::default(), FILETIME::default());
    // SAFETY: the current time zone and stack-owned structures.
    unsafe {
        TzSpecificLocalTimeToSystemTime(None, &local, &mut utc).ok()?;
        SystemTimeToFileTime(&utc, &mut file).ok()?;
    }
    let at = i64::from(file.dwHighDateTime) << 32 | i64::from(file.dwLowDateTime);
    (at > said_at).then_some(at)
}
fn moment(at: i64) -> Option<Moment> {
    let file = FILETIME {
        dwLowDateTime: at as u32,
        dwHighDateTime: (at >> 32) as u32,
    };
    let (mut utc, mut local) = (SYSTEMTIME::default(), SYSTEMTIME::default());
    // SAFETY: as above.
    unsafe {
        FileTimeToSystemTime(&file, &mut utc).ok()?;
        SystemTimeToTzSpecificLocalTime(None, &utc, &mut local).ok()?;
    }
    Some(Moment {
        year: local.wYear.into(),
        month: local.wMonth.into(),
        day: local.wDay.into(),
        minute: u32::from(local.wHour) * 60 + u32::from(local.wMinute),
    })
}

fn find_at(text: &str, said: Moment, month_first: bool) -> Option<Said> {
    let text: String = text.chars().take(READ).collect();
    let text = text
        .to_lowercase()
        .replace("a.m.", "am")
        .replace("p.m.", "pm")
        .replace(['–', '—'], "-")
        .replace('’', "'");
    sentences(&text)
        .into_iter()
        .find_map(|s| in_sentence(s, said, month_first))
}
/// Split at ! ? ; new lines and full stops, but not after "Fri." or "Mar.".
fn sentences(text: &str) -> Vec<&str> {
    let (mut out, mut from) = (vec![], 0);
    for (i, c) in text.char_indices() {
        let next = text[i + c.len_utf8()..].chars().next();
        let stop = c == '.'
            && next.is_none_or(char::is_whitespace)
            && !text[from..i]
                .split_whitespace()
                .next_back()
                .is_some_and(|w| weekday(w).is_some() || month(w).is_some());
        if stop || matches!(c, '!' | '?' | ';' | '\n') {
            out.push(&text[from..i]);
            from = i + c.len_utf8();
        }
    }
    out.push(&text[from..]);
    out
}
/// A sentence with one of these is about the past, opening hours, a code that runs out, or a
/// day this does not work out: no button.
const NOT: [&str; 35] = [
    "not",
    "moved",
    "instead",
    "cancelled",
    "canceled",
    "rescheduled",
    "24/7",
    "yesterday",
    "ago",
    "last",
    "was",
    "were",
    "ended",
    "open",
    "opens",
    "opened",
    "opening",
    "closed",
    "closes",
    "closing",
    "hours",
    "valid",
    "expires",
    "expired",
    "until",
    "till",
    "code",
    "week",
    "weeks",
    "weekend",
    "month",
    "months",
    "year",
    "daily",
    "every",
];
/// A number before one of these counts something.
const UNITS: [&str; 36] = [
    "table", "tables", "dollar", "dollars", "usd", "euro", "euros", "eur", "pound", "pounds",
    "bucks", "percent", "%", "km", "kms", "miles", "mile", "m", "meters", "metres", "kg",
    "degrees", "people", "persons", "seats", "minutes", "mins", "min", "hrs", "days", "times",
    "gb", "mb", "mph", "points", "of",
];
#[derive(Clone, Copy)]
enum DayWord {
    In(i64),
    Tonight,
    /// Sunday 0; `true` after "next".
    Week(i64, bool),
    Date(u32, u32),
}
#[derive(Clone, Copy)]
struct Time {
    hour: u32,
    minute: u32,
    pm: Option<bool>,
    /// Written so that no am or pm has to be guessed ("noon", "07:00").
    fixed: bool,
}
fn weekday(w: &str) -> Option<i64> {
    Some(match w {
        "sunday" | "sun" => 0,
        "monday" | "mon" => 1,
        "tuesday" | "tue" | "tues" => 2,
        "wednesday" | "wed" => 3,
        "thursday" | "thu" | "thur" | "thurs" => 4,
        "friday" | "fri" => 5,
        "saturday" | "sat" => 6,
        _ => return None,
    })
}
fn month(w: &str) -> Option<u32> {
    const NAMES: [&str; 12] = [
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
    let short = |n: &str| w == &n[..3] || w == "sept" && n == "september";
    let at = NAMES.iter().position(|n| w == *n || short(n))?;
    Some(at as u32 + 1)
}
/// "14" or "14th".
fn day_number(w: &str) -> Option<u32> {
    let digits = ["st", "nd", "rd", "th"]
        .iter()
        .find_map(|e| w.strip_suffix(e))
        .unwrap_or(w);
    number(digits).filter(|n| (1..=31).contains(n))
}
/// One or two digits and nothing else.
fn number(w: &str) -> Option<u32> {
    ((1..=2).contains(&w.len()) && w.bytes().all(|b| b.is_ascii_digit()))
        .then(|| w.parse().ok())
        .flatten()
}
/// "6", "6:30", "18:00", "6pm", "6:30am".
fn clock(w: &str) -> Option<(u32, Option<u32>, Option<bool>)> {
    let (w, pm) = match (w.strip_suffix("am"), w.strip_suffix("pm")) {
        (Some(w), _) => (w, Some(false)),
        (_, Some(w)) => (w, Some(true)),
        _ => (w, None),
    };
    let (hour, minute) = match w.split_once(':') {
        Some((h, m)) => (
            number(h)?,
            Some(
                (m.len() == 2)
                    .then(|| number(m))
                    .flatten()
                    .filter(|m| *m < 60)?,
            ),
        ),
        None => (number(w)?, None),
    };
    let fits = if pm.is_some() {
        (1..=12).contains(&hour)
    } else {
        hour < 24 && (hour > 0 || minute.is_some())
    };
    fits.then_some((hour, minute, pm))
}
/// The time that starts at word `i`, if one does.
fn time_at(words: &[&str], i: usize, days: &[(usize, DayWord)]) -> Option<Time> {
    let word = words[i];
    if matches!(word, "noon" | "midday") {
        return Some(Time {
            hour: 12,
            minute: 0,
            pm: None,
            fixed: true,
        });
    }
    // "6-7pm": the start.
    let (first, end) = match word.split_once('-') {
        Some((a, b)) => (a, Some(clock(b)?)),
        None => (word, None),
    };
    let (hour, minute, mut pm) = clock(first)?;
    let after = words.get(i + 1).copied().unwrap_or_default();
    let split = match after {
        "am" => Some(false),
        "pm" => Some(true),
        _ => None,
    };
    if pm.is_none() && split.is_some() {
        if !(1..=12).contains(&hour) {
            return None;
        }
        pm = split;
    }
    if pm.is_none()
        && let Some((end_hour, _, Some(end_pm))) = end
    {
        pm = Some(end_pm ^ (hour % 12 > end_hour % 12));
    }
    if pm.is_none() {
        if UNITS.contains(&after) {
            return None;
        }
        // A bare number is a time only where the words around it say so.
        let before = i.checked_sub(1).map(|j| words[j]).unwrap_or_default();
        let led = matches!(before, "at" | "by" | "before" | "around")
            || before == "from"
                && after == "to"
                && words.get(i + 2).and_then(|w| clock(w)).is_some()
            || days.iter().any(|d| d.0 + 1 == i || d.0 == i + 1);
        if minute.is_none() && !led {
            return None;
        }
    }
    Some(Time {
        hour,
        minute: minute.unwrap_or(0),
        pm,
        fixed: pm.is_none() && (hour > 12 || hour == 0 || first.starts_with('0')),
    })
}
/// A sentence's day words, and the numbers that belong to them (those are not times).
type Days = (Vec<(usize, DayWord)>, Vec<usize>);
/// None when the sentence names a day this cannot work out.
fn day_words(words: &[&str], month_first: bool) -> Option<Days> {
    let at = |i: Option<usize>| i.and_then(|i| words.get(i)).copied().unwrap_or_default();
    let (mut out, mut used) = (vec![], vec![]);
    for (i, &w) in words.iter().enumerate() {
        let (before, after) = (at(i.checked_sub(1)), at(Some(i + 1)));
        let found = match w {
            "today" => Some(DayWord::In(0)),
            "tonight" => Some(DayWord::Tonight),
            "tomorrow" | "tmrw" | "tmr" => Some(DayWord::In(1)),
            _ => {
                if let Some(day) = weekday(w) {
                    // "sat", "sun" and "wed" are words too.
                    let word = !matches!(w, "sat" | "sun" | "wed")
                        || matches!(before, "on" | "next" | "this")
                        || after == "at"
                        || after.starts_with(|c: char| c.is_ascii_digit());
                    word.then_some(DayWord::Week(day, before == "next"))
                } else if let Some(m) = month(w) {
                    let of = if before == "of" { 2 } else { 1 };
                    let number = day_number(after).map(|d| (d, i + 1)).or_else(|| {
                        let j = i.checked_sub(of)?;
                        Some((day_number(words[j])?, j))
                    });
                    number.map(|(d, j)| {
                        used.push(j);
                        DayWord::Date(m, d)
                    })
                } else if w.contains('/') && w.starts_with(|c: char| c.is_ascii_digit()) {
                    let (a, b) = w.split_once('/')?;
                    let (a, b) = (number(a)?, number(b)?);
                    let (m, d) = if month_first { (a, b) } else { (b, a) };
                    (1..=12).contains(&m).then_some(DayWord::Date(m, d))
                } else {
                    // "on the 14th", with no month beside it.
                    let ordinal = day_number(w).is_some() && number(w).is_none();
                    let named = month(after).is_some()
                        || month(before).is_some()
                        || after == "of" && month(at(Some(i + 2))).is_some();
                    if ordinal && !named {
                        return None;
                    }
                    None
                }
            }
        };
        out.extend(found.map(|f| (i, f)));
    }
    Some((out, used))
}
fn in_sentence(sentence: &str, said: Moment, month_first: bool) -> Option<Said> {
    if ["http", "www.", "://"].iter().any(|l| sentence.contains(l)) {
        return None;
    }
    let words: Vec<&str> = sentence
        .split_whitespace()
        .map(|w| w.trim_matches(|c: char| ",.:()[]{}\"'*_…".contains(c)))
        .filter(|w| !w.is_empty())
        .collect();
    if words.iter().any(|w| NOT.contains(w)) {
        return None;
    }
    let (named, used) = day_words(&words, month_first)?;
    let (i, time) = (0..words.len())
        .filter(|i| !used.contains(i))
        .find_map(|i| Some((i, time_at(&words, i, &named)?)))?;
    // The day nearest the time, at most six words away. One further off is not guessed at.
    let day = named.iter().min_by_key(|d| d.0.abs_diff(i)).copied();
    if day.is_some_and(|d| d.0.abs_diff(i) > 7) {
        return None;
    }
    let day = day.map(|d| d.1);
    let has = |w: &str| words.contains(&w);
    let hour = match time.pm {
        Some(pm) => time.hour % 12 + if pm { 12 } else { 0 },
        None if time.fixed => time.hour,
        None if has("morning") => time.hour % 12,
        None if matches!(day, Some(DayWord::Tonight)) && !(5..12).contains(&time.hour) => {
            return None;
        }
        None if ["evening", "afternoon", "tonight", "night"]
            .iter()
            .any(|w| has(w)) =>
        {
            time.hour % 12 + 12
        }
        None if time.hour < 8 => time.hour + 12,
        None => time.hour,
    };
    let minute = hour * 60 + time.minute;
    let passed = minute <= said.minute;
    let today = said.number();
    let ahead = match day {
        None => i64::from(passed),
        Some(DayWord::In(0) | DayWord::Tonight) if passed => return None,
        Some(DayWord::Tonight) => 0,
        Some(DayWord::In(n)) => n,
        Some(DayWord::Week(w, next)) => {
            // 1 January 1970 was a Thursday.
            let diff = (w - (today + 4)).rem_euclid(7);
            if diff == 0 && (next || passed) {
                7
            } else {
                diff
            }
        }
        Some(DayWord::Date(m, d)) => {
            let on = |y| (civil(days(y, m, d)) == (y, m, d)).then(|| days(y, m, d) - today);
            match on(said.year) {
                Some(n) if n > 0 || n == 0 && !passed => n,
                _ => on(said.year + 1)?,
            }
        }
    };
    (ahead <= AHEAD).then_some(Said {
        days: u32::try_from(ahead).ok()?,
        minute,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Tuesday 5 January 2027, 10:00.
    const TUE: Moment = Moment {
        year: 2027,
        month: 1,
        day: 5,
        minute: 600,
    };
    fn read(text: &str, said: Moment) -> Option<(u32, u32, u32)> {
        find_at(text, said, false).map(|s| (s.days, s.minute / 60, s.minute % 60))
    }

    #[test]
    fn a_day_and_time_in_a_message() {
        for (text, days, hour, minute) in [
            ("meet Friday at 6", 3, 18, 0),
            ("Meet on Fri at 6pm", 3, 18, 0),
            ("Fri. at 6 then", 3, 18, 0),
            ("see you at 6", 0, 18, 0),
            ("see you at 9", 1, 9, 0),
            ("dinner at 7:30", 0, 19, 30),
            ("train leaves 18:00", 0, 18, 0),
            ("call me 6pm", 0, 18, 0),
            ("call me 6 pm", 0, 18, 0),
            ("call me at 6 p.m.", 0, 18, 0),
            ("standup 9:15am tomorrow", 1, 9, 15),
            ("lunch at noon", 0, 12, 0),
            ("lunch tomorrow at 12", 1, 12, 0),
            ("tonight at 9", 0, 21, 0),
            ("8 tomorrow works", 1, 8, 0),
            ("tmrw at 8 then?", 1, 8, 0),
            ("tomorrow morning at 7", 1, 7, 0),
            ("tomorrow evening at 8", 1, 20, 0),
            ("today at 5pm", 0, 17, 0),
            ("today by 17:00 please", 0, 17, 0),
            ("be there before 4", 0, 16, 0),
            ("around 3 on Thursday", 2, 15, 0),
            ("Tuesday at 11", 0, 11, 0),
            ("Tuesday at 9", 7, 9, 0),
            ("next Tuesday at 11", 7, 11, 0),
            ("next Friday at 6", 3, 18, 0),
            ("Sat 6pm?", 4, 18, 0),
            ("on Sunday from 6 to 8", 5, 18, 0),
            ("Saturday 6-7pm", 4, 18, 0),
            ("Saturday 11-1pm", 4, 11, 0),
            ("12 January at 6", 7, 18, 0),
            ("January 8th at 10am", 3, 10, 0),
            ("the 8th of January at 10:00", 3, 10, 0),
            ("8/1 at 14:00", 3, 14, 0),
            ("jan. 8 at 4", 3, 16, 0),
            ("Great news. Party Friday at 8pm, bring snacks", 3, 20, 0),
            ("It was fun. Again Friday at 6?", 3, 18, 0),
            ("pay 20 dollars by Friday 5pm", 3, 17, 0),
            ("meet at 07:00", 1, 7, 0),
        ] {
            assert_eq!(read(text, TUE), Some((days, hour, minute)), "{text}");
        }
    }
    #[test]
    fn nothing_from_prices_scores_codes_or_the_past() {
        for text in [
            "",
            "hello there",
            "see you Friday",
            "tomorrow then",
            "it costs 6 dollars",
            "at 6 dollars each",
            "sold at $6",
            "up at 6%",
            "up 6 percent",
            "the park is at 5 km",
            "we won 2:1",
            "final score 3-1",
            "version 2.5 is out",
            "flight BA 1725 boards soon",
            "order 4418 shipped",
            "your code is 482913",
            "code valid until 18:05",
            "offer expires Friday at 18:00",
            "yesterday at 6pm",
            "it was at 6pm",
            "the call ended at 17:00",
            "we are open at 9am",
            "opening hours 9:00-17:00",
            "shop opens 8am tomorrow",
            "join https://example.com at 6pm",
            "we met last Friday at 6",
            "today at 9am",
            "tonight at 2",
            "3 people at 2 tables each",
            "back in 6 minutes",
            "top 10 of the list",
            "at 45 we stop",
            "at 6th avenue",
            "available 24/7 at 6",
            "next week at 6",
            "every Friday at 6",
            "on the 20th at 6",
            "20 January at 6",
            "14/3/2027 at 6",
            "30 February at 6",
            "Friday we talk about the long plan for the new office and then at 6 we go",
            "I sat at the desk",
            "Moved from 3pm to 4pm",
            "Dinner tomorrow at 7 is cancelled",
        ] {
            assert_eq!(read(text, TUE), None, "{text}");
        }
    }
    #[test]
    fn seen_from_the_day_the_message_came() {
        // Friday 19:00: "Friday at 6" is a week off.
        let late = Moment {
            day: 8,
            minute: 19 * 60,
            ..TUE
        };
        assert_eq!(read("meet Friday at 6", late), Some((7, 18, 0)));
        assert_eq!(read("see you at 6", late), Some((1, 18, 0)));
        // The year's end, and a leap day.
        let eve = Moment {
            year: 2026,
            month: 12,
            day: 30,
            minute: 600,
        };
        assert_eq!(read("2 January at 6", eve), Some((3, 18, 0)));
        assert_eq!(read("tomorrow at 8am", eve), Some((1, 8, 0)));
        let leap = Moment {
            year: 2028,
            month: 2,
            day: 27,
            minute: 600,
        };
        assert_eq!(read("29 February at 6", leap), Some((2, 18, 0)));
        assert_eq!(read("29 February at 6", TUE), None);
        // Month first or day first.
        let month_first = find_at("1/8 at 6", TUE, true).map(|s| s.days);
        assert_eq!(month_first, Some(3));
        assert_eq!(read("1/8 at 6", TUE), None, "1 August is too far");
        // Only the start of a long message is read.
        let long = format!("{} at 6pm", "x ".repeat(400));
        assert_eq!(read(&long, TUE), None);
    }
    #[test]
    fn ticks_go_to_this_pcs_clock_and_back() {
        // 5 January 2027 12:00 UTC.
        let at = 116_444_736_000_000_000 + 1_799_150_400 * 10_000_000i64;
        let came = moment(at).expect("moment");
        let said = Said {
            days: 1,
            minute: 18 * 60 + 30,
        };
        let back = moment(due(at, said).expect("due")).expect("moment");
        assert_eq!(back.number(), came.number() + 1);
        assert_eq!(back.minute, said.minute);
        assert_eq!(
            due(
                at,
                Said {
                    days: 0,
                    minute: came.minute
                }
            ),
            None
        );
        assert!(find("see you tomorrow at 6", at, false).is_some());
        // Nothing here may keep or show what a message said.
        let source = include_str!("said_time.rs");
        for word in ["print", "fs::", "log::", "settings_text"] {
            let code = &source[..source.find("#[cfg(test)]").expect("tests")];
            assert!(!code.contains(word), "{word}");
        }
    }
}
