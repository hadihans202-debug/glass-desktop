//! The strip's sums: the script cut into rows, and where the words are at any moment.
//! Distances are DIP from the top of the script, times are seconds.

/// The longest script, in characters.
pub(super) const LIMIT: usize = 100_000;
pub(super) const SPEED: u32 = 130;
pub(super) const SLOWEST: u32 = 80;
pub(super) const FASTEST: u32 = 220;
/// Words a minute are chosen in these steps.
pub(super) const STEP: u32 = 10;
/// The longest one movement of the compositor lasts before the next is started.
const LEG: f64 = 120.;
/// Rows mounted: these above the line being read and these below it.
const ABOVE: usize = 3;
const MOUNTED: usize = 12;

#[derive(Debug, PartialEq)]
pub(super) struct Row {
    pub text: String,
    pub y: u32,
    pub h: u32,
}

/// The text as rows no wider than `width`. An empty line he typed stays, half as high; a word
/// wider than a row is cut.
pub(super) fn rows(
    text: &str,
    width: u32,
    row_h: u32,
    mut measure: impl FnMut(&str) -> u32,
) -> Vec<Row> {
    let text: String = text.chars().take(LIMIT).collect();
    let space = measure(" ");
    let mut rows = Vec::new();
    let mut y = 0;
    let mut push = |text: String, h: u32| {
        rows.push(Row { text, y, h });
        y += h;
    };
    for line in text.trim().lines() {
        let (mut row, mut used) = (String::new(), 0);
        for word in line.split_whitespace() {
            let mut word = word.to_string();
            let mut w = measure(&word);
            // Two DIP spare: summed word widths can differ from the whole row's.
            if !row.is_empty() && used + space + w + 2 > width {
                push(std::mem::take(&mut row), row_h);
                used = 0;
            }
            while w > width && word.chars().count() > 1 {
                let count = word.chars().count();
                let mut fit = (count * width as usize / w as usize).clamp(1, count - 1);
                let cut = |n: usize| word.char_indices().nth(n).map_or(word.len(), |c| c.0);
                while fit > 1 && measure(&word[..cut(fit)]) > width {
                    fit -= 1;
                }
                let rest = word.split_off(cut(fit));
                push(std::mem::replace(&mut word, rest), row_h);
                w = measure(&word);
            }
            if !row.is_empty() {
                row.push(' ');
                used += space;
            }
            row.push_str(&word);
            used += w;
        }
        if row.is_empty() {
            push(row, row_h / 2);
        } else {
            push(row, row_h);
        }
    }
    rows
}

/// The nearest step inside the two ends.
pub(super) fn speed(words_a_minute: u32) -> u32 {
    (words_a_minute.clamp(SLOWEST, FASTEST) + STEP / 2) / STEP * STEP
}

pub(super) fn words(text: &str) -> usize {
    text.split_whitespace().count()
}
/// Whole minutes to read them aloud, never none.
pub(super) fn minutes(words: usize, words_a_minute: u32) -> usize {
    words.div_ceil(words_a_minute.max(1) as usize).max(1)
}

/// DIP a second for `words_a_minute`, over a script of these rows.
pub(super) fn pace(rows: &[Row], words_a_minute: u32) -> f64 {
    let high = rows.last().map_or(1, |r| r.y + r.h);
    let all: usize = rows.iter().map(|r| words(&r.text)).sum();
    f64::from(high) * f64::from(words_a_minute) / (60. * all.max(1) as f64)
}

/// Where the words are: `at` is the script's height that sits on the line being read.
#[derive(Clone, Copy, Debug)]
pub(super) struct Roll {
    at: f64,
    since: f64,
    speed: f64,
    end: f64,
    pub playing: bool,
}
impl Roll {
    /// `end`: the last row's place, where it stops.
    pub fn new(speed: f64, end: f64) -> Self {
        Self {
            at: 0.,
            since: 0.,
            speed,
            end,
            playing: false,
        }
    }
    pub fn position(&self, now: f64) -> f64 {
        let moved = if self.playing {
            self.speed * (now - self.since).max(0.)
        } else {
            0.
        };
        (self.at + moved).min(self.end)
    }
    /// Every change starts from where the words are now, so nothing jumps.
    fn rebase(&mut self, now: f64) {
        (self.at, self.since) = (self.position(now), now);
    }
    pub fn play(&mut self, now: f64, on: bool) {
        self.rebase(now);
        self.playing = on;
    }
    pub fn set_speed(&mut self, now: f64, speed: f64) {
        self.rebase(now);
        self.speed = speed;
    }
    /// By hand: it goes on from there.
    pub fn nudge(&mut self, now: f64, by: f64) {
        self.rebase(now);
        self.at = (self.at + by).clamp(0., self.end);
    }
    pub fn done(&self, now: f64) -> bool {
        self.position(now) >= self.end
    }
    /// The movement from now: where to, and how many seconds it takes. None: it stands.
    pub fn leg(&self, now: f64) -> Option<(f64, f64)> {
        let at = self.position(now);
        let to = (at + self.speed * LEG).min(self.end);
        (self.playing && to > at).then(|| (to, (to - at) / self.speed))
    }
    /// Seconds until another row is the one being read, or the end.
    pub fn next_row(&self, now: f64, rows: &[Row]) -> Option<f64> {
        if !self.playing || self.done(now) {
            return None;
        }
        let at = self.position(now);
        let next = rows
            .get(reading(rows, at) + 1)
            .map_or(self.end, |r| f64::from(r.y) - f64::from(r.h) / 2.);
        Some(((next.min(self.end) - at) / self.speed).max(0.) + 0.01)
    }
}

