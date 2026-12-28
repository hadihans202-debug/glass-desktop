//! A tapped battery run: Windows' energy log is read on a worker while the page shows a calm
//! light, and what it says is kept only while that page is open.
use super::more::Done;
use super::*;
use crate::ui::panel::{RunUse, started};
use glass_sys::battery_use::{self, Found};
use std::sync::atomic::{AtomicBool, Ordering};

/// Windows logs in slots of up to an hour, stamped at their end.
const SLOT: u64 = 3600;

/// The one read that runs; dropping it stops the read.
#[derive(Default)]
pub(super) struct Reader(Option<Arc<AtomicBool>>);
impl Reader {
    fn start(&mut self) -> Arc<AtomicBool> {
        self.stop();
        self.0.insert(Arc::default()).clone()
    }
    fn stop(&mut self) {
        if let Some(s) = self.0.take() {
            s.store(true, Ordering::Relaxed);
        }
    }
}
impl Drop for Reader {
    fn drop(&mut self) {
        self.stop();
    }
}

/// Unix seconds from the run's start to the end of its last slot, short of the next run.
fn span(m: &Model, i: usize) -> Option<[i64; 2]> {
    let r = m.stats.runs.get(i)?;
    let seen = r.seen.duration_since(std::time::UNIX_EPOCH).ok()?;
    let end = (seen.as_secs() + SLOT) as i64;
    let next = m.stats.runs.get(i + 1).and_then(started);
    Some([started(r)?, next.map_or(end, |n| end.min(n))])
}

impl App<'_> {
    /// Run `i` was tapped: its graph shows, and what used it is read once.
    pub(super) fn pick_run(&mut self, i: usize) -> Result<()> {
        self.model.run_pick = Some(i);
        self.model.touch_at = None;
        // Nothing new runs during a game.
        if let Some(times) = span(&self.model, i).filter(|_| !self.in_game()) {
            let known = |u: &(i64, RunUse)| u.0 == times[0] && !refused(&u.1);
            if !self.model.run_use.iter().any(known) {
                self.model
                    .run_use
                    .retain(|u| u.0 != times[0] && !matches!(u.1, RunUse::Reading));
                self.model.run_use.push((times[0], RunUse::Reading));
                let (stop, preview) = (self.run_reader.start(), self.preview);
                self.job(move || {
                    Done::RunUse(
                        times[0],
                        if preview {
                            panel::sample_use()
                        } else {
                            read(times, &stop)
                        },
                    )
                });
            }
        }
        self.redraw_panel()
    }
    /// The answer, unless its page is gone or another run was tapped since.
    pub(super) fn run_used(&mut self, at: i64, found: Found) -> Result<()> {
        let waits = |u: &&mut (i64, RunUse)| u.0 == at && matches!(u.1, RunUse::Reading);
        let Some(u) = self.model.run_use.iter_mut().find(waits) else {
            return Ok(());
        };
        u.1 = RunUse::Found(found);
        self.redraw_panel()
    }
    /// The page is left, the panel closed or a game began: the names go, a read stops.
    pub(super) fn forget_runs(&mut self) {
        self.run_reader.stop();
        self.model.run_use.clear();
    }
}
/// No answer yet: another tap tries again.
fn refused(u: &RunUse) -> bool {
    matches!(u, RunUse::Found(Found::Refused | Found::NeedsHelper))
}

fn read(times: [i64; 2], stop: &AtomicBool) -> Found {
    use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx};
    // SAFETY: this job's own thread; the shell's names and icons need COM.
    let _ = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
    battery_use::read(times, &|| stop.load(Ordering::Relaxed))
}

#[cfg(test)]
mod tests {
    use super::*;
    type R = std::result::Result<(), Box<dyn std::error::Error>>;

    /// Preview (made-up apps, no read) on a hidden window: a tap reads once, a late answer for a
    /// page that is gone is dropped, and leaving or closing forgets every name.
    #[test]
    fn a_tap_reads_once_and_leaving_forgets() -> R {
        let ui = Ui::new_proof()?;
        let mut app = super::super::tests::closing_home(&ui);
        app.model = crate::ui::tests::model(false);
        app.model.view = View::Session;
        app.panel.as_mut().ok_or("panel")?.closing = None;
        let at = |app: &App, i: usize| span(&app.model, i).map(|t| t[0]).ok_or("a run");
        let newest = app.model.stats.runs.len() - 1;
        let (a, b) = (at(&app, newest)?, at(&app, newest - 1)?);

        app.pick_run(newest)?;
        assert_eq!(app.model.run_use, [(a, RunUse::Reading)]);
        // Another run: the first read stops and its answer is not waited for.
        let first = app.run_reader.0.clone().ok_or("a read")?;
        app.pick_run(newest - 1)?;
        assert!(first.load(Ordering::Relaxed));
        assert_eq!(app.model.run_use, [(b, RunUse::Reading)]);
        app.run_used(a, panel::sample_use())?;
        assert_eq!(app.model.run_use, [(b, RunUse::Reading)]);
        app.run_used(b, panel::sample_use())?;
        let known = [(b, RunUse::Found(panel::sample_use()))];
        assert_eq!(app.model.run_use, known);
        // Known: no second read.
        app.run_reader.stop();
        app.pick_run(newest - 1)?;
        assert!(app.run_reader.0.is_none());
        assert_eq!(app.model.run_use, known);

        app.show_view(View::Home)?;
        assert!(app.model.run_use.is_empty(), "the page was left");
        // No hand is back on the page before what left it has gone.
        let gone = Instant::now() + Duration::from_millis(600);
        while Instant::now() < gone {
            glass_ui::Input::pump(&mut [])?;
            std::thread::sleep(Duration::from_millis(8));
        }
        app.run_used(b, panel::sample_use())?;
        assert!(app.model.run_use.is_empty(), "a late answer");
        app.model.view = View::Session;
        app.pick_run(newest)?;
        app.close_panel();
        assert!(app.model.run_use.is_empty(), "the panel closed");

        // In a game nothing is read.
        app.model.status.game = true;
        app.pick_run(newest)?;
        assert!(app.model.run_use.is_empty());
        Ok(())
    }

    #[test]
    fn a_run_without_an_answer_is_asked_again() {
        assert!(refused(&RunUse::Found(Found::Refused)));
        assert!(refused(&RunUse::Found(Found::NeedsHelper)));
        assert!(!refused(&RunUse::Found(Found::TooLittle)) && !refused(&RunUse::Reading));
    }

    #[test]
    fn a_run_ends_where_the_next_begins() -> R {
        let mut m = crate::ui::tests::model(false);
        let mut runs = (*m.stats.runs).clone();
        runs.truncate(2);
        let start = runs[0].points[0].when;
        runs[0].seen = start + Duration::from_secs(600);
        runs[1].points[0].when = start + Duration::from_secs(1200);
        runs[1].seen = start + Duration::from_secs(1300);
        m.stats.runs = Arc::new(runs);
        let len = |i| span(&m, i).map(|t| t[1] - t[0]);
        assert_eq!((len(0), len(1), len(2)), (Some(1200), Some(3700), None));
        Ok(())
    }
}
