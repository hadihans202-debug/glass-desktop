//! A plan with an end: holding or right-clicking its icon opens the row of end times, the ring
//! round it drains, and a line in the footer says when it is over.
use super::*;

/// How long an icon is held before the row opens.
const HOLD: Duration = Duration::from_millis(450);

/// An icon held down: when its row opens, and that it did (its release is no click).
#[derive(Default)]
pub(super) struct Hold {
    due: Option<(Instant, Plan)>,
    opened: bool,
}
impl Hold {
    pub(super) fn press(&mut self, plan: Option<Plan>, now: Instant) {
        *self = Self {
            due: plan.map(|p| (now + HOLD, p)),
            opened: false,
        };
    }
    /// The button is up or the pointer moved on. True: the row opened under this press.
    pub(super) fn end(&mut self) -> bool {
        self.due = None;
        std::mem::take(&mut self.opened)
    }
    pub(super) fn at(&self) -> Option<Instant> {
        self.due.map(|d| d.0)
    }
    fn fire(&mut self, now: Instant) -> Option<Plan> {
        let (_, plan) = self.due.take_if(|d| now >= d.0)?;
        self.opened = true;
        Some(plan)
    }
}

impl App<'_> {
    pub(super) fn plan_at(&self, id: usize) -> Option<Plan> {
        match self.panel.as_ref()?.frame.act(id)? {
            Act::Plan(p) => Some(p),
            _ => None,
        }
    }
    pub(super) fn hold_step(&mut self, now: Instant) -> Result<()> {
        match self.hold.fire(now) {
            Some(plan) => {
                self.press(Which::Panel, None)?;
                self.time_plan(Some(plan))
            }
            None => Ok(()),
        }
    }
    /// Opens the row of end times for `plan`, or closes it.
    pub(super) fn time_plan(&mut self, plan: Option<Plan>) -> Result<()> {
        let busy = self.model.switching.as_ref().is_some_and(|s| !s.done);
        if let Some(p) = plan.filter(|p| busy || !panel::can_end(&self.model, *p)) {
            if busy {
                return Ok(());
            }
            self.model.timing = None;
            let line = format!("{} has no other mode to go back to", plan_title(p));
            self.footer_note(&line)?;
            self.start_note_timer();
            return Ok(());
        }
        if std::mem::replace(&mut self.model.timing, plan) == plan {
            return Ok(());
        }
        self.redraw_panel()
    }
    /// The mode from before is on again.
    pub(super) fn timed_over(&mut self, d: &core::Done) -> Result<()> {
        let landed = matches!(d.outcome, Outcome::Confirmed | Outcome::Already);
        let Some(mode) = d.request.mode.filter(|_| landed) else {
            return Ok(()); // core asks again
        };
        let line = format!("Time is up{DOT}back to {}", self.model.title_of(mode));
        self.footer_note(&line)?;
        if self.panel.is_some() {
            self.start_note_timer();
        }
        Ok(())
    }
}

