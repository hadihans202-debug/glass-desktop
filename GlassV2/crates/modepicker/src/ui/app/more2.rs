//! Extras v2 on the UI thread (owner's picks, 2026-12-19): Stay awake with times and auto, the
//! cleanup categories, notes (search, pin, ticks, reminders), the snippets palette, quiet hours /
//! snooze / history, refresh rules, Bluetooth low alerts and history, the Apps page, the Wi-Fi
//! check, editable hotkeys, game clips, snap layouts and sound outputs. Slow work runs on job
//! threads and comes back as [`Got`]; every change goes through the gate (shut in preview and
//! tests). Notes and snippets are never logged and never reach the AI layer.
use super::more::Done;
use super::*;
use crate::extras::calm::{self, Book, Live, Never};
use crate::extras::live;
use crate::extras::os;
use crate::extras::v2::{self, AWAKE_FOR, AwakeRun, Clean, Net, QUIET, Until};
use crate::extras::{self as x, HOTKEYS, Hotkey};
use crate::lid::{Look, NAMES};
use crate::ui::pages2 as p2;
use glass_sys::space::{Said, Scan};
use std::collections::BTreeMap;
use std::time::SystemTime;

/// What a v2 job found.
pub(super) enum Got {
    /// Auto stay awake: the reason (None: nothing needs it), received bytes now.
    Auto(Option<&'static str>, u64),
    Sizes(BTreeMap<Clean, u64>),
    Cleaned(Clean, u64),
    Net([Option<bool>; 5]),
    /// A fix ran: the step, works now, a note, open the sign-in page.
    Fixed(Net, bool, Option<String>, bool),
    /// (Wi-Fi joined, internet, signal %).
    Wireless(bool, bool, Option<u8>),
    Paused(String, bool, bool),
    /// The calmed apps, the ones that may be (None: not looked at), the one asked about and
    /// whether Windows let it.
    Calm(Vec<String>, Option<Vec<String>>, Option<(String, bool)>),
    Trimmed(Option<(u64, u64)>),
    Eq(bool, Option<usize>),
    EqSet(usize, bool),
    Clips(bool),
    SnippetUsed(String),
    /// Apps' own icons, by exe name (lowercase).
    Icons(Vec<(String, glass_sys::pilot_data::Image)>),
    /// A word from the look at C: (its number, what it says).
    Space(u64, glass_sys::space::Said),
    /// The screen as it is, for a game's own rate.
    Panel(crate::planner::Panel),
}
/// The rate from before a game's own, saved before it is set: a crash is undone at the next start.
const GAME_HZ: &str = "game_hz_back";

#[derive(Default)]
pub(in crate::ui) struct State {
    auto_on: bool,
    net_last: Option<(u64, u64)>,
    outputs_seen: Vec<String>,
    bt_low: v2::BtLow,
    net: v2::NetWatch,
    hz_restore: Arc<std::sync::Mutex<Option<(String, i32)>>>,
    hz_generation: Arc<std::sync::atomic::AtomicUsize>,
    /// What a game brought along (`picker_link::GAME`): on the charger, on battery. Both 0: none.
    pub(super) game: (u32, u32),
    /// That and the power source, as the screen's rate last followed them.
    game_rated: Option<((u32, u32), bool)>,
    recording: Option<Hotkey>,
    notes_seen: Option<SystemTime>,
    keys: Vec<(Hotkey, bool)>,
    trim_name: Option<String>,
    pub(super) calm: Arc<std::sync::Mutex<Book>>,
    calm_busy: bool,
    /// Calm (true) and Undo presses not answered yet, by exe name (lowercase): the page shows
    /// them as done already.
    calm_asked: Vec<(String, bool)>,
    /// The apps whose icon was asked for.
    icons_asked: std::collections::HashSet<String>,
    calm_game: bool,
    /// The window in front at the last look, while an app is calmed.
    calm_front: isize,
}

impl App<'_> {
    fn v2_job(&self, f: impl FnOnce() -> Got + Send + 'static) {
        self.job(move || Done::V2(f()));
    }
    fn flag(&self, key: &str, def: bool) -> bool {
        self.model.more.settings.flag(key, def)
    }

    // ---- Start, stop ----

    pub(super) fn v2_start(&mut self) {
        let s = &mut self.model.more.v2;
        s.freed = v2::freed_parse(self.more.store.get("freed_log").unwrap_or(""));
        s.alert_log = v2::log_parse(self.more.store.get("alert_log").unwrap_or(""));
        s.snoozed_until = self.more.store.time("snooze_until");
        s.hz_rules = v2::rules_parse(self.more.store.get("hz_rules").unwrap_or(""));
        let hist = self.more.store.get("bt_hist").unwrap_or("").to_owned();
        for part in hist.split(';') {
            if let Some((n, v)) = part.split_once(':') {
                let v: Vec<u8> = v.split(',').filter_map(|p| p.parse().ok()).collect();
                s.bt_hist.insert(n.to_owned(), v);
            }
        }
        self.keys_register();
        self.load_notes();
        self.calm_recover();
    }
    pub(super) fn v2_stop(&mut self) {
        os::unregister_hotkeys(self.hwnd, &self.more.v2.keys);
        self.more.v2.keys.clear();
        // The list of paused apps is only in memory: none stays frozen behind us.
        for name in std::mem::take(&mut self.model.more.v2.paused) {
            live::pause(self.more.gate, &name, false, "");
        }
        calm_book(&self.more.v2.calm).close(&Live(self.more.gate), &Never::now(String::new()));
        self.model.more.v2.calm.clear();
        live::hold_awake(self.more.gate, false, false);
    }

    // ---- Calm a background app ----

