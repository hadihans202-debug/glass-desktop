use crate::{
    calendar::{Calendar, Date},
    grid::{Grid, Tile},
    ui::{Action, FOCUS_MODES, Launch, Level, Page},
};
use glass_sys::{
    app_menus::Menu,
    controls::{Command, Failure, Media as Transport, Open, Power, Secret, Tool, system, tray},
    panel_data::Snapshot,
};
use std::{
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};
/// A switched radio keeps its new look until Windows answers (or this long passes).
const SWITCHING: Duration = Duration::from_secs(12);
/// Renew IP and Winsock reset want a second click this soon (V1 "Click again to confirm").
const CONFIRM: Duration = Duration::from_secs(4);

/// The join page of a new secured network (V1 JoinPage). The key lives only here and in the
/// command that hands it to Windows; it is zeroed when dropped.
#[derive(Clone)]
pub struct Join {
    pub ssid: String,
    pub security: &'static str,
    pub key: Secret,
    /// The eye: the field shows the key instead of dots.
    pub show: bool,
    pub waiting: bool,
    pub error: &'static str,
}

/// The Battery page's per-app energy list (V1 Energy.cs). Windows' log takes ~8 s to read, so it
/// loads on its own thread and the page shows [`Energy::Loading`] meanwhile.
#[derive(Clone, Debug, Default, PartialEq)]
pub enum Energy {
    #[default]
    Idle,
    Loading,
    /// (app name, share text), biggest first.
    Ready(Vec<(String, String)>),
}
/// V1's rows: the five biggest users, named by their exe's file name or package name, "34 %".
pub fn energy_rows(list: &[glass_sys::energy::Use]) -> Vec<(String, String)> {
    let mut list: Vec<_> = list.iter().collect();
    list.sort_by(|a, b| b.share.total_cmp(&a.share));
    list.iter()
        .take(5)
        .filter_map(|u| {
            let name = if let Some(display) = u.display.as_deref().filter(|v| !v.trim().is_empty())
            {
                display
            } else {
                match (&u.exe, &u.family) {
                    (Some(exe), _) => std::path::Path::new(exe).file_stem()?.to_str()?,
                    (_, Some(family)) => family.split('_').next()?,
                    _ => return None,
                }
            };
            Some((name.to_string(), format!("{} %", (u.share * 100.).round())))
        })
        .collect()
}
/// "Connected" with the device's battery when it reports one (V1 Bluetooth menu).
pub fn connected_text(level: Option<u8>) -> String {
    level.map_or("Connected".into(), |l| format!("Connected \u{b7} {l} %"))
}
/// V1 Charge.Status: shown only while plugged in.
pub fn charge_limit_text(limit: Option<u8>, ac: bool) -> Option<String> {
    limit.filter(|_| ac).map(|l| format!("Charge limit {l} %"))
}
fn fill(slot: &Mutex<Energy>, list: Option<Vec<glass_sys::energy::Use>>) {
    if let (Some(list), Ok(mut e)) = (list, slot.lock()) {
        *e = Energy::Ready(energy_rows(&list))
    }
}

pub struct State {
    pub page: Page,
    pub root: Page,
    pub grid: Grid,
    pub essentials: bool,
    /// Selected meter in this opening of the Glass menu.
    pub(crate) gauge: usize,
    pub selected_file: Option<system::Recent>,
    pub preview_image: Option<glass_sys::pilot_data::Image>,
    preview_rx: Option<std::sync::mpsc::Receiver<Option<glass_sys::pilot_data::Image>>>,
    pub local_index: usize,
    pub editing: bool,
    pub picked: Option<Tile>,
    pub plans: bool,
    pub calendar: Calendar,
    pub(crate) schedule: crate::calendar::Schedule,
    pub today: Date,
    pub glass: u8,
    /// The switches' real states, the logo menu's card and recent items.
    pub system: system::Status,
    /// A system read has arrived (until then the switches show nothing).
    pub system_ready: bool,
    /// [`FOCUS_MODES`] key, "" when off. Glass's own setting (`focus` / `dnd=1`).
    pub focus_mode: String,
    pub focus_until: i64,
    pub focus_apps: crate::focus::Apps,
    /// The last Focus mode turned on: the Focus tile's disc turns it back on.
    pub last_focus: String,
    /// What [`Page::Confirm`] asks about.
    pub confirm: Power,
    pub tray: Vec<tray::Icon>,
    /// Status icons the bar had no room for: the tray menu offers their pages.
    pub hidden: Vec<Page>,
    pub scroll: u32,
    pub max_scroll: u32,
    pub data: Snapshot,
    pub menus: Vec<Menu>,
    pub path: Vec<usize>,
    pub charge: Option<u8>,
    pub charging: bool,
    /// G-Helper's charge limit, read when the Battery page opens (live).
    pub charge_limit: Option<u8>,
    /// Filled from glass-sys's own thread, hence shared; the wake redraws the panel.
    pub energy: Arc<Mutex<Energy>>,
    energy_pending: bool,
    pub song: String,
    pub playing: bool,
    pub cover: Option<glass_ui::Node>,
    pub accent: Option<u32>,
    pub eq_running: bool,
    pub ac: bool,
    pub live: bool,
    pub message: &'static str,
    pub busy: bool,
    pub hover: Option<usize>,
    pub focus: Option<usize>,
    pub pressed: Option<usize>,
    /// [Wi-Fi, Bluetooth] switched here and not yet answered: the wanted state and since when.
    pub switching: [Option<(bool, Instant)>; 2],
    // Master sound and brightness. Reads and writes run on different workers.
    level_targets: std::collections::HashMap<Slider, (u8, Instant)>,
    /// The same for the system switches, by [`system::Toggle`].
    pub toggling: [Option<(bool, Instant)>; 8],
    pub(crate) last_switch: Option<(usize, bool)>,
    pub join: Option<Join>,
    /// The network being connected or joined: its row says so at once.
    pub pending: Option<String>,
    /// The Wi-Fi page's network tools are unfolded.
    pub tools: bool,
    /// Appearance as a [`glass_sys::quick::APPEARANCE`] index; keyboard light 0..=3 (None:
    /// unknown). Read on each live open, changed here at once when picked.
    pub appearance: usize,
    pub keyboard: Option<u8>,
    pub(crate) key_preview: usize,
    pub(crate) color_status: &'static str,
    color_job: Option<(bool, std::sync::mpsc::Receiver<bool>)>,
    // A system read already in flight can still contain the old settings.
    quick_pending: [Option<Instant>; 2],
    // Each receiver identifies exactly one tap. Dropping it supersedes older replies.
    quick_results: [Option<std::sync::mpsc::Receiver<bool>>; 2],
    previous_theme: usize,
    previous_light: Option<u8>,
    pub(crate) retry_theme: Option<usize>,
    pub(crate) retry_light: Option<u8>,
    armed: Option<(Tool, Instant)>,
    home_scroll: u32,
}
impl State {
    const BUSY: &'static str = "Busy — retry";
    pub fn queue_busy(&self) -> bool {
        self.message == Self::BUSY
    }

