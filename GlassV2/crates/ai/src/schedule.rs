//! When to ask the cloud (owner, 2026-12-19: "i dont want to run out of usage, and make it instant
//! on major events"). Major events ask at once (a burst becomes one more request 5 s later);
//! timed checks come at a random 20-60 min; a timed check whose state fingerprint hasn't changed
//! since the last request sends nothing. Minor events wait for the next timed check.
use crate::Rng;
use std::time::{Duration, Instant};

pub const MIN_GAP: Duration = Duration::from_secs(20 * 60);
pub const MAX_GAP: Duration = Duration::from_secs(60 * 60);
pub const COALESCE: Duration = Duration::from_secs(5);

/// The next timed check: uniformly random between 20 and 60 minutes from `now`.
pub fn next_check(now: Instant, rng: &mut Rng) -> Instant {
    let spread = (MAX_GAP - MIN_GAP).as_secs();
    now + MIN_GAP + Duration::from_secs(rng.below(spread + 1))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Event {
    Plugged,
    Unplugged,
    GameStarted,
    GameStopped,
    BatteryLow,
    BatteryCritical,
    DriveLow,
    /// Heat that lasted, not a spike.
    Hot,
    WifiDropped,
    /// The user tapped Ask.
    AskTapped,
    /// Anything else: waits for the next timed check.
    Minor,
}
impl Event {
    pub fn is_major(self) -> bool {
        self != Self::Minor
    }
}

/// What the PC looks like, in the bands that matter. Only its fingerprint is kept.
pub struct Snapshot<'a> {
    pub on_ac: bool,
    pub battery_pct: u8,
    pub game: Option<&'a str>,
    /// Most used first; the top 3 count, in any order.
    pub top_apps: &'a [&'a str],
    pub drive_free_pct: u8,
    pub hottest_c: u8,
}

/// Changes only when something meaningful does: power source, battery in 20 % bands, the game,
/// the top 3 apps, free drive space in 10 % bands, temperature in 10 °C bands.
pub fn fingerprint(s: &Snapshot) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut apps: Vec<String> = s
        .top_apps
        .iter()
        .take(3)
        .map(|a| a.to_lowercase())
        .collect();
    apps.sort();
    // DefaultHasher::new() has fixed keys, so equal snapshots give equal fingerprints.
    let mut h = std::collections::hash_map::DefaultHasher::new();
    (
        s.on_ac,
        s.battery_pct / 20,
        s.game.map(str::to_lowercase),
        apps,
        s.drive_free_pct / 10,
        s.hottest_c / 10,
    )
        .hash(&mut h);
    h.finish()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Why {
    Event(Event),
    Timer,
}

pub struct Schedule {
    next: Instant,
    last_sent: Option<Instant>,
    last_fp: Option<u64>,
    pending: Option<Event>,
}

impl Schedule {
    pub fn new(now: Instant, rng: &mut Rng) -> Self {
        Self {
            next: next_check(now, rng),
            last_sent: None,
            last_fp: None,
            pending: None,
        }
    }

    /// Call on every event. Some = ask the cloud now. A major event within 5 s of the last
    /// request is held and comes out of `poll` once the 5 s are up.
    pub fn event(&mut self, now: Instant, e: Event, fp: u64, rng: &mut Rng) -> Option<Why> {
        if !e.is_major() {
            return None;
        }
        // Send already queued the user's request. Account for it exactly once,
        // without replaying it later or consuming a pending background event.
        if e == Event::AskTapped {
            self.sent(now, fp, rng);
            return Some(Why::Event(e));
        }
        self.pending.get_or_insert(e);
        self.poll(now, fp, rng)
    }

    /// Call at `wake_at` (or more often). Some = ask the cloud now.
    pub fn poll(&mut self, now: Instant, fp: u64, rng: &mut Rng) -> Option<Why> {
        if let Some(e) = self.pending {
            if self.last_sent.is_some_and(|t| now < t + COALESCE) {
                return None;
            }
            self.pending = None;
            self.sent(now, fp, rng);
            return Some(Why::Event(e));
        }
        if now < self.next {
            return None;
        }
        if self.last_fp == Some(fp) {
            // Nothing changed: no request, try again later.
            self.next = next_check(now, rng);
            return None;
        }
        self.sent(now, fp, rng);
        Some(Why::Timer)
    }

    /// The asked request got no answer (rules were used): the next timed check asks again
    /// even if nothing changed.
    pub fn failed(&mut self) {
        self.last_fp = None;
    }

    /// When `poll` next has something to do.
    pub fn wake_at(&self) -> Instant {
        match (self.pending, self.last_sent) {
            (Some(_), Some(t)) => t + COALESCE,
            _ => self.next,
        }
    }

