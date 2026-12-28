//! The AI features on the UI thread (owner picks, 2026-12-19). Events and the 20-60 min timer go
//! through `::ai::schedule` (instant on major events, skipped when nothing changed); each ask runs
//! on a thread with the shared cloud layer and comes back as [`Got`]. Suggest shows a card with
//! Do it / Not now; Fully auto runs what the owner keeps accepting (`advisor::Learn`), shows why
//! with Undo, and risky things always ask. Nothing shows over a game: cards wait for it to end.
//! Settings, learning, usage counts and cool-downs live in ai.txt (atomic writes).
use super::*;
use crate::advisor::{
    self as adv, Action as A, Board, Done as AutoDone, Facts, Feature, Mode, Tap, Waiting, view,
};
use crate::extras::os::Gate;
use ::ai::schedule::{self as sch, Event as Ev, Schedule};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering::Relaxed};

/// What a background job brings back.
pub(super) enum Got {
    Answer(Feature, Option<adv::Advice>, bool, Box<Facts>),
    /// The Wi-Fi's name from the minute check (None: not connected).
    Wifi(Option<String>),
    /// An action ran: its title, whether it worked, and the auto change to show if it did.
    Applied(String, bool, bool, Option<AutoDone>),
}

/// The UI never waits for network I/O when the daily budget changes. Both the
/// planner and the advisor read the latest budget when their turn starts.
pub(super) struct Cloud {
    inner: Mutex<::ai::Ai<::ai::Live>>,
    cap: AtomicU32,
}
impl Cloud {
    pub(super) fn lock(&self) -> Option<std::sync::MutexGuard<'_, ::ai::Ai<::ai::Live>>> {
        let mut ai = self.inner.lock().ok()?;
        ai.daily_cap = self.cap.load(Relaxed);
        Some(ai)
    }
}

pub(super) struct Advice {
    pub cloud: Arc<Cloud>,
    /// The saved settings, until `advice_start` puts them in the model.
    boot: Option<Board>,
    sched: Schedule,
    rng: ::ai::Rng,
    store: core::State,
    learn: adv::Learn,
    tx: mpsc::Sender<Got>,
    rx: mpsc::Receiver<Got>,
    queue: Vec<Feature>,
    running: Option<(Feature, Arc<AtomicBool>)>,
    next_id: u32,
    tick: Instant,
    seen_ac: Option<bool>,
    seen_game: bool,
    low: u8,
    drive_at: Option<Instant>,
    drive_pct: u8,
    hot_at: Option<Instant>,
    wifi_at: Option<Instant>,
    ssid: Option<String>,
    drops: u32,
    /// Cards that came during a game.
    held: Vec<(Option<Feature>, Card)>,
    gate: Gate,
}

fn today() -> u64 {
    unix() / 86_400
}
fn unix() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::SystemTime::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

fn usage_text(u: &::ai::Usage) -> String {
    let join = |v: &[u64]| v.iter().map(u64::to_string).collect::<Vec<_>>().join(",");
    let used: Vec<u64> = u.used.iter().map(|&n| u64::from(n)).collect();
    format!(
        "{}|{}|{}|{}",
        u.day,
        u.total,
        join(&used),
        join(&u.cool_until)
    )
}
fn usage_parse(s: &str) -> Option<::ai::Usage> {
    let p: Vec<&str> = s.split('|').collect();
    let nums = |s: &str| -> Vec<u64> { s.split(',').filter_map(|n| n.parse().ok()).collect() };
    Some(::ai::Usage {
        day: p.first()?.parse().ok()?,
        total: p.get(1)?.parse().ok()?,
        used: nums(p.get(2)?)
            .into_iter()
            .map(|n| n.min(u64::from(u32::MAX)) as u32)
            .collect(),
        cool_until: nums(p.get(3)?),
    })
}

impl Advice {
    pub fn new(preview: bool) -> Self {
        let store = hw::state_dir().map_or_else(core::State::memory, |d| {
            core::State::open_file(&d, "ai.txt", preview)
        });
        Self::from_store(store, preview)
    }
    fn from_store(mut store: core::State, preview: bool) -> Self {
        let mut cloud = ::ai::Ai::live(glass_sys::app_names::known);
        if let Some(u) = store.get("ai.usage").and_then(usage_parse) {
            cloud.restore(&u);
        }
        let mut board = Board::default();
        let s = &mut board.settings;
        s.mode = match store.get("ai.mode") {
            Some("auto") => Mode::Auto,
            _ => Mode::Suggest,
        };
        s.off = store
            .get("ai.off")
            .unwrap_or("")
            .split(',')
            .filter_map(Feature::from_id)
            .collect();
        // The list of what the owner switched off is lost: send nothing rather than guess.
        if store.problem().is_some() {
            s.off = adv::FEATURES.to_vec();
            // Saved, so the next start (a clean file by then) keeps them off.
            let off: Vec<&str> = s.off.iter().map(|f| f.id()).collect();
            store.set("ai.off", off.join(","));
        }
        s.cap = store
            .get("ai.cap")
            .and_then(|c| c.parse().ok())
            .unwrap_or(::ai::DAILY_CAP);
        cloud.daily_cap = s.cap;
        let cap = AtomicU32::new(s.cap);
        let learn = adv::Learn::load(store.values().iter().map(|(k, v)| (k.as_str(), v.as_str())));
        board.learn_left = learn.days_left(today());
        board.preview = preview;
        board.used = cloud.used_today();
        let mut rng = ::ai::Rng::from_clock();
        let (tx, rx) = mpsc::channel();
        Self {
            boot: Some(board),
            sched: Schedule::new(Instant::now(), &mut rng),
            rng,
            cloud: Arc::new(Cloud {
                inner: Mutex::new(cloud),
                cap,
            }),
            store,
            learn,
            tx,
            rx,
            queue: Vec::new(),
            running: None,
            next_id: 1,
            tick: Instant::now(),
            seen_ac: None,
            seen_game: false,
            low: 0,
            drive_at: None,
            drive_pct: 100,
            hot_at: None,
            wifi_at: None,
            ssid: None,
            drops: 0,
            held: Vec::new(),
            gate: Gate::new(!preview),
        }
    }

