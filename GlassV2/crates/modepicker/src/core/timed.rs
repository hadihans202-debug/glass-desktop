//! A mode with an end: a plan picked for 30 minutes, an hour or until the charger comes or goes,
//! then the mode from before. The return is one line in state.txt, so it survives a restart. It
//! gives way to every other pick: by hand, a planner step, G-Helper's own change, the automatic
//! plan after a charger change.
use super::*;

/// When a timed mode ends.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Until {
    Minutes(u32),
    Unplugged,
    PluggedIn,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Timed {
    pub mode: i32,
    /// The mode it returns to, and the GPU mode it had.
    pub back: i32,
    gpu: i32,
    pub until: Until,
    pub start: u64,
    /// None: the charger has not changed yet.
    pub end: Option<u64>,
    /// This pick turned the RTX off and the owner picked no graphics since.
    eco_ours: bool,
    /// How often the way back has failed.
    failed: u8,
}

const KEY: &str = "timed_mode";
/// How often a return is tried (on the 30 s tick: about 10 minutes of trying). Counted, not
/// timed: a game or sleep in between must not use it up.
const TRIES: u8 = 20;

impl Timed {
    fn line(&self) -> String {
        let until = match self.until {
            Until::Minutes(m) => m.to_string(),
            Until::Unplugged => "unplugged".into(),
            Until::PluggedIn => "plugged".into(),
        };
        let end = self.end.unwrap_or(0);
        let Self {
            mode,
            back,
            gpu,
            start,
            eco_ours,
            ..
        } = self;
        let eco = u8::from(*eco_ours);
        format!("{mode},{back},{gpu},{until},{start},{end},{eco}")
    }
    fn parse(line: &str) -> Option<Self> {
        let v: Vec<&str> = line.split(',').collect();
        let [mode, back, gpu, until, start, end, eco] = v[..] else {
            return None;
        };
        let end: u64 = end.parse().ok()?;
        Some(Self {
            mode: mode.parse().ok()?,
            back: back.parse().ok()?,
            gpu: gpu.parse().ok()?,
            until: match until {
                "unplugged" => Until::Unplugged,
                "plugged" => Until::PluggedIn,
                m => Until::Minutes(m.parse().ok()?),
            },
            start: start.parse().ok()?,
            end: (end > 0).then_some(end),
            eco_ours: eco == "1",
            failed: 0,
        })
    }
    /// Time left in ms; None for the kinds that wait for the charger.
    pub fn left(&self, now: u64) -> Option<u64> {
        matches!(self.until, Until::Minutes(_)).then(|| self.end.unwrap_or(now).saturating_sub(now))
    }
    /// The part of its time that is left: a full ring until the charger ends it.
    pub fn share(&self, now: u64) -> f32 {
        let (Some(left), Some(end)) = (self.left(now), self.end) else {
            return if self.end.is_some() { 0. } else { 1. };
        };
        (left as f64 / end.saturating_sub(self.start).max(1) as f64).clamp(0., 1.) as f32
    }
    /// G-Helper switches by itself as the charger changes; that is not a pick.
    fn charger_settling(&self, now: u64) -> bool {
        !matches!(self.until, Until::Minutes(_))
            && self.end.is_some_and(|e| now < e + 2 * AUTO_PLAN_MS)
    }
}

impl<B: Backend> Picker<B> {
    pub fn timed(&self) -> Option<Timed> {
        self.timed
    }

