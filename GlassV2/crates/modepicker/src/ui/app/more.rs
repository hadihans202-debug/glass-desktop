//! V1's extras on the UI thread: Settings switches, the 30 s alert checks, Stay awake, cleanup,
//! shader caches, game clips, notes, snippets, Wi-Fi fix, sound, hotkeys and window tools, the
//! count-up numbers and charging pulse. Slow work runs on threads and comes back as [`Done`];
//! every change goes through [`Gate`] (shut in preview and in tests).
use super::*;
use crate::extras::os::{self, Gate};
use crate::extras::{self as x, Alert, Awake, GpuWatch, Hotkey, Kind, RtxApp, Sense, Watch};
use crate::planner::Panel;
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::time::SystemTime;

/// A slider click or wheel notch glides its fill (and knob) there (spec: 120 ms `out`).
const GLIDE_MS: f32 = 120.;

/// What a background job found.
pub(super) enum Done {
    Tweaks(BTreeMap<&'static str, bool>),
    Sizes(u64, u64),
    Devices(Vec<(String, u8)>, Option<Panel>),
    Rtx(Vec<RtxApp>),
    Driver(Option<String>),
    Optimized(u64),
    Shaders(u64),
    Wifi(bool, bool, Option<String>),
    Search(Option<String>),
    Report(Option<PathBuf>),
    Ended(String, bool),
    /// Fix audio: the output that came back (None: still none), or why it couldn't run.
    Audio(Option<()>, Option<String>),
    Admin(crate::helper::Action, std::result::Result<String, String>),
    Fans(crate::ui::Fans),
    FanSet(bool),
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
}

/// A tray icon's look: colour, glyph, dot.
pub(super) type Look = (u32, char, Option<u32>);

pub(super) struct More {
    pub(super) store: core::State,
    pub(super) gate: Gate,
    watch: Watch,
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
    slash_busy: Arc<std::sync::atomic::AtomicBool>,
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
            slash_busy: Arc::default(),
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
        }
    }
}

