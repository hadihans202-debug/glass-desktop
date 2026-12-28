use crate::{
    calendar::{Calendar, Date},
    grid::{Grid, Tile},
    links::Links,
    ui::{Action, FOCUS_MODES, Frame, Launch, Level, Page},
};
use glass_sys::{
    app_menus::Menu,
    controls::{
        Command, Failure, Media as Transport, Open, Power, Secret, Tool,
        studio_levels::{self, Level as Choice},
        system, tray,
    },
    display::{Change, Display},
    energy::Use,
    panel_data::Snapshot,
    pilot_data::Image,
    sounds::Sound,
    tint::AppLook,
};
use std::{
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};
/// A switched radio keeps its new look until Windows answers (or this long passes).
const SWITCHING: Duration = Duration::from_secs(12);
/// The longest a page says "Searching…" when Windows never says it has finished.
const SEARCH: Duration = Duration::from_secs(10);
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
    /// Biggest first.
    Ready(Vec<EnergyRow>),
    /// Windows shows its log to admins only, and the admin helper is off.
    NeedsHelper,
}
/// One app of the list. Its name is never logged or saved.
#[derive(Clone, Debug, PartialEq)]
pub struct EnergyRow {
    pub name: String,
    pub share: String,
    /// None: the app has none, the row shows a plain symbol.
    pub icon: Option<Image>,
}
impl Energy {
    /// `icon` runs for the rows shown only.
    pub(crate) fn new(top: glass_sys::energy::Top, icon: impl Fn(&Use) -> Option<Image>) -> Self {
        match top {
            Ok(list) => Self::Ready(energy_rows(&list, icon)),
            Err(glass_sys::energy::Missing::NeedsHelper) => Self::NeedsHelper,
            Err(_) => Self::Ready(Vec::new()),
        }
    }
}
/// V1's rows: the five biggest users, named by their exe's file name or package name, "34 %".
pub(crate) fn energy_rows(list: &[Use], icon: impl Fn(&Use) -> Option<Image>) -> Vec<EnergyRow> {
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
            Some(EnergyRow {
                name: name.to_string(),
                share: format!("{} %", (u.share * 100.).round()),
                icon: icon(u),
            })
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
/// In its place while ModePicker rests the battery of a hot laptop.
pub(crate) fn paused_text(limit: Option<u8>) -> String {
    let after = limit.map_or(String::new(), |l| format!(" \u{b7} limit {l} %"));
    format!("Paused while hot{after}")
}
/// The app the "Glass over" page is about.
#[derive(Clone, Default)]
pub struct AppGlass {
    /// `pilot_data::Sample::app_key`.
    pub key: String,
    pub name: String,
    pub look: AppLook,
}
/// Fog on the panel that opens now: the switch, the weather, and nothing against it. (Solid
/// glass and Energy Saver can come later: `Effects::fog` asks again.)
fn fog(settings: &str) -> bool {
    glass_sys::quick::value(settings, "glass_fog") != Some("0")
        && glass_sys::widget_data::fog_now()
        && fog_allowed()
        && !glass_sys::desktop::game_holds_screen()
}
/// No fog on solid glass, nor in Energy Saver.
pub(crate) fn fog_allowed() -> bool {
    !glass_sys::tint::solid() && glass_sys::status::power().is_ok_and(|p| !p.saver)
}
/// The app's own icon, as the Sound page shows it. Reads files: on a COM worker only.
fn energy_icon(u: &Use) -> Option<Image> {
    use glass_sys::{catalog, pilot_data};
    if let Some(exe) = &u.exe {
        return pilot_data::icon(exe).ok();
    }
    // The log knows a Store app's package only; Start knows the app in it.
    let start = catalog::start_index().ok()?;
    let Ok(catalog::Update::Indexed(index)) = start.recv_timeout(Duration::from_secs(5)) else {
        return None;
    };
    let ids = index.apps().iter().filter_map(|a| match &a.launch {
        catalog::Launch::AppId(id) => Some(id.as_str()),
        _ => None,
    });
    pilot_data::app_icon(store_app(u.family.as_ref()?, ids)?).ok()
}
/// The app of package `family` among Start's ids ("Family!App"): its main one, else its first.
fn store_app<'a>(family: &str, ids: impl Iterator<Item = &'a str>) -> Option<&'a str> {
    let own = |id: &&str| {
        id.split_once('!')
            .is_some_and(|(f, _)| f.eq_ignore_ascii_case(family))
    };
    ids.filter(own).min_by_key(|id| !id.ends_with("!App"))
}
/// The read list with its icons, put on the page. On a worker. A Store app's icon takes seconds
/// (`icon`), so with one on the list a page still waiting gets the list itself first. A page that
/// shows the last list keeps it, icons and all, until the new one is whole.
fn fill(
    slot: &Mutex<Energy>,
    new: &AtomicBool,
    top: Option<glass_sys::energy::Top>,
    icon: impl Fn(&Use) -> Option<Image>,
    wake: &dyn Fn(),
) {
    let Some(top) = top else { return };
    let _com = glass_sys::status::Worker::new();
    let put = |list| {
        if let Ok(mut e) = slot.lock() {
            *e = list;
            new.store(true, Ordering::Release);
        }
        wake();
    };
    let waiting = slot.lock().is_ok_and(|e| *e == Energy::Loading);
    let store = std::cell::Cell::new(false);
    let quick = Energy::new(top.clone(), |u| {
        store.set(store.get() || u.exe.is_none());
        glass_sys::pilot_data::icon(u.exe.as_ref()?).ok()
    });
    if waiting || !store.get() {
        put(quick);
    }
    if store.get() {
        put(Energy::new(top, icon));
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
    pub editing: bool,
    pub picked: Option<Tile>,
    /// The tile he drags in Edit; the layout itself changes when he lets go.
    pub held: Option<Held>,
    /// The tile let go last, where on the panel its copy was, and since when it glides home.
    pub(crate) landed: Option<(Tile, [f32; 2], Option<std::time::Instant>)>,
    pub plans: bool,
    pub calendar: Calendar,
    pub(crate) schedule: crate::calendar::Schedule,
    /// Google Calendar: events can be added, and what is wrong with it ("" nothing).
    pub(crate) google: (bool, &'static str),
    pub(crate) adding: glass_sys::gcal_feed::Draft,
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
    /// The last Focus mode used (saved, `focus::last`): the Focus tile's disc turns it back on.
    pub last_focus: String,
    /// Presenter mode is on (glass-sys `presenter`; the bar keeps it true to that).
    pub presenting: bool,
    /// What [`Page::Confirm`] would cut off ("2 downloads · call"); empty: no line.
    pub running: String,
    /// The little laptop of a held Shut Down is wanted (setting, this laptop, motion).
    pub little_lid: bool,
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
    /// Menu levels the bar opened directly: no Back above them.
    menu_base: usize,
    /// Microphones: `connected` is the default.
    pub inputs: Vec<glass_sys::panel_data::Item>,
    pub artist: String,
    /// The World Clock widget's cities (`world_cities`), for the date menu.
    pub cities: String,
    pub charge: Option<u8>,
    pub charging: bool,
    /// G-Helper's charge limit, read when the Battery page opens (live).
    pub charge_limit: Option<u8>,
    /// ModePicker rests the battery while the laptop is hot (read with the limit).
    pub(crate) charging_paused: bool,
    /// This opening has fog on its glass.
    pub(crate) fog: bool,
    /// What [`Page::AppGlass`] is about; its key is what the bar saves the look under.
    pub app_glass: AppGlass,
    /// Filled from glass-sys's own thread, hence shared; the wake redraws the panel.
    pub energy: Arc<Mutex<Energy>>,
    /// A list came since the last look.
    energy_new: Arc<AtomicBool>,
    /// When the list on show, or the one on its way, was asked for.
    energy_asked: Option<Instant>,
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
    /// A speaker just picked: the one left, the new one, and how long an older read is held off.
    picked_output: Option<(Option<String>, String, Instant)>,
    /// The same for the system switches, by [`system::Toggle`].
    pub toggling: [Option<(bool, Instant)>; 8],
    pub(crate) last_switch: Option<(usize, bool)>,
    /// Picks on the Display page not yet answered: the change, the one that takes it back, and
    /// since when.
    display_wait: Vec<(Change, Change, Instant)>,
    /// The choices inside each Studio effect, as last read.
    pub studio_levels: [Vec<Choice>; 4],
    /// They were not read yet: none is "Unavailable" so far.
    pub studio_wait: bool,
    /// What he clicked here and Windows has not answered, for its sound.
    asked: Vec<Command>,
    pub join: Option<Join>,
    /// The Wi-Fi and Bluetooth rows' clicks and places.
    pub links: Links,
    search_until: Option<Instant>,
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
    /// Who plays, and "only this app", while the Sound page shows.
    pub(crate) sounds: Option<crate::only::Sounds>,
    home_scroll: u32,
    /// Where the rows stood when the last action came: `Effects` starts from there.
    pub(crate) scrolled: u32,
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
            editing: false,
            picked: None,
            held: None,
            landed: None,
            plans: false,
            schedule: Default::default(),
            google: Default::default(),
            adding: Default::default(),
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
            presenting: false,
            running: String::new(),
            little_lid: false,
            confirm: Power::Restart,
            tray: vec![],
            hidden: vec![],
            scroll: 0,
            max_scroll: 0,
            data: Snapshot::default(),
            menus: vec![],
            path: vec![],
            menu_base: 0,
            inputs: vec![],
            artist: String::new(),
            cities: String::new(),
            charge: None,
            charging: false,
            charge_limit: None,
            charging_paused: false,
            fog: false,
            app_glass: Default::default(),
            energy: Arc::default(),
            energy_new: Arc::default(),
            energy_asked: None,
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
            picked_output: None,
            toggling: [None; 8],
            last_switch: None,
            display_wait: vec![],
            studio_levels: Default::default(),
            studio_wait: false,
            asked: vec![],
            join: None,
            links: Default::default(),
            search_until: None,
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
            sounds: None,
            home_scroll: 0,
            scrolled: 0,
        }
    }
    fn used_focus(&mut self, mode: String) {
        if self.live && !cfg!(test) {
            crate::focus::used(&mode);
        }
        self.last_focus = mode;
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
        use glass_sys::gcal_feed as google;
        self.google = (google::signed_in(), google::note());
        self.adding.settle();
    }
    /// The day picked in the calendar, for an event typed without one.
    pub(crate) fn picked_day(&self) -> (i32, u32, u32) {
        let d = self.calendar.selected;
        (d.year.into(), d.month.into(), d.day.into())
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
        self.menu_base = 0;
        self.scroll = 0;
        self.home_scroll = 0;
        self.plans = false;
        self.editing = false;
        self.picked = None;
        self.held = None;
        self.landed = None;
        self.message = "";
        self.hover = None;
        self.focus = None;
        self.pressed = None;
        self.join = None;
        self.tools = false;
        self.armed = None;
        // (Tests never read the owner's files.)
        if self.live && !cfg!(test) {
            self.studio_wait = !studio_levels::was_read();
            let settings = glass_sys::settings_text();
            self.last_focus = crate::focus::last(&settings).into();
            // (The menus are no Control Center panels.)
            let panel = page == Page::Center || page.source().is_some();
            self.fog = panel && fog(&settings);
        }
        if self.live && !cfg!(test) && page == Page::Calendar {
            // The World Clock widget's own key and default.
            self.cities = glass_sys::settings_text()
                .trim_start_matches('\u{feff}')
                .lines()
                .filter_map(|line| line.split_once('='))
                .filter(|(k, _)| k.trim().eq_ignore_ascii_case("world_cities"))
                .map(|(_, v)| v.trim().to_owned())
                .next_back()
                .unwrap_or_else(|| "Dubai".into());
        }
        self.arrange();
        self.battery_extras();
    }
    /// The glass page of the app in front (`now`: its look).
    pub fn open_app_glass(&mut self, app_key: &str, name: &str, now: AppLook) {
        self.app_glass = AppGlass {
            key: app_key.into(),
            name: name.into(),
            look: now,
        };
        self.open(Page::AppGlass);
    }
    /// A Wi-Fi or Bluetooth list comes on: from here its rows keep their places.
    fn arrange(&mut self) {
        let items = match self.page {
            Page::Wifi => &mut self.data.networks,
            Page::Bluetooth => &mut self.data.devices,
            _ => return,
        };
        self.links
            .arrange(self.page == Page::Wifi, items, Instant::now());
    }
    /// A live list from Windows. True when a row changed.
    pub fn take_rows(
        &mut self,
        wifi: bool,
        fresh: Vec<glass_sys::panel_data::Item>,
        now: Instant,
    ) -> bool {
        let items = if wifi {
            &mut self.data.networks
        } else {
            &mut self.data.devices
        };
        let before = items.clone();
        let was = self.links.any(wifi);
        self.links.merge(wifi, items, fresh, false, now);
        before != *items || was != self.links.any(wifi)
    }
    /// The open radio page looks for new rows, or has finished. True when that changed.
    pub fn search(&mut self, on: bool, now: Instant) -> bool {
        self.search_until = on.then(|| now + SEARCH);
        std::mem::replace(&mut self.busy, on) != on
    }
    /// A read of the whole panel came. True when that ended the page's "Searching…": a live
    /// list ends it itself.
    pub fn read_done(&mut self) -> bool {
        self.search_until.is_none() && std::mem::take(&mut self.busy)
    }
    /// The rows' own time: a click's end that was read, one Windows never answered, a row gone
    /// for good, a search that never ended. Whether to draw again.
    pub fn rows_tick(&mut self, now: Instant) -> bool {
        let d = &mut self.data;
        let mut changed = self.links.tick([&mut d.networks, &mut d.devices], now);
        if self.search_until.is_some_and(|at| now >= at) {
            changed |= self.search(false, now);
        }
        // The password page waits no longer than its network's row does.
        if let Some(j) = self.join.as_mut().filter(|j| j.waiting) {
            let row = glass_sys::panel_data::Item {
                name: j.ssid.clone(),
                ..Default::default()
            };
            let end = self.links.of(true, &row).map(|l| l.1);
            if let Some(Some(Err(error))) = end {
                (j.waiting, j.error) = (false, error)
            } else if end.is_none() {
                j.waiting = false
            }
        }
        changed
    }
    /// When the rows need their next tick.
    pub fn rows_next(&self) -> Option<Instant> {
        self.links.next().into_iter().chain(self.search_until).min()
    }
    /// True once when a new list has arrived (the caller redraws).
    pub fn energy_arrived(&mut self) -> bool {
        self.energy_new.swap(false, Ordering::AcqRel)
    }
    /// What the page shows until the next list is in: the last one while part of its hour is
    /// still "the last hour", else the wait.
    fn await_energy(&mut self, now: Instant) {
        let recent = self
            .energy_asked
            .is_some_and(|at| now.duration_since(at) < Duration::from_secs(3600));
        if let Ok(mut e) = self.energy.lock()
            && !(recent && matches!(&*e, Energy::Ready(rows) if !rows.is_empty()))
        {
            *e = Energy::Loading;
        }
    }
    /// The Battery page's charge limit and energy list: never blocks, the list arrives later.
    fn battery_extras(&mut self) {
        if !self.live || cfg!(test) || self.page != Page::Battery {
            return;
        }
        use glass_sys::energy;
        self.charge_limit = energy::charge_limit();
        self.charging_paused = energy::charging_paused();
        let now = Instant::now();
        // Before the reader can finish.
        self.await_energy(now);
        let job = || {
            let (slot, new) = (self.energy.clone(), self.energy_new.clone());
            let wake = glass_sys::preview::wake();
            move |top| fill(&slot, &new, top, energy_icon, &wake)
        };
        let read = job();
        match energy::top(move || read(energy::top(|| {}))) {
            None => self.energy_asked = Some(now),
            // Read a moment ago, and not on this page: only its icons take a worker.
            Some(top) if self.energy.lock().is_ok_and(|e| *e == Energy::Loading) => {
                let show = job();
                crate::live::run("cc-energy", move || show(Some(top)));
                self.energy_asked = Some(now);
            }
            Some(_) => {}
        }
    }
    /// A typed character (WM_CHAR) on the join page: the field takes it, Backspace removes one,
    /// Enter joins. Returns the action to dispatch; None when the page isn't typing.
    pub fn key(&mut self, c: u16) -> Option<Action> {
        if self.page == Page::Calendar && self.schedule.day.is_none() && self.google.0 {
            self.adding.key(c, self.picked_day());
            return Some(Action::None);
        }
        if self.page != Page::Join {
            return None;
        }
        if c == 22 {
            // Ctrl+V.
            // shortcut: the shared paste reader skips text a password manager marks "do not
            // read"; a plain reader in glass-sys if that is wanted here.
            if self.live && !cfg!(test) {
                self.paste(glass_sys::lyrics_paste::read());
            }
            return Some(Action::None);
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
    /// A menu title on the bar opens its list: that list is the first page.
    pub fn open_menu(&mut self, index: usize) {
        self.dispatch(Action::AppMenu(index), 0, |_| false);
        self.menu_base = self.path.len();
    }
    /// Take the microphone list; true when it changed.
    pub fn absorb_inputs(&mut self, inputs: Vec<glass_sys::panel_data::Item>) -> bool {
        let changed = self.inputs != inputs;
        self.inputs = inputs;
        changed
    }
    /// What a slider shows now (None: unavailable).
    pub fn level_now(&self, level: Level) -> Option<u8> {
        match level {
            Level::Sound => self.data.volume,
            Level::Display => self.data.brightness,
            // The value of now: Settings can move it while this panel is open.
            Level::Glass if self.live => Some(glass_sys::tint::liquid()),
            Level::Glass => Some(self.glass),
            Level::Mic => self.inputs.iter().find(|i| i.connected)?.level,
            Level::App(i) => self.data.apps.get(i).map(|a| a.volume),
            Level::Warmth => self.system.display.as_ref()?.warmth,
        }
    }
    /// Ctrl+V on the join page.
    pub(crate) fn paste(&mut self, text: Option<String>) {
        let Some(text) = text else { return };
        if let Some(j) = self.join.as_mut().filter(|j| !j.waiting) {
            for c in text.chars().filter(|c| !c.is_control()) {
                j.key.push(c);
            }
            j.error = "";
        }
        // It may be the password: wipe our copy. Never logged.
        text.into_bytes().fill(0);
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
        self.root != self.page
            || self.path.len() > self.menu_base
            || self.schedule.day.is_some()
            || self.focus_apps.editing.is_some()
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
            Level::Mic => {
                let item = self.inputs.iter_mut().find(|i| i.connected)?;
                *item.level.as_mut()? = v;
                Some(Command::MicVolume(v))
            }
            Level::App(i) => {
                let app = self.data.apps.get_mut(i)?;
                app.volume = v;
                Some(Command::AppVolume(app.pid, v))
            }
            Level::Glass => {
                self.glass = v;
                if self.live {
                    crate::live::liquid(v)
                }
                None
            }
            // Steps of 5: every write moves Windows' own time stamp on.
            Level::Warmth => self.pick_display(Change::Warmth((v + 2) / 5 * 5)),
        }
    }
    /// Shows a pick on the Display page at once. None: it is that already.
    fn pick_display(&mut self, change: Change) -> Option<Command> {
        let display = self.system.display.as_mut()?;
        let was = display_now(display, change).filter(|was| *was != change)?;
        show(display, change);
        // (Several picks in a row: taken back, it is what Windows last had.)
        let old = self.display_wait.iter().position(|w| same(w.0, change));
        let was = old.map_or(was, |i| self.display_wait.remove(i).1);
        self.display_wait.push((change, was, Instant::now()));
        Some(Command::Display(change))
    }
    pub fn dispatch(&mut self, action: Action, value: u8, submit: impl FnOnce(Command) -> bool) {
        self.message = "";
        self.last_switch = None;
        self.scrolled = self.scroll;
        let command = self.act(action, value);
        // Glass's own switch: on or off at once.
        if let Action::FocusMode(_) = action {
            self.sound(on_off(!self.focus_mode.is_empty()));
        }
        if let Some(command) = command {
            if self.live
                && sound(&command, Ok(()))
                    .or(sound(&command, FAILED))
                    .is_some()
            {
                self.asked.retain(|c| *c != command);
                // (One replaced by a newer one in the queue is never answered.)
                if self.asked.len() > 15 {
                    self.asked.remove(0);
                }
                self.asked.push(command.clone());
            }
            if !self.live {
                self.switching = [None; 2];
                self.toggling = [None; 8];
                self.display_wait.clear();
                self.links.forget(true, None);
                self.links.forget(false, None);
                if let Some(j) = &mut self.join {
                    j.waiting = false
                }
                self.message = "Preview only"
            } else if !submit(command.clone()) {
                if command.link() {
                    // Its row says so.
                    return self.settle(&command, Err(Failure::Disabled));
                }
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
        let picked = self.picked_output.take_if(|p| now >= p.2).is_some();
        (
            picked || count != self.level_targets.len(),
            self.level_targets
                .values()
                .map(|(_, until)| *until)
                .chain(self.picked_output.as_ref().map(|p| p.2))
                .min(),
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
        // The rows on show stay in place; only a radio that is off has none.
        let d = &self.data;
        for (wifi, off, old, new) in [
            (
                true,
                data.wifi == Some(false) || data.location_off,
                &d.networks,
                &mut data.networks,
            ),
            (
                false,
                data.bluetooth == Some(false),
                &d.devices,
                &mut data.devices,
            ),
        ] {
            if off {
                self.links.clear(wifi);
                new.clear();
                continue;
            }
            let fresh = std::mem::replace(new, old.clone());
            self.links.merge(wifi, new, fresh, true, now);
        }
        // The reader's stand-in name for a program it could not identify: nothing to pick by.
        data.apps.retain(|a| a.name != "App" || a.icon.is_some());
        if let Some(sounds) = &self.sounds {
            sounds.mark(&mut data.apps);
        }
        // A read begun before the speaker switch keeps the tick where it was put.
        if let Some((_, to, until)) = &self.picked_output {
            if now >= *until || in_use(&data.outputs) == Some(to) {
                self.picked_output = None;
            } else if let Some(level) = tick(&mut data.outputs, to) {
                data.volume = level.or(data.volume);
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
        let mut changed = self.data != data;
        self.data = data;
        // (Tests and previews keep their own.)
        if self.live && !cfg!(test) {
            let levels = studio_levels::cached();
            changed |= levels != self.studio_levels;
            self.studio_levels = levels;
            // (Also redrawn when the read found nothing: the page has to say so.)
            let wait = !studio_levels::was_read();
            changed |= wait != self.studio_wait;
            self.studio_wait = wait;
        }
        changed
    }
    /// The first read of the Studio effects is on its way.
    pub(crate) fn studio_reading(&self) -> bool {
        self.studio_wait && self.data.studio.iter().all(Option::is_none)
    }
    /// Only in the shell: a preview and the tests make no sound.
    fn sound(&self, sound: Sound) {
        if self.live && glass_sys::preview::in_shell() {
            glass_sys::sounds::play(sound)
        }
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
        // A read without the screen keeps the last one; a pick stays until Windows has answered.
        if status.display.is_none() {
            status.display = self.system.display.clone();
        }
        self.display_wait
            .retain(|w| now.saturating_duration_since(w.2) < SWITCHING);
        if let Some(display) = &mut status.display {
            for (change, ..) in &self.display_wait {
                show(display, *change);
            }
        }
        // The bar owns the keep-awake timer, including automatic expiry.
        status.awake_mode = self.system.awake_mode;
        let changed = quick_changed
            || !self.system_ready
            || !status.device.is_empty()
            || status.toggles != self.system.toggles
            || status.display != self.system.display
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
        // Windows kept the old speaker: the tick and the slider go back to it.
        if let Command::DefaultOutput(id) = command
            && result.is_err()
            && let Some((was, ..)) = self.picked_output.take_if(|p| p.1 == *id)
            && let Some(level) = was.and_then(|was| tick(&mut self.data.outputs, &was))
        {
            self.data.volume = level.or(self.data.volume);
        }
        // Asked here, not by the bar itself (a timer, a wheel): its answer has a sound.
        let own = self.asked.iter().position(|c| c == command);
        let own = own.map(|i| self.asked.remove(i)).is_some();
        if let Command::Display(change) = command {
            let at = self.display_wait.iter().position(|w| same(w.0, *change));
            if let Some(i) = at {
                if self.display_wait[i].0 != *change {
                    return;
                }
                let (_, was, _) = self.display_wait.remove(i);
                if let (Err(_), Some(display)) = (result, &mut self.system.display) {
                    show(display, was);
                }
            }
        }
        if let Command::Studio(i, _) | Command::StudioLevel(i, _) = command {
            let i = usize::from(*i);
            // Written: the cache has it. Refused: it still has what Windows last said.
            let real = studio_levels::cached();
            if let (Some(levels), Some(real)) = (self.studio_levels.get_mut(i), real.get(i))
                && let Some(now) = real.iter().find(|l| l.now)
            {
                self.data.studio[i] = Some(now.flags != 0);
                levels.clone_from(real);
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
        if own && let Some(heard) = sound(command, result) {
            self.sound(heard);
        }
        if !command.link() {
            self.message = match result {
                Ok(()) => done(command),
                Err(e) => failure(command, e),
            };
            return;
        }
        // The row says how it went, not the foot of the page.
        let items = match command {
            Command::ConnectWifi(_) | Command::JoinWifi(..) | Command::DisconnectWifi => {
                &mut self.data.networks
            }
            _ => &mut self.data.devices,
        };
        let taken = self.links.settle(command, result, items, Instant::now());
        let error = result.map_or_else(
            |e| crate::links::why(true, crate::links::Doing::Connect, e),
            |_| "",
        );
        match (command, result) {
            (Command::JoinWifi(..), Ok(())) => {
                self.join = None;
                if self.page == Page::Join {
                    self.page = Page::Wifi;
                    self.arrange()
                }
            }
            (Command::JoinWifi(ssid, _), Err(_)) => {
                if let Some(j) = self.join.as_mut().filter(|j| &j.ssid == ssid) {
                    j.waiting = false;
                    j.error = error
                }
            }
            // A saved network's password changed: ask for the new one (V1). A late answer
            // leaves another page, and a newer click, alone.
            (Command::ConnectWifi(profile), Err(Failure::Refused))
                if taken && self.page == Page::Wifi =>
            {
                if let Some(n) = self.data.networks.iter().find(|n| &n.id == profile) {
                    self.links.forget(true, Some(&n.name));
                    self.join = Some(Join {
                        ssid: n.name.clone(),
                        security: n.security,
                        key: Secret::new(),
                        show: false,
                        waiting: false,
                        error,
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
            AddEvent => {
                let day = self.picked_day();
                self.adding.add(day);
            }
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
                self.arrange();
                self.battery_extras()
            }
            Back if self.schedule.day.is_some() => {
                self.schedule.day = Option::None;
                self.scroll = 0;
            }
            Back if self.page == Page::Join => {
                self.join = Option::None;
                self.page = Page::Wifi;
                self.scroll = self.home_scroll;
                self.arrange()
            }
            Back if self.focus_apps.editing.is_some() => {
                self.focus_apps.editing = Option::None;
                self.scroll = 0;
            }
            Back => {
                self.clear_file();
                if self.path.len() > self.menu_base {
                    self.path.pop();
                    self.scroll = 0
                } else {
                    self.page = self.root;
                    self.scroll = self.home_scroll
                }
            }
            Edit => {
                self.editing = !self.editing;
                self.picked = std::option::Option::None;
                (self.held, self.landed) = (Option::None, Option::None);
                self.scroll = 0
            }
            AppGlass(look) => self.app_glass.look = look,
            Pick(tile) => self.picked = Some(tile),
            Change(tile, edit) => {
                self.grid.edit(tile, edit);
                (self.held, self.landed) = (Option::None, Option::None);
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
            Only(index) => self.toggle_only(index),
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
            Studio(i) => {
                let on = flip(d.studio.get_mut(i)?)?;
                // On again is the choice he last had: Windows' answer says which.
                for level in self.studio_levels.get_mut(i).into_iter().flatten() {
                    level.now = !on && level.flags == 0;
                }
                return Some(Command::Studio(i as u8, on));
            }
            StudioLevel(i, j) => {
                let levels = self.studio_levels.get_mut(i)?;
                let flags = levels.get(j).filter(|l| !l.now)?.flags;
                for level in levels {
                    level.now = level.flags == flags;
                }
                *d.studio.get_mut(i)? = Some(flags != 0);
                return Some(Command::StudioLevel(i as u8, flags));
            }
            Rate(hz) => return self.pick_display(self::Change::Rate(hz)),
            Hdr => {
                let on = self.system.display.as_ref()?.hdr?.wanted;
                return self.pick_display(self::Change::Hdr(!on));
            }
            Scale(percent) => return self.pick_display(self::Change::Scale(percent)),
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
            Network(slot) => {
                let item = &d.networks[self.links.row(true, &d.networks, slot)?];
                if self.links.working(true, item) {
                    return Option::None;
                }
                // Open networks join at once; a new secured one asks for its password first.
                let command = if item.connected {
                    Some(Command::DisconnectWifi)
                } else if !item.id.is_empty() {
                    Some(Command::ConnectWifi(item.id.clone()))
                } else if matches!(item.security, "Open" | "Enhanced Open") {
                    Some(Command::JoinWifi(item.name.clone(), Secret::new()))
                } else {
                    Option::None
                };
                if let Some(command) = command {
                    self.links.begin(&command, &item.name, Instant::now());
                    return Some(command);
                }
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
                let command = Command::JoinWifi(j.ssid.clone(), j.key.clone());
                self.links.begin(&command, &j.ssid, Instant::now());
                return Some(command);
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
            Device(slot) => {
                let item = &d.devices[self.links.row(false, &d.devices, slot)?];
                if self.links.working(false, item) {
                    return Option::None;
                }
                let id = item.id.clone();
                let command = if item.connected {
                    Command::DisconnectDevice(id)
                } else if item.paired {
                    Command::ConnectDevice(id)
                } else {
                    Command::PairDevice(id)
                };
                self.links.begin(&command, &item.id, Instant::now());
                return Some(command);
            }
            Scan => {
                self.search(true, Instant::now());
            }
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
                self.used_focus(self.focus_mode.clone());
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
                    key.into()
                };
                // (Also when it goes off: it may have been turned on elsewhere.)
                self.used_focus(key.into());
            }
            Presenter => self.presenting = !self.presenting,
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
            | Launch(
                self::Launch::Shot(_)
                | self::Launch::Cast(_)
                | self::Launch::Join(_)
                | self::Launch::HotspotQr
                | self::Launch::Mirror
                | self::Launch::Prompter,
            ) if !self.live => self.message = "Preview only",
            // The island opens it (it listens).
            Launch(self::Launch::Mirror) => crate::live::run("cc-mirror", || {
                let _ = glass_sys::preview::ask("mirror");
            }),
            Launch(self::Launch::Prompter) => crate::live::run("cc-prompter", || {
                let _ = glass_sys::preview::launch_surface(prompter(&script()));
            }),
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
            Launch(self::Launch::HotspotQr) => crate::live::after_close(|| {
                glass_sys::phone_qr::ask_hotspot();
            }),
            Launch(self::Launch::Player) => return Some(Command::Media(Transport::Show)),
            Launch(self::Launch::Join(i)) => {
                let event = self.schedule.event(i)?.clone();
                crate::live::after_close(move || {
                    glass_sys::agenda::join(&event);
                })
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
                    self::Launch::NightLight => self::Open::NightLightSettings,
                    self::Launch::Store => self::Open::Store,
                    self::Launch::Updates => self::Open::Updates,
                    self::Launch::Tasks => self::Open::Tasks,
                    self::Launch::About => self::Open::About,
                    self::Launch::Glass => self::Open::GlassSettings,
                    self::Launch::ForceQuit => self::Open::ForceQuit,
                    self::Launch::Recent(i) => {
                        self::Open::File(self.system.recent.get(i)?.path.clone())
                    }
                    self::Launch::Shot(_)
                    | self::Launch::Cast(_)
                    | self::Launch::HotspotQr
                    | self::Launch::Mirror
                    | self::Launch::Prompter
                    | self::Launch::Player
                    | self::Launch::Join(_)
                    | self::Launch::Picker => {
                        return Option::None;
                    }
                }));
            }
            TrayIcon(i, right) => return Some(Command::Tray(self.tray.get(i)?.key.clone(), right)),
            AppMenu(i) => {
                // The menus were read again since the bar opened a list: start over.
                if self.path.len() < self.menu_base {
                    self.menu_base = 0;
                }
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
            Output(i) => {
                let was = in_use(&d.outputs).cloned();
                let id = pick(&mut d.outputs, i)?;
                d.volume = d.outputs[i].level.or(d.volume);
                // A level just set was the old speaker's.
                self.level_targets.remove(&Slider::Sound);
                let until = Instant::now() + Duration::from_secs(2);
                self.picked_output = Some((was, id.clone(), until));
                return Some(Command::DefaultOutput(id));
            }
            Input(i) => return pick(&mut self.inputs, i).map(Command::DefaultInput),
            Close | None => {}
        }
        std::option::Option::None
    }
}
/// A tile on the pointer in Edit.
pub struct Held {
    pub tile: Tile,
    /// Its place in the layout; None: it came from the tray.
    pub from: Option<usize>,
    /// Where it lands now; None: back in the tray.
    pub at: Option<usize>,
    /// Its middle and corner on the panel when he took it.
    corner: [f32; 2],
    size: [u32; 2],
}
/// Dragging in Edit. `drag` is always the pointer's way since the press, in DIP.
impl State {
    /// The layout to draw: with the held tile where it would land.
    pub(crate) fn shown_grid(&self) -> Grid {
        match &self.held {
            Some(h) => match h.at {
                Some(at) => self.grid.with(h.tile, at),
                None => self.grid.without(h.tile),
            },
            None => self.grid.clone(),
        }
    }
    pub(crate) fn held_size(&self) -> Option<[u32; 2]> {
        self.held.as_ref().map(|h| h.size)
    }
    /// A drag began on target `id`: takes that tile up. `pointer` is where it was pressed.
    /// False: nothing to drag there (the minus, a button).
    pub fn pick_up(&mut self, f: &Frame, id: usize, pointer: [f32; 2], scroll: f32) -> bool {
        if !self.editing || self.page != Page::Center || self.held.is_some() {
            return false;
        }
        let (tile, from, corner, size) = match f.find(id).map(|h| h.action) {
            Some(Action::Pick(tile)) => {
                let Some(s) = f.slots.iter().find(|s| s.tile == tile) else {
                    return false;
                };
                let corner = [s.x as f32, s.y as f32 - scroll];
                (tile, self.grid.place(tile), corner, [s.w, s.h])
            }
            Some(Action::Change(tile, crate::grid::Edit::Add)) => {
                let size = Grid::fresh_size(tile);
                let mut corner = [0, 1].map(|i| pointer[i] - size[i] as f32 / 2.);
                // Taken from the first or last column it still starts whole, inside the panel.
                let (left, room) = (crate::ui::OUTER, crate::grid::GRID - size[0]);
                corner[0] = corner[0].clamp(left as f32, (left + room) as f32);
                (tile, None, corner, size)
            }
            _ => return false,
        };
        self.landed = None;
        self.picked = None;
        self.held = Some(Held {
            tile,
            from,
            at: from,
            corner,
            size,
        });
        true
    }
    /// The held tile's corner on the panel.
    fn held_at(&self, drag: [f32; 2]) -> Option<[f32; 2]> {
        let h = self.held.as_ref()?;
        Some([h.corner[0] + drag[0], h.corner[1] + drag[1]])
    }
    /// How far the copy's layer ([`crate::render::HELD`]) stands from its own place, in DIP: for
    /// `Host::carry`, times the scale.
    pub fn lifted(&self, drag: [f32; 2]) -> Option<[f32; 2]> {
        let at = self.held_at(drag)?;
        Some([0, 1].map(|i| at[i] - crate::render::HELD_AT[i] as f32))
    }
    /// The pointer moved, or the rows scrolled under it: true when another place opens for the
    /// tile, and the panel must be drawn again.
    pub fn drag_to(&mut self, f: &Frame, drag: [f32; 2], pointer: [f32; 2], scroll: f32) -> bool {
        let Some(corner) = self.held_at(drag) else {
            return false;
        };
        let Some(h) = &mut self.held else {
            return false;
        };
        // Over the strip it goes back to the tray; the last tile has to stay.
        let at = if pointer[1] < f.top as f32 && (h.from.is_none() || self.grid.len() > 1) {
            None
        } else {
            let y = (f.top + crate::render::BADGE_ROOM) as f32;
            let centre = [
                corner[0] + h.size[0] as f32 / 2. - crate::ui::OUTER as f32,
                corner[1] + h.size[1] as f32 / 2. - y + scroll,
            ];
            Some(self.grid.landing(h.tile, centre, h.at))
        };
        std::mem::replace(&mut h.at, at) != at
    }
    /// He let go: true when the layout changed (save it).
    pub fn let_go(&mut self, drag: [f32; 2]) -> bool {
        let at = self.held_at(drag);
        let grid = self.shown_grid();
        let Some(h) = self.held.take() else {
            return false;
        };
        self.landed = h.at.and(at).map(|at| (h.tile, at, None));
        let changed = grid != self.grid;
        self.grid = grid;
        changed
    }
    /// Esc, a lost pointer, the panel goes: all is as before he took it.
    pub fn put_back(&mut self, drag: [f32; 2]) {
        if let Some(h) = &mut self.held {
            h.at = h.from;
        }
        self.let_go(drag);
    }
    /// After the panel is drawn with the tile in its place: every layer of it, and where it
    /// starts from there, for `Host::land`, in DIP. None once it is on its way.
    pub fn landing(&self, f: &Frame, scroll: f32) -> Option<([usize; 5], [f32; 2])> {
        let (tile, at, None) = self.landed? else {
            return None;
        };
        let s = f.slots.iter().find(|s| s.tile == tile)?;
        let from = [at[0] - s.x as f32, at[1] - (s.y as f32 - scroll)];
        Some((crate::render::tile_layers(tile), from))
    }
    /// The tile is on its way home, and the plate of its copy fades under it. The plate stays in
    /// the tree, so a draw on the way neither cuts that fade nor lets the neighbours over it.
    pub fn settled(&mut self) {
        if let Some((.., since)) = &mut self.landed {
            since.get_or_insert_with(std::time::Instant::now);
        }
    }
    /// Since when that plate fades: a panel built anew must not show it again.
    pub fn landed_since(&self) -> Option<std::time::Instant> {
        self.landed?.2
    }
}
/// The teleprompter has a script to show.
fn script() -> Option<u64> {
    let file = std::path::PathBuf::from(std::env::var_os("LOCALAPPDATA")?)
        .join(r"GlassV2\teleprompter.txt");
    Some(std::fs::metadata(file).ok()?.len())
}
/// What the Teleprompter tile opens: the strip, or the script to write first.
fn prompter(script: &Option<u64>) -> &'static str {
    if script.is_some_and(|len| len > 0) {
        "prompter"
    } else {
        "prompter-edit"
    }
}
fn same(a: Change, b: Change) -> bool {
    std::mem::discriminant(&a) == std::mem::discriminant(&b)
}
/// What the screen has now, of the kind of `like`; None: it has no such thing.
fn display_now(d: &Display, like: Change) -> Option<Change> {
    Some(match like {
        Change::Rate(_) => Change::Rate(d.hz),
        Change::Hdr(_) => Change::Hdr(d.hdr?.wanted),
        Change::Scale(_) => Change::Scale(d.scale.as_ref()?.now),
        Change::Warmth(_) => Change::Warmth(d.warmth?),
    })
}
fn show(d: &mut Display, change: Change) {
    match change {
        Change::Rate(hz) => d.hz = hz,
        Change::Hdr(on) => {
            if let Some(hdr) = &mut d.hdr {
                // (Whether it really shows is the next read's to say.)
                (hdr.wanted, hdr.active) = (on, on);
            }
        }
        Change::Scale(percent) => {
            if let Some(scale) = &mut d.scale {
                scale.now = percent;
            }
        }
        Change::Warmth(percent) => d.warmth = d.warmth.map(|_| percent),
    }
}
const FAILED: Result<(), Failure> = Err(Failure::Failed);
fn on_off(on: bool) -> Sound {
    if on {
        Sound::ToggleOn
    } else {
        Sound::ToggleOff
    }
}
/// What an answer sounds like: a switch that took, or something he clicked that did not work.
fn sound(command: &Command, result: Result<(), Failure>) -> Option<Sound> {
    use Command::*;
    let switch = match command {
        Wifi(on) | Bluetooth(on) | Toggle(_, on) | Studio(_, on) | Display(Change::Hdr(on)) => {
            Some(*on)
        }
        StudioLevel(_, flags) => Some(*flags != 0),
        // A muted one is off.
        Mute(muted) | MicMute(muted) | AppMute(_, muted) => Some(!muted),
        _ => None,
    };
    match result {
        Ok(()) => switch.map(on_off),
        // Never ran: he closed the panel, or a game came.
        Err(Failure::Disabled) => None,
        Err(_) => (switch.is_some()
            || matches!(
                command,
                Display(Change::Rate(_) | Change::Scale(_))
                    | PowerPlan(_)
                    | NetTool(_)
                    | DefaultOutput(_)
                    | DefaultInput(_)
                    | ConnectWifi(_)
                    | ConnectDevice(_)
                    | PairDevice(_)
            ))
        .then_some(Sound::Error),
    }
}
fn in_use(list: &[glass_sys::panel_data::Item]) -> Option<&String> {
    list.iter().find(|i| i.connected).map(|i| &i.id)
}
/// Tick `id` alone and give its level; None (nothing changed) when it is not in the list.
fn tick(list: &mut [glass_sys::panel_data::Item], id: &str) -> Option<Option<u8>> {
    let level = list.iter().find(|i| i.id == id)?.level;
    for item in list {
        item.connected = item.id == id;
    }
    Some(level)
}
/// The new default's id (None: it already is), ticked here at once.
fn pick(list: &mut [glass_sys::panel_data::Item], index: usize) -> Option<String> {
    let id = list.get(index).filter(|i| !i.connected)?.id.clone();
    for item in list {
        item.connected = item.id == id;
    }
    Some(id)
}
#[derive(PartialEq, Eq, Hash)]
enum Slider {
    Sound,
    Display,
    App(u32),
}
fn slider_level(command: &Command) -> Option<(Slider, u8)> {
    match command {
        Command::Volume(v) => Some((Slider::Sound, *v)),
        Command::Brightness(v) => Some((Slider::Display, *v)),
        Command::AppVolume(pid, v) => Some((Slider::App(*pid), *v)),
        _ => None,
    }
}
#[test]
fn a_brightness_that_took_says_nothing() {
    let mut s = State::new(Grid::parse(""), Date::new(2026, 12, 1));
    s.live = true;
    let mut read = Snapshot {
        brightness: Some(80),
        ..Default::default()
    };
    s.absorb(read.clone(), Instant::now());
    s.dispatch(Action::Level(Level::Display), 66, |_| true);
    // The screen took the level, but its driver answers with an error.
    s.settle(&Command::Brightness(66), Err(Failure::Failed));
    assert_eq!(s.message, "");
    read.brightness = Some(66);
    s.absorb(read, Instant::now());
    assert_eq!(s.data.brightness, Some(66));
    s.settle(&Command::Brightness(66), Err(Failure::Busy));
    assert_eq!(s.message, "Not while a game is running");
}
#[test]
fn mixer_reconciles_by_identity_after_reorder() {
    use glass_sys::panel_data::App;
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
    let mut stale = s.data.clone();
    stale.apps.reverse();
    s.dispatch(Action::Level(Level::App(0)), 73, |_| true);
    s.dispatch(Action::Level(Level::App(1)), 22, |_| true);
    let now = Instant::now();
    s.absorb(stale.clone(), now);
    assert_eq!((s.data.apps[0].volume, s.data.apps[1].volume), (22, 73));
    s.settle(&Command::AppVolume(4, 73), Err(Failure::Busy));
    s.absorb(stale.clone(), now);
    assert_eq!(s.data.apps[1].volume, 0);
    assert!(s.level_refresh(now + Duration::from_secs(3)).0);
    s.absorb(stale, now + Duration::from_secs(3));
    assert_eq!(s.data.apps[0].volume, 0);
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
        // Its row says so.
        c if c.link() => "",
        NetTool(_) => "Working…",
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
        (NetTool(self::Tool::RenewIp | self::Tool::CopyIp), Unavailable) => "No Wi-Fi connection",
        (NetTool(_), _) => "Didn't finish (cancelled?)",
        (Wifi(_), TimedOut) => "Wi-Fi didn't answer in time",
        (Wifi(_), _) => "Couldn't switch Wi-Fi",
        (Bluetooth(_), TimedOut) => "Bluetooth didn't answer in time",
        (Bluetooth(_), _) => "Couldn't switch Bluetooth",
        (Toggle(system::Toggle::Camera, _), Unavailable) => "Camera access needs admin rights",
        (Toggle(system::Toggle::Captions, _), TimedOut) => "Live Captions didn't answer",
        (Toggle(system::Toggle::Hotspot, _), _) => "Couldn't switch Mobile hotspot",
        (Toggle(system::Toggle::Airplane, _), _) => "Couldn't switch Airplane mode",
        (Toggle(system::Toggle::Saver, _), _) => "Couldn't switch Battery saver",
        (Toggle(..), _) => "Windows didn't take the change",
        (Power(_), _) => "Windows refused: try again",
        (Open(_), _) => "Couldn't open it",
        // Some screens take a level and still answer with an error. The read that follows puts
        // the slider at the real level, so it says itself when nothing changed.
        (Brightness(_), _) => "",
        // glass-sys: Unavailable = G-Helper not running or its mode list changed; Failed =
        // ModePicker failed or G-Helper hadn't shown the new mode within its 2 s wait.
        (PowerPlan(_), Unavailable) => "Open G-Helper to switch modes",
        (PowerPlan(_), _) => "G-Helper is still switching",
        (Tray(..), _) => "That app didn't answer",
        (DefaultOutput(_), _) => "Couldn't switch the speaker",
        (Display(Change::Rate(_)), _) => "The screen didn't take that rate",
        (Display(Change::Hdr(_)), _) => "Couldn't switch HDR",
        (Display(Change::Scale(_)), _) => "Couldn't change the scale",
        (Display(Change::Warmth(_)), _) => "Set warmth once in Windows Settings",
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
    // Every row works by itself; more clicks on it send nothing.
    let of = |s: &State, i: usize| s.links.of(false, &s.data.devices[i]).map(|l| l.1);
    for i in 0..3 {
        assert_eq!(of(&s, i), Some(None));
        s.dispatch(Action::Device(i), 0, |_| panic!("already on its way"));
    }
    assert_eq!(s.message, "", "nothing under the page");
    s.settle(
        &Command::ConnectDevice("b".into()),
        Err(Failure::Unavailable),
    );
    assert_eq!(s.message, "");
    assert_eq!(
        of(&s, 1),
        Some(Some(Err("Switch it on: it connects by itself")))
    );
    // Clicked again after a failure: sent again. Refused by a blocked bar: the row says so.
    s.dispatch(Action::Device(1), 0, |_| false);
    assert_eq!(of(&s, 1), Some(Some(Err("Stopped. Click to try again."))));
    let mut again = false;
    s.dispatch(Action::Device(1), 0, |_| {
        again = true;
        true
    });
    assert!(again && of(&s, 1) == Some(None));
    // A preview sends nothing and leaves nothing waiting.
    s.live = false;
    s.settle(&Command::ConnectDevice("b".into()), Err(Failure::Failed));
    s.dispatch(Action::Device(1), 0, |_| panic!("preview"));
    assert!(of(&s, 1).is_none());
}
#[test]
fn a_page_searches_until_windows_has_finished() {
    let mut s = State::new(Grid::parse(""), Date::new(2026, 12, 1));
    let now = Instant::now();
    assert!(s.search(true, now) && s.busy && !s.search(true, now));
    // A read of the whole panel is no end of the search.
    s.absorb(Snapshot::default(), now);
    assert!(!s.read_done() && s.busy);
    assert!(!s.rows_tick(now) && s.rows_next() == Some(now + SEARCH));
    assert!(s.rows_tick(now + SEARCH) && s.rows_next().is_none());
    assert!(!s.busy);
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
    // One that was turned on elsewhere is the last used once it goes off here.
    s.focus_mode = "sleep".into();
    s.dispatch(Action::FocusMode(3), 0, |_| panic!("focus is local"));
    assert_eq!(
        (s.focus_mode.as_str(), s.last_focus.as_str()),
        ("", "sleep")
    );
    // So is Presenter.
    s.dispatch(Action::Presenter, 0, |_| panic!("presenter is local"));
    assert!(s.presenting);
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
    let of = |s: &State, name: &str| {
        let n = s.data.networks.iter().find(|n| n.name == name);
        s.links.of(true, n.expect("row")).map(|l| l.1)
    };
    let slot = |s: &State, name: &str| {
        let i = s.data.networks.iter().position(|n| n.name == name);
        s.links.slot(true, &s.data.networks, i.expect("row"))
    };
    assert_eq!((s.message, of(&s, "Saved")), ("", Some(None)));
    s.dispatch(Action::Network(slot(&s, "Saved")), 0, |_| {
        panic!("already on its way")
    });
    s.settle(&sent[0], Ok(()));
    assert_eq!((s.message, of(&s, "Saved")), ("", Some(Some(Ok(())))));
    assert!(s.data.networks[0].connected, "before the list says it");
    // Open: joins at once with no key.
    sent.clear();
    s.dispatch(Action::Network(1), 0, |c| {
        sent.push(c);
        true
    });
    assert!(sent == [Command::JoinWifi("Lobby".into(), Secret::new())]);
    s.settle(&sent[0], Err(Failure::TimedOut));
    assert_eq!(
        of(&s, "Lobby"),
        Some(Some(Err("No answer. Move closer and try again.")))
    );
    // Secured and new: the join page, nothing sent yet.
    s.dispatch(Action::Network(2), 0, |_| panic!("asks first"));
    assert!(s.page == Page::Join && of(&s, "Loft").is_none());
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
    s.dispatch(Action::Network(slot(&s, "Loft")), 0, |_| {
        panic!("asks first")
    });
    "12345678".encode_utf16().for_each(|c| {
        s.key(c);
    });
    s.dispatch(Action::Join, 0, |_| true);
    s.settle(&Command::JoinWifi("Loft".into(), Secret::new()), Ok(()));
    assert!(s.page == Page::Wifi && s.join.is_none());
    assert_eq!(of(&s, "Loft"), Some(Some(Ok(()))));
    // A saved network's password changed: its join page opens, but not over a newer click.
    s.dispatch(Action::Network(slot(&s, "Saved")), 0, |_| true);
    s.dispatch(Action::Network(slot(&s, "Lobby")), 0, |_| true);
    s.settle(&Command::ConnectWifi("Saved".into()), Err(Failure::Refused));
    assert!(s.page == Page::Wifi && of(&s, "Lobby") == Some(None));
    s.dispatch(Action::Network(slot(&s, "Saved")), 0, |_| true);
    s.settle(&Command::ConnectWifi("Saved".into()), Err(Failure::Refused));
    assert!(s.page == Page::Join && s.join.as_ref().is_some_and(|j| j.ssid == "Saved"));
    // Windows never answers: the page gives up with the row and can be tried again.
    "abcdefgh".encode_utf16().for_each(|c| {
        s.key(c);
    });
    s.dispatch(Action::Join, 0, |_| true);
    let waits = |s: &State| s.join.as_ref().map(|j| (j.waiting, j.error));
    s.rows_tick(Instant::now());
    assert_eq!(waits(&s), Some((true, "")));
    s.rows_tick(Instant::now() + Duration::from_secs(23));
    let error = "No answer. Move closer and try again.";
    assert_eq!(waits(&s), Some((false, error)));
    // Preview: nothing sent, nothing left waiting.
    s.live = false;
    s.dispatch(Action::Join, 0, |_| panic!("preview"));
    assert!(s.join.as_ref().is_some_and(|j| !j.waiting) && of(&s, "Saved").is_none());
}
#[test]
fn a_late_wrong_password_leaves_the_page_being_read() {
    let mut s = State::new(Grid::parse(""), Date::new(2026, 12, 1));
    s.live = true;
    s.open(Page::Wifi);
    wifi_rows(&mut s);
    s.dispatch(Action::Network(0), 0, |_| true);
    s.open(Page::Logo);
    s.settle(&Command::ConnectWifi("Saved".into()), Err(Failure::Refused));
    assert!(s.page == Page::Logo && s.join.is_none() && s.message.is_empty());
    let end = Some(Err("Wrong password. Check it and try again."));
    assert_eq!(s.links.any(true).map(|l| l.1), Some(end));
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
    assert!(!s.energy_arrived());
    fill(&s.energy, &s.energy_new, None, |_| None, &|| {});
    assert!(!s.energy_arrived(), "nothing came");
    let none = Some(Ok(vec![]));
    fill(&s.energy, &s.energy_new, none, |_| None, &|| {});
    assert_eq!(
        s.energy.lock().ok().as_deref(),
        Some(&Energy::Ready(vec![]))
    );
    assert!(s.energy_arrived());
    assert!(!s.energy_arrived());
}
/// A Store app's icon takes seconds: the list is on the page before it is asked for.
#[test]
fn the_energy_list_does_not_wait_for_a_slow_icon() {
    let (slot, new) = (Mutex::new(Energy::Loading), AtomicBool::new(false));
    let (seen, woken) = (std::cell::Cell::new(0), std::cell::Cell::new(0));
    let app = Use {
        display: Some("App".into()),
        exe: None,
        family: Some("App_1".into()),
        share: 0.5,
    };
    let icon = |_: &Use| {
        let ready = matches!(slot.lock().as_deref(), Ok(Energy::Ready(rows)) if rows.len() == 1);
        assert!(ready && woken.get() == 1, "still loading");
        seen.set(seen.get() + 1);
        None
    };
    let wake = || woken.set(woken.get() + 1);
    fill(&slot, &new, Some(Ok(vec![app.clone()])), icon, &wake);
    assert_eq!((seen.get(), woken.get()), (1, 2));
    // The last list is on the page: its icons stay, one swap.
    fill(&slot, &new, Some(Ok(vec![app])), |_| None, &wake);
    assert_eq!(woken.get(), 3);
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
#[test]
fn the_glass_tile_shows_the_one_value_100_clear() {
    let mut s = State::new(Grid::parse(""), Date::new(2026, 12, 1));
    // Another Glass process moved it while this panel is open.
    glass_sys::tint::force_liquid(Some(30));
    s.live = true;
    let shown = s.level_now(Level::Glass);
    glass_sys::tint::force_liquid(None);
    assert_eq!(shown, Some(30));
}
/// The page opens on the last list while the next is read, but never on one from hours ago.
#[test]
fn the_last_energy_list_stays_while_the_next_is_read() {
    let mut s = crate::fixtures::sample();
    let asked = Instant::now();
    let row = EnergyRow {
        name: "a".into(),
        share: "50 %".into(),
        icon: None,
    };
    let list = Energy::Ready(vec![row]);
    let put = |s: &State, e: &Energy| *s.energy.lock().expect("lock") = e.clone();
    let shown = |s: &State| s.energy.lock().expect("lock").clone();
    s.await_energy(asked);
    assert_eq!(shown(&s), Energy::Loading, "the first time");
    s.energy_asked = Some(asked);
    put(&s, &list);
    s.await_energy(asked + Duration::from_secs(400));
    assert_eq!(shown(&s), list);
    s.await_energy(asked + Duration::from_secs(3600));
    assert_eq!(shown(&s), Energy::Loading, "none of it is the last hour's");
    for e in [Energy::NeedsHelper, Energy::Ready(vec![])] {
        put(&s, &e);
        s.await_energy(asked);
        assert_eq!(shown(&s), Energy::Loading, "tried again");
    }
}
/// A live panel with the sample's screen, and what a click sends.
#[cfg(test)]
fn live_sample() -> State {
    let mut s = crate::fixtures::sample();
    s.live = true;
    s
}
#[cfg(test)]
fn click(s: &mut State, action: Action, value: u8) -> Option<Command> {
    let mut out = None;
    s.dispatch(action, value, |c| {
        out = Some(c);
        true
    });
    out
}
#[test]
fn a_late_read_keeps_the_picked_rate() {
    let mut s = live_sample();
    let mut old = s.system.clone();
    old.device.clear(); // the short read
    let pick = Command::Display(Change::Rate(60));
    assert!(click(&mut s, Action::Rate(60), 0).as_ref() == Some(&pick));
    let again = click(&mut s, Action::Rate(60), 0);
    assert!(again.is_none(), "it is that already");
    let hz = |s: &State| s.system.display.as_ref().expect("screen").hz;
    let now = Instant::now();
    s.absorb_system(old.clone(), now);
    assert_eq!(hz(&s), 60);
    s.settle(&pick, Ok(()));
    let mut read = old.clone();
    read.display.as_mut().expect("screen").hz = 60;
    s.absorb_system(read.clone(), now);
    assert_eq!(hz(&s), 60);
    // Only the screen changed: drawn again. A read without it keeps the last one.
    assert!(s.absorb_system(old.clone(), now));
    read.display = None;
    assert!(!s.absorb_system(read, now) && hz(&s) == 120);
    // Never answered: Windows' word counts again.
    click(&mut s, Action::Rate(60), 0);
    s.absorb_system(old, now + SWITCHING + Duration::from_secs(1));
    assert_eq!(hz(&s), 120);
}
#[test]
fn a_refused_pick_goes_back_and_says_why() {
    let mut s = live_sample();
    let refuse = |s: &mut State, action, value| {
        let sent = click(s, action, value).expect("command");
        s.settle(&sent, FAILED);
        s.message
    };
    assert_eq!(
        refuse(&mut s, Action::Rate(60), 0),
        "The screen didn't take that rate"
    );
    assert_eq!(refuse(&mut s, Action::Hdr, 0), "Couldn't switch HDR");
    assert_eq!(
        refuse(&mut s, Action::Scale(150), 0),
        "Couldn't change the scale"
    );
    let warm = Action::Level(Level::Warmth);
    assert_eq!(
        refuse(&mut s, warm, 80),
        "Set warmth once in Windows Settings"
    );
    assert!(s.system.display == crate::fixtures::sample().system.display);
    // Two picks, the older answer late: the newer one stays, and refused it is the first again.
    click(&mut s, warm, 60);
    click(&mut s, warm, 70);
    s.settle(&Command::Display(Change::Warmth(60)), FAILED);
    assert_eq!(s.level_now(Level::Warmth), Some(70));
    s.settle(&Command::Display(Change::Warmth(70)), FAILED);
    assert_eq!(s.level_now(Level::Warmth), Some(48));
}
#[test]
fn warmth_moves_in_steps_of_five() {
    let mut s = live_sample();
    let warm = Action::Level(Level::Warmth);
    let sent: Vec<_> = (0..=100).filter_map(|v| click(&mut s, warm, v)).collect();
    assert!(sent.len() <= 21, "{}", sent.len());
    let step = |c: &Command| matches!(c, Command::Display(Change::Warmth(v)) if v % 5 == 0);
    assert!(sent.iter().all(step));
    assert_eq!(s.level_now(Level::Warmth), Some(100));
}
#[test]
fn a_preview_never_sends_a_display_command() {
    let mut s = crate::fixtures::sample();
    for (action, value) in [
        (Action::Rate(60), 0),
        (Action::Hdr, 0),
        (Action::Scale(150), 0),
        (Action::Level(Level::Warmth), 90),
        (Action::StudioLevel(0, 2), 0),
        (Action::Launch(Launch::Mirror), 0),
        (Action::Launch(Launch::Prompter), 0),
        (Action::Launch(Launch::NightLight), 0),
    ] {
        s.dispatch(action, value, |_| panic!("a command from a preview"));
    }
}
#[test]
fn a_studio_choice_lights_and_switches_its_effect() {
    let mut s = live_sample();
    let flags = s.studio_levels[0][2].flags;
    let lit = |s: &State| s.studio_levels[0].iter().position(|l| l.now);
    let sent = click(&mut s, Action::StudioLevel(0, 2), 0);
    assert!(sent == Some(Command::StudioLevel(0, flags)));
    assert!(lit(&s) == Some(2) && s.data.studio[0] == Some(true));
    assert!(click(&mut s, Action::StudioLevel(0, 2), 0).is_none());
    click(&mut s, Action::StudioLevel(0, 0), 0);
    assert!(lit(&s) == Some(0) && s.data.studio[0] == Some(false));
    click(&mut s, Action::Studio(0), 0);
    assert!(lit(&s).is_none() && s.data.studio[0] == Some(true));
    assert!(click(&mut s, Action::StudioLevel(9, 0), 0).is_none());
}
#[test]
fn a_switch_sounds_like_its_answer() {
    use system::Toggle::Camera;
    let on = Command::Toggle(Camera, true);
    assert_eq!(sound(&on, Ok(())), Some(Sound::ToggleOn));
    assert_eq!(sound(&on, FAILED), Some(Sound::Error), "not the on sound");
    let off = Command::Toggle(Camera, false);
    assert_eq!(sound(&off, Ok(())), Some(Sound::ToggleOff));
    assert_eq!(sound(&Command::Mute(true), Ok(())), Some(Sound::ToggleOff));
    // Never ran; a slider; a pick that is no switch.
    assert_eq!(sound(&on, Err(Failure::Disabled)), None);
    for quiet in [Command::Volume(3), Command::Display(Change::Warmth(5))] {
        assert!(sound(&quiet, Ok(())).is_none() && sound(&quiet, FAILED).is_none());
    }
    let rate = Command::Display(Change::Rate(60));
    assert_eq!(sound(&rate, Ok(())), None);
    assert_eq!(sound(&rate, FAILED), Some(Sound::Error));
    // Only what he clicked here: asked once, answered once.
    let mut s = live_sample();
    click(&mut s, Action::Toggle(Camera), 0).expect("sent");
    assert_eq!(s.asked.len(), 1);
    let sent = s.asked[0].clone();
    s.settle(&off, Ok(()));
    s.settle(&sent, Ok(()));
    assert!(s.asked.is_empty());
}
#[test]
fn the_prompter_opens_its_script_first() {
    assert_eq!(prompter(&None), "prompter-edit");
    assert_eq!(prompter(&Some(0)), "prompter-edit");
    assert_eq!(prompter(&Some(12)), "prompter");
}
#[test]
fn a_store_app_is_found_by_its_package() {
    let ids = ["Chrome", "Pkg_1!Helper", "pkg_1!App", "Claude_2!Claude"];
    let of = |f| store_app(f, ids.into_iter());
    assert_eq!(of("Pkg_1"), Some("pkg_1!App"));
    assert_eq!(of("Claude_2"), Some("Claude_2!Claude"));
    assert_eq!(of("Chrome"), None);
}