    /// A plan until `until`, then the mode from before. Same return as [`Picker::choose`]; it is
    /// not remembered as the pick for this power source.
    pub fn choose_for(
        &mut self,
        plan: Plan,
        ac: Option<bool>,
        until: Until,
        now: u64,
    ) -> Option<(u64, bool)> {
        // Timed on top of timed: still the mode from before the first.
        let first = self.wanted.map(|w| w.1).or(self.timed);
        let live = self.live.as_ref()?;
        let (back, gpu) = match first {
            // (Graphics he picked by hand since are what it goes back to now.)
            Some(t) if t.gpu == UNKNOWN => (t.back, live.gpu),
            Some(t) => (t.back, t.gpu),
            None => (live.mode?, live.gpu),
        };
        let mode = plan.mode(live)?;
        if mode == back {
            return self.choose(plan, ac); // nothing to come back to
        }
        let turns_off = matches!(
            plan,
            Plan::Silent | Plan::MaxBattery | Plan::LowPowerCharging
        ) && self.auto_gpu(mode).0 == Some(ECO);
        let queued = self.queue_plan(plan, ac, Origin::Manual)?;
        self.jobs.retain(|j| j.1 != Job::AutoPlan);
        let end = match until {
            Until::Minutes(m) => Some(now + u64::from(m) * MIN),
            Until::Unplugged | Until::PluggedIn => None,
        };
        let timed = Timed {
            mode,
            back,
            gpu,
            until,
            start: now,
            end,
            eco_ours: turns_off || first.is_some_and(|t| t.eco_ours),
            failed: 0,
        };
        self.wanted = Some((queued.0, timed));
        Some(queued)
    }

    /// Saves it and sets its one timer; None forgets both.
    pub(super) fn set_timed(&mut self, t: Option<Timed>) {
        if self.timed.is_none() && t.is_none() {
            return;
        }
        self.timed = t;
        self.jobs.retain(|j| j.1 != Job::TimedEnd);
        let Some(t) = t else {
            return self.state.remove(KEY);
        };
        self.state.set(KEY, t.line());
        if let Some(end) = t.end {
            self.schedule(Job::TimedEnd, end);
        }
    }
    /// The owner picked the graphics by hand: the way back leaves them alone.
    pub(super) fn timed_gpu_picked(&mut self) {
        if let Some((_, t)) = &mut self.wanted {
            (t.eco_ours, t.gpu) = (false, UNKNOWN);
        }
        if let Some(t) = self.timed {
            let t = Timed {
                eco_ours: false,
                gpu: UNKNOWN,
                ..t
            };
            self.timed = Some(t);
            self.state.set(KEY, t.line());
        }
    }

    /// Another pick is in charge.
    pub(super) fn drop_timed(&mut self) {
        self.wanted = None;
        self.set_timed(None);
    }

    /// At start, before the first read (which drops it when another mode is on).
    pub(super) fn load_timed(&mut self, ac: Option<bool>, now: u64) {
        let Some(line) = self.state.get(KEY) else {
            return;
        };
        let mut on = Timed::parse(line).filter(|t| {
            t.start <= now
                && match t.until {
                    Until::Minutes(_) => t.end.is_some(),
                    // The charger changed while ModePicker was off.
                    Until::Unplugged => t.end.is_none() && ac != Some(false),
                    Until::PluggedIn => t.end.is_none() && ac != Some(true),
                }
        });
        // Its time ran out while ModePicker was off: the way back is due now.
        if let Some(end) = on.as_mut().and_then(|t| t.end.as_mut()) {
            *end = (*end).max(now);
        }
        if on.is_none() {
            self.state.remove(KEY);
        }
        self.set_timed(on);
    }

    /// A mode was read back.
    pub(super) fn timed_seen(&mut self, mode: i32, now: u64) {
        if self
            .timed
            .is_some_and(|t| t.mode != mode && !t.charger_settling(now))
        {
            self.set_timed(None);
        }
    }

    /// The charger came or went: true when that is the end this one waits for.
    pub(super) fn timed_on_ac(&mut self, now: u64) -> bool {
        let Some(t) = self.timed else { return false };
        if matches!(t.until, Until::Minutes(_)) {
            return false;
        }
        // After G-Helper's own switch, like the automatic plan.
        let end = Some(now + AUTO_PLAN_MS);
        self.set_timed(Some(Timed { end, ..t }));
        true
    }

