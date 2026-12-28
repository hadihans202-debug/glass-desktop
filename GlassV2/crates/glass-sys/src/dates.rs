//! Spotlight's date questions, in English: "days until 14 March", "3 weeks from today", "45 days
//! ago", "what day is 2 June". Pure; the caller says which day today is. Whatever is not wholly
//! such a question gets no answer, so a number, a sum or a file name is never taken for one.
use crate::gcal_quick::{civil, days};

/// Days since 1 January 1970.
type Day = i64;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Dated {
    /// The number that leads the answer, if it is one ("79" of "79 days").
    pub count: Option<i64>,
    /// The words after the number, or the whole date.
    pub head: String,
    pub tail: String,
}
impl Dated {
    /// The big words of the answer.
    pub fn big(&self) -> String {
        match self.count {
            Some(n) => format!("{} {}", grouped(n), self.head),
            None => self.head.clone(),
        }
    }
    /// What Enter copies.
    pub fn text(&self) -> String {
        match self.count {
            Some(_) => format!("{} · {}", self.big(), self.tail),
            None => self.head.clone(),
        }
    }
}
/// "1,090".
pub fn grouped(n: i64) -> String {
    let digits = n.unsigned_abs().to_string();
    let mut out = String::new();
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    out
}
/// Today by the clock of this PC.
pub fn today() -> Day {
    crate::gcal_quick::now().div_euclid(crate::gcal_quick::DAY)
}
/// Whether Windows' region writes the month first (3/4 is 4 March there).
pub fn month_first() -> bool {
    use windows::Win32::Globalization::{GetLocaleInfoEx, LOCALE_SSHORTDATE};
    let mut buf = [0u16; 80];
    // SAFETY: null selects the current user's locale, the slice supplies its capacity.
    let n = unsafe {
        GetLocaleInfoEx(
            windows::core::PCWSTR::null(),
            LOCALE_SSHORTDATE,
            Some(&mut buf),
        )
    };
    let picture = String::from_utf16_lossy(&buf[..n.clamp(0, 80) as usize]);
    picture.find('M') < picture.find('d')
}

const MONTHS: [&str; 12] = [
    "January",
    "February",
    "March",
    "April",
    "May",
    "June",
    "July",
    "August",
    "September",
    "October",
    "November",
    "December",
];
const WEEKDAYS: [&str; 7] = [
    "Sunday",
    "Monday",
    "Tuesday",
    "Wednesday",
    "Thursday",
    "Friday",
    "Saturday",
];
const NAMED: [(&str, u32, u32); 17] = [
    ("christmas", 12, 25),
    ("christmas day", 12, 25),
    ("xmas", 12, 25),
    ("christmas eve", 12, 24),
    ("boxing day", 12, 26),
    ("new year", 1, 1),
    ("new years", 1, 1),
    ("new year's", 1, 1),
    ("new year's day", 1, 1),
    ("new years day", 1, 1),
    ("new year's eve", 12, 31),
    ("new years eve", 12, 31),
    ("valentines", 2, 14),
    ("valentines day", 2, 14),
    ("valentine's day", 2, 14),
    ("halloween", 10, 31),
    ("leap day", 2, 29),
];
const YEARS: std::ops::RangeInclusive<i32> = 1600..=9999;

#[derive(Clone, Copy, PartialEq)]
enum Unit {
    Day,
    Week,
    Month,
    Year,
}
fn unit(word: &str) -> Option<Unit> {
    Some(match word {
        "day" | "days" => Unit::Day,
        "week" | "weeks" => Unit::Week,
        "month" | "months" => Unit::Month,
        "year" | "years" => Unit::Year,
        _ => return None,
    })
}
/// Which of the days without a year is meant.
#[derive(Clone, Copy, PartialEq)]
enum Side {
    Next,
    Last,
}
#[derive(Clone, Copy)]
struct Asked {
    today: Day,
    month_first: bool,
}

