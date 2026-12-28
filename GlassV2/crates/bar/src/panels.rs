use crate::*;
use control_center::{
    fixtures::{PAGES, sample},
    render::render,
    state::State,
    ui::{Page, Theme},
};
use glass_ui::{Material, Node, Paint, Ui};
pub fn theme(s: &Settings, r: Route) -> Theme {
    palette(s, r, s.enabled(LIGHT))
}
/// The bar's pill style is independent from Control Center and the Glass menu: those take the
/// tone of what they open over.
pub fn panel_theme(s: &Settings, r: Route, tone: glass_ui::Tone) -> Theme {
    palette(s, r, tone == glass_ui::Tone::Light)
}
fn palette(s: &Settings, r: Route, light: bool) -> Theme {
    let mut t = Theme::new(
        light,
        Material {
            wash: s.menu_wash(r),
            frosted: s.frosted,
            squircle: s.squircle,
            active: false,
        },
    );
    if s.enabled(OUTLINE) {
        t.line = if light { 0x490e1a32 } else { 0x63ffffff }
    }
    if s.enabled(BUBBLES) {
        t.tile = if light { 0xe0ffffff } else { 0x69616a79 }
    }
    t
}
#[test]
#[ignore = "Synthetic light and dark CC and notification panels at 200 percent"]
fn edge_panel_pictures() -> Result<()> {
    use glass_sys::tint;
    use glass_ui::{Input, Kind, diagnostics::Observer};
    use std::time::{Duration, Instant};
    let ui = Ui::new_proof()?;
    let dir = std::path::PathBuf::from(std::env::var_os("GLASS_LEVEL_PICTURES").expect("output"));
    std::fs::create_dir_all(&dir)?;
    tint::set_liquid(100);
    tint::draw_as(Some(tint::Surface::Menus));
    for (tone, base, looks) in [("light", 0xffe0e9fe, LIGHT), ("dark", 0xff142344, 0)] {
        let mut cc = sample();
        cc.open(Page::Center);
        let settings = Settings {
            looks,
            ..Default::default()
        };
        let control = render(&ui, &cc, theme(&settings, Route::Center), 756)?.tree;
        let (_, center) = crate::center::comparison(&ui, base, Material::default())?.remove(0);
        for (name, panel) in [("CC", control), ("NC", center)] {
            let (w, h) = panel.size();
            let mut kids = vec![];
            for x in (0..w + 48).step_by(32) {
                let argb = if x % 64 == 0 { base } else { 0xff418ed9 };
                kids.push((
                    x,
                    0,
                    Node::leaf(
                        32.min(w + 48 - x),
                        h + 48,
                        Paint::Rect {
                            argb,
                            radius: 0.,
                            border: None,
                        },
                    )?,
                ));
            }
            kids.push((24, 24, panel));
            let scene = Node::leaf(w + 48, h + 48, Paint::Empty)?.with_children(kids)?;
            let host = ui.host(Kind::Bar, &scene, 200, false)?;
            let mut obs = Observer::proof(&host)?;
            let path = dir.join(format!("{name}-{tone}.png"));
            let start = Instant::now();
            loop {
                Input::pump(&mut [])?;
                Input::wait(&host, Duration::from_millis(12))?;
                if start.elapsed() > Duration::from_millis(240) && obs.save_fixture(&path)? {
                    break;
                }
                assert!(start.elapsed() < Duration::from_secs(3));
            }
        }
    }
    tint::draw_as(None);
    Ok(())
}
#[test]
#[ignore = "hidden renders: GLASS_LENS_PICTURES=<folder>"]
fn lens_pictures() -> Result<()> {
    use glass_sys::tint;
    let ui = Ui::new_proof()?;
    for panel in ["control-center", "notification-center", "wifi-menu"] {
        let saved = glass_ui::diagnostics::lens_pictures(&ui, panel, |bright| {
            tint::draw_as(Some(tint::Surface::Menus));
            let settings = Settings {
                looks: if bright { LIGHT } else { 0 },
                ..Default::default()
            };
            if panel == "notification-center" {
                let base = if bright { 0xffe0e9fe } else { 0xff142344 };
                let (_, center) =
                    crate::center::comparison(&ui, base, Material::default())?.remove(0);
                return Ok(center);
            }
            let mut cc = sample();
            let (page, route) = if panel == "wifi-menu" {
                (Page::Wifi, Route::Wifi)
            } else {
                (Page::Center, Route::Center)
            };
            cc.open(page);
            Ok::<_, Box<dyn std::error::Error>>(
                render(&ui, &cc, theme(&settings, route), 756)?.tree,
            )
        })?;
        saved.iter().for_each(|name| println!("{name}"));
    }
    tint::draw_as(None);
    Ok(())
}
pub fn pictures(dir: &std::path::Path) -> Result<usize> {
    std::fs::create_dir_all(dir)?;
    let ui = Ui::new()?;
    let mut count = 0;
    for scale in [100, 125, 150, 175, 200] {
        let mut shot = |name: &str, s: &State, looks: u8, limit| -> Result<()> {
            let prefs = Settings {
                looks,
                ..Default::default()
            };
            let tree = render(&ui, s, theme(&prefs, Route::Center), limit)?.tree;
            let (w, h) = tree.size();
            let bg = crate::draw::wallpaper(w, h)?;
            let root =
                Node::leaf(w, h, Paint::Empty)?.with_children(vec![(0, 0, bg), (0, 0, tree)])?;
            glass_ui::diagnostics::png(
                &dir.join(format!("{name}-{scale}.png")),
                (w * scale + 50) / 100,
                (h * scale + 50) / 100,
                ui.offscreen(&root, scale)?,
            )?;
            count += 1;
            Ok(())
        };
        for page in PAGES {
            let mut s = sample();
            s.open(page);
            let name = page.name().to_lowercase();
            let name = name
                .split(|c: char| !c.is_alphanumeric())
                .filter(|w| !w.is_empty())
                .collect::<Vec<_>>()
                .join("-");
            shot(&name, &s, 0, 756)?;
            shot(&format!("{name}-light"), &s, LIGHT, 756)?;
        }
        let mut s = sample();
        s.open(Page::Center);
        s.editing = true;
        shot("editing", &s, 0, 756)?;
        s.picked = Some(control_center::grid::Tile::Studio);
        shot("picked", &s, 0, 756)?;
        s.open(Page::Calendar);
        s.calendar.week = true;
        shot("week", &s, LIGHT, 756)?;
        s.open(Page::Apps);
        s.path.push(0);
        shot("file", &s, 0, 756)?;
        s.open(Page::Battery);
        s.plans = true;
        shot("plans", &s, 0, 756)?;
        s.open(Page::Wifi);
        s.busy = true;
        shot("searching", &s, 0, 756)?;
        s.open(Page::Center);
        s.busy = false;
        s.scroll = 1;
        shot("overflow", &s, LIGHT, 354)?;
        s.open(Page::Sound);
        for looks in 0..32 {
            shot(&format!("sound-{looks:02}"), &s, looks, 756)?
        }
    }
    Ok(count)
}
use control_center::{
    calendar::Date,
    grid::Grid,
    ui::{Action, Frame, Level},
};
use glass_sys::controls::{Command, Worker};
use glass_ui::{Event, Host};

