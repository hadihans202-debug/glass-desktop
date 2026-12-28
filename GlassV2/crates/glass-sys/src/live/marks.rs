//! What the Dock shows of the running downloads: which program, how far, and how many ended.
//! Never a name, a path or a key. The bar's one live worker publishes, the Dock (a thread of
//! the same process) reads, so nothing is watched or read twice.
use super::Download;
use std::sync::{
    Mutex, MutexGuard,
    atomic::{AtomicU32, Ordering},
};

/// One running download. `source`: the browser's program name ("chrome", "msedge", "firefox", ...)
/// when Windows told which one holds it, else "Browser", "Firefox", "Steam" or "Epic"
/// (`Download::source`). [`super::browsers`] gives the programs a browser source stands for.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DownloadMark {
    pub source: &'static str,
    /// To the half percent. None: the size is not known (a browser says it only at the end).
    pub fraction: Option<f32>,
}
#[derive(Clone, Debug, Default, PartialEq)]
pub struct DownloadMarks {
    pub running: Vec<DownloadMark>,
    /// Downloads finished per source since this process started: a count that goes up is news.
    pub finished: Vec<(&'static str, u32)>,
}
#[derive(Debug, PartialEq)]
enum News {
    /// Only how far something is.
    Progress,
    /// A source came or went, or its size became known: another picture.
    Shape,
}
impl DownloadMarks {
    /// From the list shown before to the one shown now; what a reader has to do, if anything.
    fn step(
        &mut self,
        before: &[Download],
        now: &[Download],
        program: &dyn Fn(&str) -> Option<&'static str>,
    ) -> Option<News> {
        let source = |d: &Download| program(&d.key).unwrap_or(d.source);
        let running = now
            .iter()
            .filter(|d| !d.finished)
            .map(|d| DownloadMark {
                source: source(d),
                fraction: d.fraction().map(|f| (f * 200.).round() / 200.),
            })
            .collect();
        let mut ended = false;
        for d in now.iter().filter(|d| d.finished) {
            // A browser's file takes its real name (a new key) as it ends. A Steam game keeps
            // its key: with no run seen before, its manifest was only rewritten.
            let was = before.iter().find(|b| b.key == d.key);
            if was.map_or(d.source == "Steam", |b| b.finished) {
                continue;
            }
            ended = true;
            let by = source(d);
            match self.finished.iter_mut().find(|(s, _)| *s == by) {
                Some((_, n)) => *n = n.wrapping_add(1),
                None => self.finished.push((by, 1)),
            }
        }
        let shape = |marks: &[DownloadMark]| {
            let mut kinds: Vec<_> = marks
                .iter()
                .map(|m| (m.source, m.fraction.is_some()))
                .collect();
            kinds.sort_unstable();
            kinds.dedup();
            kinds
        };
        let was = std::mem::replace(&mut self.running, running);
        if shape(&was) != shape(&self.running) {
            Some(News::Shape)
        } else {
            (ended || was != self.running).then_some(News::Progress)
        }
    }
}

type Wake = Box<dyn Fn(bool) + Send>;
struct Board {
    marks: DownloadMarks,
    /// The newest worker: an older one still ending publishes nothing any more.
    owner: u32,
    wake: Option<Wake>,
}
static BOARD: Mutex<Board> = Mutex::new(Board {
    marks: DownloadMarks {
        running: Vec::new(),
        finished: Vec::new(),
    },
    owner: 0,
    wake: None,
});
static GENERATION: AtomicU32 = AtomicU32::new(0);
fn board() -> MutexGuard<'static, Board> {
    BOARD.lock().unwrap_or_else(|e| e.into_inner())
}
/// A live worker's place on the board; leaving it takes the running marks off.
pub(super) struct Publisher(u32);
impl Publisher {
    pub(super) fn new() -> Self {
        let owner = {
            let mut b = board();
            b.owner = b.owner.wrapping_add(1);
            b.owner
        };
        let new = Self(owner);
        // What a worker before it left running is not known to run any more.
        new.publish(&[], &[], &|_| None);
        new
    }
    /// `program` tells which browser holds the download with this key.
    pub(super) fn publish(
        &self,
        before: &[Download],
        now: &[Download],
        program: &dyn Fn(&str) -> Option<&'static str>,
    ) {
        let mut b = board();
        if b.owner != self.0 {
            return;
        }
        if let Some(news) = b.marks.step(before, now, program) {
            GENERATION.fetch_add(1, Ordering::Release);
            if let Some(wake) = &b.wake {
                wake(news == News::Shape);
            }
        }
    }
}
impl Drop for Publisher {
    fn drop(&mut self) {
        self.publish(&[], &[], &|_| None);
    }
}
pub fn download_marks() -> DownloadMarks {
    board().marks.clone()
}
/// Moves with every change of the marks.
pub fn download_generation() -> u32 {
    GENERATION.load(Ordering::Acquire)
}
/// `wake` runs on the live worker after each change; true: another set of sources, not only
/// more progress. One listener, the newest (the Dock part can start again). It must not read
/// the marks itself.
pub fn watch_downloads(wake: impl Fn(bool) + Send + 'static) {
    board().wake = Some(Box::new(wake));
}

