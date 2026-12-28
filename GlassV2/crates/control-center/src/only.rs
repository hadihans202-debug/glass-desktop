//! The Sound page's "only this app makes sound" (`glass_sys::app_sound`, which does the muting,
//! remembers it and takes it back). Here: which row it is, and which rows it silenced.
use crate::state::State;
use glass_sys::{
    app_sound::{App, AppSound, Snapshot, Watch},
    panel_data,
};
use std::sync::Arc;

/// The line to the apps' sound, only while the Sound page shows.
pub(crate) struct Sounds {
    sound: AppSound,
    watch: Watch,
    seen: Option<Arc<Snapshot>>,
}
impl Sounds {
    fn app(&self, row: &panel_data::App) -> Option<&App> {
        let apps = &self.seen.as_ref()?.apps;
        apps.iter().find(|a| a.pids.contains(&row.pid))
    }
    fn solo(&self) -> Option<&str> {
        self.seen.as_ref()?.solo.as_deref()
    }
    /// What Windows says now: a mute set here has no command of its own that a read follows.
    pub(crate) fn mark(&self, rows: &mut [panel_data::App]) {
        for row in rows {
            if let Some(muted) = self.app(row).map(|a| a.muted) {
                row.muted = muted;
            }
        }
    }
}
impl State {
    /// Follow the apps' sound while `on`. "Only" itself stays when the page closes.
    pub fn hear<W: Fn() + Send + Sync + 'static>(
        &mut self,
        on: bool,
        sound: impl FnOnce() -> AppSound,
        wake: impl FnOnce() -> W,
    ) {
        if !on {
            self.sounds = None;
        } else if self.sounds.is_none() {
            let sound = sound();
            self.sounds = Some(Sounds {
                watch: sound.watch(wake()),
                sound,
                seen: None,
            });
        }
    }
    /// True when the page must be drawn again.
    pub fn heard(&mut self) -> bool {
        let Some(s) = &mut self.sounds else {
            return false;
        };
        let new = s.watch.snapshot();
        if s.seen == new {
            return false;
        }
        s.seen = new;
        s.mark(&mut self.data.apps);
        true
    }
    /// This row's app is the only one that may make a sound.
    pub(crate) fn only(&self, row: usize) -> bool {
        self.sounds.as_ref().is_some_and(|s| {
            let app = self.data.apps.get(row).and_then(|r| s.app(r));
            s.solo().is_some() && app.map(|a| a.key.as_str()) == s.solo()
        })
    }
    /// Silent because another app is the only one. (One that began to play later is not muted.)
    pub(crate) fn hushed(&self, row: usize) -> bool {
        self.sounds.as_ref().is_some_and(|s| {
            let app = self.data.apps.get(row).and_then(|r| s.app(r));
            s.solo()
                .is_some_and(|solo| app.is_some_and(|a| a.muted && a.key != solo))
        })
    }
    /// The words beside "Apps".
    pub(crate) fn only_hint(&self) -> &'static str {
        let seen = self.sounds.as_ref().and_then(|s| s.seen.as_ref());
        match seen.map(|s| &s.solo) {
            Some(Some(_)) => "Apps that start later are not muted",
            Some(None) => "Right-click a speaker for only that app",
            None => "",
        }
    }
    /// A right click on a row's speaker, or a click on its "Only".
    pub(crate) fn toggle_only(&self, row: usize) {
        let Some(s) = &self.sounds else { return };
        if self.only(row) {
            s.sound.unsolo()
        } else if let Some(app) = self.data.apps.get(row).and_then(|r| s.app(r)) {
            s.sound.solo(&app.key)
        }
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::{fixtures::sample, ui::Page};
    use glass_sys::app_sound::{Fake, Kind, Session};
    use std::time::{Duration, Instant};

    /// The Sound page over a made-up Windows: System sounds, then one app per process 1 to 4.
    /// The owner muted app 3 himself.
    pub(crate) fn page() -> (State, AppSound, Fake) {
        let mut sessions: Vec<_> = (1..=4)
            .map(|pid| Session::fake(pid, &format!(r"C:\x\app{pid}.exe")))
            .collect();
        sessions[2].muted = true;
        let mut system = Session::fake(0, "system");
        system.kind = Kind::System;
        sessions.push(system);
        let (sound, fake) = AppSound::fake(sessions);
        let mut s = sample();
        let look = s.data.apps[0].clone();
        s.data.apps = (0..=4)
            .map(|pid| panel_data::App {
                pid,
                name: format!("App {pid}"),
                muted: pid == 3,
                ..look.clone()
            })
            .collect();
        s.open(Page::Sound);
        s.hear(true, || sound.clone(), || || ());
        until(&mut s, |s| s.only_hint().starts_with("Right"));
        (s, sound, fake)
    }
    pub(crate) fn until(s: &mut State, done: impl Fn(&State) -> bool) {
        let start = Instant::now();
        while !done(s) {
            assert!(start.elapsed() < Duration::from_secs(5), "no answer");
            std::thread::sleep(Duration::from_millis(5));
            s.heard();
        }
    }
    fn muted(fake: &Fake) -> Vec<u32> {
        let world = fake.world();
        let on = world.sessions.iter().filter(|s| s.muted);
        on.map(|s| s.pid).collect()
    }
    #[test]
    fn only_one_app_and_back_keeps_the_owners_own_mute() {
        let (mut s, _sound, fake) = page();
        assert_eq!(muted(&fake), [3]);
        s.toggle_only(2);
        until(&mut s, |s| s.only(2));
        assert_eq!(muted(&fake), [1, 3, 4], "system sounds stay");
        let rows = |s: &State, f: fn(&State, usize) -> bool| -> Vec<usize> {
            (0..5).filter(|&i| f(s, i)).collect()
        };
        assert_eq!(rows(&s, State::hushed), [1, 3, 4]);
        assert!(s.data.apps[4].muted && !s.data.apps[2].muted, "the rows");
        // A read of the page that began before the click does not bring the old speakers back.
        let mut old = s.data.clone();
        old.apps[4].muted = false;
        s.absorb(old, Instant::now());
        assert!(s.data.apps[4].muted);
        // Another app instead, then off.
        s.toggle_only(4);
        until(&mut s, |s| s.only(4));
        assert_eq!(muted(&fake), [1, 2, 3]);
        s.toggle_only(4);
        until(&mut s, |s| !s.only(4));
        assert_eq!(muted(&fake), [3], "his own mute");
        assert!(rows(&s, State::hushed).is_empty());
    }
    #[test]
    fn it_outlives_the_page_and_system_sounds_cannot_be_the_only_one() {
        let (mut s, sound, fake) = page();
        s.toggle_only(0);
        s.toggle_only(9);
        s.toggle_only(1);
        until(&mut s, |s| s.only(1));
        // The page closes: nothing is heard any more, the mutes stay.
        s.hear(false, || unreachable!(), || || ());
        assert!(!s.only(1) && !s.heard() && s.only_hint().is_empty());
        assert_eq!(muted(&fake), [2, 3, 4]);
        // Opened again it shows at once.
        s.hear(true, || sound.clone(), || || ());
        until(&mut s, |s| s.only(1));
        // Glass ends: exactly ours come back.
        assert!(sound.restore_all());
        assert_eq!(muted(&fake), [3]);
    }
    #[test]
    fn an_app_that_starts_later_is_not_muted_and_does_not_look_it() {
        let (mut s, _sound, fake) = page();
        s.toggle_only(1);
        until(&mut s, |s| s.only(1));
        let mut late = s.data.apps[1].clone();
        late.pid = 9;
        s.data.apps.push(late);
        fake.change(|w| w.sessions.push(Session::fake(9, r"C:\x\late.exe")));
        until(&mut s, |s| {
            let apps = &s.sounds.as_ref().and_then(|x| x.seen.clone());
            apps.as_ref().is_some_and(|x| x.apps.len() == 5)
        });
        assert_eq!(muted(&fake), [2, 3, 4]);
        assert!(s.hushed(2) && !s.hushed(5) && !s.data.apps[5].muted);
    }
}