pub(crate) fn page(route: Route) -> Option<Page> {
    Some(match route {
        Route::Wifi => Page::Wifi,
        Route::Bluetooth => Page::Bluetooth,
        Route::Sound => Page::Sound,
        Route::Battery => Page::Battery,
        Route::App => Page::Apps,
        Route::Clock => Page::Calendar,
        Route::Center => Page::Center,
        Route::Focus => Page::Focus,
        Route::Logo => Page::Logo,
        Route::Tray => Page::Tray,
        Route::AppGlass => Page::AppGlass,
        _ => return None,
    })
}
/// Writes happen in the real shell (`--shell` runs the bar on its "shell-bar" thread) unless
/// `live_controls=0`; previews and tests stay read-only unless `live_controls=1`.
pub(crate) fn live(s: &Settings) -> bool {
    live_in(s, std::thread::current().name() == Some("shell-bar"))
}
fn live_in(s: &Settings, shell: bool) -> bool {
    match s.options.get("live_controls").map(String::as_str) {
        Some("1") => true,
        Some("0") => false,
        _ => shell,
    }
}
pub(crate) fn day(t: Time) -> Date {
    Date::new(t.year, t.month, t.day)
}
pub(crate) fn initial(s: &Settings, time: Time) -> State {
    let mut state = State::new(
        Grid::saved(s.options.get("cc_layout").map_or("", String::as_str)),
        day(time),
    );
    state.essentials = s.options.get("logo_essentials").is_some_and(|v| v == "1");
    state.calendar.week = s.options.get("cal_week").is_some_and(|v| v == "1");
    state.live = live(s);
    if state.live {
        crate::center::load_focus(&mut state);
    }
    state
}
pub(crate) fn same_style(a: &Settings, b: &Settings) -> bool {
    let keep = |(k, _): &(&String, &String)| {
        !matches!(
            k.as_str(),
            "cc_layout" | "cal_week" | "logo_essentials" | "bar_app_glass"
        )
            // A lyric timing fix, saved by the open music card itself.
            && !k.starts_with("lyrics_offset_")
    };
    a.options
        .iter()
        .filter(keep)
        .eq(b.options.iter().filter(keep))
}
/// Inline bar labels open submenus by position. Keep one-click leaf actions
/// (including window controls) exclusively inside the app-name dropdown.
pub(crate) fn menu_labels(menus: &[glass_sys::app_menus::Menu]) -> Vec<String> {
    menus
        .iter()
        .take(6)
        .take_while(|m| !m.children.is_empty())
        .map(|m| m.label.clone())
        .collect()
}
/// The titles that lead to the list at `path`.
fn titles<'a>(mut menus: &'a [glass_sys::app_menus::Menu], path: &[usize]) -> Vec<&'a str> {
    let mut out = Vec::new();
    for &i in path {
        let Some(m) = menus.get(i) else { break };
        out.push(m.label.as_str());
        menus = &m.children;
    }
    out
}
/// An app that never answers opens its menu without its rows, Windows the logo menu with the
/// numbers of last time, its meters read at the press (ms). A reading that lands later leaves
/// the open menu's numbers as they are (`settled`).
const MENU_WAIT: u64 = 1000;
/// The app menu's rows are read at the click, the logo menu's numbers at the press. It opens
/// once they are here, at its final size; before, it opened empty and grew, or with old
/// numbers that switched. Until then it holds the time it waits to.
#[derive(Default)]
pub(crate) struct MenuWait(Option<u64>);
impl MenuWait {
    /// `wanted`: its title was clicked and it is not up yet; `ask` starts the read (false: it
    /// cannot be read).
    pub(crate) fn step(&mut self, wanted: bool, now: u64, ask: impl FnOnce() -> bool) {
        if !wanted {
            self.0 = None;
        } else if self.0.is_none() {
            self.0 = Some(if ask() { now + MENU_WAIT } else { 0 });
        }
    }
    fn answered(&mut self) {
        self.0 = self.0.map(|_| 0);
    }
    /// Until when it stays closed; rows read ahead (`known`) open it at once.
    pub(crate) fn until(&self, known: bool, now: u64) -> Option<u64> {
        self.0.filter(|&t| !known && now < t)
    }
}
#[test]
fn the_app_menu_opens_with_its_rows_not_before() {
    let mut w = MenuWait::default();
    w.step(false, 10, || panic!("nobody clicked"));
    assert_eq!(w.until(false, 10), None);
    w.step(true, 10, || true);
    assert_eq!(
        w.until(false, 10),
        Some(1010),
        "it would open empty and grow"
    );
    assert_eq!(w.until(true, 10), None, "read ahead: at once");
    w.step(true, 60, || panic!("asked once"));
    w.answered();
    assert_eq!(w.until(false, 60), None);
    // It is up; the next click reads again. No answer: it opens all the same.
    w.step(false, 90, || panic!("up"));
    w.step(true, 100, || true);
    assert!(w.until(false, 1099).is_some() && w.until(false, 1100).is_none());
    // Nothing to read (one of our own windows has the front).
    w.step(false, 2000, || true);
    w.step(true, 2000, || false);
    assert_eq!(w.until(false, 2000), None);
}
#[test]
fn an_open_title_keeps_its_list_when_the_rows_are_read_again() {
    use glass_sys::app_menus::Menu;
    let menu = |label: &str, children| Menu {
        label: label.into(),
        enabled: true,
        children,
        command: None,
    };
    let rows = |last: &str| {
        vec![
            menu("File", vec![menu("Open", vec![])]),
            menu("Window controls", vec![menu(last, vec![])]),
        ]
    };
    let (before, after) = (rows("Maximize"), rows("Restore"));
    assert!(before != after && titles(&before, &[0]) == titles(&after, &[0]));
    assert_ne!(titles(&before, &[1, 0]), titles(&after, &[1, 0]));
    assert_ne!(titles(&before, &[0]), titles(&after[1..], &[0]));
    assert_ne!(titles(&before, &[0]), titles(&[], &[0]));
}
/// [`refresh`] for a page that opens: the logo menu waited for its numbers ([`MenuWait`]), and
/// a second reading would change them on screen.
pub(crate) fn reopen(w: &Worker, s: &mut State, settings: &Settings) {
    if s.page == Page::Logo {
        s.busy = w.request();
    } else {
        refresh(w, s, false, settings)
    }
}
pub(crate) fn refresh(w: &Worker, s: &mut State, menu: bool, settings: &Settings) {
    s.busy = if menu { w.request_menus() } else { w.request() };
    // The switches and the logo menu read Windows' state on their own thread.
    if matches!(
        s.page,
        Page::Center
            | Page::Logo
            | Page::Confirm
            | Page::Battery
            | Page::Power
            | Page::Buttons
            | Page::Display
    ) {
        w.request_system(matches!(s.page, Page::Logo | Page::Confirm));
    }
    if s.page == Page::Tray {
        let icons = crate::tray_sorted(settings, glass_sys::controls::tray::icons());
        let kept = crate::tray_kept(settings, &icons);
        s.tray = overflow(settings, icons, kept);
    }
    if !s.busy {
        s.message = "Unavailable"
    }
}
/// The chevron's page lists only the icons the bar has no room for (V1): with inline
/// icons on ("Always" or "On hover") the first `TRAY_MAX` sit in the bar, never twice.
/// The chevron's page: the icons after the first `kept` (at most TRAY_MAX) the bar may show.
pub(crate) fn overflow<T>(s: &Settings, mut icons: Vec<T>, kept: usize) -> Vec<T> {
    if matches!(
        s.options.get("bar_tray").map(String::as_str),
        Some("always" | "hover")
    ) {
        icons.drain(..kept.min(icons.len()).min(crate::TRAY_MAX));
    }
    icons
}
#[test]
fn chevron_page_skips_inline_icons() {
    let mut s = Settings::default();
    assert_eq!(
        overflow(&s, (0..8).collect(), 8),
        (0..8).collect::<Vec<_>>()
    );
    s.options.insert("bar_tray".into(), "hover".into());
    assert_eq!(overflow(&s, (0..8).collect(), 8), vec![6, 7]);
    assert!(overflow(&s, vec![1, 2], 2).is_empty());
    // Two unpinned apps: only the first three show in the bar.
    assert_eq!(overflow(&s, (0..5).collect(), 3), vec![3, 4]);
}
#[test]
fn unpinned_tray_icons_wait_behind_the_chevron() {
    use glass_sys::controls::tray::Icon;
    let icon = |exe: &str| Icon {
        key: exe.into(),
        tip: String::new(),
        exe: exe.into(),
        image: None,
        inverted: None,
    };
    let mut s = Settings::default();
    let (pins, hidden) = crate::tray_pin(&s, r"C:\A\Steam.exe", false);
    assert_eq!((pins.as_str(), hidden.as_str()), ("", "Steam.exe"));
    s.options.insert("tray_hidden".into(), hidden);
    let icons = crate::tray_sorted(
        &s,
        vec![
            icon(r"C:\A\steam.EXE"),
            icon(r"C:\B\one.exe"),
            icon(r"C:\C\two.exe"),
        ],
    );
    let order: Vec<_> = icons.iter().map(|i| i.exe.as_str()).collect();
    assert_eq!(order, [r"C:\B\one.exe", r"C:\C\two.exe", r"C:\A\steam.EXE"]);
    assert_eq!(crate::tray_kept(&s, &icons), 2);
    // Pinned back: out of tray_hidden, into tray_pins (V1 PinTray).
    assert_eq!(
        crate::tray_pin(&s, r"C:\A\steam.exe", true),
        ("steam.exe".into(), String::new())
    );
}
/// The logo menu that is up keeps its numbers: a late reading must not switch them under
/// the pointer (B102). `up`: it is on screen.
fn settled(
    new: &mut glass_sys::controls::system::Status,
    old: &glass_sys::controls::system::Status,
    up: bool,
) {
    if up && !new.device.is_empty() && !old.device.is_empty() {
        new.meters = old.meters.clone();
        new.recent = old.recent.clone();
        new.line = old.line.clone();
    }
}
#[test]
fn the_open_logo_menu_keeps_its_numbers() {
    use glass_sys::controls::system::{Meter, Status};
    let status = |device: &str, full: f32| Status {
        device: device.into(),
        line: format!("up {full}"),
        meters: std::array::from_fn(|_| Meter {
            fraction: Some(full),
            detail: String::new(),
        }),
        toggles: [Some(full > 0.63); 8],
        ..Status::default()
    };
    let old = status("G14", 0.64);
    for (old, up, kept) in [
        (&old, true, true),
        (&old, false, false),
        (&status("", 0.), true, false),
    ] {
        let mut new = status("G14", 0.62);
        settled(&mut new, old, up);
        assert_eq!(new.meters[0].fraction == Some(0.64), kept);
        assert_eq!(new.line == "up 0.64", kept);
        // The switches are always today's.
        assert_eq!(new.toggles, [Some(false); 8]);
    }
    // A read that cannot be asked for holds nothing back.
    let mut wait = MenuWait::default();
    wait.step(true, 10, || false);
    assert_eq!(wait.until(false, 10), None);
}
/// The microphones a panel read came with (6).
fn inputs(s: &mut State, update: &glass_sys::controls::Update) -> bool {
    let list = update.inputs.as_ref();
    list.is_some_and(|l| s.absorb_inputs(l.clone()))
}
pub(crate) fn sync(
    w: &Worker,
    s: &mut State,
    d: &mut Data,
    settings: &Settings,
    open: bool,
    [menu_wait, logo_wait]: [&mut MenuWait; 2],
) -> bool {
    let now = std::time::Instant::now();
    if s.pressed.is_some() {
        return false;
    }
    // The Battery page's energy list arrives on its own thread; redraw once when it lands.
    let energy = s.energy_arrived() | s.focus_apps.poll();
    let Some(update) = w.try_take() else {
        return energy;
    };
    // A normal reopen keeps the last snapshot. Only the radio pages draw a busy
    // indicator, so identical background reads need no new tree for the others.
    // A wheel step on a bar icon changes nothing here by itself; an open panel reads again so
    // its slider follows.
    let asked = || update.done.iter().filter(|(c, _)| !c.is_step());
    let mut changed = energy || asked().next().is_some();
    changed |= inputs(s, &update);
    if open && update.done.iter().any(|(c, r)| c.is_step() && r.is_ok()) {
        w.request();
    }
    if let Some(snapshot) = update.data {
        changed |= s.absorb(snapshot, now);
        changed |= s.read_done() && matches!(s.page, Page::Wifi | Page::Bluetooth);
    }
    if let Some(networks) = update.networks {
        changed |= s.take_rows(true, networks, now);
    }
    if let Some(devices) = update.devices {
        changed |= s.take_rows(false, devices, now);
    }
    if let Some(on) = update.scanning {
        changed |= s.search(on, now);
    }
    if let Some(mut status) = update.system {
        // (A reading without the logo menu's part has no device.)
        if !status.device.is_empty() {
            logo_wait.answered();
        }
        settled(&mut status, &s.system, open && s.page == Page::Logo);
        changed |= s.absorb_system(status, now);
    }
    if let Some(menus) = update.menus {
        changed = true;
        menu_wait.answered();
        d.menu_labels = menu_labels(&menus);
        // (The open list stays while its titles do: "Maximize" may be "Restore" by now.)
        if titles(&s.menus, &s.path) != titles(&menus, &s.path) {
            s.path.clear();
            s.scroll = 0;
        }
        s.menus = menus;
        if s.page == Page::Apps {
            s.busy = false
        }
    }
    if asked().any(|(c, r)| tray_failed(c, r)) {
        // The bar reads the icons again, so a dead one goes.
        d.tray_rev = u64::MAX;
        changed = true;
    }
    let failed = asked().any(|(c, r)| r.is_err() && !c.link());
    for (command, result) in asked() {
        s.settle(command, *result);
    }
    if failed {
        // Show Windows' real state after a failure (the switch already flipped back).
        let message = s.message;
        refresh(w, s, false, settings);
        s.message = message;
    } else if asked().any(|(c, r)| r.is_err() && c.link()) {
        // (A row's own failure is no search: only the real state is read again.)
        w.request();
    }
    changed
}
/// What the radios' tile and rows show of a status snapshot.
pub(crate) fn radios(d: &Data) -> impl PartialEq + use<> {
    (
        (d.wifi, d.wifi_enabled, d.wifi_local_only),
        (d.bluetooth, d.bluetooth_clients),
    )
}
/// The live list the open page needs, if any. Nothing watches while menus are closed.
pub(crate) fn watching(s: &State) -> Option<glass_sys::controls::Watch> {
    use glass_sys::controls::Watch;
    match s.page {
        Page::Wifi if s.data.wifi != Some(false) => Some(Watch::Wifi),
        Page::Bluetooth if s.data.bluetooth != Some(false) => Some(Watch::Bluetooth),
        _ => None,
    }
}
/// Whether Escape goes back a page instead of closing the menu.
/// A menu opened from its bar title closes: the list above it was never shown.
pub(crate) fn escape_backs(s: &State, title: Option<usize>) -> bool {
    s.back() && !(s.page == Page::Apps && title.is_some_and(|i| s.path == [i]))
}
/// Opening a page that shows Focus reads its saved state again.
pub(crate) fn reads_focus(live: bool, page: Page) -> bool {
    live && matches!(page, Page::Center | Page::Focus)
}
/// A tray click that could not be sent: the icon is likely gone.
pub(crate) fn tray_failed(
    c: &Command,
    r: &std::result::Result<(), glass_sys::controls::Failure>,
) -> bool {
    matches!(c, Command::Tray(..)) && r.is_err()
}
/// The names a status tooltip adds (V1 StatusTip).
pub(crate) fn tip_detail(r: Route, d: &glass_sys::panel_data::Snapshot) -> String {
    let list = match r {
        Route::Wifi => &d.networks,
        Route::Sound => &d.outputs,
        Route::Bluetooth => &d.devices,
        _ => return String::new(),
    };
    let names: Vec<String> = list
        .iter()
        .filter(|i| i.connected)
        .take(4)
        .map(|i| match i.level.filter(|_| r == Route::Bluetooth) {
            Some(level) => format!("{} · {level}%", i.name),
            None => i.name.clone(),
        })
        .collect();
    names.join(", ")
}
/// What a slider shows now (None: unavailable).
pub(crate) fn level_value(s: &State, level: Level) -> Option<u8> {
    s.level_now(level)
}
pub(crate) enum Change {
    Menu(glass_sys::app_menus::Command),
    None,
    Close,
    /// True when the slider's whole percent changed.
    Drag(bool),
    Act(Action),
}
pub(crate) fn input(
    frame: &Frame,
    host: &Host,
    x: f32,
    event: &Event,
    state: &mut State,
    motion: glass_ui::Motion,
    submit: impl FnOnce(Command) -> bool,
) -> Result<Change> {
    match *event {
        Event::Focus(id) => state.focus = Some(id),
        Event::Press(_) | Event::Hover(_) | Event::Close => state.focus = None,
        _ => {}
    }
    let action = match *event {
        Event::Close => return Ok(Change::Close),
        // The Wi-Fi join page's password field (nothing else types); Enter joins. Never logged.
        Event::Character(c) => match state.key(c) {
            Some(a) => a,
            None => return Ok(Change::None),
        },
        // Right click on a tray icon: the app's own menu.
        Event::Context(id) => match frame.find(id).map(|h| h.action) {
            Some(Action::TrayIcon(i, _)) => Action::TrayIcon(i, true),
            // On an app's speaker or slider: only that app makes sound, or all again.
            Some(Action::AppMute(i) | Action::Only(i) | Action::Level(Level::App(i))) => {
                Action::Only(i)
            }
            _ => return Ok(Change::None),
        },
        Event::Cancel => {
            state.pressed = None;
            return Ok(Change::None);
        }
        Event::Hover(id) => {
            state.hover = id;
            return Ok(Change::None);
        }
        Event::Focus(id) => {
            state.hover = Some(id);
            return Ok(Change::None);
        }
        Event::Press(id) | Event::Activate(id) | Event::Release(id) | Event::Drag(id, ..) => {
            let held = state.pressed == Some(id);
            let press = matches!(event, Event::Press(_));
            let drag = matches!(event, Event::Drag(..));
            if press {
                state.pressed = Some(id)
            } else if !drag {
                state.pressed = None
            }
            let Some(hit) = frame.find(id) else {
                return Ok(Change::None);
            };
            if let Action::Level(level) = hit.action {
                if !held && !press {
                    return Ok(Change::None);
                }
                let fraction = ((x - hit.r.x as f32) / hit.r.w as f32).clamp(0., 1.);
                if drag || matches!(event, Event::Release(_)) {
                    // Only drags emit Release. Never start a fresh glide on lift-off.
                    host.fill_track(id + 1, fraction)?;
                } else {
                    // A click jumps: glide there (H-B2-3); the re-render keeps the glide.
                    host.fill_track_to(id + 1, fraction, 120., glass_ui::Curve::Out, motion)?;
                }
                let before = level_value(state, level);
                state.dispatch(hit.action, hit.level(x), submit);
                return Ok(if drag || press {
                    Change::Drag(level_value(state, level) != before)
                } else {
                    Change::Act(hit.action)
                });
            }
            if !matches!(event, Event::Activate(_)) {
                return Ok(Change::None);
            }
            hit.action
        }
        _ => return Ok(Change::None),
    };
    if matches!(action, Action::Close) {
        return Ok(Change::Close);
    }
    if let Action::AppMenu(i) = action
        && state.live
        && !cfg!(test)
        && let Some(item) = state.menu().get(i)
        && item.enabled
        && item.children.is_empty()
        && let Some(command) = item.command.clone()
    {
        return Ok(Change::Menu(command));
    }
    let extending = state.focus_until > 0;
    state.dispatch(action, 0, submit);
    if state.live && !cfg!(test) {
        match action {
            Action::FocusTimer(i) => crate::center::timed_focus(
                &state.focus_mode,
                state.focus_until,
                extending && i == 0,
            ),
            Action::FocusAllow(index) => {
                if let Some(i) = state.focus_apps.editing {
                    let key = format!("focus_{}", control_center::ui::FOCUS_MODES[i].0);
                    if glass_core::shared()
                        .and_then(|mut prefs| prefs.set(&key, &state.focus_apps.lists[i]))
                        .is_err()
                    {
                        state.focus_apps.toggle(index);
                        state.message = "Couldn’t save allowed apps";
                    }
                }
            }
            _ => {}
        }
    }
    Ok(Change::Act(action))
}

