//! V1's extras on the UI thread: Settings switches, the 30 s alert checks, Stay awake, cleanup,
//! shader caches, game clips, notes, snippets, Wi-Fi fix, sound, hotkeys and window tools, the
//! count-up numbers and charging pulse. Slow work runs on threads and comes back as [`Done`];
//! every change goes through [`Gate`] (shut in preview and in tests).
use super::*;
use crate::extras::os::{self, Gate};
use crate::extras::{self as x, Alert, Awake, GpuWatch, Hotkey, Kind, RtxApp, Sense, Watch};
use crate::lid::Moment;
use crate::planner::Panel;
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::time::SystemTime;

/// A slider click or wheel notch glides its fill (and knob) there (spec: 120 ms `out`).
const GLIDE_MS: f32 = 120.;

/// What a background job found.
pub(super) enum Done {
    /// A quick note could only be written to the second file.
    NoteSpared,
    Tweaks(BTreeMap<&'static str, bool>),
    Sizes(u64, u64),
    Devices(Vec<(String, u8)>, Option<Panel>),
    Rtx(Vec<RtxApp>),
    /// The RTX driver's version, and the shader caches' size when it changed.
    Driver(Option<String>, u64),
    Optimized(u64),
    /// What used the battery run that began then.
    RunUse(i64, glass_sys::battery_use::Found),
    Shaders(u64),
    Wifi(bool, bool, Option<String>),
    Search(Option<String>),
    Report(Option<PathBuf>),
    Ended(String, bool),
    /// Fix audio: the output that came back (None: still none), or why it couldn't run.
    Audio(Option<()>, Option<String>),
    Admin(crate::helper::Action, std::result::Result<String, String>),
    Fans(crate::ui::Fans),
    FanSet(bool, bool),
    /// Dim check: sound playing now.
    Playing(bool),
    /// Headphones pause ran: still loud (muted) or paused.
    Headphones(bool),
    /// Quiet wake: the Wi-Fi after waking.
    Quiet(Option<String>),
    Helper((bool, bool), Vec<PathBuf>),
    Tools(View, u64, Vec<crate::ui::panel::Row>),
    Nothing,
    /// Extras v2 (more2.rs).
    V2(super::more2::Got),
    /// Sound page: each new app's name and icon.
    SoundApps(Vec<(u32, Option<String>, Option<glass_sys::pilot_data::Image>)>),
    /// The volume follow: when it was asked, then (volume, muted, each app's).
    Levels(Instant, Option<Levels>),
    FanRpm([Option<u32>; 2]),
    Lid(super::lid::Got),
}

type Levels = (u8, bool, Vec<(u32, u8)>);
const VOLUME_EVERY: Duration = Duration::from_millis(500);

/// A tray icon's look: colour, glyph, dot.
pub(super) type Look = (u32, char, Option<u32>);

pub(super) struct More {
    pub(super) store: core::State,
    pub(super) gate: Gate,
    watch: Watch,
    /// "Pause charging when very hot" (`feature_heatpause`).
    pub(super) heat: x::HeatRest,
    gpu: GpuWatch,
    tick: Instant,
    awake: Option<(Awake, Option<os::DiskRate>)>,
    snippets_seen: Option<SystemTime>,
    /// Extras v2's own state (more2.rs).
    pub(super) v2: super::more2::State,
    pinned: Vec<HWND>,
    pub(super) controls: Option<Arc<glass_sys::controls::Worker>>,
    /// A heat or memory alert waiting a few seconds for the app list.
    pending: Option<(Instant, Alert)>,
    /// Popups held while a game holds the screen (V1 Defer).
    held: Vec<Card>,
    /// The group of the popup whose line running out does something (hibernate, restart).
    pub timeout: Option<&'static str>,
    /// The count-up: started, length in ms, the numbers it counts to and the ones on screen.
    count: Option<(Instant, f32)>,
    count_to: [String; 4],
    count_shown: [String; 4],
    pulsing: Option<usize>,
    /// A volume slider being dragged: its id, target and the level under the pointer. The
    /// panel doesn't re-render meanwhile (the drag moves only the fill, knob and label).
    pub(super) drag: Option<(usize, Option<u32>, u8)>,
    force: Option<(u32, String)>,
    last_full: u64,
    busy: bool,
    dim: Option<os::Dimmer>,
    silent: u32,
    dim_look: Instant,
    output: String,
    /// Sound page names by pid, and the pids already looked up.
    sound_names: std::collections::HashMap<u32, String>,
    sound_asked: std::collections::HashSet<u32>,
    accent: u32,
    /// The tray morph: started, from, to, length in ms.
    pub morph: Option<(Instant, Look, Look, f32)>,
    /// The morph frame on the tray now (12 over the morph, V1).
    pub morph_frame: Option<usize>,
    pub look: Option<Look>,
    pub frame: HICON,
    pub tray_motion: Motion,
    pub plan_motion: Motion,
    /// (page, where it was opened from), for Back.
    pub trail: Vec<(View, View)>,
    /// Where each tab was scrolled to, while the panel is open.
    pub tab_scroll: Vec<(View, f32)>,
    /// A volume wheel's left-over travel.
    wheel: i32,
    /// The volume follow: the next read, one out, and when we last set a level ourselves.
    audio_at: Instant,
    audio_busy: bool,
    level_at: Instant,
    /// The tray tip last sent with the current picture.
    pub tray_sent: Option<String>,
    /// The press that closes the panel (click outside).
    pub away: glass_sys::click_away::Watcher,
}

impl More {
    pub fn new(preview: bool, wake: Wake) -> Self {
        let gate = Gate::new(!preview);
        let store = hw::state_dir().map_or_else(core::State::memory, |d| {
            core::State::open_file(&d, "extras.txt", preview)
        });
        let controls = glass_sys::controls::Worker::new(gate.allow(), move || wake.now())
            .ok()
            .map(Arc::new);
        Self {
            store,
            gate,
            watch: Watch::new(hw::now_ms()),
            heat: x::HeatRest::default(),
            gpu: GpuWatch::default(),
            tick: Instant::now(),
            awake: None,
            snippets_seen: None,
            v2: Default::default(),
            pinned: Vec::new(),
            controls,
            pending: None,
            held: Vec::new(),
            timeout: None,
            count: None,
            count_to: Default::default(),
            count_shown: Default::default(),
            pulsing: None,
            drag: None,
            force: None,
            last_full: 0,
            busy: false,
            dim: None,
            silent: 0,
            dim_look: Instant::now(),
            output: String::new(),
            sound_names: Default::default(),
            sound_asked: Default::default(),
            accent: 0,
            morph: None,
            morph_frame: None,
            look: None,
            frame: HICON::default(),
            tray_motion: Motion::resolve(Preset::Default, "tray", |_| None, true, false, false),
            plan_motion: Motion::resolve(Preset::Default, "plan", |_| None, true, false, false),
            trail: Vec::new(),
            tab_scroll: Vec::new(),
            wheel: 0,
            audio_at: Instant::now(),
            audio_busy: false,
            level_at: Instant::now(),
            tray_sent: None,
            away: glass_sys::click_away::Watcher::new(move || wake.now()),
        }
    }
}

fn snippets_file() -> Option<PathBuf> {
    hw::state_dir().map(|d| d.join(x::SNIPPETS_FILE))
}
pub(super) fn notes_file() -> Option<PathBuf> {
    glass_core::notes::path()
}
/// A query string for a web search.
fn escape(s: &str) -> String {
    s.bytes()
        .map(|b| match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                char::from(b).to_string()
            }
            b' ' => "+".into(),
            b => format!("%{b:02X}"),
        })
        .collect()
}