fn snippets_file() -> Option<PathBuf> {
    hw::state_dir().map(|d| d.join(x::SNIPPETS_FILE))
}
pub(super) fn notes_file() -> Option<PathBuf> {
    hw::state_dir().map(|d| d.join(x::NOTES_FILE))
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
        self.load_snippets();
        self.job(|| Done::Tweaks(os::read_tweaks()));
        self.job(|| Done::Devices(os::bt_batteries(), os::panel()));
        self.count_sizes();
    }
    pub(super) fn more_stop(&mut self) {
        self.more.dim = None;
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

    /// Plays a Slash animation if the switch is on and none is playing (6 s, on a thread).
    pub(super) fn slash(&self, code: u8) {
        let busy = self.more.slash_busy.clone();
        if !self.model.more.settings.feature("slash")
            || busy.swap(true, std::sync::atomic::Ordering::AcqRel)
        {
            return;
        }
        let (gate, ac) = (self.more.gate, self.model.ac());
        std::thread::spawn(move || {
            let _ = hw::slash_play(gate, code, ac);
            busy.store(false, std::sync::atomic::Ordering::Release);
        });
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
    pub(super) fn more_notice(&self, n: &Notice) {
        match n {
            Notice::Plugged { .. } => self.slash(hw::SLASH_LOADING),
            Notice::Unplugged => self.slash(hw::SLASH_FLUX),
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

    fn count_sizes(&self) {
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

    /// A popup from the extras: logged, dropped while snoozed or in quiet hours, held while a game
    /// holds the screen, never taking focus.
    pub(super) fn alert(&mut self, c: Card) -> Result<()> {
        if !self.alert_allowed(&c.title) {
            return Ok(());
        }
        if self.in_game() {
            self.more.held.retain(|h| h.group != c.group);
            self.more.held.push(c);
            return Ok(());
        }
        self.show_card(c)
    }

    /// Every step: sound updates, waiting alerts, count-up, the charging pulse.
    pub(super) fn more_step(&mut self) -> Result<()> {
        if let Some(u) = self.more.controls.as_ref().and_then(|c| c.try_take())
            && let Some(d) = u.data
        {
            self.v2_snapshot(&d);
            let sound = Sound {
                output: d
                    .outputs
                    .iter()
                    .find(|o| o.connected)
                    .map(|o| o.name.clone())
                    .unwrap_or_default(),
                volume: d.volume.unwrap_or(0),
                muted: d.muted.unwrap_or(false),
                apps: d
                    .apps
                    .iter()
                    .map(|a| {
                        let name = self.more.sound_names.get(&a.pid).unwrap_or(&a.name);
                        (a.pid, name.clone(), a.volume)
                    })
                    .collect(),
            };
            self.sound_looks(&sound);
            if sound.output != self.more.output {
                self.output_changed(&sound.output.clone());
            }
            if self.model.more.sound.as_ref() != Some(&sound) {
                self.model.more.sound = Some(sound);
                self.redraw_panel()?;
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
                p.closing.is_none() && self.model.view == View::Home && !self.motion.instant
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
        let Some(s) = self.panel.as_mut().filter(|s| s.closing.is_none()) else {
            return Ok(());
        };
        let mut stale = false;
        for (i, key) in s.frame.marks.counts.iter().enumerate().take(4) {
            let text = crate::extras::count_text(&from[i], &self.more.count_to[i], *p);
            if self.more.count_shown[i] == text {
                continue;
            }
            // Fixed-width labels: a new digit repaints the sprite only.
            let label = panel::count_label(self.ui, t, &text)?;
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
        self.more.count.is_some() || self.more.morph.is_some() || crate::ui::art::running()
    }
    pub(super) fn more_timeout(&self) -> Option<Duration> {
        if self.cpu_motion() {
            return Some(Duration::ZERO);
        }
        self.v2_recording().then(|| Duration::from_millis(16))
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
    /// V1 count-up: from zero when the panel opens (`None`), else from the numbers shown before.
    pub(super) fn count_from(&mut self, before: Option<[(String, String); 4]>) {
        let s = &self.model.more.settings;
        // Off with the switch, and on battery-simple or reduce motion (numbers just change).
        let on = s.get("anim_numbers") != Some("0") && self.motion.live;
        let now: Vec<String> = stat_cells(&self.model)
            .iter()
            .map(|c| c.0.clone())
            .collect();
        let from: [String; 4] = match &before {
            None => std::array::from_fn(|_| "0".to_owned()),
            Some(b) => std::array::from_fn(|i| b[i].0.clone()),
        };
        if !on || from.iter().zip(&now).all(|(a, b)| a == b) {
            return;
        }
        let speed = x::SPEEDS[s.speed("anim_numbers")]
            .1
            .parse::<f32>()
            .unwrap_or(1.);
        let ms = if before.is_none() { 400. } else { 280. } / speed;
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
            temp_limit: 95,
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
        let alerts = self.more.watch.tick(&sense, |k| settings.feature(k));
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
                    self.alert(card::restart_reminder(days, os::reboot_required()))?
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
                self.slash(hw::SLASH_BITSTREAM);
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
            self.job(|| Done::Driver(os::nv_driver()));
        }
        if pulse.is_multiple_of(20) {
            self.count_sizes();
        }
        self.v2_tick(now, pulse, game)?;
        // Held popups, once the game is gone and nothing else shows.
        if !game && self.popup.is_none() && !self.more.held.is_empty() {
            let c = self.more.held.remove(0);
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
        self.slash(hw::SLASH_HAZARD);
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
            Done::Driver(v) => {
                let old = self.more.store.get("nv_driver").map(str::to_owned);
                if let Some(v) = v.filter(|v| old.as_deref() != Some(v.as_str())) {
                    self.more.store.set("nv_driver", &v);
                    let size = self.model.more.shaders.unwrap_or(0);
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
            Done::Wifi(online, wlan, ssid) => {
                self.show_card(card::wifi_done(online, wlan, ssid.as_deref()))?
            }
            Done::Search(text) => match text {
                Some(t) => {
                    let t: String = t.split_whitespace().collect::<Vec<_>>().join(" ");
                    let t: String = t.chars().take(300).collect();
                    shell_open(&format!("https://www.google.com/search?q={}", escape(&t)));
                }
                None => self.show_card(card::search_none())?,
            },
            Done::Report(p) => {
                if let Some(p) = p {
                    os::open(&p);
                }
            }
            Done::Ended(label, ok) => {
                if !ok {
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
            Done::Fans(f) => {
                self.model.more.fans = Some(f);
                self.redraw_panel()?;
            }
            Done::FanSet(ok) => {
                self.show_card(card::fans_done(ok))?;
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
        let slider = p.frame.marks.sliders.iter().find(|s| s.hit == id).copied();
        let s = self.model.more.sound.clone().unwrap_or_default();
        let now = match target {
            None => s.volume,
            Some(pid) => s.apps.iter().find(|a| a.0 == pid).map_or(0, |a| a.2),
        };
        let level = match wheel {
            Some(d) => (i32::from(now) + i32::from(d) / 120 * 5).clamp(0, 100) as u8,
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
        match (wheel, slider) {
            (None, Some(sl)) => {
                let glide = self.more.drag.is_none();
                self.more.drag = Some((id, target, level));
                self.slide_paint(sl, level, glide)
            }
            (_, sl) => {
                if let (Some(sl), Some(p)) = (sl, &self.panel) {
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
        if let Some(k) = sl.glyph
            && (level == 0) != (sl.level == 0)
        {
            stale |= p
                .host
                .replace(k, panel::level_glyph(self.ui, t, level)?)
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

    /// A page opens: sound pages ask for levels, System reads Windows' settings again.
    pub(super) fn more_view(&mut self, v: View) {
        self.v2_view(v);
        match v {
            View::Sound | View::Home => self.sound_request(),
            View::System | View::Hardware => self.job(|| Done::Tweaks(os::read_tweaks())),
            View::Admin => self.helper_view(),
            View::Services | View::Devices | View::Dns => self.read_tools(v),
            View::Fans => {
                let mode = self.model.status.mode().unwrap_or(0);
                self.job(move || {
                    use crate::helper::Fan;
                    Done::Fans(crate::ui::Fans {
                        rpm: [hw::fan_rpm(Fan::Cpu), hw::fan_rpm(Fan::Gpu)],
                        curves: [hw::fan_curve(Fan::Cpu, mode), hw::fan_curve(Fan::Gpu, mode)],
                        clocks: hw::gpu_clocks(),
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

    /// Ctrl+Alt+N / T / F4 / S (V1 Hotkeys).
    pub(super) fn hotkey(&mut self, id: i32) -> Result<()> {
        let gate = self.more.gate;
        match Hotkey::from_id(id) {
            Some(Hotkey::Note) => {
                if let Some(path) = notes_file() {
                    super::super::note::open(path, light(), gate);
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
                if !gate.allow() {
                    return self.show_card(card::search_none());
                }
                if os::front_is_terminal() && os::clipboard_empty() {
                    return self.show_card(card::search_copy());
                }
                self.job(move || Done::Search(os::selected_text(gate)));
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
                    super::super::note::open(p, light(), gate);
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
                self.show_card(card::restarting())?;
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
                self.job(move || {
                    use crate::helper::{Action, win};
                    let _com = glass_sys::status::Worker::new();
                    let back = |secs: u64| {
                        (0..secs * 2).any(|_| {
                            std::thread::sleep(Duration::from_millis(500));
                            glass_sys::status::audio().is_ok()
                        })
                    };
                    if let Err(e) = win::request(gate, &Action::RestartAudio, true) {
                        return Done::Audio(None, Some(e));
                    }
                    if back(10) {
                        return Done::Audio(Some(()), None);
                    }
                    let _ = win::request(gate, &Action::RestartRealtek, true);
                    Done::Audio(back(15).then_some(()), None)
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
                        let Some(c) = (if max { Some(x::max_curve(base)) } else { base }) else {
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
                    Done::FanSet(ok && max)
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
                Done::Tweaks(os::read_tweaks())
            });
        } else if let Some((k, val)) = s.toggled(&w, seg) {
            self.more.store.set(&k, &val);
            s.values.insert(k.clone(), val.clone());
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

#[cfg(test)]
mod tests {
    use super::escape;

    #[test]
    fn search_text_is_escaped() {
        assert_eq!(escape("a b&c/é"), "a+b%26c%2F%C3%A9");
    }
}
