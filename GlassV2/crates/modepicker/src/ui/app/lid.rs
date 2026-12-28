//! The lid light on the UI thread: what is going on now (all by event), the writes on a thread,
//! and the clicks of its two pages. `crate::lid` decides, `hw::slash_write` writes.
use super::*;
use crate::lid::{self, Host, Lid, Look, Moment, Picks};

/// G-Helper writes its own look after sleep and an unlock: ours goes on after it.
const AFTER_GHELPER: u64 = 5000;

pub(super) struct State {
    lid: Lid,
    picks: Picks,
    on: bool,
    /// Glass presses these: a timer rang, a banner was shown.
    calls: Vec<(glass_sys::preview::Surface, Moment)>,
    music: Option<Music>,
    playing: bool,
    pub closed: bool,
    /// The screen was off at the last step.
    dark: bool,
    /// A timer or a download the bar told us about.
    pub(super) work: lid::Work,
    /// What the About laptop was last told while nothing of ours shows; the inner None: not known.
    told: Option<Option<Look>>,
}
impl Default for State {
    fn default() -> Self {
        Self {
            lid: Lid::default(),
            picks: [None; lid::COUNT],
            on: false,
            calls: Vec::new(),
            music: None,
            playing: false,
            closed: false,
            dark: false,
            work: lid::Work::default(),
            told: None,
        }
    }
}

/// A player between two songs says "not playing" for a moment: that long is not the end.
const BETWEEN: Duration = Duration::from_secs(2);
#[derive(Default)]
struct Gap {
    on: bool,
    quiet: Option<Instant>,
}
impl Gap {
    /// What to tell now, and how long until a silence counts.
    fn step(&mut self, playing: bool, now: Instant) -> (Option<bool>, Option<Duration>) {
        if playing || !self.on {
            self.quiet = None;
            return (
                (std::mem::replace(&mut self.on, playing) != playing).then_some(playing),
                None,
            );
        }
        let since = *self.quiet.get_or_insert(now);
        let left = BETWEEN.saturating_sub(now.saturating_duration_since(since));
        if left.is_zero() {
            (self.on, self.quiet) = (false, None);
            (Some(false), None)
        } else {
            (None, Some(left))
        }
    }
}

pub(super) enum Got {
    Host(Host),
    Wrote(bool),
    Playing(bool),
}

/// Says when music starts and stops. Windows calls back; between two calls its thread sleeps.
struct Music(mpsc::Sender<bool>);
impl Drop for Music {
    fn drop(&mut self) {
        let _ = self.0.send(false);
    }
}
impl Music {
    fn start(tell: impl Fn(bool) + Send + 'static) -> Self {
        use windows::Foundation::TypedEventHandler;
        use windows::Media::{
            Control::GlobalSystemMediaTransportControlsSessionPlaybackStatus as Playback,
            MediaPlaybackType,
        };
        let (tx, rx) = mpsc::channel();
        let me = Self(tx.clone());
        std::thread::spawn(move || {
            let _com = glass_sys::status::Worker::new();
            let Ok(all) = glass_sys::status::media() else {
                return;
            };
            let signal = |tx: &mpsc::Sender<bool>| {
                let tx = tx.clone();
                move || {
                    let _ = tx.send(true);
                }
            };
            let call = signal(&tx);
            let token = all.SessionsChanged(&TypedEventHandler::new(move |_, _| {
                call();
                Ok(())
            }));
            let mut gap = Gap::default();
            loop {
                let list = all.GetSessions().ok();
                let n = list.as_ref().map_or(0, |l| l.Size().unwrap_or(0));
                let list: Vec<_> = (0..n)
                    .filter_map(|i| list.as_ref()?.GetAt(i).ok())
                    .collect();
                // Listen first, then look: a change in between is not lost.
                let tokens: Vec<_> = list
                    .iter()
                    .map(|s| {
                        let call = signal(&tx);
                        s.PlaybackInfoChanged(&TypedEventHandler::new(move |_, _| {
                            call();
                            Ok(())
                        }))
                    })
                    .collect();
                // An app that does not say what it plays counts; a film does not.
                let now = list.iter().any(|s| {
                    s.GetPlaybackInfo().is_ok_and(|i| {
                        matches!(
                            i.PlaybackStatus(),
                            Ok(Playback::Playing | Playback::Changing)
                        ) && i
                            .PlaybackType()
                            .and_then(|t| t.Value())
                            .ok()
                            .is_none_or(|t| t != MediaPlaybackType::Video)
                    })
                });
                let (news, wait) = gap.step(now, Instant::now());
                if let Some(news) = news {
                    tell(news);
                }
                let go = match wait {
                    None => rx.recv() == Ok(true),
                    Some(d) => match rx.recv_timeout(d) {
                        Ok(go) => go,
                        Err(e) => e == mpsc::RecvTimeoutError::Timeout,
                    },
                };
                let more = go && rx.try_iter().all(|go| go);
                for (s, t) in list.iter().zip(tokens) {
                    if let Ok(t) = t {
                        let _ = s.RemovePlaybackInfoChanged(t);
                    }
                }
                if !more {
                    break;
                }
            }
            if let Ok(t) = token {
                let _ = all.RemoveSessionsChanged(t);
            }
        });
        me
    }
}