    fn cancel_feature(&mut self, f: Feature, board: &mut Board) {
        self.queue.retain(|&queued| queued != f);
        if let Some((running, cancelled)) = &self.running
            && *running == f
        {
            cancelled.store(true, Relaxed);
        }
        self.held.retain(|(owner, _)| *owner != Some(f));
        board.waiting.retain(|w| w.feature != f);
        if f == Feature::Ask {
            board.asking = false;
            board.answer = None;
        }
    }
    fn save_settings(&mut self, s: &adv::Settings) {
        self.store.set(
            "ai.mode",
            if s.mode == Mode::Auto {
                "auto"
            } else {
                "suggest"
            },
        );
        let off: Vec<&str> = s.off.iter().map(|f| f.id()).collect();
        self.store.set("ai.off", off.join(","));
        self.store.set("ai.cap", s.cap);
    }
    fn save_learn(&mut self) {
        for (k, v) in self.learn.save() {
            self.store.set(&k, v);
        }
    }
    /// Free C: bytes per day, from the daily samples of the last week.
    fn per_day(&self, free: u64) -> Option<i64> {
        let t = today();
        (1..=7u64).rev().find_map(|ago| {
            let old: u64 = self
                .store
                .get(&format!("drive.{}", t - ago))?
                .parse()
                .ok()?;
            Some((old as i64 - free as i64) / ago as i64)
        })
    }
}