impl App<'_> {
    pub(super) fn job(&self, f: impl FnOnce() -> Done + Send + 'static) {
        let (back, wake) = (self.back_tx.clone(), self.wake);
        std::thread::spawn(move || {
            let _ = back.send(Back::More(f()));
            wake.now();
        });
    }

    /// At start: settings, hotkeys, snippets and the first reads.
    pub(super) fn more_start(&mut self) {
        self.model.more.settings.values = self.more.store.values().clone();
        self.more_motion();
        self.v2_start();
        self.lid_start();
        self.load_snippets();
        self.job(|| Done::Tweaks(os::read_tweaks()));
        self.job(|| Done::Devices(os::bt_batteries(), os::panel()));
        self.count_sizes();
        // The panel's first open shows the level at once.
        self.sound_request();
    }
    pub(super) fn more_stop(&mut self) {
        self.more.dim = None;
        self.lid_stop();
        self.v2_stop();
        if self.more.awake.take().is_some() {
            os::keep_awake(self.more.gate, false);
        }
    }

    /// V1's animation switches, read like Glass reads them ("popups" is this app's area). Read
    /// again on every open and on settings, power and game changes, never from a cache.
    pub(super) fn more_motion(&mut self) {
        self.resolve_motion(false);
    }

    pub(super) fn resolve_motion(&mut self, supply_changed: bool) {
        // (In preview this PC's own Glass settings stay out of it.)
        if !self.preview {
            let own = self.more.store.values().get("reduce_motion").cloned();
            let values = &mut self.model.more.settings.values;
            match reduced(&glass_sys::settings_text(), own) {
                Some(v) => values.insert("reduce_motion".into(), v),
                None => values.remove("reduce_motion"),
            };
        }
        let s = &self.model.more.settings;
        let windows = glass_ui::windows_motion().unwrap_or(true);
        let area = |id: &str| {
            Motion::resolve(
                Preset::Default,
                id,
                |k| s.get(k),
                windows,
                !self.model.ac(),
                self.model.status.game,
            )
        };
        let art_live = self.more.plan_motion.live;
        let was = self.motion.live;
        (self.motion, self.more.tray_motion, self.more.plan_motion) =
            (area("popups"), area("tray"), area("plan"));
        // Cycle chooses interpolation when it starts. Changing power can change
        // that choice even when battery simplification is disabled.
        if refresh_loop(art_live, self.more.plan_motion.live, supply_changed)
            && let Some(p) = &self.panel
        {
            crate::ui::art::loops(&p.host, &p.frame, self.more.plan_motion.live);
        }
        // The charging pulse restarts at its new rate (or stops).
        if (was != self.motion.live || supply_changed)
            && let (Some(k), Some(p)) = (self.more.pulsing.take(), &self.panel)
        {
            let _ = p.host.cycle(k, glass_ui::Loop::Pulse, 0., 1.6, 30, false);
        }
    }

    fn keyboard(&self, level: u8) {
        let gate = self.more.gate;
        std::thread::spawn(move || hw::set_keyboard_light(gate, level));
    }
    /// The mode changed: its keyboard light, and Windows' accent if that follows it.
    pub(super) fn more_mode(&mut self, mode: i32, colour: u32) {
        let s = &self.model.more.settings;
        if let Some(l) = s
            .get(&format!("kb_{mode}"))
            .and_then(|v| v.parse::<u8>().ok())
        {
            self.keyboard(l);
        }
        self.follow_accent(colour);
    }
    fn follow_accent(&mut self, colour: u32) {
        if !self.model.more.settings.feature("winaccent")
            || colour == self.more.accent
            || colour == 0
            || self.in_game()
            || !self.more.gate.allow()
        {
            return;
        }
        if self
            .more
            .store
            .get("orig_accent_palette")
            .is_none_or(str::is_empty)
        {
            for (k, v) in os::accent_saved().unwrap_or_default() {
                self.more.store.set(&k, v);
            }
        }
        self.more.accent = colour;
        let gate = self.more.gate;
        std::thread::spawn(move || os::accent_follow(gate, colour));
    }
    fn restore_accent(&mut self) {
        self.more.accent = 0;
        let saved: BTreeMap<String, String> = self.more.store.values().clone();
        self.more.store.set("orig_accent_palette", "");
        let gate = self.more.gate;
        std::thread::spawn(move || os::accent_restore(gate, |k| saved.get(k).cloned()));
    }

    /// Back from sleep: Quiet wake mutes the speakers on battery until it knows where it is.
    pub(super) fn more_resume(&mut self) {
        let s = self.model.more.sound.clone().unwrap_or_default();
        if !self.model.more.settings.feature("quiet")
            || self.model.ac()
            || s.muted
            || x::is_headphones(&s.output)
            || !self.more.gate.allow()
        {
            return;
        }
        if let Some(c) = &self.more.controls {
            c.submit(glass_sys::controls::Command::Mute(true));
        }
        let home = self.more.store.get("home_wifi").unwrap_or("").to_owned();
        let controls = self.more.controls.clone();
        self.job(move || {
            // Wi-Fi comes back a few seconds after waking.
            for _ in 0..10 {
                if let Some(ssid) = os::wifi_ssid() {
                    if x::is_home(&home, &ssid) {
                        if let Some(c) = &controls {
                            c.submit(glass_sys::controls::Command::Mute(false));
                        }
                        return Done::Nothing;
                    }
                    return Done::Quiet(Some(ssid));
                }
                std::thread::sleep(Duration::from_secs(2));
            }
            Done::Quiet(None)
        });
    }

    /// Plug, unplug, finished downloads, heat and memory light the lid (V1 Slash.Play calls).
    pub(super) fn more_notice(&mut self, n: &Notice) {
        match n {
            Notice::Plugged { .. } => self.lid_flash(Moment::Plugged),
            Notice::Unplugged => self.lid_flash(Moment::Unplugged),
            _ => {}
        }
    }

    /// The output moved from headphones to something else while playing: pause, then mute if
    /// it is still loud (V1 OnOutputChanged).
    fn output_changed(&mut self, now: &str) {
        let was = std::mem::replace(&mut self.more.output, now.to_owned());
        if was.is_empty()
            || !x::is_headphones(&was)
            || x::is_headphones(now)
            || !self.model.more.settings.feature("headphones")
            || self.in_game()
            || !self.more.gate.allow()
        {
            return;
        }
        let controls = self.more.controls.clone();
        self.job(move || {
            use glass_sys::controls::{Command, Media};
            std::thread::sleep(Duration::from_millis(500));
            let Some(c) = controls.filter(|_| os::playing()) else {
                return Done::Nothing;
            };
            c.submit(Command::Media(Media::Pause));
            std::thread::sleep(Duration::from_millis(1200));
            let still = os::playing();
            if still {
                c.submit(Command::Mute(true));
            }
            Done::Headphones(still)
        });
    }

    pub(super) fn count_sizes(&self) {
        self.job(|| {
            let clips = x::clips_dir(&std::env::temp_dir());
            Done::Sizes(x::folder_size(&os::shader_dirs()), x::folder_size(&[clips]))
        });
    }

    /// Re-reads the snippets file when it changed (the Ctrl+Alt+V palette reads the list).
    pub(super) fn load_snippets(&mut self) {
        let Some(path) = snippets_file() else { return };
        let seen = std::fs::metadata(&path).and_then(|m| m.modified()).ok();
        if seen == self.more.snippets_seen && (seen.is_some() || self.more.snippets_seen.is_some())
        {
            return;
        }
        self.more.snippets_seen = seen;
        let list = std::fs::read_to_string(&path)
            .map(|t| x::v2::parse_snippets(&t))
            .unwrap_or_default();
        self.model.more.snippets = list.len();
        self.model.more.v2.snippets = list;
    }

    /// A popup from the extras: logged, held while snoozed, in quiet hours (a "sound was muted"
    /// notice is not) or while a game holds the screen, never taking focus.
    /// shortcut: held alerts live in memory and are lost on exit.
    pub(super) fn alert(&mut self, c: Card) -> Result<()> {
        let quiet = !self.alert_allowed(&c.title);
        if quiet && !mute_notice(&c) || holds(self.in_game(), self.popup.is_some(), &c) {
            keep(&mut self.more.held, c);
            return Ok(());
        }
        self.show_card(c)
    }

    /// A line in the panel's footer: until the next plan switch, or 8 s after the panel opens.
    pub(super) fn footer_note(&mut self, line: &str) -> Result<()> {
        if self.model.switching.as_ref().is_some_and(|s| !s.done) {
            return Ok(());
        }
        self.clear_switch = None;
        // The footer only draws a switch line. `ok`, or the hero reads "Not confirmed".
        self.model.switching = Some(super::Switching {
            plan: crate::core::Plan::Silent,
            id: None,
            line: line.to_owned(),
            done: true,
            ok: true,
        });
        self.redraw_panel()
    }

    /// A finished footer line with no timer gets one when the panel opens.
    pub(super) fn start_note_timer(&mut self) {
        if self.clear_switch.is_none() && self.model.switching.as_ref().is_some_and(|s| s.done) {
            self.clear_switch = Some(Instant::now() + Duration::from_secs(8));
        }
    }

    /// A volume bar is on screen: it follows the volume keys and other apps' changes.
    fn follows_volume(&self) -> bool {
        matches!(self.model.view, View::Home | View::Sound)
            && self.panel.as_ref().is_some_and(|p| p.closing.is_none())
            && self.model.more.sound.is_some()
            && self.more.drag.is_none()
            && !self.model.status.game
            && !glass_sys::screen::off()
    }
    /// shortcut: read twice a second while shown; an endpoint callback if that ever costs.
    fn volume_step(&mut self) {
        let now = Instant::now();
        if !self.follows_volume() || self.more.audio_busy || now < self.more.audio_at {
            return;
        }
        self.more.audio_busy = true;
        self.more.audio_at = now + VOLUME_EVERY;
        self.job(move || {
            let _com = glass_sys::status::Worker::new();
            let percent = |v: f32| (v * 100.).round().clamp(0., 100.) as u8;
            let levels = glass_sys::status::audio().ok().map(|a| {
                let apps = a.apps.iter().map(|x| (x.0, percent(x.1))).collect();
                (percent(a.master), a.muted, apps)
            });
            Done::Levels(now, levels)
        });
    }

    /// Every step: sound updates, waiting alerts, count-up, the charging pulse.
    pub(super) fn more_step(&mut self) -> Result<()> {
        self.volume_step();
        if !self.model.more.v2.calm.is_empty() {
            let game = self.in_game();
            self.calm_step(glass_sys::desktop::front_window(), game);
        }
        let update = self.more.controls.as_ref().and_then(|c| c.try_take());
        // The row was hidden on the click: a fresh read brings it back.
        if update.as_ref().is_some_and(|u| disconnect_failed(&u.done)) {
            self.sound_request();
        }
        if let Some(u) = update
            && let Some(d) = u.data
        {
            self.v2_snapshot(&d);
            let output = (d.outputs.iter())
                .find(|o| o.connected)
                .map(|o| o.name.clone())
                .unwrap_or_default();
            if output != self.more.output {
                self.output_changed(&output);
            }
            let was = self.model.more.sound.as_ref();
            // A read without a level keeps the last known one; there is no made-up 0.
            let level = d.volume.or(was.map(|s| s.volume));
            let sound = level.map(|volume| Sound {
                output,
                volume,
                muted: d.muted.or(was.map(|s| s.muted)).unwrap_or(false),
                apps: d
                    .apps
                    .iter()
                    .map(|a| {
                        let name = self.more.sound_names.get(&a.pid).unwrap_or(&a.name);
                        (a.pid, name.clone(), a.volume)
                    })
                    .collect(),
            });
            if let Some(sound) = sound {
                self.sound_looks(&sound);
                if self.model.more.sound.as_ref() != Some(&sound) {
                    self.model.more.sound = Some(sound);
                    self.redraw_panel()?;
                }
            }
        }
        self.tray_frame();
        self.dim_step();
        self.v2_step()?;
        if let Some((at, a)) = self.more.pending
            && Instant::now() >= at
        {
            self.more.pending = None;
            self.pending_alert(a)?;
        }
        if let Some((at, ms)) = self.more.count {
            let p = (at.elapsed().as_secs_f32() * 1000. / ms).min(1.);
            if p >= 1. {
                self.more.count = None;
                self.model.more.count = None;
                self.redraw_panel()?;
            } else {
                if let Some(c) = self.model.more.count.as_mut() {
                    c.0 = p;
                }
                self.count_frame()?;
            }
        }
        let want = self
            .panel
            .as_ref()
            .filter(|p| {
                p.closing.is_none()
                    && self.model.view == View::Home
                    && !self.motion.instant
                    && !self.motion.fade
                    && !glass_sys::screen::off()
            })
            .and_then(|p| p.frame.pulse);
        if want != self.more.pulsing {
            // Owner pick: 1.6 s from full to 45 %; interpolated at the display rate, stepped
            // at 15 fps only on battery-simple.
            let fps = if self.motion.live { 30 } else { 15 };
            if let Some(p) = &self.panel {
                if let Some(old) = self.more.pulsing {
                    let _ = p
                        .host
                        .cycle(old, glass_ui::Loop::Pulse, 0., 1.6, fps, false);
                }
                if let Some(k) = want {
                    let _ = p.host.cycle(k, glass_ui::Loop::Pulse, 0., 1.6, fps, true);
                }
            }
            self.more.pulsing = want;
        }
        Ok(())
    }
    /// One count-up frame: only the stat numbers whose whole number changed repaint, at the
    /// same size (figure-space padding), no layout or window change.
    fn count_frame(&mut self) -> Result<()> {
        let t = self.theme();
        let Some((p, from)) = &self.model.more.count else {
            return Ok(());
        };
        // (Mid-turn the cells are the old page's, the numbers the new one's.)
        let still = self.turning.is_none();
        let Some(s) = (self.panel.as_mut()).filter(|s| s.closing.is_none() && still) else {
            return Ok(());
        };
        let mut stale = false;
        for (i, key) in s.frame.marks.counts.iter().enumerate().take(4) {
            let text = crate::extras::count_text(&from[i], &self.more.count_to[i], *p);
            if self.more.count_shown[i] == text {
                continue;
            }
            // Fixed-width labels: a new digit repaints the sprite only.
            let label = if is_live(self.model.view) {
                panel::live_graph::number_label(self.ui, t, &text)?
            } else {
                panel::count_label(self.ui, t, i, &text)?
            };
            stale |= s.host.replace(*key, label).is_err();
            self.more.count_shown[i] = text;
        }
        if stale {
            // Only if the cell was laid out differently (never for a fixed-width number).
            return self.sync_panel();
        }
        Ok(())
    }
    /// CPU-driven motion runs: the loop steps once per composed frame (`flush_frame`).
    pub(super) fn cpu_motion(&self) -> bool {
        self.more.count.is_some()
            || self.more.morph.is_some()
            || art_moves(crate::ui::art::running(), glass_sys::screen::off())
    }
    pub(super) fn more_timeout(&self) -> Option<Duration> {
        if self.cpu_motion() {
            return Some(Duration::ZERO);
        }
        if self.v2_recording() {
            return Some(Duration::from_millis(16));
        }
        self.follows_volume().then_some(VOLUME_EVERY)
    }

    /// The tray morph (V1 Tray.Morph): 12 frames over 400 ms, each drawn once when it is due,
    /// then the final icon.
    fn tray_frame(&mut self) {
        let Some((at, from, to, ms)) = self.more.morph else {
            return;
        };
        let t = at.elapsed().as_secs_f32() * 1000. / ms;
        let done = t >= 1.;
        let i = ((t * 12.) as usize).min(11);
        if !done && self.more.morph_frame == Some(i) {
            return;
        }
        self.more.morph_frame = Some(i);
        let (new, scale, turn) = x::morph(i as f32 / 11.);
        let l = if new { to } else { from };
        let icon = if done {
            None
        } else {
            make_icon(self.ui, l.0, l.1, l.2, scale, turn).ok()
        };
        let old = std::mem::replace(&mut self.more.frame, icon.unwrap_or_default());
        if done {
            self.more.morph = None;
        }
        self.more.tray_sent = None; // a new picture
        let _ = self.tray(NIM_MODIFY);
        // SAFETY: the frame just replaced on the tray.
        unsafe {
            if !old.is_invalid() {
                let _ = DestroyIcon(old);
            }
        }
    }

    /// Dim a paused fullscreen game or video; any input, sound or leaving fullscreen undims.
    fn dim_step(&mut self) {
        if self.more.dim.is_none() || self.more.dim_look.elapsed() < Duration::from_secs(1) {
            return;
        }
        self.more.dim_look = Instant::now();
        if os::idle_s() < 2 || os::pad_idle_s() < 2 || !hw::game_screen() {
            self.more.dim = None;
        } else if self.more.silent.is_multiple_of(3) {
            self.job(|| Done::Playing(os::playing()));
        }
        self.more.silent += 1;
    }
    /// Another page opened: a live page's number counts up from zero, nothing else runs on.
    pub(super) fn count_page(&mut self, v: View) {
        (self.more.count, self.model.more.count) = (None, None);
        if is_live(v) {
            self.count_from(None);
        }
    }
    /// V1 count-up: from zero when the panel opens (`None`), else from the numbers shown before.
    pub(super) fn count_from(&mut self, before: Option<[String; 4]>) {
        let s = &self.model.more.settings;
        // Off with the switch, and on battery-simple or reduce motion (numbers just change).
        let on = s.get("anim_numbers") != Some("0") && self.motion.live;
        let now = counted(&self.model);
        let rises = before.is_none();
        let from = before.unwrap_or_else(|| std::array::from_fn(|_| "0".to_owned()));
        if !on || from.iter().zip(&now).all(|(a, b)| a == b) {
            return;
        }
        let speed = x::SPEEDS[s.speed("anim_numbers")]
            .1
            .parse::<f32>()
            .unwrap_or(1.);
        let ms = if rises { 400. } else { 280. } / speed;
        self.more.count = Some((Instant::now(), ms));
        self.more.count_shown =
            std::array::from_fn(|i| crate::extras::count_text(&from[i], &now[i], 0.));
        self.more.count_to = std::array::from_fn(|i| now[i].clone());
        self.model.more.count = Some((0., from));
    }

    /// Every 30 s (V1 Pulse).
    pub(super) fn more_tick(&mut self) -> Result<()> {
        if self.more.tick.elapsed() < Duration::from_secs(30) {
            return Ok(());
        }
        self.more.tick = Instant::now();
        let now = hw::now_ms();
        let game = self.in_game();
        if game {
            self.more.last_full = now;
        }
        self.more.busy = self.popup.is_some() || self.panel.is_some();
        let m = &self.model;
        let sense = Sense {
            now,
            temp: m.stats.cpu_temp_c.map(|t| t.value),
            temp_limit: crate::extras::CPU_LIMIT,
            turbo: m.status.mode() == Some(core::TURBO),
            mem_load: m.stats.memory.map(|r| r.value.load_pct),
            pct: m.percent().map(i32::from),
            ac: m.ac(),
            idle_s: os::idle_s(),
            fullscreen: game,
            busy: self.more.busy,
            disk_free: os::disk_free_c(),
            uptime_ms: os::uptime_ms(),
        };
        let settings = self.model.more.settings.clone();
        let status = &self.model.status;
        let heat = x::Heat {
            now,
            temp: sense.temp,
            pct: sense.pct,
            ac: sense.ac,
            limit: status.limit,
            held: status.held(),
            paused: status.heat_pause,
            on: settings.feature("heatpause"),
        };
        // Only a change is sent: a command makes the worker walk the processes.
        if let Some(on) = self.more.heat.look(&heat) {
            self.send(Cmd::HeatPause(on));
        }
        // Glass' 20-minute eye breaks replace the 2-hour card: never two reminders for one thing.
        let eyes = || {
            let text = glass_sys::settings_text();
            matches!(
                glass_sys::quick::value(&text, "eye_breaks"),
                Some("1" | "true" | "on")
            )
        };
        let alerts = self
            .more
            .watch
            .tick(&sense, |k| settings.feature(k) && (k != "break" || !eyes()));
        for a in alerts {
            match a {
                Alert::Heat(_) | Alert::Memory(_) => {
                    // Name the app: the sampler measures them for a few seconds first.
                    self.sampler.want_apps();
                    self.more.pending = Some((Instant::now() + Duration::from_secs(4), a));
                }
                Alert::SleepDrain { lost, minutes } => {
                    self.alert(card::sleep_drain(lost, minutes))?
                }
                Alert::SleepHeat { temp, .. } => self.alert(card::sleep_heat(temp))?,
                Alert::Break { minutes } => self.alert(card::break_reminder(minutes))?,
                Alert::Disk(free) => self.alert(card::disk(free))?,
                Alert::Restart { days } => {
                    let card = card::restart_reminder(days, os::reboot_required());
                    self.alert(card::with_running(card, &glass_sys::cut_off::shared()))?
                }
            }
        }
        let pulse = self.more.watch.pulses();
        if self.more.dim.is_none()
            && settings.feature("dim")
            && sense.fullscreen
            && sense.idle_s >= 600
        {
            self.job(|| Done::Playing(os::playing()));
        }
        // Stay awake: done once downloads go quiet.
        if let Some((a, disk)) = self.more.awake.as_mut() {
            let mbps = disk.as_ref().map_or(0., os::DiskRate::mbps);
            let finished = a.check(now, os::net_bytes(), mbps);
            self.model.more.awake = Some(a.mbps);
            if finished {
                self.more.awake = None;
                self.model.more.awake = None;
                self.apply_awake();
                self.lid_flash(Moment::Downloads);
                let _ = self.tray(NIM_MODIFY);
                if sense.idle_s >= 300 && !game {
                    self.more.timeout = Some("hibernate");
                    self.show_card(card::awake_away())?;
                } else {
                    self.alert(card::awake_using())?;
                }
            }
        }
        // The RTX watcher, every minute, never near a game.
        if pulse.is_multiple_of(2)
            && settings.feature("gpu")
            && m_gpu(&self.model) != core::ECO
            && !game
            && !self.more.busy
            && now.saturating_sub(self.more.last_full) >= 15 * x::MIN
            && !glass_sys::screen::off()
        {
            self.job(|| Done::Rtx(os::rtx_apps()));
        }
        self.load_snippets();
        self.more.pinned.retain(|h| os::window_alive(*h));
        self.model.more.pinned = self.more.pinned.len();
        self.job(|| Done::Devices(os::bt_batteries(), os::panel()));
        let since = |k: &str| now.saturating_sub(self.more.store.time(k).unwrap_or(0));
        if pulse % 10 == 7
            && settings.feature("cleanup")
            && since("last_cleanup") > 7 * x::DAY
            && sense.ac
            && sense.idle_s >= 300
            && !game
        {
            self.more.store.set_time("last_cleanup", now);
            let gate = self.more.gate;
            self.job(move || Done::Sizes(os::optimize(gate), u64::MAX));
        } else if pulse % 10 == 3
            && settings.feature("cleanup")
            && since("last_clip_cleanup") > x::DAY
            && !game
        {
            self.more.store.set_time("last_clip_cleanup", now);
            let gate = self.more.gate;
            self.job(move || Done::Sizes(os::clean_clips(gate), u64::MAX));
        }
        if pulse % 60 == 1 {
            let old = self.more.store.get("nv_driver").map(str::to_owned);
            // The shader caches are walked only when a new driver will offer to clear them.
            self.job(move || {
                let v = os::nv_driver();
                let size = match (&old, &v) {
                    (Some(a), Some(b)) if a != b => x::folder_size(&os::shader_dirs()),
                    _ => 0,
                };
                Done::Driver(v, size)
            });
        }
        self.v2_tick(now, pulse, game)?;
        // Held popups, once the game is gone and nothing else shows.
        if !game
            && self.popup.is_none()
            && let Some(i) = next_held(&self.more.held, self.quiet())
        {
            let c = self.more.held.remove(i);
            self.show_card(c)?;
        }
        Ok(())
    }

    /// Heat and memory: now the app list is fresh.
    fn pending_alert(&mut self, a: Alert) -> Result<()> {
        let apps = self.model.stats.apps.as_ref().map(|a| a.value.clone());
        let c = match a {
            Alert::Heat(t) => {
                let hog = apps.as_ref().and_then(|a| {
                    (a.cpu_total >= 15.)
                        .then(|| a.cpu.iter().find(|h| h.cpu >= 8.))
                        .flatten()
                        .map(|h| card::HeatApp {
                            name: h.name.clone(),
                            label: h.label.clone(),
                            cpu: h.cpu.round() as u32,
                            closable: h.closable,
                            background: h.background,
                        })
                });
                card::heat(t, hog, self.model.status.mode() != Some(core::SILENT))
            }
            Alert::Memory(load) => {
                let list: Vec<(String, String, u64)> = apps
                    .map(|a| {
                        a.memory
                            .iter()
                            .filter(|h| h.closable && !stats::is_protected(&h.name))
                            .take(2)
                            .map(|h| (h.name.clone(), h.label.clone(), h.bytes))
                            .collect()
                    })
                    .unwrap_or_default();
                card::memory(load, &list)
            }
            _ => return Ok(()),
        };
        self.lid_flash(Moment::Warning);
        self.alert(c)
    }

    /// A popup's line ran out: hibernate (if still nobody uses it) or restart.
    pub(super) fn more_timed_out(&mut self, group: &str) {
        if self.more.timeout.take() != Some(group) {
            return;
        }
        let gate = self.more.gate;
        match group {
            "hibernate" if os::idle_s() >= 60 && !self.in_game() => {
                if gate.allow() && !os::hibernate(gate) {
                    let _ = self.show_card(card::hibernate_failed());
                }
            }
            "restarting" => {
                std::thread::spawn(move || os::restart(gate));
            }
            _ => {}
        }
    }

    pub(super) fn more_back(&mut self, d: Done) -> Result<()> {
        match d {
            Done::Lid(g) => return self.lid_back(g),
            Done::Tweaks(t) => self.model.more.settings.tweaks = Some(t),
            Done::Sizes(s, c) if c == u64::MAX => {
                let _ = s; // a silent weekly or daily cleanup: count again
                self.count_sizes();
            }
            Done::Sizes(s, c) => {
                self.model.more.shaders = Some(s);
                self.model.more.clips = Some(c);
            }
            Done::Devices(bt, panel) => {
                self.model.more.bt = bt;
                self.model.more.panel = panel;
            }
            Done::Rtx(list) => {
                let ignored = self.more.store.get("gpu_ignore").unwrap_or("").to_owned();
                if !self.in_game()
                    && let Some(a) = self.more.gpu.find(&list, &ignored, hw::now_ms())
                {
                    self.alert(card::rtx_watch(&a))?;
                }
            }
            Done::Driver(v, size) => {
                let old = self.more.store.get("nv_driver").map(str::to_owned);
                if let Some(v) = v.filter(|v| old.as_deref() != Some(v.as_str())) {
                    self.more.store.set("nv_driver", &v);
                    if size > 0 {
                        self.model.more.shaders = Some(size);
                    }
                    if old.is_some()
                        && self.model.more.settings.feature("shaders")
                        && !self.more.busy
                        && size > 0
                    {
                        self.alert(card::shaders_offer(size, Some(&v)))?;
                    }
                }
            }
            Done::Optimized(freed) => {
                let off = self.model.more.settings.tweaks_off();
                self.show_card(card::optimized(freed, off))?;
                self.count_sizes();
            }
            Done::Shaders(freed) => {
                self.show_card(card::shaders_done(freed))?;
                self.count_sizes();
            }
            Done::NoteSpared => self.show_card(card::note_spared())?,
            Done::Wifi(online, wlan, ssid) => {
                self.show_card(card::wifi_done(online, wlan, ssid.as_deref()))?
            }
            // A game came forward while the selection was read: no browser over it.
            Done::Search(_) if self.in_game() => {}
            Done::Search(text) => match text {
                Some(t) => {
                    let t: String = t.split_whitespace().collect::<Vec<_>>().join(" ");
                    let t: String = t.chars().take(300).collect();
                    shell_open(&format!("https://www.google.com/search?q={}", escape(&t)));
                }
                None => self.show_card(card::search_none())?,
            },
            Done::Report(p) => {
                let in_game = p.is_some() && self.in_game();
                let (open, note) = after_report(p, in_game);
                if let Some(p) = open {
                    os::open(&p);
                }
                if let Some(line) = note {
                    self.footer_note(line)?;
                }
            }
            Done::Ended(label, ok) => {
                if !ok {
                    self.sound(Chime::Error);
                    self.show_card(card::end_failed(&label))?;
                }
            }
            Done::Audio(back, err) => {
                self.sound_request();
                let name = self.model.more.sound.as_ref().map(|s| s.output.clone());
                let out = back.and(name).map(|n| {
                    if n.is_empty() {
                        "your speakers".into()
                    } else {
                        n
                    }
                });
                self.show_card(card::audio_done(out.as_deref(), err.as_deref()))?
            }
            Done::Admin(a, r) => {
                self.show_card(card::admin_done(&a, &r))?;
                if matches!(self.model.view, View::Services | View::Devices | View::Dns) {
                    self.read_tools(self.model.view);
                } else {
                    self.helper_view();
                }
            }
            Done::Levels(asked, levels) => {
                self.more.audio_busy = false;
                // A read from before our own last change would pull the bar back.
                if self.more.drag.is_none()
                    && asked > self.more.level_at + Duration::from_millis(300)
                    && let Some((volume, muted, apps)) = levels
                    && let Some(s) = self.model.more.sound.as_mut()
                    && follow(s, volume, muted, &apps)
                {
                    self.redraw_panel()?;
                }
            }
            Done::FanRpm(rpm) => {
                if let Some(f) = self.model.more.fans.as_mut().filter(|f| f.rpm != rpm) {
                    f.rpm = rpm;
                    self.redraw_panel()?;
                }
            }
            Done::Fans(f) => {
                self.model.more.fans = Some(f);
                self.redraw_panel()?;
            }
            Done::FanSet(ok, max) => {
                self.show_card(card::fans_done(ok, max))?;
                self.more_view(View::Fans);
            }
            Done::Playing(playing) => {
                if self.more.dim.is_some() {
                    if playing {
                        self.more.dim = None;
                    }
                } else {
                    let (n, dim) = x::dim_check(
                        self.more.silent,
                        os::idle_s(),
                        os::pad_idle_s(),
                        hw::game_screen(),
                        playing,
                    );
                    self.more.silent = n;
                    if dim && self.model.more.settings.feature("dim") {
                        self.more.dim = os::Dimmer::show(self.more.gate);
                        self.more.dim_look = Instant::now();
                    }
                }
            }
            Done::Headphones(muted) => self.alert(card::headphones_gone(muted))?,
            Done::Quiet(ssid) => self.alert(card::quiet_wake(ssid.as_deref()))?,
            Done::Tools(v, n, rows) => {
                if self.model.view == v && self.model.more.admin_scan == n {
                    self.model.more.admin_rows = Some(rows);
                    self.redraw_panel()?;
                }
            }
            Done::Helper(state, list) => {
                self.model.more.helper = state;
                self.model.more.allowed = list;
                if let Some(t) = self.model.more.settings.tweaks.as_mut() {
                    t.insert("helper", state.0);
                }
                self.redraw_panel()?;
            }
            Done::Nothing => {}
            Done::V2(g) => self.v2_back(g)?,
            Done::RunUse(at, found) => self.run_used(at, found)?,
            Done::SoundApps(found) => {
                for (pid, name, img) in found {
                    if let Some(n) = name {
                        self.more.sound_names.insert(pid, n);
                    }
                    if let Some(i) = img {
                        let icons = &mut self.model.more.sound_icons;
                        icons.push((pid, i.width, i.height, i.pixels));
                    }
                }
                if let Some(s) = self.model.more.sound.as_mut() {
                    for a in &mut s.apps {
                        if let Some(n) = self.more.sound_names.get(&a.0) {
                            a.1.clone_from(n);
                        }
                    }
                }
                self.redraw_panel()?;
            }
        }
        Ok(())
    }

    fn read_tools(&mut self, v: View) {
        self.model.more.admin_rows = None;
        self.model.more.admin_scan = self.model.more.admin_scan.wrapping_add(1);
        let n = self.model.more.admin_scan;
        if self.more.gate.allow() {
            self.job(move || Done::Tools(v, n, crate::ui::admin::read(v)));
        }
    }
    fn helper_view(&self) {
        self.job(|| {
            let state = (
                crate::helper::win::running(),
                crate::helper::win::installed(),
            );
            Done::Helper(state, crate::helper::win::allowed())
        });
    }
    fn admin_job(&mut self, a: crate::helper::Action) {
        let gate = self.more.gate;
        self.job(move || {
            // A connection can disappear while its confirmation is open.
            if let crate::helper::Action::Dns(..) = &a
                && gate.allow()
                && !crate::ui::admin::read(View::Dns)
                    .iter()
                    .any(|r| matches!(&r.act,Some(Act::AdminAsk(x)) if x==&a))
            {
                return Done::Admin(a, Err("connection changed".into()));
            }
            let r = crate::helper::win::request(gate, &a, true);
            Done::Admin(a, r)
        });
    }

    /// Looks up the display name and icon of apps new on the Sound page (off the UI thread);
    /// forgets the ones gone, so a reused pid is looked up again.
    fn sound_looks(&mut self, sound: &Sound) {
        let here = |p: &u32| sound.apps.iter().any(|a| a.0 == *p);
        self.more.sound_asked.retain(here);
        self.more.sound_names.retain(|p, _| here(p));
        self.model.more.sound_icons.retain(|i| here(&i.0));
        let new: Vec<u32> = sound
            .apps
            .iter()
            .map(|a| a.0)
            .filter(|p| self.more.sound_asked.insert(*p))
            .collect();
        if new.is_empty() {
            return;
        }
        self.job(move || {
            use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx};
            // SAFETY: this job's own thread; the shell reads need COM.
            let _ = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
            Done::SoundApps(
                new.into_iter()
                    .map(|p| {
                        let (name, img) = crate::stats::app_look(p);
                        (p, name, img)
                    })
                    .collect(),
            )
        });
    }

    /// Press, drag or wheel on a volume slider: its level from the pointer (or ±5 a notch). The
    /// press glides the fill and knob there (120 ms), a drag then follows 1:1 moving only the
    /// fill, the knob and the label; a wheel notch glides the fill and animates the panel.
    pub(super) fn slide(&mut self, w: Which, id: usize, wheel: Option<i16>) -> Result<()> {
        let Some(p) = self.panel.as_ref().filter(|_| w == Which::Panel) else {
            return Ok(());
        };
        let Some(hit) = p.frame.hits.iter().find(|h| h.id == id) else {
            return Ok(());
        };
        let Act::Volume(target) = hit.act else {
            return Ok(());
        };
        // None while its level is not known yet: a step from there would start at 0.
        let Some(sl) = p.frame.marks.sliders.iter().find(|s| s.hit == id).copied() else {
            return Ok(());
        };
        let s = self.model.more.sound.clone().unwrap_or_default();
        let now = match target {
            None => s.volume,
            Some(pid) => s.apps.iter().find(|a| a.0 == pid).map_or(0, |a| a.2),
        };
        let level = match wheel {
            Some(d) => (i32::from(now) + wheel_steps(&mut self.more.wheel, d)).clamp(0, 100) as u8,
            None => {
                let [r, _, rw, _] = hit.r;
                let x = p.input.position()[0] - r as f32;
                (x / rw.max(1) as f32 * 100.).round().clamp(0., 100.) as u8
            }
        };
        if level == now && !(s.muted && target.is_none()) {
            return Ok(());
        }
        self.set_level(target, level);
        if let Some(c) = &self.more.controls {
            use glass_sys::controls::Command;
            match target {
                None => {
                    if s.muted {
                        c.submit(Command::Mute(false));
                    }
                    c.submit(Command::Volume(level));
                }
                Some(pid) => {
                    c.submit(Command::AppVolume(pid, level));
                }
            }
        }
        match wheel {
            None => {
                let glide = self.more.drag.is_none();
                self.more.drag = Some((id, target, level));
                self.slide_paint(sl, level, glide)
            }
            Some(_) => {
                if let Some(p) = &self.panel {
                    let _ = p.host.fill_track_to(
                        sl.fill,
                        sl.share(level),
                        GLIDE_MS,
                        Curve::Out,
                        self.motion,
                    );
                }
                self.redraw_panel()
            }
        }
    }
    fn set_level(&mut self, target: Option<u32>, level: u8) {
        self.more.level_at = Instant::now();
        let sound = self.model.more.sound.get_or_insert_with(Sound::default);
        match target {
            None => {
                sound.volume = level;
                sound.muted = false;
            }
            Some(pid) => {
                if let Some(a) = sound.apps.iter_mut().find(|a| a.0 == pid) {
                    a.2 = level;
                }
            }
        }
    }
    /// One drag step on the compositor: the fill's width, the knob's offset and the label leaf.
    /// `glide`: the press that starts it eases there (120 ms Out); moves after it follow 1:1.
    fn slide_paint(&mut self, sl: look::Slider, level: u8, glide: bool) -> Result<()> {
        let t = self.theme();
        let Some(p) = self.panel.as_mut() else {
            return Ok(());
        };
        let ms = if glide { GLIDE_MS } else { 0. };
        if glide {
            p.host
                .fill_track_to(sl.fill, sl.share(level), ms, Curve::Out, self.motion)?;
        } else {
            p.host.fill_track(sl.fill, sl.share(level))?;
        }
        if let Some(k) = sl.knob {
            let x = (OUTER + sl.x + sl.knob_x(level)) as f32 * p.host.scale();
            p.host
                .ease(k, "Offset.X", x.round(), ms, Curve::Out, self.motion)?;
        }
        let mut stale = false;
        if let Some(k) = sl.label {
            stale |= p
                .host
                .replace(k, panel::level_label(self.ui, t, level)?)
                .is_err();
        }
        // The press that sets a level also unmutes (`set_level`).
        if let Some(k) = sl.glyph.filter(|_| glide) {
            stale |= p
                .host
                .replace(k, panel::level_glyph(self.ui, t, false)?)
                .is_err();
        }
        if stale {
            // A label of another width: the page follows once, without animating the knob back.
            return self.sync_panel();
        }
        Ok(())
    }
    /// The drag ended: the page takes the level under the pointer (the knob's layout catches up
    /// with where the drag left it, so nothing animates back).
    pub(super) fn slide_done(&mut self, w: Which) -> Result<()> {
        let Some((_, target, level)) = self.more.drag.take().filter(|_| w == Which::Panel) else {
            return Ok(());
        };
        self.set_level(target, level);
        self.sync_panel()
    }

    pub(super) fn read_fan_speeds(&self) {
        self.job(|| {
            use crate::helper::Fan;
            Done::FanRpm([hw::fan_rpm(Fan::Cpu), hw::fan_rpm(Fan::Gpu)])
        });
    }

    /// A page opens: sound pages ask for levels, System reads Windows' settings again.
    pub(super) fn more_view(&mut self, v: View) {
        self.v2_view(v);
        if !self.preview {
            let tweaks = &mut self.model.more.settings.tweaks;
            helper_known(tweaks.as_mut(), v, crate::helper::win::running);
        }
        match v {
            View::Sound | View::Home => self.sound_request(),
            // Settings opens on Alerts: the tabs beside it are fresh by the next click.
            View::Alerts | View::System | View::Hardware => {
                self.job(|| Done::Tweaks(os::read_tweaks()))
            }
            View::Admin => self.helper_view(),
            View::Services | View::Devices | View::Dns => self.read_tools(v),
            View::Fans => {
                let mode = self.model.status.mode().unwrap_or(0);
                let gpu = m_gpu(&self.model);
                self.job(move || {
                    use crate::helper::Fan;
                    Done::Fans(crate::ui::Fans {
                        rpm: [hw::fan_rpm(Fan::Cpu), hw::fan_rpm(Fan::Gpu)],
                        curves: [hw::fan_curve(Fan::Cpu, mode), hw::fan_curve(Fan::Gpu, mode)],
                        clocks: wants_clocks(gpu, || !os::rtx_apps().is_empty())
                            .then(hw::gpu_clocks)
                            .flatten(),
                    })
                });
            }
            _ => {}
        }
    }

    /// The panel opened or a page that shows sound: ask for fresh levels.
    pub(super) fn sound_request(&self) {
        if let Some(c) = &self.more.controls {
            c.request();
        }
    }

    fn open_note(&self, path: std::path::PathBuf) {
        let (back, wake) = (self.back_tx.clone(), self.wake);
        look::load_glass();
        super::super::note::open(path, self.theme(), self.more.gate, move || {
            let _ = back.send(Back::More(Done::NoteSpared));
            wake.now();
        });
    }

    /// Ctrl+Alt+N / T / F4 / S (V1 Hotkeys).
    pub(super) fn hotkey(&mut self, id: i32) -> Result<()> {
        let gate = self.more.gate;
        match Hotkey::from_id(id) {
            Some(h) if held_in_game(h, self.in_game()) => {}
            Some(Hotkey::Note) => {
                if let Some(path) = notes_file() {
                    self.open_note(path);
                }
            }
            Some(Hotkey::Pin) => {
                if let Some((h, _)) = os::front_window() {
                    let on = !self.more.pinned.contains(&h);
                    if os::pin(gate, h, on) {
                        if on {
                            self.more.pinned.push(h);
                        } else {
                            self.more.pinned.retain(|p| *p != h);
                        }
                    }
                    self.model.more.pinned = self.more.pinned.len();
                    self.redraw_panel()?;
                }
            }
            Some(Hotkey::ForceClose) => {
                let Some((h, pid)) = os::front_window() else {
                    return Ok(());
                };
                let name = exe_name(pid);
                if name.is_empty() || stats::is_protected(&name) {
                    return self.show_card(card::force_protected());
                }
                if os::hung(h) {
                    os::end_task(gate, pid, &name, "");
                    return self.show_card(card::force_closed(&name));
                }
                self.more.force = Some((pid, name.clone()));
                self.show_card(card::force_ask(&name, pid))?;
            }
            Some(Hotkey::Palette) => self.palette()?,
            Some(Hotkey::Search) => {
                // A terminal searches what is copied; elsewhere Ctrl+C borrows the clipboard,
                // which only puts text back.
                let copy_first = || {
                    if os::front_is_terminal() {
                        os::clipboard_empty()
                    } else {
                        os::clipboard_holds_non_text()
                    }
                };
                match search_key(self.in_game(), gate.allow(), copy_first) {
                    SearchKey::Ignore => {}
                    SearchKey::Refuse => return self.show_card(card::search_none()),
                    SearchKey::CopyFirst => return self.show_card(card::search_copy()),
                    SearchKey::Run => self.job(move || Done::Search(os::selected_text(gate))),
                }
            }
            None => {}
        }
        Ok(())
    }

    /// The extras' clicks; false when it isn't one of them.
    pub(super) fn more_act(&mut self, a: &Act) -> Result<bool> {
        let gate = self.more.gate;
        match a {
            Act::Setting(v, i, seg) => self.setting(*v, *i, *seg)?,
            Act::Awake if self.more.awake.is_some() => {
                self.more_act(&Act::AwakeStop).map(|_| ())?
            }
            Act::Awake => {
                self.model.more.v2.awake = None;
                self.more.awake = Some((
                    Awake::new(hw::now_ms(), os::net_bytes()),
                    os::DiskRate::new(),
                ));
                self.model.more.awake = Some(0.);
                self.apply_awake();
                self.redraw_panel()?;
                self.show_card(card::awake_start())?;
            }
            Act::AwakeStop => {
                self.dismiss();
                self.more.awake = None;
                self.model.more.awake = None;
                self.model.more.v2.awake = None;
                self.apply_awake();
                self.redraw_panel()?;
            }
            Act::Hibernate => {
                self.dismiss();
                self.more.timeout = None;
                if gate.allow() && !os::hibernate(gate) {
                    self.sound(Chime::Error);
                    self.show_card(card::hibernate_failed())?;
                }
            }
            Act::Optimize => {
                self.close_panel();
                self.show_card(card::optimizing())?;
                self.more.store.set_time("last_cleanup", hw::now_ms());
                self.job(move || Done::Optimized(os::optimize(gate)));
            }
            Act::Shaders => {
                self.close_panel();
                let fortnite = !os::pids_named("FortniteClient-Win64-Shipping").is_empty();
                if self.in_game() || fortnite {
                    self.show_card(card::shaders_game())?;
                } else {
                    let size = self.model.more.shaders.unwrap_or(0);
                    self.show_card(card::shaders_offer(size, None))?;
                }
            }
            Act::ShadersRun => {
                self.dismiss();
                self.job(move || Done::Shaders(os::clear_shaders(gate)));
            }
            Act::Clips => {
                let dir = x::clips_dir(&std::env::temp_dir());
                if dir.is_dir() {
                    self.close_panel();
                    os::open(&dir);
                } else {
                    self.close_panel();
                    self.show_card(card::no_clips())?;
                }
            }
            Act::Notes => {
                self.close_panel();
                if let Some(p) = notes_file() {
                    self.open_note(p);
                }
            }
            Act::Snippets => {
                self.close_panel();
                if let Some(p) = snippets_file() {
                    if !p.exists() {
                        os::save_atomic(gate, &p, x::v2::SNIPPETS_HEADER);
                    }
                    if p.exists() {
                        os::open(&p);
                    }
                }
            }
            Act::WifiFix => {
                self.close_panel();
                self.show_card(card::wifi_running())?;
                let c = self.more.controls.clone();
                self.job(move || {
                    use glass_sys::controls::Command;
                    let _com = glass_sys::status::Worker::new();
                    if gate.allow()
                        && let Some(c) = &c
                    {
                        os::flush_dns_cache(gate);
                        c.submit(Command::Wifi(false));
                        std::thread::sleep(Duration::from_secs(3));
                        c.submit(Command::Wifi(true));
                    }
                    let mut last = None;
                    for _ in 0..15 {
                        std::thread::sleep(Duration::from_secs(2));
                        last = glass_sys::status::wireless().ok().flatten();
                        if last.as_ref().is_some_and(|w| w.internet) {
                            break;
                        }
                    }
                    let online = last.as_ref().is_some_and(|w| w.internet);
                    let wlan = last.as_ref().is_some_and(|w| w.wlan);
                    Done::Wifi(online, wlan, if online { os::wifi_ssid() } else { None })
                });
            }
            Act::Volume(_) => {}
            Act::Mixer => {
                self.close_panel();
                shell_open("ms-settings:apps-volume");
            }
            Act::EndAsk(name) => {
                let apps = self.model.stats.apps.as_ref().map(|a| a.value.clone());
                let hog = apps.and_then(|a| {
                    a.cpu
                        .iter()
                        .chain(&a.memory)
                        .find(|h| &h.name == name)
                        .cloned()
                });
                if let Some(h) = hog {
                    self.show_card(card::end_task(&h.label, &h.name, h.closable))?;
                }
            }
            Act::EndClose(name) => {
                self.dismiss();
                let hog = Hog {
                    name: name.clone(),
                    ..Hog::default()
                };
                if gate.allow() {
                    close_apps(&[hog]);
                }
            }
            Act::EndKill(name) => {
                self.dismiss();
                let (name, front) = (name.clone(), active_app());
                self.job(move || {
                    let pids = os::pids_named(&name);
                    let ok = !pids.is_empty()
                        && pids.iter().all(|p| os::end_task(gate, *p, &name, &front));
                    Done::Ended(name, ok || !gate.allow())
                });
            }
            Act::UseIgpu(path) => {
                self.dismiss();
                os::use_igpu(gate, path);
            }
            Act::GpuIgnore(name) => {
                self.dismiss();
                let list = x::ignore_add(self.more.store.get("gpu_ignore").unwrap_or(""), name);
                self.more.store.set("gpu_ignore", list);
            }
            Act::BreakStart => {
                self.more.watch.break_taken(hw::now_ms());
                self.show_card(card::break_running())?;
            }
            Act::RestartNow => {
                self.more.timeout = Some("restarting");
                let card = card::restarting();
                self.show_card(card::with_running(card, &glass_sys::cut_off::shared()))?;
            }
            Act::RestartLater => {
                self.dismiss();
                self.more.watch.restart_later(hw::now_ms());
            }
            Act::SleepReport => {
                self.dismiss();
                self.job(move || Done::Report(os::sleep_report(gate)));
            }
            Act::Settings(uri) => {
                if uri.starts_with("ms-settings:") {
                    self.close_panel();
                    self.dismiss();
                    shell_open(uri);
                }
            }
            Act::ForceKill(pid) => {
                self.dismiss();
                if let Some((p, name)) = self.more.force.take().filter(|f| f.0 == *pid) {
                    os::end_task(gate, p, &name, "");
                }
            }
            Act::FixAudio => {
                self.close_panel();
                self.show_card(card::audio_fixing())?;
                self.job(move || match crate::planner::check::restart_audio(gate) {
                    Ok(back) => Done::Audio(back.then_some(()), None),
                    Err(e) => Done::Audio(None, Some(e)),
                });
            }
            Act::Admin(a) => {
                self.dismiss();
                self.admin_job(a.clone());
            }
            Act::AdminAsk(a) => {
                let mut prompt = card::admin_ask(a);
                if matches!(
                    a,
                    crate::helper::Action::Dns(..)
                        | crate::helper::Action::Device(..)
                        | crate::helper::Action::Service(..)
                ) {
                    let Some(target) = self
                        .model
                        .more
                        .admin_rows
                        .as_deref()
                        .unwrap_or_default()
                        .iter()
                        .find(|r| matches!(&r.act,Some(Act::AdminAsk(action)) if action==a))
                    else {
                        return Ok(true);
                    };
                    prompt.body = Some(format!("{} · {}", target.title, prompt.choices[0].desc));
                    if let Some(verb) = &target.estimate {
                        prompt.choices[0].title.clone_from(verb);
                    }
                }
                self.show_card(prompt)?;
            }
            Act::FanMaxAsk => self.show_card(card::fans_max_ask())?,
            Act::FanMax | Act::FanRestore => {
                let max = *a == Act::FanMax;
                self.dismiss();
                let mode = self.model.status.mode().unwrap_or(0);
                // G-Helper's own curves for this mode, else the firmware's.
                let saved = |fan: &str| {
                    hw::config_value(&format!("fan_profile_{fan}_{mode}"))
                        .and_then(|s| x::parse_curve(&s))
                };
                let want = [saved("cpu"), saved("gpu")];
                self.job(move || {
                    use crate::helper::{Action, Fan, win};
                    let mut ok = true;
                    for (i, f) in [Fan::Cpu, Fan::Gpu].into_iter().enumerate() {
                        let base = want[i].or_else(|| hw::fan_curve(f, mode));
                        let Some(c) = x::fan_target(max, base) else {
                            ok = false;
                            continue;
                        };
                        ok &= match hw::set_fan_curve(gate, f, &c) {
                            Ok(()) => true,
                            Err(crate::core::Fault::Denied) => {
                                win::request(gate, &Action::FanCurve(f, c), true).is_ok()
                            }
                            Err(_) => false,
                        };
                    }
                    Done::FanSet(ok, max)
                });
            }
            Act::Unmute => {
                self.dismiss();
                if let Some(c) = &self.more.controls {
                    c.submit(glass_sys::controls::Command::Mute(false));
                }
            }
            Act::QuietHome(ssid) => {
                self.dismiss();
                let list = x::home_add(self.more.store.get("home_wifi").unwrap_or(""), ssid);
                self.more.store.set("home_wifi", list);
                if let Some(c) = &self.more.controls {
                    c.submit(glass_sys::controls::Command::Mute(false));
                }
            }
            Act::PlayPause => {
                self.dismiss();
                if let Some(c) = &self.more.controls {
                    use glass_sys::controls::{Command, Media};
                    c.submit(Command::Media(Media::Toggle));
                }
            }
            Act::LidOpen(_) | Act::LidSet(..) | Act::LidTry(_) => self.lid_act(a)?,
            _ => return self.v2_act(a),
        }
        Ok(true)
    }

    /// A Settings switch: this app's own in extras.txt; Windows' (System) on a thread, read back.
    fn setting(&mut self, v: View, i: usize, seg: usize) -> Result<()> {
        let tab = match v {
            View::System => x::Tab::System,
            View::Animations => x::Tab::Animations,
            View::Hardware => x::Tab::Hardware,
            _ => x::Tab::Alerts,
        };
        let Some(w) = x::switches(tab).get(i).copied() else {
            return Ok(());
        };
        if w.key == "helper" {
            use crate::helper::Action;
            let (running, installed) = self.model.more.helper;
            let on = self.model.more.settings.on(&w).unwrap_or(running);
            if !on && !installed && !crate::helper::win::installed() {
                return self.show_card(card::helper_install());
            }
            self.admin_job(if on {
                Action::HelperRemove
            } else {
                Action::HelperInstall
            });
            return Ok(());
        }
        let s = &mut self.model.more.settings;
        if w.kind == Kind::Tweak {
            let Some(on) = s.on(&w) else { return Ok(()) };
            if let Some(t) = s.tweaks.as_mut() {
                t.insert(w.key, !on);
            }
            let gate = self.more.gate;
            self.job(move || {
                os::set_tweak(gate, w.key, !on);
                let now = os::read_tweaks();
                if gate.allow() {
                    // What Windows says now, not what was asked.
                    glass_sys::sounds::play(match now.get(w.key) {
                        Some(is) if *is == on => Chime::Error,
                        _ if on => Chime::ToggleOff,
                        _ => Chime::ToggleOn,
                    });
                }
                Done::Tweaks(now)
            });
        } else if let Some((k, val)) = s.toggled(&w, seg) {
            self.more.store.set(&k, &val);
            s.values.insert(k.clone(), val.clone());
            if matches!(w.kind, x::Kind::Feature(_) | x::Kind::Anim) {
                self.toggle_sound(val == "1");
            }
            self.more_motion();
            let mode = self.model.status.mode();
            match k.as_str() {
                "kb_level" => self.keyboard(val.parse().unwrap_or(0)),
                _ if Some(k.as_str()) == mode.map(|m| format!("kb_{m}")).as_deref() => {
                    if let Ok(l) = val.parse() {
                        self.keyboard(l);
                    }
                }
                "feature_winaccent" if val == "1" => {
                    let c = self.mode_colour();
                    self.follow_accent(c);
                }
                "feature_winaccent" => self.restore_accent(),
                "feature_dim" if val == "0" => self.more.dim = None,
                "feature_slash" => self.lid_picks(),
                "feature_heatpause" if val == "0" => self.send(Cmd::HeatPause(false)),
                _ => {}
            }
        }
        // The knob springs across on Press, a segment's pill slides on Snappy (motion standard).
        let picker = matches!(w.kind, x::Kind::Speed | x::Kind::Pick(_));
        self.redraw_spring(if picker {
            Preset::Snappy
        } else {
            Preset::Press
        })
    }
}