/// The row on the reading line when `at` of the script sits there.
pub(super) fn reading(rows: &[Row], at: f64) -> usize {
    rows.partition_point(|r| f64::from(r.y) - f64::from(r.h) / 2. <= at)
        .saturating_sub(1)
}
/// The rows worth mounting round the one being read.
pub(super) fn mounted(rows: &[Row], at: f64) -> std::ops::Range<usize> {
    let from = reading(rows, at).saturating_sub(ABOVE);
    from..(from + MOUNTED).min(rows.len())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ten(s: &str) -> u32 {
        10 * s.chars().count() as u32
    }

    #[test]
    fn rows_keep_empty_lines_and_cut_a_word_that_is_too_long() {
        let got = rows("one two three\n\nabcdefghijklmnop end\n", 80, 32, ten);
        let texts: Vec<_> = got.iter().map(|r| r.text.as_str()).collect();
        assert_eq!(
            texts,
            ["one two", "three", "", "abcdefgh", "ijklmnop", "end"]
        );
        assert_eq!(
            got.iter().map(|r| r.y).collect::<Vec<_>>(),
            [0, 32, 64, 80, 112, 144]
        );
        assert_eq!(got[2].h, 16);
        assert!(rows("  \n ", 80, 32, ten).is_empty());
    }
    #[test]
    fn a_long_script_mounts_twelve_rows_at_most() {
        let text = "word ".repeat(1500);
        let got = rows(&text, 448, 32, ten);
        assert_eq!(got.iter().map(|r| words(&r.text)).sum::<usize>(), 1500);
        for at in [0., 500., 3000., 1e9] {
            let range = mounted(&got, at);
            assert!(
                range.len() <= 12 && range.contains(&reading(&got, at)),
                "{at}"
            );
        }
        assert_eq!(
            rows(&"a".repeat(2 * LIMIT), 448, 32, ten)
                .iter()
                .map(|r| r.text.len())
                .sum::<usize>(),
            LIMIT
        );
        assert_eq!((minutes(412, 130), minutes(3, 130)), (4, 1));
        assert_eq!(
            [speed(10), speed(134), speed(135), speed(999)],
            [80, 130, 140, 220]
        );
    }
    #[test]
    fn pause_speed_and_the_wheel_never_jump() {
        let got = rows(&"word ".repeat(400), 448, 32, ten);
        let end = f64::from(got.last().expect("rows").y);
        let slow = pace(&got, SLOWEST);
        assert!(pace(&got, FASTEST) > 2.7 * slow);
        let mut roll = Roll::new(slow, end);
        assert_eq!((roll.position(9.), roll.leg(9.)), (0., None));
        roll.play(10., true);
        let at = roll.position(20.);
        assert!((at - 10. * slow).abs() < 1e-9);
        roll.set_speed(20., pace(&got, FASTEST));
        assert!((roll.position(20.) - at).abs() < 1e-9);
        roll.play(21., false);
        let held = roll.position(21.);
        assert_eq!(roll.position(99.), held);
        roll.nudge(30., -5.);
        assert!((roll.position(30.) - (held - 5.)).abs() < 1e-9);
        roll.nudge(30., -1e9);
        assert_eq!(roll.position(30.), 0.);
        roll.play(31., true);
        let (to, seconds) = roll.leg(31.).expect("moving");
        assert!(seconds <= LEG + 1e-9 && (roll.position(31. + seconds) - to).abs() < 1e-6);
        let row = roll.next_row(31., &got).expect("a next row");
        assert_eq!(reading(&got, roll.position(31. + row)), 1);
        // The end stops it.
        assert!(roll.done(1e6) && roll.position(1e6) == end);
        assert_eq!((roll.leg(1e6), roll.next_row(1e6, &got)), (None, None));
    }
}