impl App<'_> {
    pub(super) fn advice_start(&mut self) {
        if let Some(b) = self.advice.boot.take() {
            self.model.advice = b;
        }
        self.model.settings_problem = self.more.store.problem().or(self.advice.store.problem());
        self.advice_usage();
    }

    /// Facts the UI thread already has (cheap); the job adds the slow ones.
    fn advice_facts(&self) -> (Facts, crate::planner::Machine) {
        let mach = machine(&self.model, &active_app());
        let f = Self::facts_of(&self.model, &mach, self.advice.drops);
        (f, mach)
    }

    /// The facts from the model: never the owner's notes or snippets (`more.v2`).
    fn facts_of(m: &Model, mach: &crate::planner::Machine, drops: u32) -> Facts {
        let mut powers = vec![("silent", core::SILENT), ("balanced", core::BALANCED)];
        if m.ac() {
            powers.push(("turbo", core::TURBO));
        }
        if mach.work_key {
            powers.push(("work", mach.work_slot));
        }
        if mach.max_battery_key {
            powers.push(("maxbattery", mach.max_battery_slot));
        }
        let mut apps: Vec<adv::App> = Vec::new();
        if let Some(a) = &m.stats.apps {
            for h in a.value.cpu.iter().chain(&a.value.memory) {
                if apps.len() < 16 && !apps.iter().any(|x| x.name == h.name) {
                    apps.push(adv::App {
                        name: h.name.clone(),
                        label: h.label.clone(),
                        cpu: h.cpu,
                        mb: h.bytes / 1_048_576,
                        window: h.closable,
                        background: h.background,
                        endable: h.endable() && !stats::spared(h),
                    });
                }
            }
        }
        let now = std::time::SystemTime::now();
        let runs = m
            .stats
            .runs
            .iter()
            .rev()
            .take(7)
            .filter_map(|r| {
                let (a, b) = (r.points.first()?, r.points.last()?);
                Some(adv::Run {
                    from: a.percent,
                    to: b.percent,
                    minutes: r
                        .seen
                        .duration_since(a.when)
                        .map_or(0, |d| d.as_secs() / 60),
                    end: match r.end {
                        None => "now",
                        Some(stats::RunEnd::Plugged) => "plugged",
                        Some(stats::RunEnd::Died) => "ran out",
                        Some(stats::RunEnd::Unknown) => "unknown",
                    },
                    days_ago: now
                        .duration_since(a.when)
                        .map_or(0, |d| d.as_secs() / 86_400),
                })
            })
            .collect();
        let s = &m.status;
        Facts {
            on_ac: m.ac(),
            pct: m.percent().map_or(-1, i32::from),
            watts_now: m
                .stats
                .battery
                .and_then(|b| b.value.rate_mw)
                .filter(|r| *r < 0)
                .map(|r| f64::from(-r) / 1000.),
            health: m.stats.health_pct(),
            cycles: m.stats.report.and_then(|r| r.value.cycles),
            limit: s.limit,
            held: s.held(),
            mode: s
                .mode()
                .map(|x| mode_title(&s.name(x)).to_owned())
                .unwrap_or_default(),
            slot: s.mode().unwrap_or(-1),
            powers,
            gpu: s.gpu(),
            gpu_apps: mach.gpu_apps.iter().map(|h| h.label.clone()).collect(),
            hz: mach.panel.as_ref().map_or(0, |p| p.hz),
            rates: mach.panel.as_ref().map_or(Vec::new(), |p| p.rates.clone()),
            temp: mach.cpu_temp,
            temps: m.stats.temps.to_vec(),
            fans: m.more.fans.as_ref().map_or([None; 2], |f| f.rpm),
            cpu_total: mach.cpu_total,
            ram: mach.ram_load,
            apps,
            active: mach.active_app.clone(),
            game: s.game.then(|| mach.active_app.clone()),
            runs,
            watts: m
                .stats
                .watts
                .iter()
                .map(|(slot, w)| (mode_title(&s.name(*slot)).to_owned(), *w))
                .collect(),
            changes: s
                .history
                .iter()
                .map(|c| {
                    format!(
                        "{} ({}) {}",
                        mode_title(&s.name(c.mode)),
                        reason_text(c.reason),
                        ago(m.now_ms, c.at_ms)
                    )
                })
                .collect(),
            bluetooth: m.more.bt.iter().map(|b| b.0.clone()).collect(),
            wifi_drops: drops,
            account: std::env::var("USERNAME").unwrap_or_default(),
            ..Facts::default()
        }
    }

    /// Every loop: answers, events, the timer, held cards.
    pub(super) fn advice_step(&mut self) -> Result<()> {
        while let Ok(g) = self.advice.rx.try_recv() {
            self.advice_got(g)?;
        }
        let now = Instant::now();
        if now - self.advice.tick < Duration::from_secs(1) {
            return Ok(());
        }
        self.advice.tick = now;
        self.advice_events(now);
        let fp = self.advice_fingerprint();
        let a = &mut self.advice;
        if let Some(why) = a.sched.poll(now, fp, &mut a.rng) {
            self.advice_why(why);
        }
        self.advice_next();
        if !self.in_game() && self.popup.is_none() && !self.advice.held.is_empty() {
            let (_, c) = self.advice.held.remove(0);
            self.show_card(c)?;
        }
        Ok(())
    }

    fn advice_fingerprint(&self) -> u64 {
        let m = &self.model;
        let top: Vec<&str> = m
            .stats
            .apps
            .as_ref()
            .map(|a| {
                a.value
                    .cpu
                    .iter()
                    .take(3)
                    .map(|h| h.name.as_str())
                    .collect()
            })
            .unwrap_or_default();
        let game = m.status.game.then_some("game");
        sch::fingerprint(&sch::Snapshot {
            on_ac: m.ac(),
            battery_pct: m.percent().unwrap_or(0),
            game,
            top_apps: &top,
            drive_free_pct: self.advice.drive_pct,
            hottest_c: m.stats.cpu_temp_c.map_or(0, |t| t.value),
        })
    }

    /// Turns what changed into the schedule's events.
    fn advice_events(&mut self, now: Instant) {
        let m = &self.model;
        let (ac, game, pct) = (m.ac(), m.status.game, m.percent());
        let mut events = Vec::new();
        if self.advice.seen_ac.is_some_and(|a| a != ac) {
            events.push(if ac { Ev::Plugged } else { Ev::Unplugged });
        }
        self.advice.seen_ac = Some(ac);
        if game != self.advice.seen_game {
            events.push(if game {
                Ev::GameStarted
            } else {
                Ev::GameStopped
            });
            if !game {
                // Game prep's suggestions are stale once it ends.
                self.model
                    .advice
                    .waiting
                    .retain(|w| w.feature != Feature::Game);
            }
        }
        self.advice.seen_game = game;
        match pct {
            Some(p) if !ac && p <= 10 && self.advice.low < 2 => {
                self.advice.low = 2;
                events.push(Ev::BatteryCritical);
            }
            Some(p) if !ac && p <= 20 && self.advice.low < 1 => {
                self.advice.low = 1;
                events.push(Ev::BatteryLow);
            }
            Some(p) if ac || p > 25 => self.advice.low = 0,
            _ => {}
        }
        // Sustained heat: the last 2 minutes all at 90 °C or more, once per 30 minutes.
        let temps = &self.model.stats.temps;
        let hot = temps.len() >= 12 && temps.iter().rev().take(12).all(|t| *t >= 90);
        if hot
            && self
                .advice
                .hot_at
                .is_none_or(|t| now - t >= Duration::from_secs(1800))
        {
            self.advice.hot_at = Some(now);
            events.push(Ev::Hot);
        }
        // C: every 10 minutes: a sample a day for the fill rate; low = under 10% or 15 GB.
        if self
            .advice
            .drive_at
            .is_none_or(|t| now - t >= Duration::from_secs(600))
        {
            self.advice.drive_at = Some(now);
            if let Some((free, total)) = adv::os::space(r"C:\") {
                let pct = (free * 100 / total.max(1)) as u8;
                self.advice.drive_pct = pct;
                let key = format!("drive.{}", today());
                if self.advice.store.get(&key).is_none() && !self.preview {
                    self.advice.store.set(&key, free);
                    let old = format!("drive.{}", today().saturating_sub(15));
                    self.advice.store.remove(&old);
                }
                let low_key = "drive.low";
                let warned = self.advice.store.get(low_key) == Some(today().to_string().as_str());
                if (pct < 10 || free < 15 << 30) && !warned {
                    self.advice.store.set(low_key, today());
                    events.push(Ev::DriveLow);
                }
            }
        }
        // Wi-Fi every minute, on a thread, while the explainer is on.
        if wifi_due(
            self.model.advice.settings.on(Feature::Wifi),
            self.in_game(),
            self.advice.wifi_at.map(|t| now - t),
        ) {
            self.advice.wifi_at = Some(now);
            let (tx, wake) = (self.advice.tx.clone(), self.wake);
            std::thread::spawn(move || {
                let _ = tx.send(Got::Wifi(crate::extras::os::wifi_ssid()));
                wake.now();
            });
        }
        let fp = self.advice_fingerprint();
        for e in events {
            let a = &mut self.advice;
            if let Some(why) = a.sched.event(now, e, fp, &mut a.rng) {
                self.advice_why(why);
            }
        }
    }

    fn advice_why(&mut self, why: sch::Why) {
        let s = &self.model.advice.settings;
        let f = match why {
            sch::Why::Event(e) => adv::for_event(e),
            sch::Why::Timer => {
                let t = time_parts();
                let store = &self.advice.store;
                adv::timed(
                    s,
                    self.model.ac(),
                    |f| {
                        store
                            .get(&last_key(f, t.1))
                            .and_then(|v| v.parse().ok())
                            .unwrap_or(0)
                    },
                    unix(),
                    t.0,
                    t.1,
                )
            }
        };
        if let Some(f) = f.filter(|f| s.on(*f) && !self.advice.queue.contains(f)) {
            self.advice.queue.push(f);
        }
    }

    /// Starts the next queued ask on a thread (one at a time).
    fn advice_next(&mut self) {
        if self.advice.running.is_some() || self.advice.queue.is_empty() {
            return;
        }
        let Some(i) = next_ask(&self.advice.queue, self.in_game()) else {
            return;
        };
        let f = self.advice.queue.remove(i);
        if !self.model.advice.settings.on(f) {
            return;
        }
        let cancelled = Arc::new(AtomicBool::new(false));
        self.advice.running = Some((f, cancelled.clone()));
        let sunday = time_parts().1;
        self.advice.store.set(&last_key(f, sunday), unix());
        let (mut facts, mach) = self.advice_facts();
        facts.period = if sunday { "week" } else { "day" };
        let question = self.model.advice.question.trim().to_owned();
        let per_day = adv::os::space(r"C:\").and_then(|(free, _)| self.advice.per_day(free));
        let (cloud, tx, wake, preview) = (
            self.advice.cloud.clone(),
            self.advice.tx.clone(),
            self.wake,
            self.preview,
        );
        // The question he asked shows the assistant's rings on the island while it thinks; only
        // that it thinks goes there, no words.
        let asked = f == Feature::Ask && self.more.gate.allow();
        std::thread::spawn(move || {
            use glass_sys::rings_door::{State, say};
            let rings = asked.then(|| say(State::Thinking));
            gather(&mut facts, f, per_day);
            let (a, ok) = if preview {
                (
                    adv::run::<::ai::Live>(None, f, &facts, Some(&mach), &question).0,
                    true,
                )
            } else {
                match cloud.lock() {
                    Some(mut c) if !cancelled.load(Relaxed) => {
                        adv::run(Some(&mut *c), f, &facts, Some(&mach), &question)
                    }
                    _ => (None, false),
                }
            };
            drop(rings);
            let _ = tx.send(Got::Answer(f, a, ok, Box::new(facts)));
            wake.now();
        });
    }

    fn advice_got(&mut self, g: Got) -> Result<()> {
        match g {
            Got::Wifi(ssid) => {
                if self.advice.ssid.is_some() && ssid.is_none() {
                    self.advice.drops += 1;
                    let (now, fp) = (Instant::now(), self.advice_fingerprint());
                    let a = &mut self.advice;
                    if let Some(why) = a.sched.event(now, Ev::WifiDropped, fp, &mut a.rng) {
                        self.advice_why(why);
                    }
                }
                self.advice.ssid = ssid;
            }
            Got::Answer(f, a, ok, facts) => {
                let cancelled = self
                    .advice
                    .running
                    .take()
                    .is_some_and(|(_, flag)| flag.load(Relaxed));
                if cancelled || !self.model.advice.settings.on(f) {
                    self.advice_usage();
                    return Ok(());
                }
                if !ok {
                    self.advice.sched.failed();
                }
                self.advice_usage();
                self.advice_answer(f, a, &facts)?;
                self.redraw_panel()?;
            }
            Got::Applied(title, ok, report, auto) => match auto {
                Some(d) if ok => {
                    let c = view::done(&d);
                    let b = &mut self.model.advice;
                    b.done.insert(0, d);
                    b.done.truncate(5);
                    self.advice_card(None, c)?;
                }
                _ if report => {
                    let c = view::result(ok, &title, self.preview);
                    self.advice_card(None, c)?;
                }
                _ => {}
            },
        }
        Ok(())
    }

    /// Saves today's counts and cool-downs (a busy lock: next time).
    pub(super) fn advice_usage(&mut self) {
        let Ok(c) = self.advice.cloud.inner.try_lock() else {
            return;
        };
        let (u, used, ready) = (c.usage(), c.used_today(), c.ready());
        drop(c);
        if !self.preview {
            self.advice.store.set("ai.usage", usage_text(&u));
        }
        let b = &mut self.model.advice;
        (b.used, b.ready) = (used, ready);
    }

    fn advice_answer(&mut self, f: Feature, a: Option<adv::Advice>, facts: &Facts) -> Result<()> {
        if f == Feature::Ask {
            let b = &mut self.model.advice;
            b.asking = false;
            b.answer = a;
            return Ok(());
        }
        let Some(a) = a else {
            return Ok(());
        };
        let b = &mut self.model.advice;
        if let Some(say) = &a.say {
            b.notes.retain(|n| n.0 != f);
            b.notes.insert(0, (f, say.clone(), a.by));
            b.notes.truncate(4);
        }
        let explain = matches!(
            f,
            Feature::Heat | Feature::Wifi | Feature::Summary | Feature::Drive
        );
        if explain
            && a.items.iter().all(|i| i.action.is_none())
            && let Some(say) = &a.say
        {
            self.advice_card(Some(f), view::note(f, say, a.by))?;
        }
        let (settings, day) = (self.model.advice.settings.clone(), today());
        let mut first: Option<Card> = None;
        for it in a.items {
            if let Some((act, undo)) =
                adv::automatic_action(&settings, &self.advice.learn, f, &it, day, facts)
                && !(waits_for_game(f, &act) && self.in_game())
            {
                let id = self.advice_id();
                let done = AutoDone {
                    id,
                    feature: f,
                    title: it.title.clone(),
                    why: it.why.clone(),
                    undo: Some(undo),
                };
                self.advice_do(act, it.title, false, Some(done));
                continue;
            }
            let b = &mut self.model.advice;
            let dup = b.waiting.iter().any(|w| {
                w.item.title == it.title || (it.action.is_some() && w.item.action == it.action)
            });
            if dup {
                continue;
            }
            let id = self.advice_id();
            let w = Waiting {
                id,
                feature: f,
                item: it,
                by: a.by,
            };
            if first.is_none() && w.item.action.is_some() {
                first = Some(view::suggestion(&w));
            }
            let b = &mut self.model.advice;
            b.waiting.insert(0, w);
            b.waiting.truncate(8);
        }
        // Game prep's cards would cover the game: they wait in the list instead.
        if let Some(c) = first.filter(|_| f != Feature::Game) {
            self.advice_card(Some(f), c)?;
        }
        Ok(())
    }

    fn advice_id(&mut self) -> u32 {
        self.advice.next_id += 1;
        self.advice.next_id
    }

    /// A card now, or after the game.
    fn advice_card(&mut self, feature: Option<Feature>, c: Card) -> Result<()> {
        if self.in_game() {
            self.advice.held.retain(|(_, h)| h.title != c.title);
            self.advice.held.push((feature, c));
            return Ok(());
        }
        self.show_card(c)
    }

    /// Runs an action. `tapped`: the owner asked for it (an admin job may then show UAC);
    /// `auto`: Fully auto's card to show once it worked.
    fn advice_do(&mut self, a: A, title: String, tapped: bool, auto: Option<AutoDone>) {
        match &a {
            // These ask or report themselves.
            A::Close(name) => {
                let _ = self.act(Act::EndAsk(name.clone()));
                return;
            }
            A::Settings(page) => {
                let _ = self.act(Act::Settings(page));
                return;
            }
            A::WifiFix => {
                let _ = self.act(Act::WifiFix);
                return;
            }
            A::Link(u) => {
                if adv::official(u).is_some() {
                    shell_open(u);
                }
                return;
            }
            _ => {}
        }
        let (cmd, tx, wake, gate) = (
            self.tx.clone(),
            self.advice.tx.clone(),
            self.wake,
            self.advice.gate,
        );
        let report = tapped;
        std::thread::spawn(move || {
            let ok = gate.allow() && exec(&a, &cmd, gate, tapped);
            let _ = tx.send(Got::Applied(title, ok, report, auto));
            wake.now();
        });
    }

    pub(super) fn advice_tap(&mut self, t: Tap) -> Result<()> {
        let day = today();
        match t {
            Tap::Show(id) => {
                if let Some(w) = self.model.advice.waiting.iter().find(|w| w.id == id) {
                    let c = view::suggestion(w);
                    self.show_card(c)?;
                }
            }
            Tap::Do(id) | Tap::NotNow(id) => {
                self.dismiss();
                let b = &mut self.model.advice;
                let Some(i) = b.waiting.iter().position(|w| w.id == id) else {
                    return Ok(());
                };
                let w = b.waiting.remove(i);
                let yes = matches!(t, Tap::Do(_));
                if let Some(a) = w.item.action {
                    self.advice.learn.vote(a.kind(), day, yes);
                    self.advice.save_learn();
                    if yes {
                        self.advice_do(a, w.item.title, true, None);
                    }
                }
            }
            Tap::Undo(id) => {
                self.dismiss();
                let b = &mut self.model.advice;
                let Some(i) = b.done.iter().position(|d| d.id == id) else {
                    return Ok(());
                };
                let d = b.done.remove(i);
                if let Some(u) = d.undo {
                    // An undo is a "no": Fully auto stops doing this kind for 14 days.
                    self.advice.learn.vote(u.kind(), day, false);
                    self.advice.save_learn();
                    self.advice_do(u, format!("Undone: {}", d.title), true, None);
                }
            }
            Tap::Mode(m) => {
                self.model.advice.settings.mode = m;
                if m == Mode::Auto && self.advice.learn.since.is_none() {
                    self.advice.learn.since = Some(day);
                    self.advice.save_learn();
                }
                self.model.advice.learn_left = self.advice.learn.days_left(day);
                let s = self.model.advice.settings.clone();
                self.advice.save_settings(&s);
            }
            Tap::Toggle(f) => {
                let s = &mut self.model.advice.settings;
                match s.off.iter().position(|x| *x == f) {
                    Some(i) => {
                        s.off.remove(i);
                    }
                    None => s.off.push(f),
                }
                let s = s.clone();
                if !s.on(f) {
                    self.advice.cancel_feature(f, &mut self.model.advice);
                }
                self.advice.save_settings(&s);
            }
            Tap::Cap => {
                let s = &mut self.model.advice.settings;
                s.cap = match s.cap {
                    ..=50 => 100,
                    51..=100 => ::ai::DAILY_CAP,
                    _ => 50,
                };
                self.advice.cloud.cap.store(s.cap, Relaxed);
                let s = s.clone();
                self.advice.save_settings(&s);
            }
            Tap::Send => {
                let b = &mut self.model.advice;
                if !b.settings.on(Feature::Ask) || b.question.trim().is_empty() || b.asking {
                    return Ok(());
                }
                (b.asking, b.answer) = (true, None);
                self.advice.queue.retain(|f| *f != Feature::Ask);
                // The owner is waiting: Ask goes first.
                self.advice.queue.insert(0, Feature::Ask);
                let (now, fp) = (Instant::now(), self.advice_fingerprint());
                let a = &mut self.advice;
                let _ = a.sched.event(now, Ev::AskTapped, fp, &mut a.rng);
                self.advice_next();
            }
            Tap::Clear => {
                let b = &mut self.model.advice;
                b.question.clear();
                b.answer = None;
            }
            Tap::AskDo(i) => {
                let it = self
                    .model
                    .advice
                    .answer
                    .as_ref()
                    .and_then(|a| a.items.get(i))
                    .cloned();
                if let Some(it) = it
                    && let Some(a) = it.action
                {
                    self.advice.learn.vote(a.kind(), day, true);
                    self.advice.save_learn();
                    self.advice_do(a, it.title, true, None);
                }
            }
        }
        self.redraw_panel()
    }

    /// Typing on the Ask page.
    pub(super) fn advice_key(&mut self, c: u16) -> Result<()> {
        // A submitted question may still be queued behind a background request.
        // Keep the text fixed until the worker has returned or been cancelled.
        if self.model.advice.asking {
            return Ok(());
        }
        let q = &mut self.model.advice.question;
        match c {
            8 => {
                q.pop();
            }
            13 => return self.advice_tap(Tap::Send),
            c if c >= 32 && q.chars().count() < 200 => {
                if let Some(ch) = char::from_u32(u32::from(c)) {
                    q.push(ch);
                }
            }
            _ => return Ok(()),
        }
        self.redraw_panel()
    }
}