fn date(y: i32, m: u32, d: u32) -> Option<Day> {
    if !YEARS.contains(&y) || !(1..=12).contains(&m) || !(1..=31).contains(&d) {
        return None;
    }
    let n = days(y, m, d);
    (civil(n) == (y, m, d)).then_some(n)
}
/// `n` months on; the 31st becomes the last day of a shorter month.
fn add_months(from: Day, n: i64) -> Option<Day> {
    let (y, m, d) = civil(from);
    let all = i64::from(y) * 12 + i64::from(m) - 1 + n;
    let (y, m) = (
        i32::try_from(all.div_euclid(12)).ok()?,
        all.rem_euclid(12) as u32 + 1,
    );
    (28..=d.max(28))
        .rev()
        .find_map(|last| date(y, m, d.min(last)))
}
fn shift(from: Day, n: i64, unit: Unit) -> Option<Day> {
    let to = match unit {
        Unit::Day => from + n,
        Unit::Week => from + n * 7,
        Unit::Month => add_months(from, n)?,
        Unit::Year => add_months(from, n * 12)?,
    };
    YEARS.contains(&civil(to).0).then_some(to)
}
fn weekday(day: Day) -> usize {
    (day + 4).rem_euclid(7) as usize
}
fn written(day: Day, year: bool) -> String {
    let (y, m, d) = civil(day);
    let text = format!("{} {d} {}", WEEKDAYS[weekday(day)], MONTHS[m as usize - 1]);
    if year { format!("{text} {y}") } else { text }
}
fn plural(n: i64, one: &str) -> String {
    if n == 1 {
        one.into()
    } else {
        format!("{one}s")
    }
}
/// From one day to a later one: the number, and the words after it ("weeks 3 days").
fn span(from: Day, to: Day, unit: Unit) -> (i64, String) {
    let months = || {
        let ((y, m, _), (y2, m2, _)) = (civil(from), civil(to));
        let n = i64::from(y2 - y) * 12 + i64::from(m2) - i64::from(m);
        n - i64::from(add_months(from, n).is_none_or(|d| d > to))
    };
    let (n, one, rest) = match unit {
        Unit::Day => (to - from, "day", 0),
        Unit::Week => ((to - from) / 7, "week", (to - from) % 7),
        Unit::Month => {
            let n = months();
            (n, "month", to - add_months(from, n).unwrap_or(to))
        }
        Unit::Year => {
            let n = months() / 12;
            (n, "year", to - add_months(from, n * 12).unwrap_or(to))
        }
    };
    if n == 0 {
        // "0 weeks 3 days" is 3 days.
        return (to - from, plural(to - from, "day"));
    }
    let mut words = plural(n, one);
    if rest > 0 {
        words += &format!(" {rest} {}", plural(rest, "day"));
    }
    (n, words)
}
fn number(word: &str) -> Option<i64> {
    const WORDS: [&str; 12] = [
        "one", "two", "three", "four", "five", "six", "seven", "eight", "nine", "ten", "eleven",
        "twelve",
    ];
    if matches!(word, "a" | "an") {
        return Some(1);
    }
    if let Some(i) = WORDS.iter().position(|w| *w == word) {
        return Some(i as i64 + 1);
    }
    digits(word, 5).map(i64::from)
}
/// Only digits, at most `most` of them.
fn digits(word: &str, most: usize) -> Option<u32> {
    (!word.is_empty() && word.len() <= most && word.bytes().all(|b| b.is_ascii_digit()))
        .then(|| word.parse().ok())
        .flatten()
}
fn month(word: &str) -> Option<u32> {
    let whole = |m: &str| m.eq_ignore_ascii_case(word);
    let short = |m: &str| word.len() == 3 && m[..3].eq_ignore_ascii_case(word);
    MONTHS
        .iter()
        .position(|m| whole(m) || short(m) || word == "sept" && *m == "September")
        .map(|i| i as u32 + 1)
}
/// "14", "14th".
fn day_of_month(word: &str) -> Option<u32> {
    let bare = ["st", "nd", "rd", "th"]
        .iter()
        .find_map(|end| word.strip_suffix(end));
    digits(bare.unwrap_or(word), 2).filter(|d| (1..=31).contains(d))
}
fn year(word: &str) -> Option<i32> {
    (word.len() == 4)
        .then(|| digits(word, 4))?
        .map(|y| y as i32)
}
impl Asked {
    /// The next or last such day, today included; 29 February waits for its leap year.
    fn near(self, m: u32, d: u32, side: Side) -> Option<Day> {
        let y = civil(self.today).0;
        (0..=8).find_map(|n| match side {
            Side::Next => date(y + n, m, d).filter(|day| *day >= self.today),
            Side::Last => date(y - n, m, d).filter(|day| *day <= self.today),
        })
    }
    /// The day these words name, and whether they name its year too.
    fn day(self, words: &[&str], side: Side) -> Option<(Day, bool)> {
        let words = match words {
            ["the", rest @ ..] => rest,
            _ => words,
        };
        let whole = words.join(" ");
        match whole.as_str() {
            "today" | "now" => return Some((self.today, false)),
            "tomorrow" => return Some((self.today + 1, false)),
            "yesterday" => return Some((self.today - 1, false)),
            _ => {}
        }
        if let Some((_, m, d)) = NAMED.iter().find(|n| n.0 == whole) {
            return Some((self.near(*m, *d, side)?, false));
        }
        // "christmas 2027"
        if let [name @ .., y] = words
            && let Some(y) = year(y)
            && let Some((_, m, d)) = NAMED.iter().find(|n| n.0 == name.join(" "))
        {
            return Some((date(y, *m, *d)?, true));
        }
        if let [word] = words {
            if let Some(i) = (WEEKDAYS.iter()).position(|w| w.eq_ignore_ascii_case(word)) {
                // The next Friday is never today.
                let ahead = (i + 7 - weekday(self.today)) % 7;
                let ahead = if ahead == 0 { 7 } else { ahead as i64 };
                let back = if ahead == 7 { 7 } else { 7 - ahead };
                return Some(match side {
                    Side::Next => (self.today + ahead, false),
                    Side::Last => (self.today - back, false),
                });
            }
            return self.short(word, side);
        }
        let (d, m, rest) = match words {
            [d, "of", m, rest @ ..] | [d, m, rest @ ..] if day_of_month(d).is_some() => {
                (day_of_month(d)?, month(m)?, rest)
            }
            [m, d, rest @ ..] => (day_of_month(d)?, month(m)?, rest),
            _ => return None,
        };
        match rest {
            [] => Some((self.near(m, d, side)?, false)),
            [y] => Some((date(year(y)?, m, d)?, true)),
            _ => None,
        }
    }
    /// "2027-03-14", "14/3", "14.3.2027": two numbers in the region's order.
    fn short(self, word: &str, side: Side) -> Option<(Day, bool)> {
        let sign = ['/', '.', '-'].into_iter().find(|c| word.contains(*c))?;
        let parts: Vec<&str> = word.split(sign).collect();
        if let [y, m, d] = parts[..]
            && sign != '.'
            && let Some(y) = year(y)
        {
            return Some((date(y, digits(m, 2)?, digits(d, 2)?)?, true));
        }
        let order = |a: &str, b: &str| -> Option<(u32, u32)> {
            let (a, b) = (digits(a, 2)?, digits(b, 2)?);
            Some(if self.month_first { (a, b) } else { (b, a) })
        };
        match parts[..] {
            [a, b] => {
                let (m, d) = order(a, b)?;
                Some((self.near(m, d, side)?, false))
            }
            [a, b, y] => {
                let (m, d) = order(a, b)?;
                let y = match y.len() {
                    2 => 2000 + digits(y, 2)? as i32,
                    _ => year(y)?,
                };
                Some((date(y, m, d)?, true))
            }
            _ => None,
        }
    }
    /// "79 days · Sunday 14 March".
    fn count(self, unit: Unit, to: Day, with_year: bool, since: bool) -> Dated {
        let (n, mut head) = span(self.today.min(to), self.today.max(to), unit);
        // A year that was typed can turn the question round.
        match (since, to < self.today) {
            (false, true) => head += " ago",
            (true, false) if to > self.today => head += " to go",
            _ => {}
        }
        let far = (to - self.today).abs() > 366;
        Dated {
            count: Some(n),
            head,
            tail: written(to, with_year || far),
        }
    }
    /// "Friday 15 January 2027", "in 21 days".
    fn that_day(self, day: Day) -> Dated {
        let away = day - self.today;
        let n = grouped(away);
        Dated {
            count: None,
            head: written(day, true),
            tail: match away {
                0 => "Today".into(),
                1 => "Tomorrow".into(),
                -1 => "Yesterday".into(),
                2.. => format!("In {n} days"),
                _ => format!("{n} days ago"),
            },
        }
    }
    fn answer(self, words: &[&str]) -> Option<Dated> {
        // "what day is ..."
        let what: [(&[&str], Side); 13] = [
            (&["what", "day", "is", "it", "on"], Side::Next),
            (&["what", "day", "is"], Side::Next),
            (&["what", "day", "of", "the", "week", "is"], Side::Next),
            (&["what", "weekday", "is"], Side::Next),
            (&["which", "day", "is"], Side::Next),
            (&["which", "weekday", "is"], Side::Next),
            (&["what", "date", "is"], Side::Next),
            (&["when", "is"], Side::Next),
            (&["what", "day", "was"], Side::Last),
            (&["what", "day", "of", "the", "week", "was"], Side::Last),
            (&["what", "weekday", "was"], Side::Last),
            (&["what", "date", "was"], Side::Last),
            (&["when", "was"], Side::Last),
        ];
        if matches!(
            words,
            ["what", "day", "is", "it"]
                | ["what", "day", "is", "it" | "today", "today"]
                | ["what", "day", "is", "today"]
        ) {
            return Some(self.that_day(self.today));
        }
        for (ask, side) in what {
            if let Some(rest) = words.strip_prefix(ask) {
                let day = (self.day(rest, side).map(|d| d.0)).or_else(|| self.moved(rest));
                if day.is_some() {
                    return day.map(|day| self.that_day(day));
                }
            }
        }
        if let Some(day) = self.moved(words) {
            return Some(self.that_day(day));
        }
        let (kind, rest) = match words {
            ["how", "many", u, rest @ ..] => (unit(u)?, rest),
            ["how", "long", rest @ ..] => (Unit::Day, rest),
            [u, rest @ ..] => (unit(u)?, rest),
            [] => return None,
        };
        // "are left until", "is it until"
        let filler = |w: &&&str| matches!(**w, "left" | "are" | "is" | "it" | "there");
        let rest = &rest[rest.iter().take_while(filler).count()..];
        match rest {
            ["until" | "till" | "til" | "to", when @ ..] => {
                let (day, year) = self.day(when, Side::Next)?;
                Some(self.count(kind, day, year, false))
            }
            ["since", when @ ..] => {
                let (day, year) = self.day(when, Side::Last)?;
                Some(self.count(kind, day, year, true))
            }
            _ => None,
        }
    }
    /// "3 weeks from today", "45 days ago", "2 days before christmas".
    fn moved(self, words: &[&str]) -> Option<Day> {
        let [n, u, how, when @ ..] = words else {
            return None;
        };
        let (n, u) = (number(n)?, unit(u)?);
        match (*how, when) {
            ("ago", []) => shift(self.today, -n, u),
            ("from" | "after", [_, ..]) => shift(self.day(when, Side::Next)?.0, n, u),
            ("before", [_, ..]) => shift(self.day(when, Side::Next)?.0, -n, u),
            _ => None,
        }
    }
}
/// The answer to a date question asked on `today`; None for any other text.
pub fn answer(query: &str, today: Day, month_first: bool) -> Option<Dated> {
    if query.len() > 80 {
        return None;
    }
    let q = query.trim().to_lowercase().replace('\u{2019}', "'");
    // (a comma only parts words: "March 14, 2027")
    let q = q.trim_end_matches('?').replace(", ", " ");
    let words: Vec<&str> = q.split_whitespace().collect();
    Asked { today, month_first }.answer(&words)
}

