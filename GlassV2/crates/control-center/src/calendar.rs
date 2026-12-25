//! Gregorian month and week navigation with dates independent from view coordinates.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
pub struct Date {
    pub year: u16,
    pub month: u16,
    pub day: u16,
}
impl Date {
    pub fn new(year: u16, month: u16, day: u16) -> Self {
        let mut date = Self {
            year: year.clamp(1, 9999),
            month: month.clamp(1, 12),
            day: 1,
        };
        date.day = day.clamp(1, date.days());
        date
    }
    pub fn days(self) -> u16 {
        let leap = self.year.is_multiple_of(4)
            && (!self.year.is_multiple_of(100) || self.year.is_multiple_of(400));
        match self.month {
            2 if leap => 29,
            2 => 28,
            4 | 6 | 9 | 11 => 30,
            _ => 31,
        }
    }
    pub fn offset(self, forward: bool) -> Self {
        let month = (i32::from(self.year) - 1) * 12 + i32::from(self.month) - 1;
        let next = (month + if forward { 1 } else { -1 }).clamp(0, 9999 * 12 - 1);
        Self::new((next / 12 + 1) as u16, (next % 12 + 1) as u16, self.day)
    }
    pub fn add_days(self, delta: i16) -> Self {
        let mut date = self;
        for _ in 0..delta.unsigned_abs() {
            if delta > 0 {
                if date.day == date.days() {
                    let next = date.offset(true);
                    if next == date {
                        break;
                    }
                    date = Self { day: 1, ..next }
                } else {
                    date.day += 1
                }
            } else if date.day == 1 {
                let prev = date.offset(false);
                if prev == date {
                    break;
                }
                date = Self {
                    day: prev.days(),
                    ..prev
                }
            } else {
                date.day -= 1
            }
        }
        date
    }
    /// Sunday zero, matching SYSTEMTIME.
    pub fn weekday(self) -> u16 {
        let y = u32::from(self.year) - 1;
        let offset = [0u32, 31, 59, 90, 120, 151, 181, 212, 243, 273, 304, 334]
            [self.month.clamp(1, 12) as usize - 1];
        let leap = self.month > 2 && Self { month: 2, ..self }.days() == 29;
        ((y * 365 + y / 4 - y / 100 + y / 400 + offset + u32::from(leap) + u32::from(self.day)) % 7)
            as u16
    }
    pub fn name(self) -> &'static str {
        [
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
        ][self.month.clamp(1, 12) as usize - 1]
    }
}
pub struct Calendar {
    pub selected: Date,
    pub week: bool,
    pub first: u16,
}
impl Calendar {
    pub fn advance(&mut self, forward: bool) {
        self.selected = if self.week {
            self.selected.add_days(if forward { 7 } else { -7 })
        } else {
            self.selected.offset(forward)
        }
    }
    pub fn cells(&self) -> Vec<(usize, Date)> {
        let mut day = self.selected;
        if !self.week {
            day.day = 1
        }
        let offset = (day.weekday() + 7 - self.first % 7) % 7;
        if self.week {
            let start = day.add_days(-(offset as i16));
            (0..7).map(|i| (i, start.add_days(i as i16))).collect()
        } else {
            (1..=day.days())
                .map(|d| ((d - 1 + offset) as usize, Date { day: d, ..day }))
                .collect()
        }
    }
}
#[test]
fn month_edges() {
    assert_eq!(Date::new(2024, 2, 29).weekday(), 4);
    assert_eq!(Date::new(2100, 2, 29).day, 28);
    assert_eq!(Date::new(2000, 2, 29).day, 29);
    let mut c = Calendar {
        selected: Date::new(2026, 12, 31),
        week: false,
        first: 1,
    };
    assert_eq!(c.cells()[0], (1, Date::new(2026, 12, 1)));
    c.week = true;
    assert_eq!(c.cells()[6], (6, Date::new(2027, 1, 3)));
    c.advance(true);
    assert_eq!(c.selected, Date::new(2027, 1, 7));
    c.week = false;
    c.advance(false);
    assert_eq!(c.selected, Date::new(2026, 12, 7));
    for y in 2000..2400 {
        for m in 1..=12 {
            let last = Date::new(y, m, 31);
            assert_eq!((last.weekday() + 1) % 7, last.add_days(1).weekday());
            assert_eq!(last.add_days(1).add_days(-1), last);
        }
    }
}