    pub fn new(grid: Grid, today: Date) -> Self {
        Self {
            page: Page::Center,
            root: Page::Center,
            grid,
            essentials: false,
            gauge: 0,
            selected_file: None,
            preview_image: None,
            preview_rx: None,
            local_index: 0,
            editing: false,
            picked: None,
            plans: false,
            schedule: Default::default(),
            calendar: Calendar {
                selected: today,
                week: false,
                first: 0,
            },
            today,
            glass: 60,
            system: system::Status::default(),
            system_ready: false,
            focus_mode: String::new(),
            focus_until: 0,
            focus_apps: Default::default(),
            last_focus: "dnd".into(),
            confirm: Power::Restart,
            tray: vec![],
            hidden: vec![],
            scroll: 0,
            max_scroll: 0,
            data: Snapshot::default(),
            menus: vec![],
            path: vec![],
            charge: None,
            charging: false,
            charge_limit: None,
            energy: Arc::default(),
            energy_pending: false,
            song: String::new(),
            playing: false,
            cover: None,
            accent: None,
            eq_running: false,
            ac: false,
            live: false,
            message: "",
            busy: false,
            hover: None,
            focus: None,
            pressed: None,
            switching: [None; 2],
            level_targets: Default::default(),
            toggling: [None; 8],
            last_switch: None,
            join: None,
            pending: None,
            tools: false,
            appearance: 0,
            keyboard: None,
            key_preview: 0,
            color_status: "",
            color_job: None,
            quick_pending: [None; 2],
            quick_results: [None, None],
            previous_theme: 0,
            previous_light: None,
            retry_theme: None,
            retry_light: None,
            armed: None,
            home_scroll: 0,
        }
    }
    pub fn expire_focus(&mut self) -> bool {
        if self.focus_until > 0 && self.focus_until <= crate::focus::now_ticks() {
            self.focus_mode.clear();
            self.focus_until = 0;
            return true;
        }
        false
    }
    fn clear_file(&mut self) {
        self.selected_file = None;
        self.preview_image = None;
        self.preview_rx = None;
    }
    pub fn set_calendar_events(&mut self, items: Vec<glass_sys::agenda::Event>, now: i64) {
        self.schedule.update(items, now, self.calendar.selected);
    }
    pub fn open(&mut self, page: Page) {
        self.schedule.day = None;
        self.clear_file();
        self.root = page;
        self.gauge = 0;
        // A fresh open asks for current system state, including external edits.
        self.last_switch = None;
        self.retry_theme = None;
        self.retry_light = None;
        self.focus_apps.editing = None;
        self.expire_focus();
        self.page = page;
        self.path.clear();
        self.scroll = 0;
        self.home_scroll = 0;
        self.plans = false;
        self.editing = false;
        self.picked = None;
        self.message = "";
        self.hover = None;
        self.focus = None;
        self.pressed = None;
        self.join = None;
        self.tools = false;
        self.armed = None;
        // (Tests never read the owner's files.)
        if self.live && !cfg!(test) {
            self.glass = glass_sys::tint::level();
        }
        self.battery_extras();
    }
    /// True once when a list that was loading has arrived (the caller redraws).
    pub fn energy_arrived(&mut self) -> bool {
        let ready = self
            .energy
            .lock()
            .is_ok_and(|e| !matches!(*e, Energy::Loading));
        let arrived = self.energy_pending && ready;
        self.energy_pending &= !arrived;
        arrived
    }
    /// The Battery page's charge limit and energy list: never blocks, the list arrives later.
    fn battery_extras(&mut self) {
        if !self.live || cfg!(test) || self.page != Page::Battery {
            return;
        }
        use glass_sys::energy;
        self.charge_limit = energy::charge_limit();
        let slot = self.energy.clone();
        let wake = glass_sys::preview::wake();
        // Publish Loading before the reader can finish. Never acquire the slot
        // a second time while a match scrutinee still owns its lock.
        if let Ok(mut state) = self.energy.lock() {
            *state = Energy::Loading;
        }
        self.energy_pending = true;
        if let Some(list) = energy::top(move || {
            fill(&slot, energy::top(|| {}));
            wake();
        }) && let Ok(mut state) = self.energy.lock()
            && matches!(*state, Energy::Loading)
        {
            *state = Energy::Ready(energy_rows(&list));
        }
    }
    /// A typed character (WM_CHAR) on the join page: the field takes it, Backspace removes one,
    /// Enter joins. Returns the action to dispatch; None when the page isn't typing.
    pub fn key(&mut self, c: u16) -> Option<Action> {
        if self.page != Page::Join {
            return None;
        }
        let j = self.join.as_mut().filter(|j| !j.waiting)?;
        match c {
            13 => return Some(Action::Join),
            8 => j.key.pop(),
            _ => j
                .key
                .push(char::from_u32(u32::from(c)).filter(|c| !c.is_control())?),
        }
        j.error = "";
        Some(Action::None)
    }
    pub fn menu(&self) -> &[Menu] {
        let mut level = self.menus.as_slice();
        for &idx in &self.path {
            let Some(entry) = level.get(idx) else {
                return &[];
            };
            level = &entry.children
        }
        level
    }
    pub(crate) fn inline(&self) -> bool {
        self.root == Page::Center
            && self.page != Page::Join
            && self
                .page
                .source()
                .is_some_and(|tile| self.grid.contains(tile))
    }
    pub fn back(&self) -> bool {
        self.root != self.page || !self.path.is_empty() || self.schedule.day.is_some()
    }
    pub fn level(&mut self, level: Level, value: u8) -> Option<Command> {
        let v = value.min(100);
        match level {
            Level::Sound => {
                *self.data.volume.as_mut()? = v;
                Some(Command::Volume(v))
            }
            Level::Display => {
                *self.data.brightness.as_mut()? = v;
                Some(Command::Brightness(v))
            }
            Level::Output(i) => {
                let item = self.data.outputs.get_mut(i)?;
                *item.level.as_mut()? = v;
                Some(Command::OutputVolume(item.id.clone(), v))
            }
            Level::App(i) => {
                let app = self.data.apps.get_mut(i)?;
                app.volume = v;
                Some(Command::AppVolume(app.pid, v))
            }
            Level::Glass => {
                self.glass = v;
                if self.live {
                    crate::live::tint(v)
                }
                None
            }
        }
    }
    pub fn dispatch(&mut self, action: Action, value: u8, submit: impl FnOnce(Command) -> bool) {
        self.message = "";
        self.last_switch = None;
        if let Some(command) = self.act(action, value) {
            if !self.live {
                self.switching = [None; 2];
                self.toggling = [None; 8];
                self.pending = None;
                if let Some(j) = &mut self.join {
                    j.waiting = false
                }
                self.message = "Preview only"
            } else if !submit(command.clone()) {
                self.settle(&command, Err(Failure::Busy));
                self.message = Self::BUSY;
            } else {
                if let Some((i, v)) = slider_level(&command) {
                    self.level_targets
                        .insert(i, (v, Instant::now() + Duration::from_secs(2)));
                }
                self.message = progress(&command)
            }
        }
    }
    /// A dropped command or a display with discrete levels may never echo the
    /// exact target. Request one fresh read, even when no more input arrives.
    pub fn level_refresh(&mut self, now: Instant) -> (bool, Option<Instant>) {
        let count = self.level_targets.len();
        self.level_targets.retain(|_, (_, until)| now < *until);
        (
            count != self.level_targets.len(),
            self.level_targets.values().map(|(_, until)| *until).min(),
        )
    }
    /// Take a full read, keeping radios switched here until Windows has answered.
    pub fn absorb(&mut self, mut data: Snapshot, now: Instant) -> bool {
        for (slot, value) in self
            .switching
            .iter_mut()
            .zip([&mut data.wifi, &mut data.bluetooth])
        {
            match *slot {
                Some((on, since)) if now.duration_since(since) < SWITCHING => *value = Some(on),
                _ => *slot = None,
            }
        }
        // Suppress a stale read queued during the drag. Accept a matching
        // echo immediately, or the actual hardware level after the deadline.
        self.level_targets.retain(|key, &mut (v, until)| {
            if now >= until {
                return false;
            }
            let value = match key {
                Slider::Sound => data.volume.as_mut(),
                Slider::Display => data.brightness.as_mut(),
                Slider::Output(id) => data
                    .outputs
                    .iter_mut()
                    .find(|item| item.id == *id)
                    .and_then(|item| item.level.as_mut()),
                Slider::App(pid) => data
                    .apps
                    .iter_mut()
                    .find(|app| app.pid == *pid)
                    .map(|app| &mut app.volume),
            };
            let Some(value) = value else {
                match key {
                    Slider::Sound => data.volume = Some(v),
                    Slider::Display => data.brightness = Some(v),
                    _ => return false,
                }
                return true;
            };
            if *value == v {
                return false;
            }
            *value = v;
            true
        });
        let changed = self.data != data;
        self.data = data;
        changed
    }
    pub(crate) fn quick_wait(&self, index: usize) -> bool {
        self.quick_results.get(index).is_some_and(Option::is_some)
    }
    pub fn quick_busy(&self) -> bool {
        self.color_busy() || self.quick_results.iter().any(Option::is_some)
    }
    pub(crate) fn color_busy(&self) -> bool {
        self.color_job.is_some()
    }
    // Sending an Aura effect does not light the keyboard. Keep the owner's
    // brightness and point to the existing Low chip instead of changing it.
    pub(crate) fn color_feedback(&self) -> &str {
        match (self.keyboard, self.color_status) {
            (Some(0), "") => "Off · tap Low",
            (Some(0), "Color sent" | "Restore sent") => "Sent · lights off",
            (_, status) => status,
        }
    }
    /// No blocking or full system refresh while waiting for a specific tap.
    pub fn poll_quick(&mut self, now: Instant) -> bool {
        let mut changed = false;
        if let Some(rx) = &self.preview_rx {
            match rx.try_recv() {
                Err(std::sync::mpsc::TryRecvError::Empty) => {}
                result => {
                    self.preview_rx = None;
                    self.preview_image = result.ok().flatten();
                    changed = true;
                }
            }
        }
        if let Some((restore, rx)) = &self.color_job {
            match rx.try_recv() {
                Err(std::sync::mpsc::TryRecvError::Empty) => {}
                result => {
                    self.color_status = match (result, *restore) {
                        (Ok(true), true) => "Restore sent",
                        (Ok(true), false) => "Color sent",
                        _ => "Failed · check Aura",
                    };
                    self.color_job = None;
                    changed = true;
                }
            }
        }
        for (i, result) in self.quick_results.iter_mut().enumerate() {
            let Some(rx) = result else { continue };
            match rx.try_recv() {
                Ok(true) => self.quick_pending[i] = Some(now),
                Err(std::sync::mpsc::TryRecvError::Empty)
                    if self.quick_pending[i].is_some_and(|at| {
                        now.saturating_duration_since(at) < Duration::from_secs(6)
                    }) =>
                {
                    continue;
                }
                _ => {
                    self.quick_pending[i] = None;
                    if i == 0 {
                        self.retry_theme = Some(self.appearance);
                        self.appearance = self.previous_theme;
                        self.message = "Theme not confirmed. Tap again to retry.";
                    } else {
                        self.retry_light = self.keyboard;
                        self.keyboard = self.previous_light;
                        self.message = "Keyboard not confirmed. Tap again to retry.";
                    }
                }
            }
            *result = None;
            changed = true;
        }
        changed
    }
    /// Take a system read, keeping switches flipped here until Windows has answered.
    pub fn absorb_system(&mut self, mut status: system::Status, now: Instant) -> bool {
        for (slot, value) in self.toggling.iter_mut().zip(status.toggles.iter_mut()) {
            match *slot {
                Some((on, since)) if now.duration_since(since) < SWITCHING => *value = Some(on),
                _ => *slot = None,
            }
        }
        let quick_changed = self.poll_quick(now);
        // A saved preference alone is not confirmation that Windows applied it.
        if self.retry_theme.is_some() {
            status.appearance = self.previous_theme;
        }
        if self.retry_light.is_some() {
            status.keyboard = self.previous_light;
        }
        let [appearance, keyboard] = &mut self.quick_pending;
        let pending = |since: &mut Option<Instant>, confirmed: bool| {
            if confirmed
                || since
                    .is_some_and(|at| now.saturating_duration_since(at) >= Duration::from_secs(2))
            {
                *since = None;
            }
            since.is_some()
        };
        if self.quick_results[0].is_some()
            || pending(appearance, status.appearance == self.appearance)
        {
            status.appearance = self.appearance;
        }
        if self.quick_results[1].is_some() || pending(keyboard, status.keyboard == self.keyboard) {
            status.keyboard = self.keyboard;
        }
        // The bar owns the keep-awake timer, including automatic expiry.
        status.awake_mode = self.system.awake_mode;
        let changed = quick_changed
            || !self.system_ready
            || !status.device.is_empty()
            || status.toggles != self.system.toggles
            || status.staged != self.system.staged
            || status.picker != self.system.picker
            || status.appearance != self.appearance
            || status.keyboard != self.keyboard;
        self.appearance = status.appearance;
        self.keyboard = status.keyboard;
        // A partial read keeps the logo menu's parts from the last full one.
        if status.device.is_empty() {
            let old = std::mem::take(&mut self.system);
            status.device = old.device;
            status.line = old.line;
            status.meters = old.meters;
            status.recent = old.recent;
            status.unsaved = old.unsaved;
        }
        self.system = status;
        self.system_ready = true;
        changed
    }
    /// A command's result: a failed switch flips back at once, and the header says what happened.
    pub fn settle(&mut self, command: &Command, result: Result<(), Failure>) {
        if let Some((i, v)) = slider_level(command) {
            if self
                .level_targets
                .get(&i)
                .is_some_and(|(target, _)| *target != v)
            {
                return;
            }
            if result.is_err() {
                self.level_targets.remove(&i);
            } else if let Some((_, until)) = self.level_targets.get_mut(&i) {
                *until = Instant::now() + Duration::from_millis(400);
            }
        }
        if let Command::AppMute(pid, on) = command
            && result.is_err()
        {
            for app in &mut self.data.apps {
                if app.pid == *pid && app.muted == *on {
                    app.muted = !on;
                }
            }
        }
        let radio = match command {
            Command::Wifi(on) => Some((0, *on)),
            Command::Bluetooth(on) => Some((1, *on)),
            _ => None,
        };
        if let Command::Toggle(t, on) = command {
            if self.toggling[*t as usize].is_some_and(|(target, _)| target != *on) {
                return;
            }
            self.last_switch = Some((2 + *t as usize, result.is_ok()));
            self.toggling[*t as usize] = None;
            if result.is_err() {
                self.system.toggles[*t as usize] = Some(!on);
            }
        }
        if let Some((i, on)) = radio {
            if self.switching[i].is_some_and(|(target, _)| target != on) {
                return;
            }
            self.last_switch = Some((i, result.is_ok()));
            self.switching[i] = None;
            if result.is_err() {
                *[&mut self.data.wifi, &mut self.data.bluetooth][i] = Some(!on);
            }
        }
        self.message = match result {
            Ok(()) => done(command),
            Err(e) => failure(command, e),
        };
        match (command, result) {
            (Command::JoinWifi(..) | Command::ConnectWifi(_), _) => self.pending = None,
            _ => return,
        }
        match (command, result) {
            (Command::JoinWifi(..), Ok(())) => {
                self.join = None;
                if self.page == Page::Join {
                    self.page = Page::Wifi
                }
            }
            (Command::JoinWifi(ssid, _), Err(_)) => {
                if let Some(j) = self.join.as_mut().filter(|j| &j.ssid == ssid) {
                    j.waiting = false;
                    j.error = self.message
                }
            }
            // A saved network's password changed: ask for the new one (V1).
            (Command::ConnectWifi(profile), Err(Failure::Refused)) => {
                if let Some(n) = self.data.networks.iter().find(|n| &n.id == profile) {
                    self.join = Some(Join {
                        ssid: n.name.clone(),
                        security: n.security,
                        key: Secret::new(),
                        show: false,
                        waiting: false,
                        error: self.message,
                    });
                    self.page = Page::Join;
                    self.scroll = 0;
                }
            }
            _ => {}
        }
    }
    fn act(&mut self, action: Action, value: u8) -> Option<Command> {
        use Action::*;
        let d = &mut self.data;
        match action {
            Gauge(i) => {
                if self.page == Page::Logo && !self.essentials && i < self.system.meters.len() {
                    self.gauge = i;
                }
            }
            Essentials => {
                self.essentials = !self.essentials;
                self.scroll = 0;
            }
            FileOptions(i) => {
                let file = self.system.recent.get(i)?.clone();
                self.home_scroll = self.scroll;
                self.scroll = 0;
                self.page = Page::Recent;
                self.clear_file();
                if self.live {
                    let path = std::path::PathBuf::from(&file.path);
                    let (tx, rx) = std::sync::mpsc::channel();
                    self.preview_rx = Some(rx);
                    let _ = std::thread::Builder::new()
                        .name("recent-preview".into())
                        .spawn(move || {
                            let Ok(_worker) = glass_sys::status::Worker::new() else {
                                return;
                            };
                            let _ = tx.send(glass_sys::pilot_data::file_preview(&path, 256).ok());
                        });
                }
                self.selected_file = Some(file);
            }
            Open(page) => {
                self.focus_apps.editing = Option::None;
                if self.page == self.root {
                    self.home_scroll = self.scroll;
                }
                let folded = self.inline() && page == self.page;
                self.page = if folded { self.root } else { page };
                self.scroll = if folded {
                    self.home_scroll
                } else if self.inline() {
                    self.scroll
                } else {
                    0
                };
                self.plans = false;
                self.battery_extras()
            }
            Back if self.schedule.day.is_some() => {
                self.schedule.day = Option::None;
                self.scroll = 0;
            }
            Back if self.page == Page::Join => {
                self.join = Option::None;
                self.page = Page::Wifi;
                self.scroll = self.home_scroll
            }
            Back => {
                self.clear_file();
                if self.path.pop().is_none() {
                    self.page = self.root;
                    self.scroll = self.home_scroll
                } else {
                    self.scroll = 0
                }
            }
            NextTile => self.local_index += 1,
            Edit => {
                self.editing = !self.editing;
                self.picked = std::option::Option::None;
                self.scroll = 0
            }
            Pick(tile) => self.picked = Some(tile),
            Change(tile, edit) => {
                self.grid.edit(tile, edit);
                self.picked = std::option::Option::None;
                self.scroll = 0
            }
            Wifi | Bluetooth => {
                let i = usize::from(matches!(action, Bluetooth));
                let on = flip([&mut d.wifi, &mut d.bluetooth][i])?;
                self.switching[i] = Some((on, Instant::now()));
                return Some(if i == 0 {
                    Command::Wifi(on)
                } else {
                    Command::Bluetooth(on)
                });
            }
            AppMute(index) => {
                let app = d.apps.get_mut(index)?;
                app.muted = !app.muted;
                return Some(Command::AppMute(app.pid, app.muted));
            }
            KeyPreview(index) => {
                if !self.color_busy() && index < crate::render::KEY_COLORS.len() {
                    self.key_preview = index;
                    self.color_status = "";
                }
            }
            KeyColor(restore) => {
                if !self.live {
                    self.color_status = "Preview only";
                } else if !self.color_busy() {
                    let rgb = crate::render::KEY_COLORS[self.key_preview].0;
                    self.color_status = "Sending…";
                    self.color_job = Some((restore, crate::live::color((!restore).then_some(rgb))));
                }
            }
            KeySettings if !self.live => self.message = "Preview only",
            KeySettings => {
                let icon = tray::icons().into_iter().find(|a| {
                    std::path::Path::new(&a.exe)
                        .file_name()
                        .is_some_and(|n| n.eq_ignore_ascii_case("GHelper.exe"))
                });
                if let Some(icon) = icon {
                    return Some(Command::Tray(icon.key, false));
                }
                self.message = "Open G-Helper to apply colors";
            }
            Mute => return flip(&mut d.muted).map(Command::Mute),
            Mic => return flip(&mut d.mic_muted).map(Command::MicMute),
            Studio(i) => return flip(d.studio.get_mut(i)?).map(|v| Command::Studio(i as u8, v)),
            Level(l) => return self.level(l, value),
            Plans => self.plans = !self.plans,
            Plan(i) => {
                let plan = d.plans.get(i)?;
                if plan.active {
                    return Option::None;
                }
                let id = plan.id;
                for p in &mut d.plans {
                    p.active = p.id == id
                }
                return Some(Command::PowerPlan(id));
            }
            Network(i) => {
                let item = d.networks.get(i)?;
                if item.connected {
                    return Some(Command::DisconnectWifi);
                }
                if self.pending.is_some() {
                    return Option::None;
                }
                self.pending = Some(item.name.clone());
                if !item.id.is_empty() {
                    return Some(Command::ConnectWifi(item.id.clone()));
                }
                // Open networks join at once; a new secured one asks for its password first.
                if matches!(item.security, "Open" | "Enhanced Open") {
                    return Some(Command::JoinWifi(item.name.clone(), Secret::new()));
                }
                self.pending = Option::None;
                self.join = Some(self::Join {
                    ssid: item.name.clone(),
                    security: item.security,
                    key: Secret::new(),
                    show: false,
                    waiting: false,
                    error: "",
                });
                self.home_scroll = self.scroll;
                self.page = Page::Join;
                self.scroll = 0
            }
            Join => {
                let j = self.join.as_mut()?;
                if j.waiting || j.key.is_empty() {
                    return Option::None;
                }
                if !glass_sys::controls::key_fits(j.security, j.key.reveal()) {
                    j.error = if j.security == "WEP" {
                        "WEP keys are 5 or 13 characters"
                    } else {
                        "Wi-Fi passwords are 8 to 63 characters"
                    };
                    return Option::None;
                }
                j.waiting = true;
                j.error = "";
                self.pending = Some(j.ssid.clone());
                return Some(Command::JoinWifi(j.ssid.clone(), j.key.clone()));
            }
            Reveal => {
                if let Some(j) = &mut self.join {
                    j.show = !j.show
                }
            }
            Tools => self.tools = !self.tools,
            Tool(t) => {
                let now = Instant::now();
                let asks = matches!(t, self::Tool::RenewIp | self::Tool::ResetWinsock);
                let armed = self
                    .armed
                    .take()
                    .is_some_and(|(a, at)| a == t && now.duration_since(at) < CONFIRM);
                if asks && !armed {
                    self.armed = Some((t, now));
                    self.message = "Click again to confirm";
                    return Option::None;
                }
                return Some(Command::NetTool(t));
            }
            Device(i) => {
                let item = d.devices.get(i)?;
                let id = item.id.clone();
                return Some(if item.connected {
                    Command::DisconnectDevice(id)
                } else if item.paired {
                    Command::ConnectDevice(id)
                } else {
                    Command::PairDevice(id)
                });
            }
            Scan => self.busy = true,
            Media(i) => {
                return [Transport::Previous, Transport::Toggle, Transport::Next]
                    .get(i)
                    .copied()
                    .map(Command::Media);
            }
            Toggle(t) => {
                let i = t as usize;
                let on = flip(&mut self.system.toggles[i])?;
                self.toggling[i] = Some((on, Instant::now()));
                return Some(Command::Toggle(t, on));
            }
            FocusTimer(choice) => {
                if self.focus_mode.is_empty() {
                    self.focus_mode = "dnd".into();
                }
                self.focus_until =
                    crate::focus::until(crate::focus::now_ticks(), choice, self.focus_until);
            }
            FocusApps(mode) => self.focus_apps.open(mode, self.live),
            FocusAllow(i) => self.focus_apps.toggle(i),
            FocusMore(next) => {
                let a = &mut self.focus_apps;
                if next && a.offset + crate::focus::PAGE < a.names.len() {
                    a.offset += crate::focus::PAGE
                } else if !next {
                    a.offset = a.offset.saturating_sub(crate::focus::PAGE)
                }
            }
            FocusMode(i) => {
                let key = FOCUS_MODES.get(i)?.0;
                self.focus_until = 0;
                self.focus_mode = if self.focus_mode == key {
                    String::new()
                } else {
                    self.last_focus = key.into();
                    key.into()
                };
            }
            Confirm(p) => {
                self.confirm = p.with_update(self.system.staged);
                self.home_scroll = self.scroll;
                self.page = Page::Confirm;
                self.scroll = 0;
            }
            Power(p) => return Some(Command::Power(p)),
            Appearance(_)
            | Keyboard(_)
            | KeepAwake(_)
            | Launch(self::Launch::Shot(_) | self::Launch::Cast(_))
                if !self.live =>
            {
                self.message = "Preview only"
            }
            Appearance(i) => {
                if self.quick_results[0].is_none() {
                    self.previous_theme = self.appearance;
                }
                self.retry_theme = Option::None;
                self.quick_pending[0] = Some(Instant::now());
                self.appearance = i.min(2);
                self.quick_results[0] = Some(crate::live::appearance(i));
            }
            KeepAwake(i) => self.system.awake_mode = i.min(3),
            Keyboard(level) => {
                if self.quick_results[1].is_none() {
                    self.previous_light = self.keyboard;
                }
                self.retry_light = Option::None;
                self.quick_pending[1] = Some(Instant::now());
                self.keyboard = Some(level.min(3));
                self.quick_results[1] = Some(crate::live::keyboard(level, self.ac));
            }
            Launch(self::Launch::Shot(shot)) => {
                crate::live::after_close(move || glass_sys::quick::screenshot(shot))
            }
            Launch(self::Launch::Cast(project)) => {
                crate::live::after_close(move || glass_sys::quick::cast(project))
            }
            Launch(self::Launch::Picker) => {
                return Some(Command::Tray(self.system.picker.clone()?, false));
            }
            Launch(l) => {
                return Some(Command::Open(match l {
                    self::Launch::Settings(page) => match page {
                        Page::Wifi => self::Open::WifiSettings,
                        Page::Bluetooth => self::Open::BluetoothSettings,
                        Page::Battery | Page::Power => self::Open::BatterySettings,
                        Page::Display => self::Open::DisplaySettings,
                        Page::Sound => self::Open::SoundSettings,
                        Page::Studio => self::Open::CameraSettings,
                        Page::Focus => self::Open::FocusSettings,
                        _ => self::Open::Settings,
                    },
                    self::Launch::Storage => self::Open::Storage,
                    self::Launch::CopyPath => {
                        self::Open::CopyPath(self.selected_file.as_ref()?.path.clone())
                    }
                    self::Launch::RevealFile => {
                        self::Open::RevealFile(self.selected_file.as_ref()?.path.clone())
                    }
                    self::Launch::SelectedFile => {
                        self::Open::File(self.selected_file.as_ref()?.path.clone())
                    }
                    self::Launch::Store => self::Open::Store,
                    self::Launch::Updates => self::Open::Updates,
                    self::Launch::Tasks => self::Open::Tasks,
                    self::Launch::About => self::Open::About,
                    self::Launch::Glass => self::Open::GlassSettings,
                    self::Launch::ForceQuit => self::Open::ForceQuit,
                    self::Launch::Recent(i) => {
                        self::Open::File(self.system.recent.get(i)?.path.clone())
                    }
                    self::Launch::Shot(_) | self::Launch::Cast(_) | self::Launch::Picker => {
                        return Option::None;
                    }
                }));
            }
            TrayIcon(i, right) => return Some(Command::Tray(self.tray.get(i)?.key.clone(), right)),
            AppMenu(i) => {
                let item = self.menu().get(i)?;
                if item.enabled && !item.children.is_empty() {
                    self.path.push(i);
                    self.scroll = 0
                } else {
                    self.message = "Read only"
                }
            }
            Week => self.calendar.week = !self.calendar.week,
            Today => {
                self.calendar.selected = self.today;
                if self.schedule.day.is_some() {
                    self.schedule.select(self.today);
                    self.scroll = 0;
                }
            }
            Date(d) => {
                self.calendar.selected = d;
                self.schedule.select(d);
                self.scroll = 0;
            }
            Advance(fwd) if self.schedule.day.is_some() => {
                self.calendar.selected = self.calendar.selected.add_days(if fwd { 1 } else { -1 });
                self.schedule.select(self.calendar.selected);
                self.scroll = 0;
            }
            Advance(fwd) => self.calendar.advance(fwd),
            Scroll(fwd) => {
                self.scroll = if fwd {
                    (self.scroll + 1).min(self.max_scroll)
                } else {
                    self.scroll.saturating_sub(1)
                }
            }
            Close | None => {}
        }
        std::option::Option::None
    }
}
#[derive(PartialEq, Eq, Hash)]
enum Slider {
    Sound,
    Display,
    Output(String),
    App(u32),
}
fn slider_level(command: &Command) -> Option<(Slider, u8)> {
    match command {
        Command::Volume(v) => Some((Slider::Sound, *v)),
        Command::Brightness(v) => Some((Slider::Display, *v)),
        Command::OutputVolume(id, v) => Some((Slider::Output(id.clone()), *v)),
        Command::AppVolume(pid, v) => Some((Slider::App(*pid), *v)),
        _ => None,
    }
}
#[test]
fn mixer_reconciles_by_identity_after_reorder() {
    use glass_sys::panel_data::{App, Item};
    let mut s = State::new(Grid::parse(""), Date::new(2026, 12, 1));
    s.live = true;
    s.data.apps = vec![
        App {
            pid: 4,
            ..Default::default()
        },
        App {
            pid: 5,
            ..Default::default()
        },
    ];
    s.data.outputs = vec![
        Item {
            id: "a".into(),
            level: Some(1),
            ..Default::default()
        },
        Item {
            id: "b".into(),
            level: Some(2),
            ..Default::default()
        },
    ];
    let mut stale = s.data.clone();
    stale.apps.reverse();
    stale.outputs.reverse();
    s.dispatch(Action::Level(Level::App(0)), 73, |_| true);
    s.dispatch(Action::Level(Level::Output(0)), 22, |_| true);
    let now = Instant::now();
    s.absorb(stale.clone(), now);
    assert_eq!((s.data.apps[0].volume, s.data.apps[1].volume), (0, 73));
    assert_eq!(
        (s.data.outputs[0].level, s.data.outputs[1].level),
        (Some(2), Some(22))
    );
    s.settle(&Command::AppVolume(4, 73), Err(Failure::Busy));
    s.absorb(stale.clone(), now);
    assert_eq!(s.data.apps[1].volume, 0);
    assert!(s.level_refresh(now + Duration::from_secs(3)).0);
    s.absorb(stale, now + Duration::from_secs(3));
    assert_eq!(s.data.outputs[1].level, Some(1));
}
#[test]
fn stale_reads_and_earlier_failures_do_not_pull_back_sliders() {
    let mut s = State::new(Grid::parse(""), Date::new(2026, 12, 1));
    s.live = true;
    s.data.volume = Some(10);
    s.data.brightness = Some(70);
    let stale = s.data.clone();
    for (level, v) in [(Level::Sound, 25), (Level::Sound, 80), (Level::Display, 0)] {
        s.dispatch(Action::Level(level), v, |_| true);
    }
    s.settle(&Command::Volume(25), Err(Failure::Busy));
    s.settle(&Command::Brightness(0), Ok(()));
    let now = Instant::now();
    s.absorb(stale.clone(), now);
    assert_eq!((s.data.volume, s.data.brightness), (Some(80), Some(0)));
    let mut echo = stale.clone();
    echo.volume = Some(80);
    s.absorb(echo, now);
    s.absorb(stale.clone(), now);
    assert_eq!(s.data.volume, Some(10));
    assert_eq!(s.level_refresh(now + Duration::from_secs(3)), (true, None));
    s.absorb(stale.clone(), now);
    assert_eq!(s.data.brightness, Some(70));
    s.dispatch(Action::Level(Level::Display), 100, |_| true);
    s.settle(&Command::Brightness(100), Err(Failure::Busy));
    s.absorb(stale, now);
    assert_eq!(s.data.brightness, Some(70));
}