// A Saturday daily summary must not consume Sunday's weekly slot.
fn last_key(f: Feature, sunday: bool) -> String {
    if f == Feature::Summary && sunday {
        "last.summary.week".into()
    } else {
        format!("last.{}", f.id())
    }
}
/// (local hour, Sunday). Windows numbers Sunday zero, independent of UTC day.
fn time_parts() -> (u32, bool) {
    // SAFETY: GetLocalTime returns a value and requires no caller-owned buffer.
    let t = unsafe { windows::Win32::System::SystemInformation::GetLocalTime() };
    (u32::from(t.wHour), t.wDayOfWeek == 0)
}

/// The slow facts, on the job's thread: only what this feature is told.
fn gather(f: &mut Facts, feature: Feature, per_day: Option<i64>) {
    use adv::os;
    f.local_time = crate::planner::sys::local_time();
    f.time_zone = os::time_zone();
    let drive = || {
        os::space(r"C:\").map(|(free, total)| adv::Drive {
            free,
            total,
            per_day,
            d_free: os::d_free(),
        })
    };
    match feature {
        Feature::Drive => {
            f.drive = drive();
            f.files = os::scan_files();
        }
        Feature::Summary => f.drive = drive(),
        Feature::Game => f.onedrive = os::onedrive_running(),
        Feature::Wifi => f.wifi = os::wifi(),
        Feature::Startup => {
            f.startup = os::startup();
            f.installed = os::installed();
            f.laptop = os::laptop();
        }
        Feature::Background => f.startup = os::startup(),
        Feature::Drivers => {
            f.drivers = os::drivers();
            f.windows = os::windows_version();
            f.laptop = os::laptop();
        }
        Feature::Ask => {
            f.drive = drive();
            f.wifi = os::wifi();
            f.onedrive = os::onedrive_running();
            f.startup = os::startup();
            f.laptop = os::laptop();
            f.windows = os::windows_version();
        }
        _ => {}
    }
}