    /// Every tick: queues the way back once its time is over. A game keeps its mode; the next
    /// tick after it asks again. Some: it was given up.
    pub(super) fn end_timed(&mut self, now: u64) -> Option<Notice> {
        let over = |t: &Timed| t.end.is_some_and(|e| e <= now);
        if !self.timed.as_ref().is_some_and(over) || self.backend.game_running() {
            return None;
        }
        self.refresh(now); // a change by hand in G-Helper since then wins
        let t = self.timed.filter(over)?;
        if t.failed >= TRIES {
            self.set_timed(None);
            return Some(Notice::TimedGaveUp);
        }
        let gpu = match (t.gpu, self.gpu()) {
            // Only what this pick turned off itself, and never on the battery.
            (STANDARD, ECO) if t.eco_ours && self.ac == Some(true) => Some(STANDARD),
            (ECO, STANDARD) => {
                let screen = self.backend.screen_on_rtx();
                let apps = !screen && self.backend.rtx_apps().is_none_or(|a| !a.is_empty());
                (gpu_action(true, false, false, apps, screen) == GpuAction::PlanAndGpu)
                    .then_some(ECO)
            }
            _ => None,
        };
        self.queue.push(Request {
            origin: Origin::Back,
            ..Request::manual(Some(t.back), gpu)
        });
        None
    }