    fn sent(&mut self, now: Instant, fp: u64, rng: &mut Rng) {
        self.last_sent = Some(now);
        self.last_fp = Some(fp);
        self.next = next_check(now, rng);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn jitter_stays_in_20_to_60_minutes_and_varies() {
        let (now, mut rng) = (Instant::now(), Rng::new(7));
        let gaps: Vec<Duration> = (0..2000).map(|_| next_check(now, &mut rng) - now).collect();
        assert!(gaps.iter().all(|g| (1200..=3600).contains(&g.as_secs())));
        let (lo, hi) = (gaps.iter().min(), gaps.iter().max());
        assert!(
            lo < Some(&Duration::from_secs(22 * 60)) && hi > Some(&Duration::from_secs(58 * 60))
        );
    }

    #[test]
    fn major_events_are_instant_and_bursts_coalesce() {
        let (t0, mut rng) = (Instant::now(), Rng::new(1));
        let mut s = Schedule::new(t0, &mut rng);
        assert_eq!(s.event(t0, Event::Minor, 1, &mut rng), None);
        assert_eq!(
            s.event(t0, Event::Unplugged, 1, &mut rng),
            Some(Why::Event(Event::Unplugged))
        );
        // A burst: held, then one request 5 s after the last.
        let t1 = t0 + Duration::from_secs(1);
        assert_eq!(s.event(t1, Event::GameStarted, 2, &mut rng), None);
        assert_eq!(s.event(t1, Event::Hot, 2, &mut rng), None);
        assert_eq!(s.wake_at(), t0 + COALESCE);
        assert_eq!(s.poll(t0 + Duration::from_secs(4), 2, &mut rng), None);
        assert_eq!(
            s.poll(t0 + COALESCE, 2, &mut rng),
            Some(Why::Event(Event::GameStarted))
        );
        assert_eq!(s.poll(t0 + COALESCE, 2, &mut rng), None);
    }

    #[test]
    fn manual_ask_is_never_replayed_and_preserves_pending_work() {
        let (start, mut rng) = (Instant::now(), Rng::new(1));
        for pending in [None, Some(Event::GameStarted)] {
            let mut s = Schedule::new(start, &mut rng);
            let _ = s.event(start, Event::Plugged, 1, &mut rng);
            let now = start + Duration::from_secs(1);
            if let Some(event) = pending {
                assert_eq!(s.event(now, event, 2, &mut rng), None);
            }
            assert_eq!(
                s.event(now, Event::AskTapped, 3, &mut rng),
                Some(Why::Event(Event::AskTapped))
            );
            assert_eq!(s.poll(now + COALESCE, 3, &mut rng), pending.map(Why::Event));
            assert_eq!(s.poll(now + COALESCE * 2, 3, &mut rng), None);
        }
    }

    #[test]
    fn timed_check_skips_when_nothing_changed() {
        let (t0, mut rng) = (Instant::now(), Rng::new(3));
        let mut s = Schedule::new(t0, &mut rng);
        assert_eq!(s.poll(t0, 5, &mut rng), None, "not yet due");
        let due = s.wake_at();
        assert_eq!(s.poll(due, 5, &mut rng), Some(Why::Timer));
        let due = s.wake_at();
        assert_eq!(s.poll(due, 5, &mut rng), None, "same state: no request");
        assert!(s.wake_at() >= due + MIN_GAP);
        let due = s.wake_at();
        assert_eq!(s.poll(due, 6, &mut rng), Some(Why::Timer), "changed");
        s.failed();
        let due = s.wake_at();
        assert_eq!(
            s.poll(due, 6, &mut rng),
            Some(Why::Timer),
            "retry after a failure"
        );
    }

    #[test]
    fn fingerprint_ignores_small_changes() {
        let snap = |battery_pct, hottest_c, top_apps: &'static [&'static str], game| Snapshot {
            on_ac: false,
            battery_pct,
            game,
            top_apps,
            drive_free_pct: 34,
            hottest_c,
        };
        let a = fingerprint(&snap(61, 71, &["Chrome", "Code", "Spotify", "Teams"], None));
        assert_eq!(
            a,
            fingerprint(&snap(78, 79, &["code", "Spotify", "Chrome"], None))
        );
        assert_ne!(
            a,
            fingerprint(&snap(59, 71, &["Chrome", "Code", "Spotify"], None))
        );
        assert_ne!(
            a,
            fingerprint(&snap(61, 80, &["Chrome", "Code", "Spotify"], None))
        );
        assert_ne!(
            a,
            fingerprint(&snap(61, 71, &["Chrome", "Code", "Steam"], None))
        );
        assert_ne!(
            a,
            fingerprint(&snap(
                61,
                71,
                &["Chrome", "Code", "Spotify"],
                Some("Elden Ring")
            ))
        );
    }
}