/// Keep the agenda feed local. Day navigation never fetches; only a Join click opens a meeting.
#[derive(Default)]
pub(crate) struct Schedule {
    events: Vec<glass_sys::agenda::Event>,
    /// Each event's first and last local day.
    days: Vec<Option<(Date, Date)>>,
    received: i64,
    pub day: Option<Vec<Slot>>,
}

pub(crate) struct Slot {
    pub start: u16,
    pub end: u16,
    pub event: Option<usize>,
}

fn local_date(at: i64) -> Option<Date> {
    let (y, m, d) = glass_sys::widget_data::local_date(at)?;
    Some(Date::new(y as u16, m as u16, d as u16))
}

fn minute(at: i64, date: Date) -> Option<u16> {
    use std::cmp::Ordering;
    match local_date(at)?.cmp(&date) {
        Ordering::Less => Some(0),
        Ordering::Greater => Some(1440),
        Ordering::Equal => {
            let text = glass_sys::widget_data::local_time(at);
            let (hr, min) = text.split_once(':')?;
            Some(hr.parse::<u16>().ok()? * 60 + min.parse::<u16>().ok()?)
        }
    }
}

impl Schedule {
    pub fn update(&mut self, mut items: Vec<glass_sys::agenda::Event>, now: i64, date: Date) {
        // A reminder's synthetic 10-minute lifetime is not reserved meeting time.
        items.retain(|e| !e.reminder && e.end > e.start);
        items.sort_by_key(|e| e.start);
        self.days = items
            .iter()
            .map(|e| Some((local_date(e.start)?, local_date(e.end - 1)?)))
            .collect();
        self.events = items;
        self.received = now;
        if self.day.is_some() {
            self.select(date);
        }
    }
    pub fn is_empty(&self) -> bool {
        self.events.is_empty()
    }
    pub fn event(&self, index: usize) -> Option<&glass_sys::agenda::Event> {
        self.events.get(index)
    }
    pub fn busy(&self, date: Date) -> bool {
        self.days
            .iter()
            .flatten()
            .any(|&(first, last)| first <= date && date <= last)
    }
    /// V1's two lists: today's events, and the next four within five days.
    pub fn listed(&self, today: Date) -> (Vec<usize>, Vec<usize>) {
        let until = today.add_days(5);
        let pick = |want: &dyn Fn(Date, Date) -> bool| {
            (0..self.events.len())
                .filter(|&i| self.days[i].is_some_and(|(a, b)| want(a, b)))
                .collect::<Vec<_>>()
        };
        let mut soon = pick(&|first, _| today < first && first <= until);
        soon.truncate(4);
        (pick(&|first, last| first <= today && today <= last), soon)
    }
    pub fn title(&self, index: usize) -> &str {
        let title = self.events[index].title.trim();
        if title.is_empty() { "Event" } else { title }
    }
    pub fn select(&mut self, date: Date) {
        const DAY: i64 = 864_000_000_000;
        let mut slots = Vec::new();
        if let Some(today) = local_date(self.received) {
            // Filter in UTC before asking Windows for local calendar dates.
            // Allow for time of day, offset transitions and partial boundary days.
            let estimate = self.received + (date.ordinal() - today.ordinal()) * DAY;
            for (i, e) in self.events.iter().enumerate() {
                if e.end <= estimate - 2 * DAY || e.start >= estimate + 2 * DAY {
                    continue;
                }
                if let (Some(start), Some(end)) = (minute(e.start, date), minute(e.end, date))
                    && end > start
                {
                    slots.push(Slot {
                        start,
                        end,
                        event: Some(i),
                    });
                }
            }
        }
        self.day = Some(timeline(slots));
    }
}
impl Date {
    fn ordinal(self) -> i64 {
        let y = i64::from(self.year) - 1;
        365 * y + y / 4 - y / 100
            + y / 400
            + (1..self.month)
                .map(|month| i64::from(Self { month, ..self }.days()))
                .sum::<i64>()
            + i64::from(self.day)
    }
}
fn timeline(mut events: Vec<Slot>) -> Vec<Slot> {
    if events.is_empty() {
        return events;
    }
    events.sort_by_key(|e| e.start);
    let mut out = Vec::with_capacity(events.len() * 2 + 1);
    // Show the daytime window, extending in either direction for earlier or later events.
    let mut cursor = events[0].start.min(9 * 60);
    for e in events {
        if e.start > cursor {
            out.push(Slot {
                start: cursor,
                end: e.start,
                event: None,
            });
        }
        cursor = cursor.max(e.end);
        out.push(e);
    }
    if cursor < 18 * 60 {
        out.push(Slot {
            start: cursor,
            end: 18 * 60,
            event: None,
        });
    }
    out
}
#[test]
fn day_view_overlapping_and_adjacent_events_do_not_create_false_gaps() {
    let event = |start, end| Slot {
        start,
        end,
        event: Some(0),
    };
    let rows = timeline(vec![
        event(750, 780),
        event(610, 620),
        event(600, 630),
        event(630, 660),
    ]);
    assert_eq!(
        rows.iter()
            .filter(|r| r.event.is_none())
            .map(|r| (r.start, r.end))
            .collect::<Vec<_>>(),
        [(540, 600), (660, 750), (780, 1080)]
    );
    assert_eq!(rows.len(), 7);
    assert_eq!(timeline(vec![event(0, 1440)]).len(), 1);
    assert!(timeline(vec![]).is_empty());
}
#[test]
fn day_view_real_filetime_clips_midnight_and_ignores_reminders() {
    let now = 134_130_240_000_000_000;
    let date = local_date(now).expect("valid test date");
    let event = glass_sys::agenda::Event {
        id: 1,
        title: String::new(),
        start: now - 864_000_000_000,
        end: now + 864_000_000_000,
        join: None,
        reminder: false,
    };
    let mut s = Schedule::default();
    s.select(date);
    s.update(
        vec![
            event.clone(),
            glass_sys::agenda::Event {
                reminder: true,
                ..event
            },
        ],
        now,
        date,
    );
    let rows = s.day.expect("selected day");
    assert_eq!(rows.len(), 1);
    assert_eq!((rows[0].start, rows[0].end), (0, 1440));
}
/// V1's line under the date menu: up to three World Clock cities that are on another time than
/// here. `utc` in Unix seconds; `offset("")` is the local one.
pub(crate) fn clocks_line(cities: &str, utc: i64, offset: impl Fn(&str) -> Option<i64>) -> String {
    let Some(here) = offset("") else {
        return String::new();
    };
    let day = |at: i64| at.div_euclid(86_400);
    cities
        .split('|')
        .filter_map(|city| {
            let there = utc + offset(city).filter(|&o| o != here)?;
            let next = match day(there).cmp(&day(utc + here)) {
                std::cmp::Ordering::Less => " \u{2212}1",
                std::cmp::Ordering::Greater => " +1",
                std::cmp::Ordering::Equal => "",
            };
            let m = there.rem_euclid(86_400) / 60;
            Some(format!("{city} {:02}:{:02}{next}", m / 60, m % 60))
        })
        .take(3)
        .collect::<Vec<_>>()
        .join("  \u{b7}  ")
}