#[test]
fn click_gate_and_direct_slider() -> Result<()> {
    use control_center::ui::Level;
    let motion = || {
        crate::animations::resolve(
            &Settings::default(),
            &Data::default(),
            glass_ui::Preset::Snappy,
            "menus",
        )
    };
    let ui = Ui::new()?;
    let mut state = sample();
    state.open(Page::Sound);
    let frame = render(&ui, &state, theme(&Settings::default(), Route::Sound), 760)?;
    let host = ui.host(glass_ui::Kind::Bar, &frame.tree, 100, false)?;
    frame.install(&host)?;
    let hit = frame
        .hits
        .iter()
        .find(|h| matches!(h.action, Action::Level(Level::Sound)))
        .ok_or("slider")?;
    let id = hit.id;
    for event in [Event::Press(id), Event::Drag(id, 6, 0), Event::Release(id)] {
        input(
            &frame,
            &host,
            (hit.r.x + hit.r.w / 2) as f32,
            &event,
            &mut state,
            motion(),
            |_| panic!("system change in preview"),
        )?;
    }
    assert_eq!(state.data.volume, Some(50));
    let id = frame
        .hits
        .iter()
        .find(|h| matches!(h.action, Action::Mute))
        .ok_or("mute")?
        .id;
    input(
        &frame,
        &host,
        0.,
        &Event::Activate(id),
        &mut state,
        motion(),
        |_| panic!("mute in preview"),
    )?;
    assert_eq!(state.data.muted, Some(true));
    state.live = true;
    let mut got = None;
    input(
        &frame,
        &host,
        0.,
        &Event::Activate(id),
        &mut state,
        motion(),
        |cmd| {
            got = Some(cmd);
            true
        },
    )?;
    assert!(got == Some(Command::Mute(false)));
    Ok(())
}