#[cfg(test)]
mod tests {
    use super::*;
    const NONE: fn(&str) -> Option<&'static str> = |_| None;
    fn item(key: &str, source: &'static str, done: u64, total: u64, finished: bool) -> Download {
        Download {
            key: key.into(),
            name: "private.zip".into(),
            source,
            done,
            total,
            speed: 0.,
            finished,
        }
    }
    #[test]
    fn marks_tell_progress_from_a_new_picture_and_carry_no_name() {
        let mut m = DownloadMarks::default();
        let chrome = |done| item(r"c:\d\private.zip.crdownload", "Browser", done, 0, false);
        let steam = |done, total| item("steam:7", "Steam", done, total, false);
        assert_eq!(m.step(&[], &[], &NONE), None);
        assert_eq!(m.step(&[], &[chrome(0)], &NONE), Some(News::Shape));
        // A browser's bytes alone are no news: no size, nothing to move.
        assert_eq!(m.step(&[chrome(0)], &[chrome(900)], &NONE), None);
        // The same picture twice over: another file from the same browser.
        let two = [chrome(900), item("b.crdownload", "Browser", 1, 0, false)];
        assert_eq!(m.step(&[chrome(900)], &two, &NONE), Some(News::Progress));
        assert_eq!(m.step(&two, &[steam(0, 0)], &NONE), Some(News::Shape));
        // The size becomes known: the bar fills from now on.
        assert_eq!(
            m.step(&[steam(0, 0)], &[steam(100, 1000)], &NONE),
            Some(News::Shape)
        );
        assert_eq!(m.running[0].fraction, Some(0.1));
        assert_eq!(
            m.step(&[steam(100, 1000)], &[steam(101, 1000)], &NONE),
            None
        );
        assert_eq!(
            m.step(&[steam(101, 1000)], &[steam(500, 1000)], &NONE),
            Some(News::Progress)
        );
        assert!(!format!("{m:?}").contains("private"));
    }
    #[test]
    fn a_finished_download_counts_once_and_a_second_one_again() {
        let mut m = DownloadMarks::default();
        let part = item("a.zip.crdownload", "Browser", 9, 0, false);
        let done = item("a.zip", "Browser", 9, 9, true);
        for n in 1..=2 {
            m.step(&[], std::slice::from_ref(&part), &NONE);
            m.step(
                std::slice::from_ref(&part),
                std::slice::from_ref(&done),
                &NONE,
            );
            assert_eq!(m.finished, [("Browser", n)]);
            // Kept on the list for 8 s, then gone: no news either way.
            assert_eq!(
                m.step(
                    std::slice::from_ref(&done),
                    std::slice::from_ref(&done),
                    &NONE
                ),
                None
            );
            assert_eq!(m.step(std::slice::from_ref(&done), &[], &NONE), None);
            assert_eq!(m.finished, [("Browser", n)]);
        }
        // Cancelled: it leaves, nothing finished.
        m.step(&[], std::slice::from_ref(&part), &NONE);
        assert_eq!(m.step(&[part], &[], &NONE), Some(News::Shape));
        assert_eq!(m.finished, [("Browser", 2)]);
        // A Steam game counts only after it was seen running; its second update counts again.
        let (run, end) = (
            item("steam:7", "Steam", 5, 10, false),
            item("steam:7", "Steam", 10, 10, true),
        );
        assert_eq!(m.step(&[], std::slice::from_ref(&end), &NONE), None);
        for n in 1..=2 {
            m.step(&[], std::slice::from_ref(&run), &NONE);
            m.step(
                std::slice::from_ref(&run),
                std::slice::from_ref(&end),
                &NONE,
            );
            assert_eq!(m.finished[1], ("Steam", n));
        }
    }
    #[test]
    fn a_known_browser_is_named_and_its_end_counted_for_it_alone() {
        let mut m = DownloadMarks::default();
        let part = [item("a.zip.crdownload", "Browser", 9, 0, false)];
        let done = [item("a.zip", "Browser", 9, 9, true)];
        let edge: fn(&str) -> Option<&'static str> = |_| Some("msedge");
        assert_eq!(m.step(&[], &part, &NONE), Some(News::Shape));
        // Found on a later read: another picture, now under one browser.
        assert_eq!(m.step(&part, &part, &edge), Some(News::Shape));
        assert_eq!(m.running[0].source, "msedge");
        m.step(&part, &done, &edge);
        assert_eq!(m.finished, [("msedge", 1)]);
    }
    #[test]
    fn only_the_newest_worker_publishes() {
        use std::sync::Arc;
        let heard = Arc::new(Mutex::new(Vec::new()));
        let log = heard.clone();
        watch_downloads(move |shape| log.lock().expect("log").push(shape));
        let run = [item("steam:7", "Steam", 1, 4, false)];
        let old = Publisher::new();
        old.publish(&[], &run, &NONE);
        assert_eq!(download_marks().running.len(), 1);
        let new = Publisher::new();
        new.publish(&[], &run, &NONE);
        let at = download_generation();
        // The old one ends after the new one's first word: it takes nothing away.
        drop(old);
        assert_eq!(
            (download_generation(), download_marks().running.len()),
            (at, 1)
        );
        drop(new);
        assert!(download_marks().running.is_empty() && download_generation() != at);
        assert_eq!(*heard.lock().expect("log"), [true; 4]);
        board().wake = None;
    }
}