/// Fully auto leaves these for after the game: the screen blanks on a refresh change, and a
/// mode's keys would reach the game (Game prep's own mode change is meant for it). Cleanup and
/// file moves would compete with the game for the disk.
fn waits_for_game(f: Feature, a: &A) -> bool {
    match a {
        A::Refresh(_) | A::Gpu { .. } | A::CleanTemp | A::Move(_) => true,
        A::Mode(_) => f != Feature::Game,
        _ => false,
    }
}

#[test]
fn fully_auto_leaves_cleanup_and_file_moves_for_after_a_game() {
    for a in [A::CleanTemp, A::Move(Default::default())] {
        assert!(waits_for_game(Feature::Game, &a), "{a:?}");
    }
}

/// Which queued ask may start now: in a game only Game prep and the owner's own question.
fn next_ask(queue: &[Feature], in_game: bool) -> Option<usize> {
    queue
        .iter()
        .position(|f| !in_game || matches!(f, Feature::Game | Feature::Ask))
}

/// The minute check of the Wi-Fi's name is due.
fn wifi_due(on: bool, in_game: bool, since: Option<Duration>) -> bool {
    on && !in_game && since.is_none_or(|t| t >= Duration::from_secs(60))
}

/// Performs one action off the UI thread; false when it didn't take.
fn exec(a: &A, cmd: &mpsc::Sender<Cmd>, gate: Gate, tapped: bool) -> bool {
    let core_step = |p: planner::Action| {
        let (t, r) = mpsc::channel();
        cmd.send(Cmd::Act(p, t)).is_ok() && r.recv_timeout(Duration::from_secs(30)).unwrap_or(false)
    };
    let admin = |h: crate::helper::Action| crate::helper::win::request(gate, &h, tapped).is_ok();
    match a {
        A::Mode(s) => core_step(planner::Action::Mode(*s)),
        A::Gpu { eco } => core_step(planner::Action::Gpu { eco: *eco }),
        A::Charge(c) => core_step(planner::Action::Charge(*c)),
        A::Refresh(hz) => crate::extras::os::set_refresh(gate, *hz),
        A::PauseUpdates => admin(crate::helper::Action::PauseUpdates(7)),
        A::ResumeUpdates => admin(crate::helper::Action::ResumeUpdates),
        A::CleanTemp => admin(crate::helper::Action::CleanWindowsTemp),
        A::PauseOneDrive => adv::os::onedrive(gate, false),
        A::ResumeOneDrive => adv::os::onedrive(gate, true),
        A::StartupOff(p, n) => adv::os::set_startup(gate, *p, n, false),
        A::StartupOn(p, n) => adv::os::set_startup(gate, *p, n, true),
        A::Recycle(p) => adv::os::recycle(gate, p),
        A::Move(p) => {
            adv::os::in_folders(p)
                && adv::os::moved_to(p).is_some_and(|to| adv::os::move_file(gate, p, &to))
        }
        A::MoveBack { from, to } => adv::os::move_file(gate, from, to),
        // The UI thread's own (advice_do).
        A::Close(_) | A::Link(_) | A::Settings(_) | A::WifiFix => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::extras::v2::{Note, Snippet};

    #[test]
    fn advisor_summary_weekly_and_daily_independent() {
        let mut store = core::State::memory();
        let now = 1_000_000_000u64;
        let mut settings = adv::Settings::default();
        settings
            .off
            .extend(adv::FEATURES.into_iter().filter(|f| *f != Feature::Summary));
        let due = |store: &core::State, sunday| {
            adv::timed(
                &settings,
                true,
                |f| {
                    store
                        .get(&last_key(f, sunday))
                        .and_then(|v| v.parse().ok())
                        .unwrap_or(0)
                },
                now,
                19,
                sunday,
            )
        };
        store.set(&last_key(Feature::Summary, false), now - 86400);
        assert_eq!(due(&store, true), Some(Feature::Summary));
        store.set(&last_key(Feature::Summary, true), now);
        assert_eq!(due(&store, true), None);
        assert_eq!(due(&store, false), Some(Feature::Summary));
        assert_eq!(
            last_key(Feature::Plan, true),
            last_key(Feature::Plan, false)
        );
    }
    #[test]
    fn advisor_unreadable_settings_keep_every_feature_off() {
        let dir = std::env::temp_dir().join(format!("modepicker-aitxt-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("ai.txt")).expect("a folder cannot be read");
        let a = Advice::from_store(core::State::open_file(&dir, "ai.txt", false), true);
        let s = a.boot.expect("board").settings;
        assert!(adv::FEATURES.into_iter().all(|f| !s.on(f)));
        let _ = std::fs::remove_dir_all(&dir);
    }
    #[test]
    fn advisor_damaged_settings_keep_every_feature_off_after_restart() {
        let dir = std::env::temp_dir().join(format!("modepicker-aizero-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("dir");
        std::fs::write(dir.join("ai.txt"), [0u8; 64]).expect("zeros");
        for start in 0..2 {
            let a = Advice::from_store(core::State::open_file(&dir, "ai.txt", false), true);
            let s = a.boot.expect("board").settings;
            assert!(adv::FEATURES.into_iter().all(|f| !s.on(f)), "{start}");
        }
        let _ = std::fs::remove_dir_all(&dir);
    }
    #[test]
    fn advisor_cap_changes_while_worker_holds_lock() {
        let a = Advice::from_store(core::State::memory(), true);
        let active = a.cloud.lock().expect("worker");
        a.cloud.cap.store(50, Relaxed);
        drop(active);
        assert_eq!(a.cloud.lock().expect("next worker").daily_cap, 50);
    }
    #[test]
    fn advisor_disable_cancels_pending_and_active() {
        let mut a = Advice::from_store(core::State::memory(), true);
        let mut board = Board {
            asking: true,
            ..Board::default()
        };
        let flag = Arc::new(AtomicBool::new(false));
        a.running = Some((Feature::Ask, flag.clone()));
        a.queue = vec![Feature::Drive, Feature::Ask];
        a.cancel_feature(Feature::Ask, &mut board);
        assert_eq!(a.queue, vec![Feature::Drive]);
        assert!(flag.load(Relaxed));
        assert!(!board.asking);
    }
    #[test]
    fn in_a_game_only_game_and_ask_start_and_wifi_waits() {
        use Feature::{Ask, Drive, Game, Plan};
        assert_eq!(next_ask(&[Plan, Drive, Game], true), Some(2));
        assert_eq!(next_ask(&[Plan, Ask], true), Some(1));
        assert_eq!(next_ask(&[Plan, Drive], true), None);
        assert_eq!(next_ask(&[Plan], false), Some(0));
        assert_eq!(next_ask(&[], false), None);
        assert!(!wifi_due(true, true, None));
        assert!(wifi_due(true, false, None));
        assert!(!wifi_due(true, false, Some(Duration::from_secs(5))));
    }
    #[allow(clippy::unwrap_used)]
    #[test]
    fn fully_auto_leaves_the_screen_and_mode_alone_in_a_game() {
        let ui = glass_ui::Ui::new_proof().unwrap();
        let mut app = super::super::tests::closing_home(&ui);
        app.panel = None;
        app.advice = Advice::from_store(core::State::memory(), true);
        app.model.advice = Board::default();
        app.model.advice.settings.mode = Mode::Auto;
        let day = today();
        app.advice.learn.since = Some(day - adv::LEARN_DAYS);
        for kind in [adv::Kind::Refresh, adv::Kind::Mode] {
            (0..3).for_each(|_| app.advice.learn.vote(kind, day, true));
        }
        app.model.status.game = true;
        let item = |title: &str, action| adv::Item {
            title: title.into(),
            why: String::new(),
            action: Some(action),
        };
        let answer = adv::Advice {
            feature: Feature::Battery,
            say: None,
            items: vec![item("60 Hz", A::Refresh(60)), item("Silent", A::Mode(2))],
            by: None,
        };
        let facts = Facts {
            hz: 120,
            slot: 0,
            ..Facts::default()
        };
        app.advice_answer(Feature::Battery, Some(answer), &facts)
            .unwrap();
        assert_eq!(app.model.advice.waiting.len(), 2, "ran during the game");
    }
    /// The owner's notes and snippets never reach an advisor's facts or any prompt.
    #[test]
    fn notes_and_snippets_never_reach_a_prompt() {
        let mut m = Model::new(
            crate::ui::Status::default(),
            crate::stats::Stats::default(),
            1,
            false,
        );
        m.more.v2.notes = vec![Note {
            line: 0,
            stamp: "2026-12-19 08:00".into(),
            text: "NOTE-SECRET bank pin reminder".into(),
            pinned: true,
            check: None,
        }];
        m.more.v2.snippets = vec![Snippet {
            code: ";addr".into(),
            text: "SNIPPET-SECRET 12 Home Street".into(),
            folder: "Me".into(),
        }];
        m.more.v2.note_query = "NOTE-QUERY".into();
        let mach = machine(&m, "Code");
        let f = App::facts_of(&m, &mach, 0);
        let mut seen = format!("{f:?}{mach:?}");
        for feature in adv::FEATURES {
            seen.push_str(&adv::user_text(feature, &f, "why is it loud"));
        }
        for secret in ["NOTE-SECRET", "SNIPPET-SECRET", ";addr", "NOTE-QUERY"] {
            assert!(!seen.contains(secret), "{secret} leaked");
        }
    }
}