fn m_gpu(m: &Model) -> i32 {
    m.status.gpu()
}

fn refresh_loop(previous: bool, live: bool, supply_changed: bool) -> bool {
    previous != live || (live && supply_changed)
}

#[test]
fn refresh_loop_on_power_and_motion_boundaries() {
    assert!(refresh_loop(true, true, true));
    assert!(refresh_loop(false, true, false));
    assert!(refresh_loop(true, false, false));
    assert!(!refresh_loop(false, false, true));
    assert!(!refresh_loop(true, true, false));
}

/// A finished sleep report: the file to open now, else what the panel's footer says.
fn after_report(
    report: Option<std::path::PathBuf>,
    in_game: bool,
) -> (Option<std::path::PathBuf>, Option<&'static str>) {
    if in_game && report.is_some() {
        return (None, Some("Sleep report saved in Temp"));
    }
    (report, None)
}

/// What Ctrl+Alt+S does.
#[derive(Debug, PartialEq, Eq)]
enum SearchKey {
    Ignore,
    /// Changes are off (preview).
    Refuse,
    /// A terminal with nothing copied.
    CopyFirst,
    Run,
}

/// The "Reduce motion" in force: Glass Settings' switch counts here too, else ModePicker's own.
fn reduced(glass: &str, own: Option<String>) -> Option<String> {
    match glass_sys::quick::value(glass, "reduce_motion") {
        Some("1" | "true" | "on") => Some("1".into()),
        _ => own,
    }
}
#[test]
fn glass_reduce_motion_counts_in_modepicker_too() {
    let fades = |glass: &str, own: Option<&str>| {
        let v = reduced(glass, own.map(Into::into));
        let read = |k: &str| v.as_deref().filter(|_| k == "reduce_motion");
        Motion::resolve(Preset::Default, "popups", read, true, false, false).fade
    };
    assert!(fades("anim=1\nreduce_motion=1\n", None));
    assert!(fades("reduce_motion=1", Some("0")));
    assert!(fades("reduce_motion=0", Some("1")), "its own still counts");
    assert!(!fades("reduce_motion=0", None) && !fades("", None));
}