    /// Apps left calm by a run that did not end properly go back first.
    fn calm_recover(&mut self) {
        let gate = self.more.gate;
        if !gate.allow() {
            return;
        }
        let text = calm::record().and_then(|p| std::fs::read_to_string(p).ok());
        let Some(text) = text.filter(|t| !t.is_empty()) else {
            return;
        };
        *calm_book(&self.more.v2.calm) = Book::left(&text);
        let book = self.more.v2.calm.clone();
        self.v2_job(move || {
            let mut b = calm_book(&book);
            b.undo(&Live(gate), &Never::now(active_app()), "");
            Got::Calm(b.names(), None, None)
        });
    }
    /// The Apps page is open (or a game began): what the calmed apps started, and who may be calmed.
    pub(super) fn calm_look(&mut self) {
        self.icon_look();
        if std::mem::replace(&mut self.more.v2.calm_busy, true) {
            return;
        }
        let (gate, book) = (self.more.gate, self.more.v2.calm.clone());
        let apps = self.model.stats.apps.as_ref().map(|a| a.value.clone());
        let more = self.model.more.v2.apps_more;
        self.v2_job(move || {
            let never = Never::now(active_app());
            let mut b = calm_book(&book);
            b.look(&Live(gate), &never);
            let mut offer = apps.map_or(Vec::new(), |a| {
                let mut a = (*a).clone();
                if !more {
                    a.open.clear(); // not on the page
                }
                calm::offered(&a, &never)
            });
            // No button that would do nothing.
            let all = os::running();
            offer.retain(|n| b.can_calm(&Live(gate), &never, n, &os::named(&all, n)));
            Got::Calm(b.names(), Some(offer), None)
        });
    }
    /// The apps the page lists (exe names, lowercase) from the top down, and whether each stands
    /// under "More apps".
    pub(super) fn apps_shown(&self) -> Vec<(String, bool)> {
        let (x, view) = (&self.model.more.v2, self.model.view);
        let Some(apps) = &self.model.stats.apps else {
            return Vec::new();
        };
        if view != View::Apps {
            let shown = panel::live_graph::listed(&apps.value, view, &x.held_live);
            return (shown.iter().map(|h| (h.name.to_lowercase(), false))).collect();
        }
        let [top, more] = p2::listed_apps(x, &apps.value);
        let more = more.into_iter().filter(|_| x.apps_more).map(|u| (u, true));
        (top.into_iter().map(|u| (u, false)).chain(more))
            .map(|(u, under)| (u.name.to_lowercase(), under))
            .collect()
    }
    /// The page's list of apps keeps its order from now on, newcomers since the last hold too.
    fn keep_order(&mut self) {
        let (v, eco) = (self.model.view, self.model.status.gpu() == core::ECO);
        let x = &mut self.model.more.v2;
        let Some(a) = &self.model.stats.apps else {
            return;
        };
        if is_live(v) {
            let mut now = panel::live_graph::listed(&a.value, v, &x.held_live);
            // (In Eco the page leaves out what an old reading still says is on the RTX.)
            if v == View::Gpu && eco {
                let busy = &a.value.gpu_busy;
                now.retain(|h| (busy.iter().chain(&x.held_live)).any(|b| b.name == h.name));
            }
            x.held_live = now;
        } else {
            x.held = Some(p2::listed_apps(x, &a.value));
        }
    }
    /// A list of apps keeps its order while the pointer is on the panel. Called where new numbers
    /// come, so that a row never leaves its place from under a click.
    pub(super) fn hold_apps(&mut self) {
        let open = self.panel.as_ref().filter(|p| p.closing.is_none());
        let on = open.is_some_and(|p| p.hover.is_some() || p.pointer().is_some());
        if on && (self.model.view == View::Apps || is_live(self.model.view)) {
            self.keep_order();
        } else {
            self.model.more.v2.held = None;
            self.model.more.v2.held_live.clear();
        }
    }
    /// New numbers came to a list that stood in `order`: the apps that pass others go out where
    /// they were and come in at their new place, so no two texts slide through each other.
    pub(super) fn pass_apps(&mut self, order: &[(String, bool)]) {
        for name in v2::passing(order, &self.apps_shown()) {
            let passed = &mut self.model.more.v2.passed;
            if !passed.remove(&name) {
                passed.insert(name);
            }
        }
    }
    /// A page lists apps it has no icon of yet: read once each, off the UI thread.
    pub(super) fn icon_look(&mut self) {
        if self.in_game() {
            return;
        }
        let new: Vec<_> = (self.apps_shown().into_iter())
            .filter_map(|(n, _)| self.more.v2.icons_asked.insert(n.clone()).then_some(n))
            .collect();
        if new.is_empty() {
            return;
        }
        self.v2_job(move || {
            use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx};
            // SAFETY: this job's own thread; the shell reads need COM.
            let _ = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
            let all = os::running();
            let icon = |n: String| {
                let pid = *os::named(&all, &n).first()?;
                // It runs for many apps and carries the package of the one that started it.
                let picture = if n == "msedgewebview2" {
                    let file = glass_sys::desktop::process_file(pid).ok()?;
                    glass_sys::pilot_data::icon(&file).ok()
                } else {
                    crate::stats::app_look(pid).1
                };
                Some((n, picture?))
            };
            Got::Icons(new.into_iter().filter_map(icon).collect())
        });
    }

    // ---- Hotkeys ----

    fn combos(&self) -> Vec<(Hotkey, String)> {
        HOTKEYS
            .iter()
            .map(|(h, key, _, stock)| {
                let c = self
                    .more
                    .store
                    .get(&format!("hotkey_{key}"))
                    .filter(|c| x::parse_hotkey(c).is_some())
                    .unwrap_or(stock);
                (*h, c.to_owned())
            })
            .collect()
    }
    fn keys_register(&mut self) {
        os::unregister_hotkeys(self.hwnd, &self.more.v2.keys);
        let combos = self.combos();
        self.more.v2.keys = os::register_hotkeys(self.more.gate, self.hwnd, &combos);
        let got = &self.more.v2.keys;
        self.model.more.v2.hotkeys = combos
            .into_iter()
            .map(|(h, c)| {
                let ok = got.iter().any(|k| k.0 == h && k.1) || !self.more.gate.allow();
                (h, c, ok)
            })
            .collect();
        self.model.more.v2.recording = self.more.v2.recording;
    }
    /// Recording: the next combo held while the panel is open becomes the hotkey.
    fn record_step(&mut self) -> Result<()> {
        let Some(h) = self.more.v2.recording else {
            return Ok(());
        };
        // Esc arrives as the panel's Close, which stops the recording and stays on the page.
        if self.panel.is_none() {
            self.stop_recording();
            return Ok(());
        }
        let Some((mods, vk)) = live::keys_down().filter(|k| v2::hotkey_ok(k.0, k.1)) else {
            return Ok(());
        };
        let text = v2::hotkey_text(mods, vk);
        self.more.v2.recording = None;
        self.more.store.set(&format!("hotkey_{}", h.key()), &text);
        self.keys_register();
        if self.model.more.v2.hotkeys.iter().any(|k| k.0 == h && !k.2) {
            self.show_card(p2::hotkey_taken(&text))?;
        }
        self.redraw_panel()
    }
    #[cfg(test)]
    pub(super) fn record_for_test(&mut self) {
        self.more.v2.recording = Some(Hotkey::Note);
        self.model.more.v2.recording = self.more.v2.recording;
    }
    /// Gives up a hotkey recording and puts the hotkeys back; false: none was running.
    pub(super) fn stop_recording(&mut self) -> bool {
        if self.more.v2.recording.take().is_none() {
            return false;
        }
        self.keys_register();
        true
    }
    pub(super) fn v2_recording(&self) -> bool {
        self.more.v2.recording.is_some()
    }
    pub(super) fn palette(&mut self) -> Result<()> {
        self.load_snippets();
        let list = self.model.more.v2.snippets.clone();
        if list.is_empty() {
            return self.show_card(p2::palette_empty());
        }
        let recent: Vec<String> = self
            .more
            .store
            .get("snip_recent")
            .unwrap_or("")
            .split('|')
            .map(str::to_owned)
            .collect();
        let (back, wake) = (self.back_tx.clone(), self.wake);
        super::super::look::load_glass();
        super::super::palette::open(list, recent, self.theme(), self.more.gate, move |code| {
            let _ = back.send(Back::More(Done::V2(Got::SnippetUsed(code))));
            wake.now();
        });
        Ok(())
    }

    // ---- Stay awake ----

    /// The one keep-awake request this thread holds: downloads, a timed run or auto.
    pub(super) fn apply_awake(&mut self) {
        let x = &self.model.more;
        let on = x.awake.is_some() || x.v2.awake.is_some() || self.more.v2.auto_on;
        live::hold_awake(self.more.gate, on, on && self.flag("awake_screen", false));
        let _ = self.tray(NIM_MODIFY);
    }

    // ---- Notes ----

    pub(super) fn load_notes(&mut self) {
        let Some(path) = super::more::notes_file() else {
            return;
        };
        let seen = std::fs::metadata(&path).and_then(|m| m.modified()).ok();
        if seen.is_some() && seen == self.more.v2.notes_seen {
            return;
        }
        self.more.v2.notes_seen = seen;
        self.model.more.v2.notes = std::fs::read_to_string(&path)
            .map(|t| v2::parse_notes(&t))
            .unwrap_or_default();
    }
    /// Typing on the Notes page searches.
    pub(super) fn note_char(&mut self, c: u16) -> Result<()> {
        let q = &mut self.model.more.v2.note_query;
        match c {
            8 => {
                q.pop();
            }
            27 | 13 => {}
            c if c >= 32 => {
                if let Some(ch) = char::from_u32(u32::from(c))
                    && q.chars().count() < 40
                {
                    q.push(ch);
                }
            }
            _ => return Ok(()),
        }
        self.redraw_panel()
    }
    fn notes_write(&mut self, change: impl FnOnce(&str) -> Option<String>) {
        let Some(path) = super::more::notes_file() else {
            return;
        };
        // A notes file that can't be read is never written over.
        let old = match std::fs::read_to_string(&path) {
            Ok(t) => t,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => String::new(),
            Err(_) => return,
        };
        if let Some(new) = change(&old) {
            os::save_atomic(self.more.gate, &path, &new);
        }
        self.more.v2.notes_seen = None;
        self.load_notes();
    }
    fn reminders(&mut self) -> Result<()> {
        let now = crate::planner::sys::local_time();
        let Some(now_m) = v2::civil_minutes(&now) else {
            return Ok(());
        };
        let done = self.more.store.get("reminded").unwrap_or("").to_owned();
        let mut due: Vec<(String, String)> = self
            .model
            .more
            .v2
            .notes
            .iter()
            .filter(|n| n.check != Some(true))
            .filter_map(|n| Some((v2::reminder(&n.stamp, &n.text)?, n.text.clone())))
            .filter(|(d, _)| {
                *d > done && v2::civil_minutes(d).is_some_and(|m| m <= now_m && now_m - m <= 60)
            })
            .collect();
        due.sort();
        if let Some(last) = due.last() {
            self.more.store.set("reminded", &last.0);
        }
        for (_, text) in due {
            self.alert(p2::reminder(&text))?;
        }
        Ok(())
    }

    // ---- Alerts: quiet hours, snooze, history ----

    /// Every extras alert passes here: logged (title only), then dropped while snoozed or in
    /// quiet hours. Battery warnings don't come this way.
    pub(super) fn alert_allowed(&mut self, title: &str) -> bool {
        let now = hw::now_ms();
        let log = v2::log_add(self.more.store.get("alert_log").unwrap_or(""), now, title);
        self.model.more.v2.alert_log = v2::log_parse(&log);
        self.more.store.set("alert_log", log);
        !self.quiet()
    }
    /// Snoozed, or inside the quiet hours.
    pub(super) fn quiet(&self) -> bool {
        let now = hw::now_ms();
        let snoozed = self.model.more.v2.snoozed_until.is_some_and(|u| u > now);
        let quiet = v2::quiet_now(
            self.model.more.settings.get("quiet_hours").unwrap_or(""),
            live::local_minute(),
        );
        snoozed || quiet
    }

    // ---- From the controls worker: outputs, mic, Bluetooth ----

    pub(super) fn v2_snapshot(&mut self, d: &glass_sys::panel_data::Snapshot) {
        let s = &mut self.model.more.v2;
        s.outputs = d
            .outputs
            .iter()
            .map(|o| (o.id.clone(), o.name.clone(), o.connected))
            .collect();
        s.mic_muted = d.mic_muted;
        if !d.devices.is_empty() || d.bluetooth == Some(false) {
            s.bt = d
                .devices
                .iter()
                .filter(|b| b.connected)
                .map(|b| (b.id.clone(), b.name.clone(), b.level))
                .collect();
        }
        let ids: Vec<String> = s.outputs.iter().map(|o| o.0.clone()).collect();
        let before = std::mem::replace(&mut self.more.v2.outputs_seen, ids);
        if self.flag("autohp", true)
            && let Some(id) = v2::new_headphones(&before, &self.model.more.v2.outputs)
        {
            let gate = self.more.gate;
            std::thread::spawn(move || live::set_default_output(gate, &id));
            self.sound_request();
        }
    }

    // ---- Every 30 s ----

    pub(super) fn plan_side(&self, low: bool) {
        self.refresh_screen(Some(low), self.model.ac(), false);
    }

    // Serialize the display writes, re-read the actual display after the GPU
    // switch, and discard obsolete requests. A failed auto rate can retry on
    // the next regular pulse instead of being remembered as already applied.
    fn refresh_screen(&self, low: Option<bool>, ac: bool, game: bool) {
        use std::sync::atomic::Ordering;
        let gate = self.more.gate;
        let auto = self.flag("autohz", false);
        let rule = auto
            .then(|| {
                self.model
                    .more
                    .v2
                    .hz_rules
                    .get(&active_app().to_lowercase())
                    .copied()
            })
            .flatten();
        let own = self.own_game().0;
        let restore = self.more.v2.hz_restore.clone();
        let generation = self.more.v2.hz_generation.clone();
        let ticket = generation.fetch_add(1, Ordering::Relaxed).wrapping_add(1);
        std::thread::spawn(move || {
            let Ok(mut saved) = restore.lock() else {
                return;
            };
            if generation.load(Ordering::Relaxed) != ticket || !gate.allow() {
                return;
            }
            // An automatic pulse must not undo the temporary 60 Hz override.
            if low.is_none() && saved.is_some() && ac && !game {
                return;
            }
            let Some(panel) = os::panel() else { return };
            // The plan that comes along with a game leaves the game's own rate alone.
            if low.is_some() && panel.rates.contains(&own) {
                return;
            }
            let managed = crate::hw::config_value("screen_auto").as_deref() == Some("1");
            let target = if low == Some(true) {
                if game || hw::game_screen() {
                    return;
                }
                x::sixty(Some(&panel))
            } else if auto && !managed {
                v2::want_hz(&panel, ac, game, rule, own)
            } else if low == Some(false) {
                restore_rate(&panel, saved.as_ref(), ac)
            } else {
                None
            };
            if generation.load(Ordering::Relaxed) != ticket {
                return;
            }
            if let Some(hz) = target {
                if !os::set_refresh(gate, hz) {
                    return;
                }
                if low == Some(true) {
                    *saved = Some((panel.device, panel.hz));
                    return;
                }
            }
            if low == Some(false) {
                *saved = None;
            }
        });
    }

    /// The rate (0: as always) and the lid look the running game brought along, for the power
    /// source there is now. The numbers come from another program: an unknown look is none.
    pub(super) fn own_game(&self) -> (i32, Option<Look>) {
        let (on_charger, on_battery) = self.more.v2.game;
        let side = if self.model.ac() {
            on_charger
        } else {
            on_battery
        };
        let (hz, lid) = glass_sys::picker_link::game_unpair(side);
        let look = match usize::from(lid) {
            0 => None,
            1 => Some(Look::Off),
            n => (n - 2 < NAMES.len()).then(|| Look::new(lid as u8 - 2)),
        };
        (i32::from(hz), look)
    }
    /// Every pass of the loop: the screen follows a game's own rate when the game comes, when the
    /// charger does, and back when the game is gone.
    pub(super) fn game_step(&mut self) {
        let now = (self.more.v2.game, self.model.ac());
        let (none, owed) = (now.0 == (0, 0), self.more.store.get(GAME_HZ).is_some());
        // (Told it is over with the game still there: the screen does not blink in it.)
        if self.more.v2.game_rated == Some(now) || none && owed && self.model.status.game {
            return;
        }
        self.more.v2.game_rated = Some(now);
        if self.more.gate.allow() && (!none || owed) {
            let (back, wake) = (self.back_tx.clone(), self.wake);
            std::thread::spawn(move || {
                if let Some(p) = os::panel() {
                    let _ = back.send(Back::More(Done::V2(Got::Panel(p))));
                    wake.now();
                }
            });
        }
    }
    fn game_rate(&mut self, p: &crate::planner::Panel) {
        let back = self.more.store.get(GAME_HZ).and_then(v2::game_back);
        let (set, keep) = v2::game_hz(p, self.own_game().0, back);
        match keep {
            Some((device, before, own)) => {
                let text = format!("{before}|{own}|{device}");
                self.more.store.set(GAME_HZ, text);
            }
            None => self.more.store.remove(GAME_HZ),
        }
        if let Some(hz) = set {
            let (gate, writes) = (self.more.gate, self.more.v2.hz_restore.clone());
            std::thread::spawn(move || {
                let _one = writes.lock();
                os::set_refresh(gate, hz)
            });
        }
    }

    /// Every pass of the loop while an app is calmed, so a program opened from it is not slow
    /// for long: a look when another window (`front`) comes to the front, or a game begins.
    pub(super) fn calm_step(&mut self, front: isize, game: bool) {
        let began = game && !self.more.v2.calm_game;
        self.more.v2.calm_game = game;
        // (While a look runs the change waits for the next pass.)
        if self.model.more.v2.calm.is_empty() || self.more.v2.calm_busy {
            return;
        }
        let moved = !game && front != 0 && front != self.more.v2.calm_front;
        if moved {
            self.more.v2.calm_front = front;
        }
        if began || moved {
            self.calm_look();
        }
    }

    pub(super) fn v2_tick(&mut self, now: u64, pulse: u64, game: bool) -> Result<()> {
        let (ac, pct) = (self.model.ac(), self.model.percent().map(i32::from));
        // Stay awake: timed runs end; auto looks again.
        if let Some(r) = self.model.more.v2.awake
            && let Some(why) = r.end(now, ac, pct)
        {
            self.model.more.v2.awake = None;
            self.apply_awake();
            self.alert(p2::awake_ended(why))?;
        }
        let manual = self.model.more.v2.awake.is_some() || self.model.more.awake.is_some();
        if self.flag("awake_auto", true) && !manual {
            let last = self.more.v2.net_last;
            self.v2_job(move || {
                let bytes = os::net_bytes();
                let mbps = last.map_or(0., |(t, b)| {
                    bytes.saturating_sub(b) as f64
                        / 1_048_576.
                        / (now.saturating_sub(t) as f64 / 1000.).max(1.)
                });
                let video = || hw::game_screen() && os::playing();
                let call = glass_sys::sounds::call_now;
                Got::Auto(v2::auto_reason(call, video, mbps, ac, pct), bytes)
            });
        } else if self.more.v2.auto_on {
            self.more.v2.auto_on = false;
            self.model.more.v2.awake_auto = None;
            self.apply_awake();
        }
        // Notes and their reminders.
        self.load_notes();
        self.reminders()?;
        // Battery health, hourly.
        if pulse % 120 == 1
            && self.model.more.settings.feature("health")
            && let Some(h) = self.model.stats.health_pct()
        {
            let seen = self
                .more
                .store
                .get("health_seen")
                .and_then(|v| v.parse().ok());
            if v2::health_dropped(seen, h) {
                self.alert(p2::health(h))?;
            }
            self.more.store.set("health_seen", h);
        }
        // Bluetooth batteries: low alert, and a reading every 10 minutes.
        let bt = self.model.more.bt.clone();
        if self.model.more.settings.feature("btlow") {
            for (n, l) in self.more.v2.bt_low.check(&bt) {
                self.alert(p2::bt_low(&n, l))?;
            }
        }
        if pulse % 20 == 2 && !bt.is_empty() {
            let h = &mut self.model.more.v2.bt_hist;
            v2::bt_hist_add(h, &bt);
            let text: Vec<String> = h
                .iter()
                .map(|(n, v)| {
                    let v: Vec<String> = v.iter().map(u8::to_string).collect();
                    format!("{}:{}", n.replace([':', ';'], " "), v.join(","))
                })
                .collect();
            self.more.store.set("bt_hist", text.join(";"));
        }
        // Refresh rate follows the power source, games and per-app rules; never while G-Helper's
        // own auto refresh (screen_auto) is on, so the two don't fight.
        if self.flag("autohz", false) && self.switching_mut().is_none_or(|s| s.done) {
            self.refresh_screen(None, ac, game);
        }
        // Wi-Fi: the signal graph and auto-fix on a drop.
        self.v2_job(|| {
            let _com = glass_sys::status::Worker::new();
            let w = glass_sys::status::wireless().ok().flatten();
            Got::Wireless(
                w.as_ref().is_some_and(|w| w.wlan),
                w.as_ref().is_some_and(|w| w.internet),
                w.and_then(|w| w.bars)
                    .map(|b| (u32::from(b) * 20).min(100) as u8),
            )
        });
        Ok(())
    }

    /// A page opens: fresh reads for it.
    pub(super) fn v2_view(&mut self, v: View) {
        let gate = self.more.gate;
        match v {
            View::Cleanup if !self.model.more.v2.sizes_running => {
                self.model.more.v2.sizes_running = true;
                self.v2_job(|| {
                    Got::Sizes(
                        Clean::ALL
                            .iter()
                            .map(|c| (*c, live::clean_size(*c)))
                            .collect(),
                    )
                });
            }
            View::Outputs => {
                self.sound_request();
                self.v2_job(|| {
                    let (i, p) = live::eq_read();
                    Got::Eq(i, p)
                });
            }
            View::Bluetooth => self.sound_request(),
            View::Clips => self.v2_job(|| Got::Clips(live::clips30())),
            View::Notes => {
                self.more.v2.notes_seen = None;
                self.load_notes();
            }
            View::Snippets => self.load_snippets(),
            View::Wifi if !self.model.more.v2.net_running => {
                self.model.more.v2.net_running = true;
                self.model.more.v2.net = Some([None; 5]);
                self.v2_job(|| Got::Net(live::net_check()));
            }
            View::Hotkeys => {
                self.keys_register();
            }
            View::Apps => self.calm_look(),
            _ => {}
        }
        let _ = gate;
    }

    // ---- Where the space went ----

    /// Page `v` opens: its look at C: starts, every other page stops the one that runs.
    pub(super) fn space_view(&mut self, v: View) {
        if v != View::Space || !self.model.more.settings.feature("spacemap") {
            return self.space_look(None);
        }
        // Its own tab again: the look goes on.
        let runs = self.panel.as_ref().is_some_and(|p| p.space.is_some());
        if !(runs && self.model.view == v) {
            let folder = self.model.more.v2.space.open();
            self.space_look(folder);
        }
    }
    /// Stops the running look and starts one of `folder`. Preview never reads the disk.
    pub(super) fn space_look(&mut self, folder: Option<std::path::PathBuf>) {
        let map = &mut self.model.more.v2.space;
        map.stopped();
        // A folder's size is known from the look above it, the drive's from Windows.
        if folder.is_some() {
            let drive = || crate::advisor::os::space(r"C:\").map(|(free, all)| all - free);
            let of = map.here().map(|h| h.size).or_else(drive);
            self.model.more.v2.space_of = of.unwrap_or(0);
        }
        let Some(p) = self.panel.as_mut() else {
            return;
        };
        p.space = None;
        let Some(folder) = folder.filter(|_| p.closing.is_none()) else {
            return;
        };
        if self.preview {
            map.looking = Some((0, 0));
            map.hear(0, Said::Done(panel::space::sample()));
            return;
        }
        let (back, wake) = (self.back_tx.clone(), self.wake);
        p.space = Scan::start(folder, move |id, said| {
            let _ = back.send(Back::More(Done::V2(Got::Space(id, said))));
            wake.now();
        });
        if let Some(scan) = &p.space {
            map.started(scan);
        }
    }
    fn space_heard(&mut self, id: u64, said: Said) -> Result<()> {
        let map = &mut self.model.more.v2.space;
        if !map.hear(id, said) {
            return Ok(());
        }
        let bytes = map.looking.map(|l| l.1);
        let of = self.model.more.v2.space_of;
        let t = self.theme();
        let Some(p) = self.panel.as_mut() else {
            return Ok(());
        };
        match (bytes, p.frame.marks.space) {
            (Some(bytes), Some([key, bar])) => {
                let label = panel::space::looking_label(self.ui, t, bytes, of)?;
                // The next word comes in about a second: the bar is on its way until then.
                let share = panel::space::share(bytes, of);
                let glide = |h: &glass_ui::Host| {
                    h.fill_track_to(bar, share, 1000., glass_ui::Curve::Out, self.motion)
                };
                if p.host.replace(key, label).is_ok() && glide(&p.host).is_ok() {
                    return Ok(());
                }
            }
            (None, _) => p.space = None,
            _ => {}
        }
        self.redraw_panel()
    }
    /// Another folder is on the page: it starts at its top.
    fn space_moved(&mut self) -> Result<()> {
        if let Some(s) = self.panel.as_mut().and_then(|p| p.input.scroller()) {
            s.drag_to(0.)?;
        }
        self.redraw_panel()
    }

    // ---- Results ----

    pub(super) fn v2_back(&mut self, g: Got) -> Result<()> {
        let now = hw::now_ms();
        match g {
            Got::Space(id, said) => return self.space_heard(id, said),
            Got::Panel(p) => {
                self.game_rate(&p);
                return Ok(());
            }
            Got::Auto(why, bytes) => {
                self.more.v2.net_last = Some((now, bytes));
                let on = why.is_some();
                self.model.more.v2.awake_auto = why;
                if on != self.more.v2.auto_on {
                    self.more.v2.auto_on = on;
                    self.apply_awake();
                }
            }
            Got::Sizes(m) => {
                self.model.more.v2.sizes_running = false;
                self.model.more.v2.cleanup = m;
            }
            Got::Cleaned(c, freed) => {
                let log = v2::freed_add(self.more.store.get("freed_log").unwrap_or(""), now, freed);
                self.model.more.v2.freed = v2::freed_parse(&log);
                self.more.store.set("freed_log", log);
                self.show_card(p2::cleaned(c, freed))?;
                // A walk from before the clean-up has the old sizes: always walk again.
                self.model.more.v2.sizes_running = false;
                self.v2_view(View::Cleanup);
            }
            Got::Net(r) => {
                self.model.more.v2.net = Some(r);
                self.model.more.v2.net_running = false;
                self.model.more.v2.net_note = None;
            }
            Got::Fixed(n, works, note, sign_in) => {
                self.model.more.v2.net_running = false;
                let (open, note) = after_fix(sign_in, note, sign_in && self.in_game());
                if open {
                    shell_open(live::SIGN_IN);
                }
                self.model.more.v2.net_note = note.clone();
                self.alert(p2::wifi_fixed(n, works, note.as_deref()))?;
                self.v2_view(View::Wifi);
            }
            Got::Wireless(wlan, internet, signal) => {
                if let Some(s) = signal {
                    v2::signal_add(&mut self.model.more.v2.signal, s);
                }
                if self.flag("wifi_auto", true)
                    && self.more.v2.net.check(wlan, internet, now)
                    && !self.in_game()
                {
                    self.wifi_repair(None);
                }
            }
            Got::Paused(name, on, ok_) => {
                paused_after(&mut self.model.more.v2.paused, &name, on, ok_);
                self.show_card(p2::paused(&name, on, ok_))?;
            }
            Got::Calm(names, offer, answered) => {
                let (s, x) = (&mut self.more.v2, &mut self.model.more.v2);
                if let Some((name, _)) = &answered {
                    s.calm_asked.retain(|a| a.0 != name.to_lowercase());
                }
                let was = (std::mem::replace(&mut x.calm, names), x.calm_offer.clone());
                if let Some(o) = offer {
                    x.calm_offer = o;
                    s.calm_busy = false;
                }
                // A look from before a press must not turn its button back.
                for (name, on) in &s.calm_asked {
                    calm_shown(x, name, *on);
                }
                let same = was.0 == x.calm && was.1 == x.calm_offer;
                match answered {
                    Some((name, false)) => self.show_card(p2::paused(&name, true, false))?,
                    _ if same => return Ok(()),
                    _ => {}
                }
            }
            Got::Icons(new) => {
                self.model.more.v2.app_icons.extend(new);
                if self.model.view != View::Apps && !is_live(self.model.view) {
                    return Ok(());
                }
            }
            Got::Trimmed(r) => {
                let (b, a) = r.unwrap_or((0, 0));
                self.more.v2.trim_name = None;
                self.show_card(p2::trimmed(b, a))?;
            }
            Got::Eq(installed, picked) => {
                self.model.more.v2.eq_installed = installed;
                self.model.more.v2.eq = picked;
            }
            Got::EqSet(i, ok_) => {
                if ok_ {
                    self.model.more.v2.eq = Some(i);
                }
                self.show_card(p2::eq_done(v2::EQ[i].0, ok_))?;
            }
            Got::Clips(on) => self.model.more.v2.clips30 = Some(on),
            Got::SnippetUsed(code) => {
                let r = v2::recent_add(self.more.store.get("snip_recent").unwrap_or(""), &code);
                self.more.store.set("snip_recent", r);
            }
        }
        self.redraw_panel()
    }

    /// The Wi-Fi check, then the fix for the first broken step only (None: check first).
    fn wifi_repair(&mut self, step: Option<Net>) {
        let (gate, c) = (self.more.gate, self.more.controls.clone());
        self.model.more.v2.net_running = true;
        self.v2_job(move || {
            use glass_sys::controls::Command;
            let r = live::net_check();
            let Some(n) = step.or_else(|| v2::first_broken(&r)) else {
                return Got::Net(r);
            };
            let mut note = None;
            let mut sign_in = false;
            match n {
                Net::Adapter | Net::Address | Net::Router => {
                    if gate.allow()
                        && let Some(c) = &c
                    {
                        let _com = glass_sys::status::Worker::new();
                        c.submit(Command::Wifi(false));
                        std::thread::sleep(Duration::from_secs(3));
                        c.submit(Command::Wifi(true));
                        for _ in 0..15 {
                            std::thread::sleep(Duration::from_secs(2));
                            if v2::first_broken(&live::net_check()).is_none() {
                                break;
                            }
                        }
                    }
                }
                Net::Dns => os::flush_dns_cache(gate),
                Net::Internet => {
                    if live::captive() {
                        sign_in = gate.allow();
                        note = Some("Sign in on the page that opened".into());
                    } else {
                        note = Some("Try Settings › Hardware › Admin › Reset the network".into());
                    }
                }
            }
            let works = v2::first_broken(&live::net_check()).is_none();
            Got::Fixed(n, works, note, sign_in)
        });
    }

    // ---- Clicks ----

    pub(super) fn v2_act(&mut self, a: &Act) -> Result<bool> {
        let gate = self.more.gate;
        match a {
            Act::Flag("clips30", _) => {
                let on = self.model.more.v2.clips30 != Some(true);
                self.v2_job(move || {
                    live::set_clips30(gate, on);
                    Got::Clips(live::clips30())
                });
            }
            Act::Flag("clips_open", _) => {
                self.close_panel();
                if let Some(d) = live::captures_dir() {
                    if !d.is_dir() && gate.allow() {
                        let _ = std::fs::create_dir_all(&d);
                    }
                    os::open(&d);
                }
            }
            Act::Flag(k, def) => {
                let on = !self.flag(k, *def);
                let v = if on { "1" } else { "0" };
                self.more.store.set(k, v);
                self.model
                    .more
                    .settings
                    .values
                    .insert((*k).to_owned(), v.into());
                self.toggle_sound(on);
                if *k == "awake_screen" {
                    self.apply_awake();
                } else if *k == "autohz" {
                    self.more
                        .v2
                        .hz_generation
                        .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                }
                self.redraw_panel()?;
            }
            Act::AwakeFor(i) => {
                let Some((_, until)) = AWAKE_FOR.get(*i) else {
                    return Ok(true);
                };
                if *until == Until::Downloads {
                    self.model.more.v2.awake = None;
                    if self.model.more.awake.is_none() {
                        self.more_act(&Act::Awake)?;
                    }
                } else {
                    if self.model.more.awake.is_some() {
                        self.more_act(&Act::AwakeStop)?;
                    }
                    let r = AwakeRun {
                        until: *until,
                        since: hw::now_ms(),
                    };
                    self.model.more.v2.awake = Some(r);
                    self.apply_awake();
                    self.show_card(p2::awake_for(&r.line(hw::now_ms())))?;
                }
                self.redraw_panel()?;
            }
            Act::CleanAsk(c) => {
                let size = self.model.more.v2.cleanup.get(c).copied();
                if *c == Clean::Shaders && (self.in_game() || hw::game_screen()) {
                    self.show_card(card::shaders_game())?;
                } else {
                    self.show_card(p2::clean_ask(*c, size))?;
                }
            }
            Act::CleanRun(c) => {
                self.dismiss();
                let c = *c;
                if c == Clean::Temp {
                    self.more.store.set_time("last_cleanup", hw::now_ms());
                }
                self.v2_job(move || Got::Cleaned(c, live::clean_run(gate, c)));
            }
            Act::SpaceInto(i) => {
                let folder = self.model.more.v2.space.enter(*i);
                self.space_look(folder);
                self.space_moved()?;
            }
            Act::SpaceUp => {
                self.space_look(None);
                self.model.more.v2.space.up();
                self.space_moved()?;
            }
            Act::SpaceOpen => {
                if gate.allow() && self.model.more.v2.space.show() {
                    self.close_panel();
                }
            }
            Act::SpaceName | Act::GraphTouch => {}
            Act::NoteFlip(line, pin) => {
                let (line, pin) = (*line, *pin);
                self.notes_write(|f| v2::note_flip(f, line, pin));
                self.redraw_panel()?;
            }
            Act::NoteDeleteAsk(line, stamp) => {
                let notes = &self.model.more.v2.notes;
                if let Some(n) = notes.iter().find(|n| n.line == *line) {
                    let title = n.text.lines().next().unwrap_or("");
                    self.show_card(p2::note_ask(*line, stamp.clone(), title))?;
                }
            }
            Act::NoteDelete(line, stamp) => {
                self.dismiss();
                self.notes_write(|f| v2::note_delete(f, *line, stamp));
                self.redraw_panel()?;
            }
            Act::NoteClip => {
                let text = os::clipboard_text().unwrap_or_default();
                match x::note_entry(&crate::planner::sys::local_time(), &text) {
                    Some(e) => self.notes_write(|f| Some(f.to_owned() + &e)),
                    None => self.show_card(card::search_none())?,
                }
                self.redraw_panel()?;
            }
            Act::NotesFile => {
                self.close_panel();
                if let Some(p) = super::more::notes_file() {
                    if !p.exists() {
                        os::save_atomic(gate, &p, "");
                    }
                    if p.exists() {
                        os::open(&p);
                    }
                }
            }
            Act::NoteQuery => {
                self.model.more.v2.note_query.clear();
                self.redraw_panel()?;
            }
            Act::Palette => {
                self.close_panel();
                self.palette()?;
            }
            Act::Snooze(h) => {
                let until = (*h > 0).then(|| hw::now_ms() + v2::hours(*h));
                match until {
                    Some(u) => self.more.store.set_time("snooze_until", u),
                    None => self.more.store.remove("snooze_until"),
                }
                self.model.more.v2.snoozed_until = until;
                self.redraw_panel()?;
            }
            Act::Quiet => {
                let s = &self.model.more.settings;
                let now = s.get("quiet_hours").unwrap_or("");
                let i = QUIET.iter().position(|q| q.1 == now).unwrap_or(0);
                let next = QUIET[(i + 1) % QUIET.len()].1;
                self.more.store.set("quiet_hours", next);
                self.model
                    .more
                    .settings
                    .values
                    .insert("quiet_hours".into(), next.into());
                self.redraw_panel()?;
            }
            Act::HzRule(app) => {
                let r = &mut self.model.more.v2.hz_rules;
                match v2::rule_next(r.get(app).copied()) {
                    Some(hz) => r.insert(app.clone(), hz),
                    None => r.remove(app),
                };
                let text = v2::rules_text(r);
                self.more.store.set("hz_rules", text);
                self.more
                    .v2
                    .hz_generation
                    .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                self.redraw_panel()?;
            }
            Act::BtDisconnect(id) => {
                if let Some(c) = &self.more.controls {
                    c.submit(glass_sys::controls::Command::DisconnectDevice(id.clone()));
                }
                let gone = self.model.more.v2.bt.iter().find(|b| &b.0 == id);
                if let Some(name) = gone.map(|b| b.1.clone()) {
                    self.model.more.bt.retain(|b| !p2::bt_same(&name, &b.0));
                }
                self.model.more.v2.bt.retain(|b| &b.0 != id);
                self.redraw_panel()?;
            }
            Act::AppsSort => {
                let s = &mut self.model.more.v2.apps_by_battery;
                *s = !*s;
                self.model.more.v2.held = None;
                self.redraw_panel()?;
            }
            Act::AppsMore => {
                let s = &mut self.model.more.v2.apps_more;
                *s = !*s;
                self.redraw_panel()?;
                self.calm_look();
            }
            Act::AppTreeAsk(name) => {
                let label = self
                    .model
                    .stats
                    .apps
                    .as_ref()
                    .and_then(|a| {
                        v2::merge_apps(&a.value)
                            .into_iter()
                            .find(|u| &u.name == name)
                            .map(|u| u.label)
                    })
                    .unwrap_or_else(|| name.clone());
                let paused = self
                    .model
                    .more
                    .v2
                    .paused
                    .iter()
                    .any(|p| p.eq_ignore_ascii_case(name));
                self.show_card(p2::app_ask(&label, name, paused))?;
            }
            Act::AppPause(name, on) => {
                self.dismiss();
                let (name, on, front) = (name.clone(), *on, active_app());
                self.v2_job(move || {
                    let ok_ = live::pause(gate, &name, on, &front);
                    Got::Paused(name, on, ok_)
                });
            }
            Act::AppCalm(name, on) => {
                let (name, on, book) = (name.clone(), *on, self.more.v2.calm.clone());
                let low = name.to_lowercase();
                // The button has just turned into the other one: a double click is one press.
                if self.more.v2.calm_asked.iter().any(|a| a.0 == low) {
                    return Ok(true);
                }
                self.keep_order();
                calm_shown(&mut self.model.more.v2, &low, on);
                self.more.v2.calm_asked.push((low, on));
                self.redraw_panel()?;
                self.v2_job(move || {
                    let (os_, never) = (Live(gate), Never::now(active_app()));
                    let roots = if on {
                        os::pids_named(&name)
                    } else {
                        Vec::new()
                    };
                    let mut b = calm_book(&book);
                    let ok_ = if on {
                        b.calm(&os_, &never, &name, &roots)
                    } else {
                        b.undo(&os_, &never, &name)
                    };
                    Got::Calm(b.names(), None, Some((name, ok_)))
                });
            }
            Act::AppTree(name) => {
                self.dismiss();
                let (name, front) = (name.clone(), active_app());
                let paused = &mut self.model.more.v2.paused;
                let before = paused.len();
                paused.retain(|p| !p.eq_ignore_ascii_case(&name));
                let was_paused = paused.len() < before;
                self.job(move || {
                    let ok_ = end_or_thaw(
                        was_paused,
                        || live::end_tree(gate, &name, &front),
                        || {
                            live::pause(gate, &name, false, "");
                        },
                    );
                    Done::Ended(name, ok_ || !gate.allow())
                });
            }
            Act::AppTrim => {
                self.dismiss();
                if self.more.v2.trim_name.is_none() {
                    self.more.v2.trim_name = Some(String::new());
                    let keep = os::front_window().map(|w| w.1);
                    self.v2_job(move || Got::Trimmed(os::trim_memory(gate, keep)));
                }
            }
            Act::WifiCheck => {
                self.model.more.v2.net_running = false;
                self.v2_view(View::Wifi);
                self.redraw_panel()?;
            }
            Act::WifiStep(n) => {
                self.wifi_repair(Some(*n));
                self.redraw_panel()?;
            }
            Act::HotkeyRecord(h) => {
                os::unregister_hotkeys(self.hwnd, &self.more.v2.keys);
                self.more.v2.keys.clear();
                self.more.v2.recording = Some(*h);
                self.model.more.v2.recording = Some(*h);
                self.redraw_panel()?;
            }
            Act::HotkeysReset => {
                for (_, key, _, _) in HOTKEYS {
                    self.more.store.remove(&format!("hotkey_{key}"));
                }
                self.more.v2.recording = None;
                self.keys_register();
                self.redraw_panel()?;
            }
            Act::Cheats => {
                let list = v2::cheat_sheet(&self.model.more.v2.hotkeys);
                self.show_card(p2::cheats(&list))?;
            }
            Act::Layout(i) => {
                let f = v2::LAYOUTS.get(*i).map(|l| l.1);
                match (live::top_window(), f) {
                    (Some(h), Some(f)) => {
                        self.close_panel();
                        live::snap(gate, h, f);
                    }
                    _ => self.show_card(p2::layout_none())?,
                }
            }
            Act::Output(id) => {
                let id = id.clone();
                for o in &mut self.model.more.v2.outputs {
                    o.2 = o.0 == id;
                }
                let c = self.more.controls.clone();
                std::thread::spawn(move || {
                    live::set_default_output(gate, &id);
                    if let Some(c) = c {
                        c.request();
                    }
                });
                self.redraw_panel()?;
            }
            Act::Eq(i) => {
                let i = *i;
                self.v2_job(move || Got::EqSet(i, live::eq_apply(gate, i)));
            }
            Act::MicMute => {
                let m = !self.model.more.v2.mic_muted.unwrap_or(false);
                if let Some(c) = &self.more.controls
                    && gate.allow()
                {
                    c.submit(glass_sys::controls::Command::MicMute(m));
                    self.model.more.v2.mic_muted = Some(m);
                }
                self.redraw_panel()?;
            }
            _ => return Ok(false),
        }
        Ok(true)
    }

    /// Recording polls the keys every frame (16 ms) while it waits.
    pub(super) fn v2_step(&mut self) -> Result<()> {
        self.record_step()
    }
}

