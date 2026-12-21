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
/// The bar's pill style is independent from Control Center and the Glass menu.
/// Respect an immediate selection while its background save finishes. Auto
/// follows Windows, including battery overrides applied by the desktop worker.
pub fn panel_theme(s: &Settings, r: Route, cc: &State) -> Theme {
    let light = match (cc.system_ready, cc.appearance) {
        (true, 0) => false,
        (true, 1) => true,
        _ => glass_sys::theme::apps_light(),
    };
    palette(s, r, light)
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
    tint::set_glass_level(None, Some(0));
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
    ui::{Action, Frame},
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
        Grid::parse(s.options.get("cc_layout").map_or("", String::as_str)),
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
        !matches!(k.as_str(), "cc_layout" | "cal_week" | "logo_essentials")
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
pub(crate) fn refresh(w: &Worker, s: &mut State, menu: bool, settings: &Settings) {
    s.busy = if menu { w.request_menus() } else { w.request() };
    // The switches and the logo menu read Windows' state on their own thread.
    if matches!(
        s.page,
        Page::Center | Page::Logo | Page::Confirm | Page::Battery | Page::Power | Page::Buttons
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
    assert!(!crate::tray_dropped(3, 4) && crate::tray_dropped(0, 30));
}
pub(crate) fn sync(w: &Worker, s: &mut State, d: &mut Data, settings: &Settings) -> bool {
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
    let mut changed = energy || !update.done.is_empty();
    if let Some(snapshot) = update.data {
        changed |= s.busy && matches!(s.page, Page::Wifi | Page::Bluetooth);
        changed |= s.absorb(snapshot, std::time::Instant::now());
        s.busy = false;
    }
    if let Some(networks) = update.networks {
        changed |= s.data.networks != networks;
        s.data.networks = networks;
    }
    if let Some(devices) = update.devices {
        changed |= s.data.devices != devices;
        s.data.devices = devices;
    }
    if let Some(status) = update.system {
        changed |= s.absorb_system(status, std::time::Instant::now());
    }
    if let Some(menus) = update.menus {
        changed = true;
        d.menu_labels = menu_labels(&menus);
        if s.menus != menus {
            s.path.clear();
            s.scroll = 0;
        }
        s.menus = menus;
        if s.page == Page::Apps {
            s.busy = false
        }
    }
    let failed = update.done.iter().any(|(_, r)| r.is_err());
    for (command, result) in &update.done {
        s.settle(command, *result);
    }
    if failed {
        // Show Windows' real state after a failure (the switch already flipped back).
        let message = s.message;
        refresh(w, s, false, settings);
        s.message = message;
    }
    changed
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
pub(crate) enum Change {
    Menu(glass_sys::app_menus::Command),
    None,
    Close,
    Drag,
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
            if matches!(hit.action, Action::Level(_)) {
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
                state.dispatch(hit.action, hit.level(x), submit);
                return Ok(if drag || press {
                    Change::Drag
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