/// A newer card of a kind replaces the older one held; every reminder stays.
pub(super) fn keep(held: &mut Vec<Card>, c: Card) {
    held.retain(|h| {
        h.group != c.group
            || c.group == "info" && h.overline != c.overline
            || c.overline == "REMINDER" && h.title != c.title
    });
    held.push(c);
}
/// Held until the game is over (and, for a reminder, until no popup shows).
fn holds(in_game: bool, popup: bool, c: &Card) -> bool {
    in_game || popup && c.overline == "REMINDER"
}
/// Why the sound went quiet: shown even in quiet hours.
fn mute_notice(c: &Card) -> bool {
    c.group == "quiet" || c.overline == "HEADPHONES DISCONNECTED"
}
/// The held alert to show next.
fn next_held(held: &[Card], quiet: bool) -> Option<usize> {
    held.iter().position(|c| !quiet || mute_notice(c))
}

#[cfg(test)]
mod held_tests {
    use super::*;

    #[allow(clippy::unwrap_used)]
    #[test]
    fn quiet_alerts_wait_and_reminders_all_stay() {
        let ui = glass_ui::Ui::new_proof().unwrap();
        let mut app = super::super::tests::closing_home(&ui);
        app.panel = None;
        app.more.store = core::State::memory();
        app.model.status.game = true;
        app.model.more.v2.snoozed_until = Some(u64::MAX);
        app.alert(crate::ui::pages2::reminder("one")).unwrap();
        app.alert(crate::ui::pages2::reminder("two")).unwrap();
        assert_eq!(app.more.held.len(), 2, "an alert was thrown away");
        app.alert(card::headphones_gone(true)).unwrap();
        assert_eq!(app.more.held.len(), 3);
        // While quiet, only the "sound was muted" notices come out.
        assert_eq!(next_held(&app.more.held, true), Some(2));
        assert_eq!(next_held(&app.more.held[..2], true), None);
        assert_eq!(next_held(&app.more.held, false), Some(0));
        let reminder = crate::ui::pages2::reminder("three");
        assert!(holds(false, true, &reminder), "it would replace the popup");
        assert!(!holds(false, false, &reminder));
        assert!(!holds(false, true, &card::headphones_gone(true)));
    }

