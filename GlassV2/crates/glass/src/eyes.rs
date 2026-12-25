//! "Eye breaks" (Settings > Notifications, off at first): when 20 minutes at the screen are up.
//! Rides the shell's 2 s housekeeping loop; the bar shows the pill or drops it.
const MIN: u64 = 60_000;

#[derive(Default)]
pub struct Eyes {
    /// When these 20 minutes began; None before the first look and while off.
    since: Option<u64>,
    /// Windows' last input tick, and when it was seen changing.
    tick: u32,
    input: u64,
    last: u64,
}
impl Eyes {
    /// One look at `now` (ms). True: the 20 minutes are up, and they start again. `game` is
    /// asked only while the switch is on.
    pub fn step(&mut self, now: u64, tick: Option<u32>, on: bool, game: impl Fn() -> bool) -> bool {
        if !on {
            self.since = None;
            return false;
        }
        if tick.is_some_and(|t| t != self.tick) || self.since.is_none() {
            self.tick = tick.unwrap_or(self.tick);
            self.input = now;
        }
        // Asleep: no look for a while.
        let slept = now.saturating_sub(self.last) > 30_000;
        self.last = now;
        let away = now.saturating_sub(self.input);
        let since = match self.since {
            Some(since) if !slept && away < 5 * MIN && !game() => since,
            _ => now,
        };
        let due = now.saturating_sub(since) >= 20 * MIN && away < MIN;
        self.since = Some(if due { now } else { since });
        due
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    /// Looks every 2 s from `from` to `to` minutes; the minutes it was due at.
    fn run(
        eyes: &mut Eyes,
        from: u64,
        to: u64,
        input: impl Fn(u64) -> bool,
        on: bool,
        game: bool,
    ) -> Vec<u64> {
        (from * MIN..to * MIN)
            .step_by(2000)
            .filter(|&t| {
                let tick = if input(t) { t as u32 } else { eyes.tick };
                eyes.step(t, Some(tick), on, || game)
            })
            .map(|t| t / MIN)
            .collect()
    }
    #[test]
    fn a_break_every_twenty_minutes_of_use() {
        let mut e = Eyes::default();
        assert_eq!(run(&mut e, 1, 70, |_| true, true, false), [21, 41, 61]);
        // Off: nothing, and the time starts again when it is on.
        assert!(run(&mut e, 70, 100, |_| true, false, false).is_empty());
        assert_eq!(run(&mut e, 100, 125, |_| true, true, false), [120]);
        // Five minutes without input, a game or sleep start them again.
        assert!(run(&mut e, 125, 131, |_| false, true, false).is_empty());
        assert_eq!(run(&mut e, 131, 160, |_| true, true, false), [150]);
        assert!(run(&mut e, 160, 200, |_| true, true, true).is_empty());
        assert!(run(&mut e, 200, 219, |_| true, true, false).is_empty());
        assert_eq!(
            run(&mut e, 260, 281, |_| true, true, false),
            [280],
            "slept 41 min"
        );
    }
    #[test]
    fn nobody_at_the_screen_gets_no_pill() {
        let mut e = Eyes::default();
        // The last input was 2 minutes before the 20 are up: it waits for the next one.
        let quiet = |t: u64| !(19 * MIN..23 * MIN).contains(&t);
        assert_eq!(run(&mut e, 1, 30, quiet, true, false), [23]);
        assert!(!e.step(30 * MIN, None, true, || false), "no tick to read");
    }
    #[test]
    fn a_game_is_not_looked_for_while_off() {
        assert!(!Eyes::default().step(0, None, false, || unreachable!()));
    }
}