fn flip(v: &mut Option<bool>) -> Option<bool> {
    *v = Some(!(*v)?);
    *v
}
fn progress(command: &Command) -> &'static str {
    use Command::*;
    match command {
        Wifi(true) | Bluetooth(true) => "Turning on…",
        Wifi(false) | Bluetooth(false) => "Turning off…",
        ConnectWifi(_) | JoinWifi(..) | ConnectDevice(_) => "Connecting…",
        NetTool(_) => "Working…",
        DisconnectWifi | DisconnectDevice(_) => "Disconnecting…",
        PairDevice(_) => "Pairing…",
        Toggle(_, true) => "Turning on…",
        Toggle(_, false) => "Turning off…",
        Power(p) => match p {
            self::Power::Restart | self::Power::UpdateRestart => "Restarting…",
            self::Power::ShutDown | self::Power::UpdateShutDown => "Shutting down…",
            self::Power::LogOut => "Logging out…",
            self::Power::Sleep => "Going to sleep…",
            self::Power::Lock => "Locking…",
        },
        Open(_) | Tray(..) => "Opening…",
        PowerPlan(_) => "Switching mode…",
        _ => "Applying…",
    }
}
/// What a command that worked says (V1 tool results).
fn done(command: &Command) -> &'static str {
    match command {
        Command::ConnectWifi(_) | Command::JoinWifi(..) => "Connected",
        Command::NetTool(t) => match t {
            Tool::FlushDns => "DNS cache flushed",
            Tool::RenewIp => "IP address renewed",
            Tool::ResetWinsock => "Restart to finish",
            Tool::CopyIp => "IP address copied",
            Tool::SpeedTest | Tool::Settings => "Opened",
        },
        _ => "Applied",
    }
}
fn failure(command: &Command, e: Failure) -> &'static str {
    use {Command::*, Failure::*};
    match (command, e) {
        (_, Busy) => "Not while a game is running",
        (JoinWifi(..) | ConnectWifi(_), Refused) => "Wrong password. Check it and try again.",
        (JoinWifi(..), Unavailable) => "Needs a sign-in: use Wi-Fi Settings",
        (JoinWifi(..), TimedOut) => "No answer: move closer and try again",
        (JoinWifi(..), _) => "Couldn't join: try Wi-Fi Settings",
        (NetTool(self::Tool::RenewIp | self::Tool::CopyIp), Unavailable) => "No Wi-Fi connection",
        (NetTool(_), _) => "Didn't finish (cancelled?)",
        (Wifi(_), TimedOut) => "Wi-Fi didn't answer in time",
        (Wifi(_), _) => "Couldn't switch Wi-Fi",
        (Bluetooth(_), TimedOut) => "Bluetooth didn't answer in time",
        (Bluetooth(_), _) => "Couldn't switch Bluetooth",
        (ConnectWifi(_), TimedOut) => "Network didn't answer in time",
        (ConnectWifi(_), _) => "Couldn't connect to the network",
        // Only audio devices connect from here (V1 L80); a keyboard, pad or LE device does it itself.
        (ConnectDevice(_), Unavailable) => "Connect it from the device itself",
        (ConnectDevice(_), TimedOut) => "No answer: is it on and nearby?",
        (DisconnectDevice(_), Unavailable) => "Disconnect it in Windows Settings",
        (DisconnectDevice(_) | DisconnectWifi, _) => "Couldn't disconnect",
        (PairDevice(_), Unavailable) => "Pair it in Windows Settings",
        (PairDevice(_), TimedOut) => "Pairing timed out",
        (PairDevice(_), _) => "Couldn't pair: is it in pairing mode?",
        (ConnectDevice(_), _) => "Couldn't connect",
        (Toggle(system::Toggle::Camera, _), Unavailable) => "Camera access needs admin rights",
        (Toggle(system::Toggle::Captions, _), TimedOut) => "Live Captions didn't answer",
        (Toggle(system::Toggle::Hotspot, _), _) => "Couldn't switch Mobile hotspot",
        (Toggle(system::Toggle::Airplane, _), _) => "Couldn't switch Airplane mode",
        (Toggle(system::Toggle::Saver, _), _) => "Couldn't switch Battery saver",
        (Toggle(..), _) => "Windows didn't take the change",
        (Power(_), _) => "Windows refused: try again",
        (Open(_), _) => "Couldn't open it",
        // glass-sys: Unavailable = G-Helper not running or its mode list changed; Failed =
        // ModePicker failed or G-Helper hadn't shown the new mode within its 2 s wait.
        (PowerPlan(_), Unavailable) => "Open G-Helper to switch modes",
        (PowerPlan(_), _) => "G-Helper is still switching",
        (Tray(..), _) => "That app didn't answer",
        _ => "Unavailable",
    }
}