    #[allow(clippy::unwrap_used)]
    #[test]
    fn quitting_resumes_paused_apps() {
        let ui = glass_ui::Ui::new_proof().unwrap();
        let mut app = super::super::tests::closing_home(&ui);
        // The preview gate is shut: no real process is touched.
        app.model.more.v2.paused = vec!["no-such-app".into()];
        app.v2_stop();
        assert!(app.model.more.v2.paused.is_empty());
    }
}

/// In a game: nothing at all, so no Ctrl+C reaches it and no browser opens.
/// The shortcuts that would open a window over a game, or pin or end it.
/// shortcut: the keys stay registered in a game (swallowed, not passed on); unregister on game
/// start if a game ever needs one of them.
fn held_in_game(h: Hotkey, in_game: bool) -> bool {
    in_game && matches!(h, Hotkey::Note | Hotkey::Pin | Hotkey::ForceClose)
}

fn search_key(in_game: bool, allowed: bool, terminal_empty: impl FnOnce() -> bool) -> SearchKey {
    if in_game {
        SearchKey::Ignore
    } else if !allowed {
        SearchKey::Refuse
    } else if terminal_empty() {
        SearchKey::CopyFirst
    } else {
        SearchKey::Run
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_sleep_report_never_opens_over_a_game() {
        let file = Some(std::path::PathBuf::from("report.html"));
        let (open, note) = super::after_report(file.clone(), true);
        // The note outlives the game, so it must not say one is on.
        assert!(open.is_none() && note.is_some_and(|n| n.contains("saved") && !n.contains("game")));
        assert_eq!(super::after_report(file.clone(), false), (file, None));
        assert_eq!(super::after_report(None, false), (None, None));
    }

    use super::escape;

    #[test]
    fn search_text_is_escaped() {
        assert_eq!(escape("a b&c/é"), "a+b%26c%2F%C3%A9");
    }
}

#[test]
fn shortcuts_that_touch_a_window_do_nothing_in_a_game() {
    for h in [Hotkey::Note, Hotkey::Pin, Hotkey::ForceClose] {
        assert!(held_in_game(h, true), "{h:?}");
        assert!(!held_in_game(h, false), "{h:?}");
    }
    // Search and the palette say or do their own thing in a game.
    assert!(!held_in_game(Hotkey::Search, true));
    // Only the code above the helper: this test's own text holds the string too.
    let src = include_str!("more.rs");
    let src = &src[..src.find("fn held_in_game").expect("helper")];
    assert!(src.contains("Some(h) if held_in_game(h, self.in_game()) => {}"));
}

#[test]
fn ctrl_alt_s_does_nothing_in_a_game() {
    for allowed in [true, false] {
        let key = search_key(true, allowed, || panic!("read the game's window"));
        assert_eq!(key, SearchKey::Ignore);
    }
    assert_eq!(search_key(false, true, || false), SearchKey::Run);
    assert_eq!(search_key(false, true, || true), SearchKey::CopyFirst);
    assert_eq!(search_key(false, false, || false), SearchKey::Refuse);
}

/// The helper's switch is right before its page is drawn, or it stands off and slides on by
/// itself. `running` asks for a pipe's name only.
fn helper_known(
    tweaks: Option<&mut std::collections::BTreeMap<&'static str, bool>>,
    v: View,
    running: impl FnOnce() -> bool,
) {
    if let Some(t) = tweaks.filter(|_| v == View::Hardware) {
        t.insert("helper", running());
    }
}
#[test]
fn the_helper_switch_is_right_when_its_page_opens() {
    // Read when the app started, before the helper ran.
    let mut t = std::collections::BTreeMap::from([("helper", false)]);
    helper_known(Some(&mut t), View::Home, || unreachable!());
    helper_known(Some(&mut t), View::Hardware, || true);
    assert!(t["helper"]);
}