/// A right click on an app's speaker or slider asks for "only this app" and sends no mute.
#[test]
fn a_right_click_on_an_apps_row_makes_it_the_only_one() -> Result<()> {
    use control_center::{fixtures::sample, render::render};
    use glass_sys::app_sound::{AppSound, Session};
    use std::time::{Duration, Instant};
    let ui = glass_ui::Ui::new_proof()?;
    let motion = glass_ui::Motion::resolve(
        glass_ui::Preset::Snappy,
        "menus",
        |_| None,
        true,
        false,
        false,
    );
    let mut state = sample();
    state.live = true;
    state.open(Page::Sound);
    let pid = state.data.apps[0].pid;
    let (sound, fake) = AppSound::fake(vec![
        Session::fake(pid, r"C:\x\one.exe"),
        Session::fake(pid + 1, r"C:\x\two.exe"),
    ]);
    state.hear(true, || sound.clone(), || || ());
    let start = Instant::now();
    while !state.heard() {
        assert!(start.elapsed() < Duration::from_secs(5));
        std::thread::sleep(Duration::from_millis(5));
    }
    let frame = render(&ui, &state, theme(&Settings::default(), Route::Sound), 760)?;
    let host = ui.host(glass_ui::Kind::Bar, &frame.tree, 100, false)?;
    let muted = || -> Vec<u32> {
        let world = fake.world();
        let on = world.sessions.iter().filter(|s| s.muted);
        on.map(|s| s.pid).collect()
    };
    let mut expected = vec![pid + 1];
    for wanted in [
        (|a| matches!(a, Action::AppMute(0))) as fn(Action) -> bool,
        |a| matches!(a, Action::Level(Level::App(0))),
    ] {
        let hit = frame.hits.iter().find(|h| wanted(h.action)).ok_or("hit")?;
        input(
            &frame,
            &host,
            0.,
            &Event::Context(hit.id),
            &mut state,
            motion,
            |_| panic!("no command of the page"),
        )?;
        let start = Instant::now();
        while muted() != expected {
            assert!(start.elapsed() < Duration::from_secs(5), "{:?}", muted());
            std::thread::sleep(Duration::from_millis(5));
            state.heard();
        }
        // The second click takes it back once the page knows of the first.
        while expected.is_empty() == state.heard() && start.elapsed() < Duration::from_secs(1) {
            std::thread::sleep(Duration::from_millis(5));
        }
        expected.clear();
    }
    Ok(())
}