// Only undo a low-power override that still belongs to this panel.
fn restore_rate(p: &crate::planner::Panel, saved: Option<&(String, i32)>, ac: bool) -> Option<i32> {
    let (device, hz) = saved?;
    (ac && device == &p.device && p.hz == 60 && *hz > 60 && p.rates.contains(hz)).then_some(*hz)
}

#[test]
fn restore_only_owned_low_power_rate() {
    let mut p = crate::planner::Panel {
        device: "main".into(),
        hz: 60,
        rates: vec![60, 90, 120],
    };
    let saved = ("main".into(), 120);
    assert_eq!(restore_rate(&p, Some(&saved), true), Some(120));
    assert_eq!(restore_rate(&p, None, true), None);
    assert_eq!(restore_rate(&p, Some(&saved), false), None);
    p.hz = 90;
    assert_eq!(restore_rate(&p, Some(&saved), true), None);
    p.hz = 60;
    p.device = "other".into();
    assert_eq!(restore_rate(&p, Some(&saved), true), None);
}

fn calm_book(b: &std::sync::Mutex<Book>) -> std::sync::MutexGuard<'_, Book> {
    b.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// The page shows `name` (lowercase) calmed, or with its Calm button again. Both lists stay sorted.
fn calm_shown(x: &mut v2::Shown, name: &str, on: bool) {
    x.calm.retain(|c| c != name);
    let list = if on { &mut x.calm } else { &mut x.calm_offer };
    if let Err(at) = list.binary_search_by(|n| n.as_str().cmp(name)) {
        list.insert(at, name.to_owned());
    }
}
/// The paused list after a pause (`on`) or resume that worked or not.
fn paused_after(list: &mut Vec<String>, name: &str, on: bool, ok: bool) {
    list.retain(|x| !x.eq_ignore_ascii_case(name));
    // Paused, or a resume that failed and leaves it frozen.
    if on == ok {
        list.push(name.to_owned());
    }
}
/// Ends an app; a paused one that could not be ended is thawed, not left frozen and unlisted.
fn end_or_thaw(was_paused: bool, end: impl FnOnce() -> bool, thaw: impl FnOnce()) -> bool {
    let ended = end();
    if !ended && was_paused {
        thaw();
    }
    ended
}
#[test]
fn a_paused_app_is_never_forgotten_while_frozen() {
    let mut list = Vec::new();
    paused_after(&mut list, "Notepad", true, true);
    assert_eq!(list, ["Notepad"]);
    paused_after(&mut list, "notepad", false, false);
    assert_eq!(list, ["notepad"], "the resume failed: still offered");
    paused_after(&mut list, "Notepad", false, true);
    assert!(list.is_empty());
    paused_after(&mut list, "Notepad", true, false);
    assert!(list.is_empty(), "a failed pause is undone by live::pause");
    for (was, ends, thaws) in [
        (true, false, true),
        (true, true, false),
        (false, false, false),
    ] {
        let mut thawed = false;
        assert_eq!(end_or_thaw(was, || ends, || thawed = true), ends);
        assert_eq!(thawed, thaws, "{was} {ends}");
    }
}
/// The end of a Wi-Fi repair: whether to open the sign-in page now, and the panel's note.
fn after_fix(sign_in: bool, note: Option<String>, in_game: bool) -> (bool, Option<String>) {
    if sign_in && in_game {
        let later = "Sign in needed: run Repair again after the game";
        return (false, Some(later.into()));
    }
    (sign_in, note)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_sign_in_page_never_opens_over_a_game() {
        let said = Some("Sign in on the page that opened".to_owned());
        let (open, note) = after_fix(true, said.clone(), true);
        assert!(!open);
        assert!(note.is_some_and(|n| !n.contains("opened") && n.contains("after the game")));
        assert_eq!(after_fix(true, said.clone(), false), (true, said.clone()));
        assert_eq!(after_fix(false, None, true), (false, None));
    }

    /// Closing ModePicker closes the book of calmed apps: nothing is calmed after that.
    #[test]
    fn quitting_puts_calmed_apps_back() -> std::result::Result<(), Box<dyn std::error::Error>> {
        let ui = glass_ui::Ui::new_proof()?;
        let mut app = super::super::tests::closing_home(&ui);
        // Numbers no process has: nothing real is read or changed.
        *calm_book(&app.more.v2.calm) = Book::left("4294967292 1 1 32 0 0\n");
        app.model.more.v2.calm = vec!["no-such-app".into()];
        app.v2_stop();
        assert!(app.model.more.v2.calm.is_empty());
        let mut book = calm_book(&app.more.v2.calm);
        assert!(!format!("{book:?}").contains("4294967292"));
        assert!(!book.calm(&Live(app.more.gate), &Never::default(), "late", &[]));
        assert!(format!("{book:?}").contains("closed: true"));
        Ok(())
    }

    /// One look at a time, and only its own answer lets the next one start.
    #[test]
    fn a_click_keeps_the_offers_and_a_look_renews_them()
    -> std::result::Result<(), Box<dyn std::error::Error>> {
        let ui = glass_ui::Ui::new_proof()?;
        let mut app = super::super::tests::closing_home(&ui);
        app.more.v2.calm_busy = true;
        app.v2_back(Got::Calm(vec![], Some(vec!["chat".into()]), None))?;
        assert!(!app.more.v2.calm_busy);
        assert_eq!(app.model.more.v2.calm_offer, ["chat"]);
        app.more.v2.calm_busy = true;
        app.v2_back(Got::Calm(vec!["chat".into()], None, None))?;
        assert!(app.more.v2.calm_busy, "the look still runs");
        assert_eq!(app.model.more.v2.calm, ["chat"]);
        assert_eq!(app.model.more.v2.calm_offer, ["chat"]);
        Ok(())
    }

    /// Live the button answered only when the worker did, and a look from before the press turned
    /// it back.
    #[test]
    fn a_calm_press_shows_at_once_and_counts_once()
    -> std::result::Result<(), Box<dyn std::error::Error>> {
        let ui = glass_ui::Ui::new_proof()?;
        let mut app = super::super::tests::closing_home(&ui);
        // (An app that does not run: nothing real is read or changed.)
        let name = "No-Such-App".to_owned();
        let low = name.to_lowercase();
        app.v2_act(&Act::AppCalm(name.clone(), true))?;
        assert_eq!(app.model.more.v2.calm, std::slice::from_ref(&low));
        app.v2_back(Got::Calm(vec![], Some(vec![]), None))?;
        assert_eq!(
            app.model.more.v2.calm,
            std::slice::from_ref(&low),
            "an older look"
        );
        app.v2_act(&Act::AppCalm(name.clone(), false))?;
        assert_eq!(app.more.v2.calm_asked, [(low.clone(), true)]);
        // (A hidden window can't show the card that says no.)
        let _ = app.v2_back(Got::Calm(vec![], None, Some((name.clone(), false))));
        assert!(app.model.more.v2.calm.is_empty() && app.more.v2.calm_asked.is_empty());
        // Undo: the button is Calm again, whatever an older look says.
        app.v2_back(Got::Calm(vec![low.clone()], None, None))?;
        app.v2_act(&Act::AppCalm(name.clone(), false))?;
        app.v2_back(Got::Calm(vec![low.clone()], Some(vec![]), None))?;
        assert!(app.model.more.v2.calm.is_empty());
        assert_eq!(app.model.more.v2.calm_offer, [low]);
        app.v2_back(Got::Calm(vec![], None, Some((name, true))))?;
        assert!(app.more.v2.calm_asked.is_empty());
        Ok(())
    }

    /// A front window that changed is looked at on this pass, not on the 30 s tick.
    #[test]
    fn a_changed_front_window_starts_a_look_while_an_app_is_calm()
    -> std::result::Result<(), Box<dyn std::error::Error>> {
        let ui = glass_ui::Ui::new_proof()?;
        let mut app = super::super::tests::closing_home(&ui);
        app.calm_step(5, false);
        assert!(!app.more.v2.calm_busy, "nothing is calm");
        app.model.more.v2.calm = vec!["chat".into()];
        app.calm_step(5, false);
        assert!(app.more.v2.calm_busy);
        app.more.v2.calm_busy = false;
        app.calm_step(5, false);
        assert!(!app.more.v2.calm_busy, "the same window");
        // A change while a look runs is not lost.
        app.more.v2.calm_busy = true;
        app.calm_step(6, false);
        app.more.v2.calm_busy = false;
        app.calm_step(6, false);
        assert!(app.more.v2.calm_busy);
        Ok(())
    }

    /// Only the running walk's end lets the next tap on the Cleanup tab start another.
    #[test]
    fn the_cleanup_tab_starts_one_walk_at_a_time()
    -> std::result::Result<(), Box<dyn std::error::Error>> {
        use std::sync::mpsc::{self, TryRecvError};
        let ui = glass_ui::Ui::new_proof()?;
        let mut app = super::super::tests::closing_home(&ui);
        app.model.more.v2.sizes_running = true;
        let (tx, jobs) = mpsc::channel();
        let keep = std::mem::replace(&mut app.back_tx, tx);
        app.v2_view(View::Cleanup);
        app.back_tx = keep;
        // A job holds the sender until it has answered: none was started.
        assert!(matches!(jobs.try_recv(), Err(TryRecvError::Disconnected)));
        app.v2_back(Got::Sizes(Default::default()))?;
        assert!(!app.model.more.v2.sizes_running);
        app.v2_view(View::Cleanup);
        assert!(app.model.more.v2.sizes_running);
        Ok(())
    }
}