#[test]
fn preview_blocks_dispatch_and_restores_own_tile() {
    let mut s = State::new(Grid::parse("sound:w"), Date::new(2026, 12, 1));
    s.data.volume = Some(44);
    s.data.wifi = Some(false);
    s.scroll = 3;
    for action in [
        Action::Open(Page::Sound),
        Action::Level(Level::Sound),
        Action::Wifi,
        Action::Media(1),
        Action::Back,
    ] {
        s.dispatch(action, 99, |_| panic!("write in preview"))
    }
    assert_eq!(s.data.volume, Some(99));
    assert_eq!(s.scroll, 3);
    s.live = true;
    let mut commands = Vec::new();
    s.dispatch(Action::Level(Level::Sound), 18, |c| {
        commands.push(c);
        true
    });
    assert!(commands == [Command::Volume(18)]);
}

#[test]
fn radio_switch_is_optimistic_and_reverts_on_failure() {
    let mut s = State::new(Grid::parse(""), Date::new(2026, 12, 1));
    s.live = true;
    s.data.wifi = Some(false);
    s.data.bluetooth = Some(true);
    let mut sent = vec![];
    s.dispatch(Action::Wifi, 0, |c| {
        sent.push(c);
        true
    });
    assert!(sent == [Command::Wifi(true)]);
    assert_eq!((s.data.wifi, s.message), (Some(true), "Turning on…"));
    // A full read taken before Windows answered still shows the switch where it was put.
    let now = Instant::now();
    let stale = Snapshot {
        wifi: Some(false),
        bluetooth: Some(true),
        ..Default::default()
    };
    s.absorb(stale.clone(), now);
    assert_eq!(s.data.wifi, Some(true));
    // Failure: back to off at once, with a reason.
    s.settle(&Command::Wifi(true), Err(Failure::TimedOut));
    assert_eq!(s.data.wifi, Some(false));
    assert_eq!(s.message, "Wi-Fi didn't answer in time");
    assert!(s.switching[0].is_none());
    // Success: the next read is believed.
    s.dispatch(Action::Bluetooth, 0, |_| true);
    assert_eq!(s.data.bluetooth, Some(false));
    s.settle(&Command::Bluetooth(false), Ok(()));
    s.absorb(stale.clone(), now);
    assert_eq!(s.data.bluetooth, Some(true));
    // An answer that never came stops holding the switch.
    s.dispatch(Action::Wifi, 0, |_| true);
    s.absorb(stale.clone(), Instant::now() + SWITCHING);
    assert_eq!(s.data.wifi, Some(false));
    // A full queue: nothing was sent, so nothing is held.
    assert!(!s.queue_busy());
    s.dispatch(Action::Wifi, 0, |_| false);
    assert!(s.queue_busy());
    assert_eq!((s.data.wifi, s.message), (Some(false), "Busy — retry"));
}
#[test]
fn device_rows_pick_connect_disconnect_or_pair() {
    use glass_sys::panel_data::Item;
    let mut s = State::new(Grid::parse(""), Date::new(2026, 12, 1));
    s.live = true;
    let row = |id: &str, connected, paired| Item {
        id: id.into(),
        name: id.into(),
        connected,
        paired,
        level: None,
        ..Default::default()
    };
    s.data.devices = vec![
        row("a", true, true),
        row("b", false, true),
        row("c", false, false),
    ];
    let mut sent = vec![];
    for i in 0..4 {
        s.dispatch(Action::Device(i), 0, |c| {
            sent.push(c);
            true
        });
    }
    assert!(
        sent == [
            Command::DisconnectDevice("a".into()),
            Command::ConnectDevice("b".into()),
            Command::PairDevice("c".into()),
        ]
    );
    assert_eq!(s.message, "");
    s.settle(
        &Command::ConnectDevice("b".into()),
        Err(Failure::Unavailable),
    );
    assert_eq!(s.message, "Connect it from the device itself");
}