#[test]
fn shell_writes_by_default_previews_do_not() {
    let with = |v: Option<&str>| {
        let mut s = Settings::default();
        if let Some(v) = v {
            s.options.insert("live_controls".into(), v.into());
        }
        s
    };
    assert!(live_in(&with(None), true) && !live_in(&with(None), false));
    assert!(!live_in(&with(Some("0")), true) && live_in(&with(Some("1")), false));
    assert!(!live(&with(None)), "tests are never the shell");
    assert!(page(Route::Logo) == Some(Page::Logo));
    assert!(page(Route::Tray) == Some(Page::Tray));
}

#[test]
fn the_microphone_list_and_level_reach_the_panel() {
    let mut s = State::new(
        control_center::grid::Grid::parse(""),
        control_center::calendar::Date::new(2026, 12, 1),
    );
    let mut update = glass_sys::controls::Update::default();
    update.inputs = Some(vec![glass_sys::panel_data::Item {
        id: "m".into(),
        name: "Mic".into(),
        connected: true,
        level: Some(40),
        ..Default::default()
    }]);
    assert!(inputs(&mut s, &update));
    assert_eq!(level_value(&s, Level::Mic), Some(40));
}
#[test]
fn a_lyric_timing_fix_does_not_rebuild_the_bar() {
    let with = |key: &str, value: &str| {
        crate::config::settings([(key.to_owned(), value.to_owned())].into())
    };
    let plain = crate::config::settings(Default::default());
    assert!(same_style(&plain, &with("lyrics_offset_deadbeef", "-0.25")));
    assert!(!same_style(&plain, &with("bar_light", "1")));
}