#[cfg(test)]
mod tests {
    use super::*;
    /// Friday 25 December 2026.
    fn on(q: &str) -> Option<String> {
        at(q, 2026, 12, 25)
    }
    fn at(q: &str, y: i32, m: u32, d: u32) -> Option<String> {
        answer(q, days(y, m, d), false).map(|a| match a.count {
            Some(_) => a.text(),
            None => format!("{} | {}", a.head, a.tail),
        })
    }
    fn table(rows: &[(&str, &str)]) {
        for (q, want) in rows {
            assert_eq!(on(q).as_deref(), Some(*want), "{q}");
        }
    }
    #[test]
    fn how_long_until_and_since() {
        table(&[
            ("days until 14 March", "79 days · Sunday 14 March"),
            ("Days Until March 14th?", "79 days · Sunday 14 March"),
            ("days until the 14th of march", "79 days · Sunday 14 March"),
            ("how many days until 14 mar", "79 days · Sunday 14 March"),
            ("how long until 14 march", "79 days · Sunday 14 March"),
            ("days left until 14 march", "79 days · Sunday 14 March"),
            ("days to 14 march", "79 days · Sunday 14 March"),
            (
                "days until March 14, 2027",
                "79 days · Sunday 14 March 2027",
            ),
            ("days until 14/3", "79 days · Sunday 14 March"),
            ("days until 2027-03-14", "79 days · Sunday 14 March 2027"),
            ("days until 14.3.27", "79 days · Sunday 14 March 2027"),
            ("days until tomorrow", "1 day · Saturday 26 December"),
            ("days until today", "0 days · Friday 25 December"),
            ("days until friday", "7 days · Friday 1 January"),
            ("days since friday", "7 days · Friday 18 December"),
            ("days since monday", "4 days · Monday 21 December"),
            ("days until monday", "3 days · Monday 28 December"),
            ("weeks until 14 march", "11 weeks 2 days · Sunday 14 March"),
            ("weeks until 27 december", "2 days · Sunday 27 December"),
            (
                "months until 14 march",
                "2 months 17 days · Sunday 14 March",
            ),
            (
                "days since 1 Jan 2024",
                "1,089 days · Monday 1 January 2024",
            ),
            (
                "years since 1 jan 2024",
                "2 years 358 days · Monday 1 January 2024",
            ),
            // A typed year can turn the question round.
            (
                "days until 24 dec 2026",
                "1 day ago · Thursday 24 December 2026",
            ),
            (
                "days since 27 dec 2026",
                "2 days to go · Sunday 27 December 2026",
            ),
        ]);
    }
    #[test]
    fn a_day_without_a_year_rolls_over_once_it_has_passed() {
        let ask = |q, m, d| at(q, 2026, m, d);
        let xmas = "days until christmas";
        assert_eq!(
            ask(xmas, 12, 24).as_deref(),
            Some("1 day · Friday 25 December")
        );
        assert_eq!(
            ask(xmas, 12, 25).as_deref(),
            Some("0 days · Friday 25 December")
        );
        assert_eq!(
            ask(xmas, 12, 26).as_deref(),
            Some("364 days · Saturday 25 December")
        );
        assert_eq!(
            ask("weeks until christmas", 12, 26).as_deref(),
            Some("52 weeks · Saturday 25 December")
        );
        assert_eq!(
            ask("days since christmas", 12, 24).as_deref(),
            Some("364 days · Thursday 25 December")
        );
        assert_eq!(
            ask("days until new year's eve", 12, 30).as_deref(),
            Some("1 day · Thursday 31 December")
        );
        // Typed with the curly sign of a phone or Word.
        assert!(ask("days until new year\u{2019}s eve", 12, 30).is_some());
    }
    #[test]
    fn leap_years_and_month_ends() {
        assert_eq!(
            on("days until 29 february").as_deref(),
            Some("431 days · Tuesday 29 February 2028")
        );
        assert_eq!(on("days until 29 february 2027"), None);
        assert_eq!(on("days until 31 april"), None);
        assert_eq!(on("what day is 29 feb 2100"), None, "no leap year");
        assert!(on("what day is 29 feb 2000").is_some());
        let head = |q: &str, y, m, d| answer(q, days(y, m, d), false).map(|a| a.head);
        for (q, (y, m, d), want) in [
            (
                "1 month from today",
                (2027, 1, 31),
                "Sunday 28 February 2027",
            ),
            (
                "a month from today",
                (2028, 1, 31),
                "Tuesday 29 February 2028",
            ),
            (
                "1 year from today",
                (2028, 2, 29),
                "Wednesday 28 February 2029",
            ),
            ("1 day from today", (2027, 2, 28), "Monday 1 March 2027"),
            ("2 months ago", (2027, 1, 15), "Sunday 15 November 2026"),
        ] {
            assert_eq!(head(q, y, m, d).as_deref(), Some(want), "{q}");
        }
        // Counted by hand over the end of February.
        assert_eq!(
            at("days until 1 march", 2028, 2, 28).as_deref(),
            Some("2 days · Wednesday 1 March")
        );
        assert_eq!(
            at("months until 28 february", 2027, 1, 31).as_deref(),
            Some("1 month · Sunday 28 February")
        );
    }
    #[test]
    fn a_step_from_a_day() {
        table(&[
            ("3 weeks from today", "Friday 15 January 2027 | In 21 days"),
            (
                "three weeks from now",
                "Friday 15 January 2027 | In 21 days",
            ),
            ("45 days ago", "Tuesday 10 November 2026 | 45 days ago"),
            ("1 day ago", "Thursday 24 December 2026 | Yesterday"),
            (
                "2 days before 1 jan",
                "Wednesday 30 December 2026 | In 5 days",
            ),
            ("10 days after 1 jan", "Monday 11 January 2027 | In 17 days"),
            (
                "what date is 3 weeks from tomorrow",
                "Saturday 16 January 2027 | In 22 days",
            ),
        ]);
    }
    #[test]
    fn which_day_a_date_is() {
        table(&[
            ("what day is 2 June", "Wednesday 2 June 2027 | In 159 days"),
            ("what day was 2 June", "Tuesday 2 June 2026 | 206 days ago"),
            (
                "what day is 2 June 2030?",
                "Sunday 2 June 2030 | In 1,255 days",
            ),
            ("what day is today", "Friday 25 December 2026 | Today"),
            ("when is halloween", "Sunday 31 October 2027 | In 310 days"),
            (
                "what day is christmas 2027",
                "Saturday 25 December 2027 | In 365 days",
            ),
        ]);
    }
    #[test]
    fn a_short_date_follows_the_region() {
        let today = days(2026, 12, 25);
        let tail = |us| answer("days until 3/4", today, us).map(|a| a.tail);
        assert_eq!(tail(false).as_deref(), Some("Saturday 3 April"));
        assert_eq!(tail(true).as_deref(), Some("Thursday 4 March"));
        assert_eq!(answer("days until 14/3", today, true), None);
        // The region itself can be read.
        month_first();
    }
    #[test]
    fn nothing_else_is_taken_for_a_date_question() {
        for q in [
            "",
            "2024",
            "14 march",
            "2024-05-12",
            "3/4",
            "10-2",
            "7*24",
            "45",
            "days",
            "3 weeks",
            "3 weeks to days",
            "1 week in days",
            "days until",
            "days until 1",
            "days until 14 m",
            "days until christmas.docx",
            "days since launch.txt",
            "days until 32 march",
            "days until 3/4/5/6",
            "days until 14 march 27 notes",
            "day one",
            "weeks",
            "week 12 report",
            "3 days grace",
            "45 min",
            "5 days ago.png",
            "2 days from hell",
            "today",
            "christmas",
            "friday",
            "what day",
            "what is love",
            "when is lunch",
            "time in tokyo",
            "-3 days ago",
            "999999 days ago",
            "99999 years ago",
            "50 usd to eur",
            "month end summary",
            "\u{1f4c5} until 14 march",
        ] {
            assert_eq!(on(q), None, "{q}");
        }
        assert_eq!(on(&format!("days until {}", "x".repeat(200))), None);
    }
    #[test]
    fn common_wordings_are_understood() {
        table(&[
            (
                "how many days are left until christmas",
                &on("days until christmas").expect("a date"),
            ),
            (
                "how many days is it until 14 march",
                "79 days · Sunday 14 March",
            ),
            ("what day is it", "Friday 25 December 2026 | Today"),
            ("what day is it today?", "Friday 25 December 2026 | Today"),
        ]);
    }
    /// Every day of eight years counts down by one, and a week's step is seven.
    #[test]
    fn the_count_goes_down_by_one_a_day() {
        let to = days(2032, 6, 2);
        for day in days(2024, 6, 2)..to {
            let a = answer("days until 2 june 2032", day, false).expect("a count");
            assert_eq!(a.count, Some(to - day));
            let on = |asked| {
                let (n, words) = span(day, to, asked);
                // (less than one of them is told in days)
                let unit = match words.starts_with("day") {
                    true => Unit::Day,
                    false => asked,
                };
                shift(day, n, unit).is_some_and(|d| d <= to)
                    && shift(day, n + 1, unit).is_some_and(|d| d > to)
            };
            assert!(on(Unit::Week) && on(Unit::Month) && on(Unit::Year), "{day}");
        }
    }
    #[test]
    fn long_numbers_are_grouped() {
        assert_eq!(
            [0, 7, 999, 1000, 1_234_567].map(grouped),
            ["0", "7", "999", "1,000", "1,234,567"]
        );
    }
}
