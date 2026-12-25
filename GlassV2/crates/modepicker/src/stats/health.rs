//! Battery health over the months: one reading a week in battery-health.txt.
use super::{read_saved, write_atomic};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

const KEPT: usize = 200;
/// The card waits for this many days and readings.
const SPAN: u32 = 56;
const READINGS: usize = 6;

/// (Unix day, full charge mWh, design mWh)
type Line = (u32, u32, u32);

/// Percent of design; None for what no battery reads (a cut or edited number).
fn percent((_, full, design): Line) -> Option<u8> {
    let p = (u64::from(full) * 100 + u64::from(design) / 2).checked_div(design.into())?;
    (1..=150).contains(&p).then_some(p as u8)
}

/// Every line that reads, and whether all of them did (days only go up).
fn parse(text: &str) -> (Vec<Line>, bool) {
    let (mut log, mut whole) = (Vec::<Line>::new(), true);
    for l in text.lines().filter(|l| !l.trim().is_empty()) {
        let n: Option<Vec<u32>> = l.split_whitespace().map(|w| w.parse().ok()).collect();
        match n.as_deref() {
            Some(&[day, full, design])
                if percent((day, full, design)).is_some()
                    && log.last().is_none_or(|p| p.0 < day) =>
            {
                log.push((day, full, design));
            }
            _ => whole = false,
        }
    }
    (log, whole)
}

pub(super) struct Health {
    /// None: preview, or a damaged file: shown, never overwritten.
    path: Option<PathBuf>,
    log: Vec<Line>,
}
impl Health {
    pub(super) fn open(store: Option<&Path>) -> Self {
        let path = store.map(|s| s.with_file_name("battery-health.txt"));
        let saved = path.as_deref().and_then(read_saved);
        let readable = saved.is_some();
        let (log, whole) = parse(&saved.unwrap_or_default());
        Self {
            path: path.filter(|_| readable && whole),
            log,
        }
    }

    /// Logs today's reading when the last one is a week old. True when the log changed.
    pub(super) fn add(&mut self, wall: SystemTime, full: u32, design: u32) -> bool {
        let Some(path) = &self.path else {
            return false;
        };
        let days = wall
            .duration_since(SystemTime::UNIX_EPOCH)
            .map_or(0, |d| d.as_secs() / 86_400) as u32;
        if percent((days, full, design)).is_none()
            || self.log.last().is_some_and(|l| days < l.0 + 7)
        {
            return false;
        }
        if self.log.len() >= KEPT {
            self.log.remove(1);
        }
        self.log.push((days, full, design));
        let text: String = (self.log.iter())
            .map(|(day, full, design)| format!("{day} {full} {design}\r\n"))
            .collect();
        // Not saved now: next week's save has the whole log again.
        let _ = write_atomic(path, &text);
        true
    }

    pub(super) fn percents(&self) -> Vec<(u32, u8)> {
        (self.log.iter())
            .filter_map(|l| Some((l.0, percent(*l)?)))
            .collect()
    }
}

impl super::Stats {
    /// (Unix day, percent of design) weekly, once it says something: 8 weeks and 6 readings.
    pub fn health_history(&self) -> Option<&[(u32, u8)]> {
        let h = &self.health;
        let span = h.last()?.0 - h.first()?.0;
        (span >= SPAN && h.len() >= READINGS).then_some(h.as_slice())
    }
}