/// The ring of a plan with an end: it sweeps in when new, then follows the time left with each
/// redraw of the open panel (nothing of its own runs).
pub(in crate::ui) fn timed_ring(
    host: &Host,
    old: Option<&Frame>,
    new: &Frame,
    motion: Motion,
) -> Result<()> {
    let Some((key, ring)) = new.marks.ring else {
        return Ok(());
    };
    if old.and_then(|f| f.marks.ring).map(|r| r.0) != Some(key) {
        let empty = glass_ui::Ring {
            progress: 0.,
            ms: 0.,
            ..ring
        };
        host.ring(key, empty, motion)?;
    }
    Ok(host.ring(key, ring, motion)?)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_held_icon_opens_its_row_once_and_its_release_is_no_click() {
        let (now, mut h) = (Instant::now(), Hold::default());
        h.press(Some(Plan::Turbo), now);
        assert_eq!(h.fire(now + HOLD / 2), None);
        assert!(!h.end(), "a click stays a click");
        assert_eq!(h.fire(now + HOLD), None, "let go in time");
        h.press(Some(Plan::Turbo), now);
        assert_eq!(h.at(), Some(now + HOLD));
        assert_eq!(h.fire(now + HOLD), Some(Plan::Turbo));
        assert_eq!((h.at(), h.fire(now + 2 * HOLD)), (None, None));
        assert!(h.end() && !h.end());
        h.press(None, now);
        assert_eq!(h.at(), None, "another target");
    }

    /// Hidden window: a right click opens the row, Esc closes the row and not the panel, a held
    /// icon's release is no pick, and a time asks core for that plan with that end.
    #[test]
    fn right_click_hold_and_esc() -> std::result::Result<(), Box<dyn std::error::Error>> {
        let ui = Ui::new_proof()?;
        let mut app = super::super::tests::closing_home(&ui);
        let (tx, asked) = mpsc::channel();
        app.tx = tx;
        app.model = crate::ui::tests::model(true);
        app.panel.as_mut().ok_or("panel")?.closing = None;
        app.redraw_panel()?;
        let id = |app: &App, a: &Act| {
            let hit = app.panel.as_ref().and_then(|p| p.frame.find(a));
            hit.map(|h| h.id).ok_or("a target")
        };
        let turbo = id(&app, &Act::Plan(Plan::Turbo))?;

        app.on_ui(Which::Panel, Ui_::Context(turbo))?;
        assert_eq!(app.model.timing, Some(Plan::Turbo));
        app.on_ui(Which::Panel, Ui_::Close)?;
        assert_eq!(app.model.timing, None);
        let open = |app: &App| app.panel.as_ref().is_some_and(|p| p.closing.is_none());
        assert!(open(&app), "Esc closed only the row");

        // The plan in force has nothing to come back to: a line says so.
        let work = id(&app, &Act::Plan(Plan::Work))?;
        app.on_ui(Which::Panel, Ui_::Context(work))?;
        assert_eq!(app.model.timing, None);
        assert!(app.model.switching.take().is_some_and(|s| s.done && s.ok));

        app.on_ui(Which::Panel, Ui_::Press(turbo))?;
        app.hold_step(Instant::now() + HOLD)?;
        assert_eq!(app.model.timing, Some(Plan::Turbo));
        app.on_ui(Which::Panel, Ui_::Activate(turbo))?;
        assert_eq!(app.model.timing, Some(Plan::Turbo), "the release");
        assert!(asked.try_recv().is_err(), "nothing was picked yet");

        let until = core::Until::Minutes(30);
        let half = id(&app, &Act::PlanFor(Plan::Turbo, until))?;
        app.on_ui(Which::Panel, Ui_::Activate(half))?;
        assert_eq!(app.model.timing, None);
        assert!(matches!(asked.try_recv(),
            Ok(Cmd::PlanFor(Plan::Turbo, Some(true), u)) if u == until));
        Ok(())
    }

    #[test]
    fn its_end_is_said_in_the_footer() -> std::result::Result<(), Box<dyn std::error::Error>> {
        let ui = Ui::new_proof()?;
        let mut app = super::super::tests::closing_home(&ui);
        app.panel = None;
        app.model = crate::ui::tests::model(true);
        let done = |outcome| {
            Reply::Done(core::Done {
                id: 9,
                request: core::Request {
                    origin: core::Origin::Back,
                    ..core::Request::manual(Some(3), None)
                },
                outcome,
                actual: Some(3),
            })
        };
        app.on_reply(done(Outcome::TimedOut))?;
        assert!(app.model.switching.is_none(), "core asks again");
        app.on_reply(done(Outcome::Confirmed))?;
        let line = app.model.switching.as_ref().map(|s| s.line.as_str());
        assert_eq!(line, Some("Time is up · back to Work"));
        assert!(app.clear_switch.is_none(), "it waits for the panel");
        Ok(())
    }
}