impl App<'_> {
    fn lid_now(&self) -> u64 {
        self.started.elapsed().as_millis() as u64
    }
    pub(super) fn lid_start(&mut self) {
        self.lid_picks();
        self.lid_read();
        // A preview must not take the live one's calls.
        if !self.preview {
            self.lid.calls = [("lid-timer", Moment::Timer), ("lid-notice", Moment::Notice)]
                .into_iter()
                .filter_map(|(n, m)| Some((glass_sys::preview::listen(n).ok()??, m)))
                .collect();
        }
    }
    /// What the loop waits on besides messages.
    pub(super) fn lid_signals(&self) -> impl Iterator<Item = HANDLE> + '_ {
        self.lid.calls.iter().map(|c| c.0.signals()[0])
    }
    /// G-Helper's look goes back before we leave.
    /// shortcut: a crash leaves ours until G-Helper writes next (sleep, unlock, its own start).
    pub(super) fn lid_stop(&mut self) {
        self.lid.music = None;
        if std::mem::take(&mut self.lid.lid).ours() {
            let _ = hw::slash_write(self.more.gate, None, true);
        }
    }
    /// The bar says how far a timer or a download is.
    pub(super) fn lid_hear(&mut self, kind: usize, value: isize) {
        let now = self.lid_now();
        self.lid.work.hear(kind, value, now);
    }
    /// G-Helper's settings, at the start and when it saves them.
    pub(super) fn lid_read(&self) {
        let known = self.model.more.lid.host.as_ref().map(|h| h.present);
        // Looked for once: a laptop without the strip is not asked again.
        if known != Some(false) {
            self.job(move || more::Done::Lid(Got::Host(hw::slash_read(known))));
        }
    }
    /// The choices as they are now (start, a click, G-Helper's settings).
    pub(super) fn lid_picks(&mut self) {
        let s = &self.model.more.settings;
        let on = (self.model.more.lid.host.as_ref()).is_some_and(Host::on);
        self.lid.picks = lid::picks(s, on);
        self.lid.on = s.feature("slash");
    }
    /// Sleep or a locked screen ended.
    pub(super) fn lid_again(&mut self) {
        let at = self.lid_now() + AFTER_GHELPER;
        self.lid.lid.stale(at);
    }
    /// The screen came back: G-Helper writes its own look then too.
    fn lid_screen(&mut self, dark: bool) {
        if std::mem::replace(&mut self.lid.dark, dark) && !dark {
            self.lid_again();
        }
    }
    pub(super) fn lid_flash(&mut self, m: Moment) {
        let now = self.lid_now();
        self.lid.lid.flash(m, &self.lid.picks, now);
    }
    pub(super) fn lid_back(&mut self, g: Got) -> Result<()> {
        let now = self.lid_now();
        match g {
            Got::Playing(p) => self.lid.playing = p,
            Got::Wrote(ok) => {
                self.lid.lid.wrote(ok, now);
                let failed = self.lid.lid.gave_up();
                if std::mem::replace(&mut self.model.more.lid.failed, failed) != failed {
                    self.lid_redraw()?;
                }
            }
            Got::Host(h) => {
                let was = self.model.more.lid.host.replace(h);
                if was != self.model.more.lid.host {
                    // It wrote its new look itself.
                    self.lid.lid.stale(now);
                    self.lid_picks();
                    self.lid_redraw()?;
                }
            }
        }
        Ok(())
    }
    fn lid_redraw(&mut self) -> Result<()> {
        match self.model.view {
            View::Lid | View::LidPick | View::Hardware => self.redraw_panel(),
            _ => Ok(()),
        }
    }
    /// Every step of the loop: the moments as they are, and the write that follows from them.
    pub(super) fn lid_step(&mut self) -> Result<()> {
        self.lid_screen(glass_sys::screen::off());
        let called: Vec<Moment> = (self.lid.calls.iter())
            .filter(|c| c.0.requested())
            .map(|c| c.1)
            .collect();
        for m in called {
            self.lid_flash(m);
        }
        let Some(host) = self.model.more.lid.host.as_ref().filter(|h| h.present) else {
            return Ok(());
        };
        let (m, gate) = (&self.model, self.more.gate);
        let (ac, pct) = (m.ac(), m.percent());
        let blocked = host.blocked(ac).is_some();
        // G-Helper keeps the strip dark, or shows its own look, or one that can't be read.
        let rests = host.base.map(|b| if blocked { Look::Off } else { b });
        let (own, now) = (self.own_game().1, self.lid_now());
        let s = &mut self.lid;
        let mut picks = s.picks;
        // A game that brought its own look has it in place of the one for all games.
        let game = &mut picks[Moment::Game as usize];
        *game = own.or(*game);
        let (timer, download) = (s.work.timer(now), s.work.download(now));
        for (what, level) in [
            (
                Moment::Charging,
                pct.map(|p| lid::level28(f32::from(p) / 100.)),
            ),
            (Moment::Timing, timer),
            (Moment::Loading, download),
        ] {
            s.lid.level(what, level.unwrap_or(0));
        }
        let listen = gate.allow() && s.on && s.picks[Moment::Music as usize].is_some();
        if listen != s.music.is_some() {
            s.playing = false;
            s.music = listen.then(|| {
                let (back, wake) = (self.back_tx.clone(), self.wake);
                Music::start(move |p| {
                    let _ = back.send(Back::More(more::Done::Lid(Got::Playing(p))));
                    wake.now();
                })
            });
        }
        for (what, on) in [
            (Moment::Charging, lid::charging(ac, pct, m.status.stop_at())),
            (Moment::Low, !ac && pct.is_some_and(|p| p <= 20)),
            // (A game that brought a look may run in a window, where `status.game` is off.)
            (Moment::Game, m.status.game || own.is_some()),
            (Moment::Music, s.playing),
            (Moment::Closed, s.closed),
            (Moment::Timing, timer.is_some()),
            (Moment::Loading, download.is_some()),
        ] {
            s.lid.state(what, on);
        }
        let write = s.lid.next(now, &picks, s.on, blocked);
        let setup = s.lid.setup();
        let shows = (s.on && !blocked).then(|| s.lid.wanted(&picks)).flatten();
        // Ours on the strip: its own write says so. (Blocked, it is dark whoever wrote last.)
        let ours = s.lid.ours() && !blocked;
        let tell = (!ours).then_some(rests);
        if std::mem::replace(&mut s.told, tell) != tell
            && let Some(look) = tell.filter(|_| gate.allow())
        {
            std::thread::spawn(move || hw::slash_rests(gate, look));
        }
        if let Some(look) = write {
            self.job(move || {
                let ok = hw::slash_write(gate, look, setup).is_ok();
                more::Done::Lid(Got::Wrote(ok))
            });
        }
        let shown = &mut self.model.more.lid;
        let level = match shows {
            Some((_, Look::Bar { level, .. })) => Some(level),
            _ => None,
        };
        let shows = (shows.map(|w| w.0), level);
        if (shown.now, shown.level) != shows {
            (shown.now, shown.level) = shows;
            self.lid_redraw()?;
        }
        Ok(())
    }
    pub(super) fn lid_due(&self) -> Option<Duration> {
        let now = self.lid_now();
        // (With the switch off, or no strip, a timer's steps wake nothing.)
        let steps = self.lid.on && self.model.more.lid.host.as_ref().is_some_and(|h| h.present);
        let step = self.lid.work.due(now).filter(|_| steps);
        (self.lid.lid.due(now).into_iter().chain(step))
            .min()
            .map(|t| Duration::from_millis(t.saturating_sub(now)))
    }
    pub(super) fn lid_act(&mut self, a: &Act) -> Result<()> {
        match a {
            Act::LidOpen(i) => {
                self.model.more.lid.pick = *i;
                self.act(Act::Open(View::LidPick))
            }
            Act::LidSet(i, look) => {
                let info = &lid::MOMENTS[*i];
                if matches!(look, Some(Look::Bar { .. })) && !info.moment.fills() {
                    return Ok(());
                }
                let key = info.key;
                let values = &mut self.model.more.settings.values;
                if let Some(v) = look.map(Look::store) {
                    self.more.store.set(key, &v);
                    values.insert(key.into(), v);
                } else {
                    // Nothing stored: what it did before anyone chose is back.
                    self.more.store.remove(key);
                    values.remove(key);
                }
                self.lid_picks();
                self.redraw_spring(Preset::Snappy)
            }
            Act::LidTry(i) => {
                let now = self.lid_now();
                // A write that failed before is no reason to refuse: Try is how to ask again.
                let ac = self.model.ac();
                let host = self.model.more.lid.host.as_ref();
                if self.model.more.settings.feature("slash")
                    && host.is_some_and(|h| h.blocked(ac).is_none())
                    && !self.in_game()
                    && let Some(look) = self.lid.picks[*i]
                {
                    self.lid.lid.try_out(*i, look, now);
                }
                Ok(())
            }
            _ => Ok(()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_short_gap_between_songs_is_not_the_end() {
        let (mut gap, start) = (Gap::default(), Instant::now());
        let at = |ms| start + Duration::from_millis(ms);
        assert_eq!(gap.step(false, at(0)), (None, None));
        assert_eq!(gap.step(true, at(0)), (Some(true), None));
        assert_eq!(gap.step(false, at(100)), (None, Some(BETWEEN)));
        assert_eq!(gap.step(true, at(200)), (None, None));
        assert!(gap.step(false, at(300)).0.is_none());
        assert_eq!(gap.step(false, at(300) + BETWEEN), (Some(false), None));
    }

    /// The two calls this file listens for are pressed by the bar.
    #[test]
    fn the_bar_says_when_a_timer_rang_and_a_banner_came() {
        let bar = include_str!("../../../../bar/src/preview.rs");
        let center = include_str!("../../../../bar/src/center/mod.rs");
        assert!(bar.contains("ask(\"lid-timer\")") && center.contains("ask(\"lid-notice\")"));
    }

    /// The app's own events reach the light: a hidden app, its gate shut (nothing is written).
    #[allow(clippy::unwrap_used)]
    #[test]
    fn the_apps_events_pick_the_moment() {
        let ui = glass_ui::Ui::new_proof().unwrap();
        let mut app = super::super::tests::closing_home(&ui);
        // (On the charger the strip would fill up with the battery.)
        app.model.status.ac = Some(false);
        app.more.store = core::State::memory();
        app.model.more.lid.host = Some(Host {
            present: true,
            base: Some(Look::new(12)),
            ..Host::default()
        });
        let shown = |app: &mut App| {
            app.lid_step().unwrap();
            app.model.more.lid.now
        };
        app.lid_picks();
        assert_eq!(shown(&mut app), None, "nothing chosen");
        for m in [Moment::Normal, Moment::Game, Moment::Closed, Moment::Timer] {
            app.lid_act(&Act::LidSet(m as usize, Some(Look::new(m as u8))))
                .unwrap();
        }
        assert_eq!(app.more.store.get("lid_game"), Some("Bit Stream:3:0"));
        assert_eq!(shown(&mut app), Some(Moment::Normal as usize));
        // A windowed game with its own look (the Games window's message) turns the moment on.
        app.more.v2.game = (
            glass_sys::picker_link::game_pair(0, 2),
            glass_sys::picker_link::game_pair(0, 2),
        );
        assert_eq!(shown(&mut app), Some(Moment::Game as usize));
        app.more.v2.game = (0, 0);
        assert_eq!(shown(&mut app), Some(Moment::Normal as usize));
        app.model.status.game = true;
        assert_eq!(shown(&mut app), Some(Moment::Game as usize));
        // No try during a game.
        app.lid_act(&Act::LidTry(Moment::Timer as usize)).unwrap();
        assert_eq!(shown(&mut app), Some(Moment::Game as usize));
        app.lid.closed = true;
        assert_eq!(shown(&mut app), Some(Moment::Closed as usize));
        app.lid_flash(Moment::Timer);
        assert_eq!(shown(&mut app), Some(Moment::Timer as usize));
        // The charger's flash comes with core's own notice, as before.
        app.more_notice(&Notice::Unplugged);
        assert_eq!(shown(&mut app), Some(Moment::Unplugged as usize));
        // The screen goes off and comes back: ours is written again, after G-Helper's.
        app.lid_screen(true);
        app.lid_screen(false);
        let now = app.lid_now();
        assert!((app.lid.lid.due(now)).is_some_and(|t| t <= now + AFTER_GHELPER));
        // "No change" leaves no trace in the settings, and the usual flash is back.
        let plug = Moment::Plugged as usize;
        let show = Some(Look::new(12));
        app.model.more.lid.host.as_mut().unwrap().base = show;
        app.lid_picks();
        let usual = app.lid.picks[plug];
        assert!(usual.is_some());
        app.lid_act(&Act::LidSet(plug, show)).unwrap();
        assert_eq!(app.lid.picks[plug], show);
        app.lid_act(&Act::LidSet(plug, None)).unwrap();
        assert_eq!(app.more.store.get("lid_plug"), None);
        assert!(!app.model.more.settings.values.contains_key("lid_plug"));
        assert_eq!(app.lid.picks[plug], usual);
        // The master switch, by its own row.
        let i = (crate::extras::ALERTS.iter())
            .position(|s| s.key == "slash")
            .unwrap();
        app.act(Act::Setting(View::Alerts, i, 0)).unwrap();
        assert_eq!(shown(&mut app), None);
        assert!(app.model.more.lid_note(true).is_some(), "it says why");
        // Without a lid light nothing runs.
        app.act(Act::Setting(View::Alerts, i, 0)).unwrap();
        app.model.more.lid.host = Some(Host::default());
        app.model.more.lid.now = None;
        assert_eq!(shown(&mut app), None);
    }
}