#[test]
fn system_switches_confirm_and_launch() {
    use glass_sys::controls::{Open, Power, Toggle};
    let mut s = State::new(Grid::parse(""), Date::new(2026, 12, 1));
    s.live = true;
    let mut sent = vec![];
    // No reading yet: nothing to flip.
    s.dispatch(Action::Toggle(Toggle::Hotspot), 0, |c| {
        sent.push(c);
        true
    });
    assert!(sent.is_empty());
    let mut read = system::Status::default();
    read.toggles[Toggle::Hotspot as usize] = Some(false);
    s.absorb_system(read.clone(), Instant::now());
    s.dispatch(Action::Toggle(Toggle::Hotspot), 0, |c| {
        sent.push(c);
        true
    });
    assert!(sent == [Command::Toggle(Toggle::Hotspot, true)]);
    // A read that lands before Windows answers keeps the flip; a refusal puts it back.
    s.absorb_system(read, Instant::now());
    assert_eq!(s.system.get(Toggle::Hotspot), Some(true));
    s.settle(&sent[0], Err(Failure::Unavailable));
    assert_eq!(s.system.get(Toggle::Hotspot), Some(false));
    assert_eq!(s.message, "Couldn't switch Mobile hotspot");
    // Restart asks first, and with an update staged becomes "Update and restart".
    s.system.staged = true;
    sent.clear();
    s.dispatch(Action::Confirm(Power::Restart), 0, |c| {
        sent.push(c);
        true
    });
    assert!(sent.is_empty() && s.page == Page::Confirm && s.confirm == Power::UpdateRestart);
    s.dispatch(Action::Power(s.confirm), 0, |c| {
        sent.push(c);
        true
    });
    s.system.recent = vec![system::Recent {
        when: String::new(),
        name: "a".into(),
        path: "C:\\a.txt".into(),
        icon: None,
    }];
    s.dispatch(Action::Launch(Launch::Recent(0)), 0, |c| {
        sent.push(c);
        true
    });
    s.dispatch(Action::Launch(Launch::Recent(5)), 0, |_| {
        panic!("no such item")
    });
    assert!(
        sent == [
            Command::Power(Power::UpdateRestart),
            Command::Open(Open::File("C:\\a.txt".into()))
        ]
    );
    // Focus is Glass's own setting: no command, a second tap turns it off.
    s.dispatch(Action::FocusMode(1), 0, |_| panic!("focus is local"));
    assert_eq!(s.focus_mode, "work");
    s.dispatch(Action::FocusMode(1), 0, |_| panic!("focus is local"));
    assert!(s.focus_mode.is_empty());
}
#[cfg(test)]
fn wifi_rows(s: &mut State) {
    use glass_sys::panel_data::Item;
    let row = |id: &str, name: &str, security| Item {
        id: id.into(),
        name: name.into(),
        security,
        ..Default::default()
    };
    s.data.networks = vec![
        row("Saved", "Saved", "WPA2-Personal"),
        row("", "Lobby", "Open"),
        row("", "Loft", "WPA2-Personal"),
    ];
}
#[test]
fn join_asks_for_a_password_and_keeps_it_out_of_the_way() {
    let mut s = State::new(Grid::parse(""), Date::new(2026, 12, 1));
    s.live = true;
    s.open(Page::Wifi);
    wifi_rows(&mut s);
    let mut sent = vec![];
    // Saved: connect; the row says so at once and a second click waits for the answer.
    s.dispatch(Action::Network(0), 0, |c| {
        sent.push(c);
        true
    });
    assert!(sent == [Command::ConnectWifi("Saved".into())]);
    assert_eq!(
        (s.message, s.pending.as_deref()),
        ("Connecting…", Some("Saved"))
    );
    s.dispatch(Action::Network(1), 0, |_| panic!("one join at a time"));
    s.settle(&sent[0], Ok(()));
    assert_eq!((s.message, s.pending.as_deref()), ("Connected", None));
    // Open: joins at once with no key.
    sent.clear();
    s.dispatch(Action::Network(1), 0, |c| {
        sent.push(c);
        true
    });
    assert!(sent == [Command::JoinWifi("Lobby".into(), Secret::new())]);
    s.settle(&sent[0], Err(Failure::TimedOut));
    assert_eq!(s.message, "No answer: move closer and try again");
    // Secured and new: the join page, nothing sent yet.
    s.dispatch(Action::Network(2), 0, |_| panic!("asks first"));
    assert!(s.page == Page::Join && s.pending.is_none());
    assert_eq!(s.join.as_ref().map(|j| j.security), Some("WPA2-Personal"));
    // Typing: characters, Backspace, controls ignored; Enter joins.
    for c in "pass1234x".encode_utf16().chain([8, 27, 9]) {
        if let Some(a) = s.key(c) {
            s.dispatch(a, 0, |_| panic!("typing sends nothing"))
        }
    }
    assert_eq!(s.join.as_ref().map(|j| j.key.reveal()), Some("pass1234"));
    s.dispatch(Action::Reveal, 0, |_| panic!("local"));
    assert!(s.join.as_ref().is_some_and(|j| j.show));
    let enter = s.key(13).expect("enter joins");
    sent.clear();
    s.dispatch(enter, 0, |c| {
        sent.push(c);
        true
    });
    let mut key = Secret::new();
    "pass1234".chars().for_each(|c| key.push(c));
    assert!(sent == [Command::JoinWifi("Loft".into(), key)]);
    assert!(s.join.as_ref().is_some_and(|j| j.waiting) && s.key(65).is_none());
    // Wrong password: stays on the page with what was typed and says why.
    s.settle(&sent[0], Err(Failure::Refused));
    let j = s.join.as_ref().expect("still asking");
    assert_eq!(
        (j.waiting, j.error),
        (false, "Wrong password. Check it and try again.")
    );
    assert_eq!(j.key.reveal(), "pass1234");
    // Too short: refused here, nothing sent.
    for _ in 0..5 {
        s.key(8);
    }
    s.dispatch(Action::Join, 0, |_| panic!("too short"));
    assert_eq!(
        s.join.as_ref().map(|j| j.error),
        Some("Wi-Fi passwords are 8 to 63 characters")
    );
    // Cancel: back to the list, the key gone.
    s.dispatch(Action::Back, 0, |_| panic!("local"));
    assert!(s.page == Page::Wifi && s.join.is_none());
    // Success: back on the list.
    s.dispatch(Action::Network(2), 0, |_| panic!("asks first"));
    "12345678".encode_utf16().for_each(|c| {
        s.key(c);
    });
    s.dispatch(Action::Join, 0, |_| true);
    s.settle(&Command::JoinWifi("Loft".into(), Secret::new()), Ok(()));
    assert!(s.page == Page::Wifi && s.join.is_none() && s.message == "Connected");
    // A saved network's password changed: its join page opens.
    s.settle(&Command::ConnectWifi("Saved".into()), Err(Failure::Refused));
    assert!(s.page == Page::Join && s.join.as_ref().is_some_and(|j| j.ssid == "Saved"));
    // Preview: nothing sent, nothing left waiting.
    s.live = false;
    "abcdefgh".encode_utf16().for_each(|c| {
        s.key(c);
    });
    s.dispatch(Action::Join, 0, |_| panic!("preview"));
    assert!(s.join.as_ref().is_some_and(|j| !j.waiting) && s.pending.is_none());
}
#[test]
fn studio_routes_every_camera_effect_and_its_settings() {
    let mut state = crate::fixtures::sample();
    state.data.studio = [Some(false); 4];
    for i in 0..4 {
        assert!(
            matches!(state.act(Action::Studio(i),0),Some(Command::Studio(k,true)) if usize::from(k)==i)
        );
    }
    assert!(state.act(Action::Studio(4), 0).is_none());
    assert!(matches!(
        state.act(Action::Launch(Launch::Settings(Page::Studio)), 0),
        Some(Command::Open(Open::CameraSettings))
    ));
}
#[test]
fn network_tools_confirm_the_ones_that_drop_the_connection() {
    let mut s = State::new(Grid::parse(""), Date::new(2026, 12, 1));
    s.live = true;
    s.open(Page::Wifi);
    let mut sent = vec![];
    s.dispatch(Action::Tools, 0, |_| panic!("local"));
    assert!(s.tools);
    s.dispatch(Action::Tool(Tool::FlushDns), 0, |c| {
        sent.push(c);
        true
    });
    s.dispatch(Action::Tool(Tool::RenewIp), 0, |_| panic!("asks first"));
    assert_eq!(s.message, "Click again to confirm");
    // Another tool in between disarms it.
    s.dispatch(Action::Tool(Tool::ResetWinsock), 0, |_| {
        panic!("asks first")
    });
    s.dispatch(Action::Tool(Tool::RenewIp), 0, |_| panic!("asks again"));
    s.dispatch(Action::Tool(Tool::RenewIp), 0, |c| {
        sent.push(c);
        true
    });
    assert!(
        sent == [
            Command::NetTool(Tool::FlushDns),
            Command::NetTool(Tool::RenewIp)
        ]
    );
    assert_eq!(s.message, "Working…");
    s.settle(&sent[1], Ok(()));
    assert_eq!(s.message, "IP address renewed");
    s.settle(&Command::NetTool(Tool::CopyIp), Err(Failure::Unavailable));
    assert_eq!(s.message, "No Wi-Fi connection");
    s.open(Page::Wifi);
    assert!(!s.tools);
}
#[test]
fn color_feedback_tracks_brightness_without_changing_it() {
    let mut s = State::new(Grid::parse(""), Date::new(2026, 12, 1));
    assert_eq!(s.color_feedback(), "");
    s.keyboard = Some(0);
    assert_eq!(s.color_feedback(), "Off · tap Low");
    for restore in [false, true] {
        let (tx, rx) = std::sync::mpsc::channel();
        s.color_job = Some((restore, rx));
        assert!(tx.send(true).is_ok());
        assert!(s.poll_quick(Instant::now()));
        assert_eq!(s.color_feedback(), "Sent · lights off");
        assert_eq!(s.keyboard, Some(0));
    }
    s.keyboard = Some(2);
    assert_eq!(s.color_feedback(), "Restore sent");
    s.keyboard = Some(0);
    s.color_status = "Failed · check Aura";
    assert_eq!(s.color_feedback(), s.color_status);
}