    /// A request finished: a timed one starts its time, any other mode ends it.
    pub(super) fn timed_done(&mut self, d: &Done) {
        if d.request.mode.is_none() {
            return;
        }
        let ok = matches!(d.outcome, Outcome::Confirmed | Outcome::Already);
        if let Some((_, t)) = self.wanted.take_if(|w| w.0 == d.id) {
            // A slow or failed graphics switch: the mode is on all the same, so its time runs.
            if ok || d.actual == Some(t.mode) {
                self.set_timed(Some(t));
            }
            return;
        }
        if ok {
            self.set_timed(None);
        } else if d.request.origin == Origin::Back
            && let Some(t) = &mut self.timed
        {
            t.failed += 1;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const T0: u64 = 1_800_000_000_000;
    const HALF: Until = Until::Minutes(30);
    const END: u64 = T0 + 30 * MIN;

    fn picker() -> Picker<Fake> {
        Picker::new(
            Fake::new(BALANCED, STANDARD),
            State::memory(),
            Arc::default(),
            T0,
        )
    }
    fn run(p: &mut Picker<Fake>, now: u64) -> Vec<Done> {
        std::iter::from_fn(|| p.work(Duration::ZERO, now)).collect()
    }
    /// Turbo for `until`, on.
    fn turbo(until: Until) -> Picker<Fake> {
        let mut p = picker();
        p.choose_for(Plan::Turbo, p.ac(), until, T0).expect("sent");
        run(&mut p, T0);
        assert_eq!((p.mode(), p.backend.modes_sent.len()), (Some(TURBO), 1));
        assert!(p.timed().is_some());
        p
    }
    /// Nothing is left of it: no saved line, no timer, and its end sends nothing.
    fn cancelled(mut p: Picker<Fake>, what: &str) {
        assert_eq!(p.timed(), None, "{what}");
        assert_eq!(p.state.get(KEY), None, "{what}");
        assert_eq!(p.next_job(), None, "{what}: a timer");
        let sent = p.backend.modes_sent.clone();
        p.tick(END + MIN);
        run(&mut p, END + MIN);
        assert_eq!(p.backend.modes_sent, sent, "{what}");
    }

    #[test]
    fn it_ends_in_the_mode_from_before() {
        let mut p = turbo(HALF);
        assert_eq!(p.next_job(), Some(END), "one timer");
        assert_eq!(
            p.state.get("last_pick_ac"),
            None,
            "not the pick for this source"
        );
        let t = p.timed().expect("on");
        assert_eq!(t.left(T0 + 10 * MIN), Some(20 * MIN));
        assert!((t.share(T0 + 15 * MIN) - 0.5).abs() < 0.001);
        p.tick(END - 1);
        assert!(run(&mut p, END - 1).is_empty(), "not before its end");
        p.tick(END);
        let d = run(&mut p, END);
        assert_eq!(d[0].request.origin, Origin::Back);
        assert_eq!((d[0].outcome, p.mode()), (Outcome::Confirmed, Some(0)));
        assert_eq!(p.history()[0].reason, Reason::Timed);
        assert_eq!(p.backend.gpus_sent, [] as [i32; 0]);
        cancelled(p, "over");
        assert_eq!(picker().next_job(), None, "no timer without one");
    }

    #[test]
    fn the_gpu_comes_back_only_when_it_is_free() {
        for (busy, gpus) in [(false, vec![STANDARD, ECO]), (true, vec![STANDARD])] {
            let mut p = Picker::new(Fake::new(SILENT, ECO), State::memory(), Arc::default(), T0);
            p.choose_for(Plan::Turbo, p.ac(), HALF, T0).expect("sent");
            run(&mut p, T0);
            if busy {
                p.backend.rtx_apps = Some(vec![("render".into(), 1)]);
            }
            p.tick(END);
            run(&mut p, END);
            assert_eq!((p.mode(), &p.backend.gpus_sent), (Some(SILENT), &gpus));
        }
    }

    #[test]
    fn every_other_pick_cancels_it() {
        let mut p = turbo(HALF);
        p.choose(Plan::Silent, Some(true)).expect("sent");
        assert_eq!(p.timed(), None, "at once");
        run(&mut p, T0 + MIN);
        p.state.remove("last_pick_ac");
        cancelled(p, "a pick by hand");

        let mut p = turbo(HALF);
        p.choose(Plan::Turbo, None).expect("sent");
        run(&mut p, T0 + MIN);
        cancelled(p, "the same mode by hand: it stays");

        let mut p = turbo(HALF);
        p.switch(SILENT, None);
        run(&mut p, T0 + MIN);
        cancelled(p, "--mode");

        // A game profile or a planner step, also when it wants the mode that is on.
        for mode in [SILENT, TURBO] {
            let mut p = turbo(HALF);
            p.queue().push(Request::manual(Some(mode), None));
            run(&mut p, T0 + MIN);
            cancelled(p, "a profile");
        }

        let mut p = turbo(HALF);
        p.backend.config.as_mut().expect("config").mode = Some(SILENT);
        p.on(Event::ConfigChanged, T0 + MIN);
        cancelled(p, "G-Helper's own change");
    }

    #[test]
    fn a_gpu_change_keeps_it() {
        let mut p = turbo(HALF);
        p.gpu_request(ECO);
        run(&mut p, T0 + MIN);
        assert!(p.timed().is_some());
    }

    #[test]
    fn the_automatic_charger_plan_cancels_a_timed_kind() {
        let mut p = turbo(HALF);
        p.state.set("last_pick_battery", "Silent");
        p.backend.battery.ac = Some(false);
        p.on(Event::Ac(false), T0 + MIN);
        assert!(p.timed().is_some(), "until that rule runs");
        p.tick(T0 + MIN + AUTO_PLAN_MS);
        run(&mut p, T0 + 2 * MIN);
        assert_eq!(p.mode(), Some(SILENT));
        cancelled(p, "the charger rule");

        // With no plan saved for the battery that rule does nothing, so the time runs on.
        let mut p = turbo(HALF);
        p.backend.battery.ac = Some(false);
        p.on(Event::Ac(false), T0 + MIN);
        p.tick(T0 + MIN + AUTO_PLAN_MS);
        assert!(p.timed().is_some());
    }

    #[test]
    fn until_the_charger_changes() {
        for (until, ac) in [(Until::Unplugged, true), (Until::PluggedIn, false)] {
            let mut fake = Fake::new(BALANCED, STANDARD);
            fake.battery.ac = Some(ac);
            let mut p = Picker::new(fake, State::memory(), Arc::default(), T0);
            p.choose_for(Plan::Turbo, Some(ac), until, T0).expect("on");
            run(&mut p, T0);
            assert_eq!(p.next_job(), None, "it waits without a timer");
            assert_eq!(p.timed().map(|t| t.share(T0 + 60 * MIN)), Some(1.));
            // The plan saved for the other source does not run over the return.
            p.state.set(pick_key(!ac), "Silent");
            p.backend.battery.ac = Some(!ac);
            let at = T0 + 90 * MIN;
            p.on(Event::Ac(!ac), at);
            // G-Helper switches by itself first.
            p.backend.config.as_mut().expect("config").mode = Some(3);
            p.on(Event::ConfigChanged, at + SEC);
            assert!(p.timed().is_some());
            p.tick(at + AUTO_PLAN_MS);
            let d = run(&mut p, at + AUTO_PLAN_MS);
            assert_eq!(d.len(), 1);
            assert_eq!((p.mode(), p.timed()), (Some(BALANCED), None));
        }
    }

    #[test]
    fn a_game_keeps_the_mode_until_it_ends() {
        let mut p = turbo(HALF);
        p.backend.game = true;
        p.tick(END);
        assert!(run(&mut p, END).is_empty());
        assert_eq!(p.next_job(), None, "no timer of its own while it plays");
        p.backend.game = false;
        p.tick(END + 60 * MIN);
        run(&mut p, END + 60 * MIN);
        assert_eq!((p.mode(), p.timed()), (Some(BALANCED), None));
    }

    #[test]
    fn a_pick_that_fails_leaves_no_return() {
        let mut p = picker();
        p.backend.write_fault = Some(Fault::Preview);
        p.choose_for(Plan::Turbo, None, HALF, T0).expect("queued");
        run(&mut p, T0);
        cancelled(p, "never switched");
    }

    #[test]
    fn a_return_that_fails_is_tried_again_for_a_while() {
        let mut p = turbo(HALF);
        p.backend.write_fault = Some(Fault::Unavailable);
        p.tick(END);
        run(&mut p, END);
        assert!(p.timed().is_some());
        let mut q = turbo(HALF);
        p.backend.write_fault = None;
        p.tick(END + 30 * SEC);
        run(&mut p, END + 30 * SEC);
        assert_eq!((p.mode(), p.timed()), (Some(BALANCED), None));
        // One failure, then an hour of game or sleep: still tried again.
        q.backend.write_fault = Some(Fault::Unavailable);
        q.tick(END);
        run(&mut q, END);
        q.backend.write_fault = None;
        q.backend.game = true;
        q.tick(END + 60 * MIN);
        q.backend.game = false;
        q.tick(END + 61 * MIN);
        run(&mut q, END + 61 * MIN);
        assert_eq!((q.mode(), q.timed()), (Some(BALANCED), None));
        // It never works: given up after its tries.
        let mut r = turbo(HALF);
        r.backend.write_fault = Some(Fault::Unavailable);
        for i in 0..u64::from(TRIES) {
            let at = END + i * 30 * SEC;
            assert!(r.tick(at).is_empty());
            run(&mut r, at);
            assert!(r.timed().is_some());
        }
        assert_eq!(r.tick(END + 20 * MIN), [Notice::TimedGaveUp]);
        assert_eq!(r.timed(), None);
    }

    #[test]
    fn a_gpu_that_fails_keeps_the_way_back() {
        let mut p = Picker::new(Fake::new(SILENT, ECO), State::memory(), Arc::default(), T0);
        p.backend.gpu_fault = Some(Fault::Unavailable);
        p.choose_for(Plan::Turbo, p.ac(), HALF, T0).expect("sent");
        let d = run(&mut p, T0);
        assert_eq!(d[0].outcome, Outcome::Failed(Fault::Unavailable));
        assert_eq!(
            (p.mode(), p.timed().map(|t| t.mode)),
            (Some(TURBO), Some(TURBO))
        );
    }

    #[test]
    fn the_way_back_never_switches_the_rtx_on_behind_his_back() {
        // Unplugged, and G-Helper turned the RTX off itself.
        let mut p = turbo(Until::Unplugged);
        p.backend.battery.ac = Some(false);
        p.backend.config.as_mut().expect("config").gpu = ECO;
        p.on(Event::Ac(false), T0 + MIN);
        p.tick(T0 + MIN + AUTO_PLAN_MS);
        run(&mut p, T0 + 2 * MIN);
        assert_eq!(
            (p.mode(), p.gpu(), p.backend.gpus_sent.len()),
            (Some(BALANCED), ECO, 0)
        );
        // He picked Eco himself.
        let mut p = turbo(HALF);
        p.gpu_request(ECO);
        run(&mut p, T0 + MIN);
        p.tick(END);
        run(&mut p, END);
        assert_eq!(
            (p.mode(), &p.backend.gpus_sent),
            (Some(BALANCED), &vec![ECO])
        );
        // The timed Silent turned it off: that one comes back.
        let mut p = picker();
        p.choose_for(Plan::Silent, Some(true), HALF, T0)
            .expect("sent");
        run(&mut p, T0);
        p.tick(END);
        run(&mut p, END);
        assert_eq!(
            (p.gpu(), &p.backend.gpus_sent),
            (STANDARD, &vec![ECO, STANDARD])
        );
    }

    #[test]
    fn the_way_back_keeps_the_graphics_he_picked_himself() {
        // The RTX was off; he turned it on during the timed mode: it stays on.
        let mut p = Picker::new(Fake::new(SILENT, ECO), State::memory(), Arc::default(), T0);
        p.choose_for(Plan::Turbo, p.ac(), HALF, T0).expect("sent");
        run(&mut p, T0);
        p.gpu_request(STANDARD);
        run(&mut p, T0 + MIN);
        let sent = p.backend.gpus_sent.clone();
        p.tick(END);
        run(&mut p, END);
        assert_eq!(
            (p.mode(), p.gpu(), &p.backend.gpus_sent),
            (Some(SILENT), STANDARD, &sent)
        );
    }

    #[test]
    fn a_second_timed_pick_keeps_the_first_mode() {
        let mut p = turbo(HALF);
        p.choose_for(Plan::Silent, None, Until::Minutes(60), T0 + MIN)
            .expect("sent");
        run(&mut p, T0 + MIN);
        let t = p.timed().expect("on");
        assert_eq!((t.mode, t.back, t.end), (2, 0, Some(T0 + 61 * MIN)));
        // Timed back to the first mode itself is a plain pick.
        p.choose_for(Plan::Gaming, None, HALF, T0 + 2 * MIN)
            .expect("sent");
        run(&mut p, T0 + 2 * MIN);
        assert_eq!((p.mode(), p.timed()), (Some(BALANCED), None));
    }

    /// ModePicker off from `T0 + MIN` to `now`, then on in `mode` and on `ac`.
    fn restart(until: Until, now: u64, mode: i32, ac: bool) -> Picker<Fake> {
        let mut state = State::memory();
        let saved = turbo(until);
        state.set(KEY, saved.state.get(KEY).expect("saved"));
        let mut fake = Fake::new(mode, STANDARD);
        fake.battery.ac = Some(ac);
        Picker::new(fake, state, Arc::default(), now)
    }

    #[test]
    fn a_restart_goes_on_with_the_time_left() {
        let mut p = restart(HALF, T0 + 20 * MIN, TURBO, true);
        assert_eq!(
            p.timed().and_then(|t| t.left(T0 + 20 * MIN)),
            Some(10 * MIN)
        );
        assert_eq!(p.next_job(), Some(END));
        p.tick(END);
        run(&mut p, END);
        assert_eq!(p.mode(), Some(BALANCED));
        assert!(
            restart(Until::Unplugged, END, TURBO, true)
                .timed()
                .is_some()
        );
    }

    #[test]
    fn a_restart_after_its_time_goes_back_at_once() {
        let mut p = restart(HALF, END + MIN, TURBO, true);
        assert_eq!(p.next_job(), Some(END + MIN));
        p.tick(END + MIN);
        run(&mut p, END + MIN);
        assert_eq!((p.mode(), p.timed()), (Some(BALANCED), None));
        cancelled(restart(HALF, END, SILENT, true), "another mode since");
    }

    #[test]
    fn a_restart_drops_what_no_longer_holds() {
        cancelled(restart(HALF, T0 + MIN, SILENT, true), "another mode is on");
        cancelled(restart(HALF, T0 - MIN, TURBO, true), "the clock went back");
        let p = restart(Until::Unplugged, T0 + MIN, TURBO, false);
        assert_eq!((p.timed(), p.state.get(KEY)), (None, None), "unplugged");
        let mut state = State::memory();
        state.set(KEY, "2,broken");
        let p = Picker::new(Fake::new(TURBO, STANDARD), state, Arc::default(), T0);
        cancelled(p, "a broken line");
    }
}