/// "3 Jan", with the year once it is over 12 months before `now`.
pub fn day_text(day: u32, now: SystemTime) -> String {
    let civil = crate::extras::v2::civil_text(i64::from(day) * 1440);
    let part = |r: std::ops::Range<usize>| civil.get(r).unwrap_or_default();
    let month = part(5..7).parse::<usize>().unwrap_or(1).clamp(1, 12);
    let months = [
        "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
    ];
    let mut s = format!(
        "{} {}",
        part(8..10).trim_start_matches('0'),
        months[month - 1]
    );
    let at = SystemTime::UNIX_EPOCH + Duration::from_secs(u64::from(day) * 86_400);
    if now
        .duration_since(at)
        .is_ok_and(|d| d.as_secs() > 365 * 86_400)
    {
        s += &format!(" {}", part(0..4));
    }
    s
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;

    fn on(day: u32) -> SystemTime {
        SystemTime::UNIX_EPOCH + Duration::from_secs(u64::from(day) * 86_400 + 3600)
    }
    /// A folder of its own; the store the sampler would get, and the log beside it.
    fn place(name: &str) -> (PathBuf, PathBuf) {
        let dir = std::env::temp_dir().join(format!("mp-health-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("folder");
        (
            dir.join("battery-stats.txt"),
            dir.join("battery-health.txt"),
        )
    }

    #[test]
    fn health_log_adds_one_a_week_and_keeps_the_first() {
        let (store, file) = place("weekly");
        let mut h = Health::open(Some(&store));
        assert!(h.add(on(20_000), 76_000, 80_000));
        assert!(!h.add(on(20_006), 76_000, 80_000), "same week");
        assert!(!h.add(on(19_000), 76_000, 80_000), "clock set back");
        assert!(!h.add(on(20_007), 0, 80_000) && !h.add(on(20_007), 76_000, 0));
        assert!(h.add(on(20_007), 75_200, 80_000));
        let mut h = Health::open(Some(&store));
        assert_eq!(h.percents(), [(20_000, 95), (20_007, 94)]);
        for week in 2..250 {
            assert!(h.add(on(20_000 + week * 7), 70_000, 80_000));
        }
        let h = Health::open(Some(&store)).percents();
        assert_eq!((h.len(), h[0]), (KEPT, (20_000, 95)));
        assert_eq!(h[KEPT - 1].0, 20_000 + 249 * 7);
        // Preview: nothing kept, nothing written.
        assert!(!Health::open(None).add(on(20_000), 76_000, 80_000));
        let _ = std::fs::remove_dir_all(file.parent().expect("folder"));
    }

    #[test]
    fn a_half_damaged_health_log_is_never_overwritten() {
        let (store, file) = place("damaged");
        for bad in [
            "20000 76\r\n20007 76000 80000\r\n",
            "20000 76000 80000\r\n20007 76000 8",
            "edited\r\n20007 76000 80000\r\n",
            "20007 76000 80000\r\n20000 76000 80000\r\n",
        ] {
            std::fs::write(&file, bad).expect("write");
            let mut h = Health::open(Some(&store));
            assert_eq!(h.percents().len(), 1, "what reads still shows");
            assert!(!h.add(on(21_000), 70_000, 80_000));
            assert_eq!(std::fs::read_to_string(&file).expect("read"), bad);
        }
        let bytes = [0xff, 0xfe, 0x32];
        std::fs::write(&file, bytes).expect("write");
        assert!(!Health::open(Some(&store)).add(on(21_000), 70_000, 80_000));
        assert_eq!(std::fs::read(&file).expect("read"), bytes);
        let _ = std::fs::remove_dir_all(file.parent().expect("folder"));
    }

    #[test]
    fn health_card_needs_eight_weeks() {
        let with = |days: &[u32]| {
            let s = super::super::Stats {
                health: Arc::new(days.iter().map(|d| (*d, 95)).collect()),
                ..Default::default()
            };
            s.health_history().is_some()
        };
        assert!(!with(&[]));
        assert!(!with(&[0, 7, 14, 21, 28, 55]));
        assert!(with(&[0, 7, 14, 21, 28, 56]));
        assert!(!with(&[0, 90]), "two readings are no line");
    }

    #[test]
    fn first_day_gets_its_year_after_twelve_months() {
        // 3 Jan 2026.
        assert_eq!(day_text(20_456, on(20_456 + 100)), "3 Jan");
        assert_eq!(day_text(20_456, on(20_456 + 400)), "3 Jan 2026");
    }
}