#[test]
fn quick_actions_stay_local_in_preview() {
    let mut s = State::new(Grid::parse(""), Date::new(2026, 12, 1));
    for action in [
        Action::Appearance(1),
        Action::Keyboard(2),
        Action::KeepAwake(3),
        Action::Launch(Launch::Shot(glass_sys::quick::Shot::Area)),
        Action::Launch(Launch::Cast(false)),
    ] {
        s.dispatch(action, 0, |_| panic!("no command"));
        assert_eq!(s.message, "Preview only");
    }
    // Nothing applied: the picks don't even show (a live open re-reads Windows' state).
    assert_eq!((s.appearance, s.keyboard), (0, None));
    let shared = glass_sys::tint::generation();
    s.dispatch(Action::Level(Level::Glass), 30, |_| panic!("no command"));
    assert_eq!(s.glass, 30);
    assert_eq!(
        glass_sys::tint::generation(),
        shared,
        "preview leaves the shared tint alone"
    );
}
#[test]
fn energy_arrival_redraws_once() {
    let mut s = crate::fixtures::sample();
    if let Ok(mut e) = s.energy.lock() {
        *e = Energy::Loading
    }
    s.energy_pending = true;
    assert!(!s.energy_arrived());
    if let Ok(mut e) = s.energy.lock() {
        *e = Energy::Ready(vec![])
    }
    assert!(s.energy_arrived());
    assert!(!s.energy_arrived());
}

#[test]
fn old_system_snapshot_does_not_undo_new_quick_actions() {
    let mut s = crate::fixtures::sample();
    let now = Instant::now();
    s.quick_pending = [Some(now); 2];
    s.appearance = 2;
    s.keyboard = Some(3);
    s.absorb_system(system::Status::default(), now);
    assert_eq!((s.appearance, s.keyboard), (2, Some(3)));
    s.absorb_system(system::Status::default(), now + Duration::from_secs(3));
    assert_eq!((s.appearance, s.keyboard), (0, None));
}

#[test]
fn day_view_back_preserves_week_and_selection() {
    let today = Date::new(2026, 12, 31);
    let mut s = State::new(Grid::parse(""), today);
    s.open(Page::Calendar);
    s.calendar.week = true;
    for action in [Action::Date(today), Action::Advance(true)] {
        s.dispatch(action, 0, |_| panic!());
        assert!(s.back());
    }
    s.dispatch(Action::Back, 0, |_| panic!());
    assert!(!s.back() && s.calendar.week);
    assert_eq!(s.calendar.selected, Date::new(2027, 1, 1));
    s.dispatch(Action::Date(today), 0, |_| panic!());
    s.open(Page::Calendar);
    assert!(!s.back());
}
