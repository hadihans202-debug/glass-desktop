//! The interaction batch: each case failed before its fix.
use crate::{
    calendar::Date,
    fixtures::sample,
    grid::Tile,
    render::{TOP, render},
    state::State,
    ui::{Action, Frame, Launch, Level, OUTER, Page, Theme, WIDTH},
};
use glass_sys::{
    controls::{Command, Media, Power, tray},
    panel_data::Item,
};
use glass_ui::{Node, Ui};

fn draw(ui: &Ui, s: &State) -> Frame {
    render(ui, s, Theme::new(false, Default::default()), 4000).expect("batch")
}
fn height(ui: &Ui, s: &State) -> u32 {
    draw(ui, s).tree.size().1
}
fn find(n: &Node, key: usize) -> Option<&Node> {
    if n.key() == Some(key) {
        return Some(n);
    }
    n.children().iter().find_map(|c| find(c, key))
}
fn hit(f: &Frame, want: impl Fn(&Action) -> bool) -> Option<crate::ui::Hit> {
    f.hits.iter().copied().find(|h| want(&h.action))
}
/// What a click sends, on a live panel.
fn sent(s: &mut State, action: Action, value: u8) -> Option<Command> {
    s.live = true;
    let mut out = None;
    s.dispatch(action, value, |c| {
        out = Some(c);
        true
    });
    s.live = false;
    out
}
fn item(id: &str, connected: bool) -> Item {
    Item {
        id: id.into(),
        name: id.into(),
        connected,
        level: Some(40),
        ..Default::default()
    }
}

#[test]
fn tray_page_has_no_header_and_fits_its_icons() {
    let ui = Ui::new().expect("batch");
    let mut s = sample();
    s.open(Page::Tray);
    s.hidden.clear();
    for (count, width) in [(0, 216), (1, 56), (3, 136), (11, 256)] {
        s.tray = (0..count)
            .map(|i| tray::Icon {
                key: i.to_string(),
                tip: String::new(),
                exe: String::new(),
                image: None,
                inverted: None,
            })
            .collect();
        let f = draw(&ui, &s);
        assert!(hit(&f, |a| matches!(a, Action::Close)).is_none());
        assert_eq!(f.top, OUTER);
        assert_eq!(f.tree.size().0, width + 2 * OUTER, "{count} icons");
        if count > 0 {
            let first = hit(&f, |a| matches!(a, Action::TrayIcon(0, _))).expect("batch");
            assert_eq!((first.r.x, first.r.y), (OUTER + 8, OUTER + 8));
        }
    }
    s.hidden = vec![Page::Wifi];
    s.tray.truncate(1);
    assert_eq!(draw(&ui, &s).tree.size().0, 216 + 2 * OUTER);
}

#[test]
fn no_page_has_a_close_button_and_the_header_ends_at_the_edge() {
    let ui = Ui::new().expect("batch");
    for page in [
        Page::Center,
        Page::Sound,
        Page::Calendar,
        Page::Logo,
        Page::Confirm,
    ] {
        let mut s = sample();
        s.open(page);
        let f = draw(&ui, &s);
        assert!(
            hit(&f, |a| matches!(a, Action::Close)).is_none(),
            "{}",
            page.name()
        );
        assert_eq!(f.top, TOP);
        let edge = match page {
            Page::Center => hit(&f, |a| matches!(a, Action::Edit)),
            Page::Logo => hit(&f, |a| matches!(a, Action::Launch(Launch::About))),
            _ => continue,
        };
        if page == Page::Center {
            assert_eq!(edge.expect("batch").r.right(), OUTER + WIDTH);
        }
    }
}

#[test]
fn an_answer_on_its_way_does_not_grow_the_panel() {
    let ui = Ui::new().expect("batch");
    for page in [Page::Center, Page::Tray] {
        let mut s = sample();
        s.open(page);
        let calm = height(&ui, &s);
        for text in ["Applying…", "Turning on…", "Turning off…", "Opening…"] {
            s.message = text;
            assert_eq!(height(&ui, &s), calm, "{text}");
        }
        s.message = "Working…";
        assert_eq!(height(&ui, &s), calm + 32);
    }
}

#[test]
fn speakers_and_microphones_can_be_picked() {
    let ui = Ui::new().expect("batch");
    let mut s = sample();
    s.open(Page::Sound);
    s.data.outputs = vec![item("a", true), item("b", false)];
    assert!(s.absorb_inputs(vec![item("m", true), item("n", false)]));
    assert!(!s.absorb_inputs(vec![item("m", true), item("n", false)]));
    let f = draw(&ui, &s);
    let out = hit(&f, |a| matches!(a, Action::Output(1))).expect("output row");
    assert!(hit(&f, |a| matches!(a, Action::Input(1))).is_some());
    assert!(hit(&f, |a| matches!(a, Action::Level(Level::Mic))).is_some());
    assert!(matches!(
        sent(&mut s, out.action, 0),
        Some(Command::DefaultOutput(id)) if id == "b"
    ));
    assert!(s.data.outputs[1].connected && !s.data.outputs[0].connected);
    assert!(
        sent(&mut s, Action::Output(1), 0).is_none(),
        "already the default"
    );
    // The page holds a heading per list.
    assert!(find(&f.tree, 2960).is_some() && find(&f.tree, 2153).is_some());
    s.data.outputs.clear();
    let bare = draw(&ui, &s);
    assert!(find(&bare.tree, 2960).is_none() && find(&bare.tree, 2153).is_some());
    assert!(matches!(
        sent(&mut s, Action::Input(1), 0),
        Some(Command::DefaultInput(id)) if id == "n"
    ));
    assert!(matches!(
        sent(&mut s, Action::Level(Level::Mic), 70),
        Some(Command::MicVolume(70))
    ));
    assert_eq!(s.inputs[1].level, Some(70));
}

#[test]
fn a_speaker_that_would_not_switch_gives_the_tick_back() {
    use glass_sys::controls::Failure;
    use std::time::{Duration, Instant};
    let mut s = sample();
    s.live = true;
    s.open(Page::Sound);
    s.data.outputs = vec![item("a", true), item("b", false)];
    s.data.outputs[0].level = Some(60);
    s.data.outputs[1].level = Some(20);
    s.data.volume = Some(60);
    let before = s.data.clone();
    let ticked = |s: &State| s.data.outputs.iter().position(|o| o.connected);
    // The old speaker's level, set just before, does not follow to the new one.
    s.dispatch(Action::Level(Level::Sound), 55, |_| true);
    s.dispatch(Action::Output(1), 0, |_| true);
    assert_eq!((ticked(&s), s.data.volume), (Some(1), Some(20)));
    // A read begun before the click does not put the old tick back.
    s.absorb(before.clone(), Instant::now());
    assert_eq!((ticked(&s), s.data.volume), (Some(1), Some(20)));
    s.settle(&Command::DefaultOutput("b".into()), Err(Failure::Failed));
    assert_eq!((ticked(&s), s.data.volume), (Some(0), Some(60)));
    assert_eq!(s.message, "Couldn't switch the speaker");
    // Refused before it was even queued: the same.
    s.dispatch(Action::Output(1), 0, |_| false);
    assert_eq!(ticked(&s), Some(0));
    // Windows never confirms: one more read is asked for, and it wins.
    s.dispatch(Action::Output(1), 0, |_| true);
    let late = Instant::now() + Duration::from_secs(3);
    assert!(s.level_refresh(late).0);
    s.absorb(before, late);
    assert_eq!(ticked(&s), Some(0));
}

#[test]
fn sleep_does_not_ask_first() {
    let ui = Ui::new().expect("batch");
    let mut s = sample();
    s.open(Page::Logo);
    let f = draw(&ui, &s);
    assert!(hit(&f, |a| matches!(a, Action::Power(Power::Sleep))).is_some());
    assert!(hit(&f, |a| matches!(a, Action::Confirm(Power::Sleep))).is_none());
    assert!(hit(&f, |a| matches!(a, Action::Confirm(Power::UpdateShutDown))).is_some());
}

#[test]
fn a_switched_tile_shows_its_real_status() {
    let ui = Ui::new().expect("batch");
    let mut s = sample();
    s.open(Page::Center);
    let key = crate::render::tile_id(Tile::Focus) + 4;
    let calm = find(&draw(&ui, &s).tree, key).map(Node::size);
    assert!(calm.is_some());
    // Focus has no switch, so take a switch tile and the Wi-Fi card.
    s.grid = crate::grid::Grid::parse("camera,connections");
    s.system.toggles[glass_sys::controls::Toggle::Camera as usize] = Some(true);
    for (key, switch) in [
        (
            crate::render::tile_id(Tile::Camera) + 4,
            2 + glass_sys::controls::Toggle::Camera as usize,
        ),
        (crate::render::tile_id(Tile::Connections) + 15, 0),
    ] {
        s.last_switch = None;
        let calm = find(&draw(&ui, &s).tree, key).map(Node::size);
        s.last_switch = Some((switch, true));
        assert_eq!(find(&draw(&ui, &s).tree, key).map(Node::size), calm);
    }
}

#[test]
fn song_and_laptop_card_open_their_places() {
    let ui = Ui::new().expect("batch");
    let mut s = sample();
    s.open(Page::Center);
    s.song = "Song".into();
    s.artist.clear();
    let one_line = draw(&ui, &s);
    let player = hit(&one_line, |a| matches!(a, Action::Launch(Launch::Player))).expect("player");
    assert!(matches!(
        sent(&mut s, player.action, 0),
        Some(Command::Media(Media::Show))
    ));
    let artist = crate::render::tile_id(Tile::Media) + 9;
    assert!(find(&one_line.tree, artist).is_none());
    s.artist = "Artist".into();
    assert!(find(&draw(&ui, &s).tree, artist).is_some());
    s.open(Page::Logo);
    let f = draw(&ui, &s);
    let about = f
        .hits
        .iter()
        .filter(|h| matches!(h.action, Action::Launch(Launch::About)))
        .count();
    assert_eq!(about, 2, "the card and the button");
}

#[test]
fn edit_mode_offers_every_missing_control_at_once() {
    let ui = Ui::new().expect("batch");
    let mut s = sample();
    s.grid = crate::grid::Grid::parse("media");
    s.open(Page::Center);
    s.editing = true;
    let missing = crate::grid::TILES
        .into_iter()
        .filter(|t| !s.grid.contains(*t))
        .count();
    let adds = draw(&ui, &s)
        .hits
        .iter()
        .filter(|h| matches!(h.action, Action::Change(_, crate::grid::Edit::Add)))
        .count();
    assert_eq!(adds, missing);
}

#[test]
fn back_from_allowed_apps_shows_the_focus_list() {
    let mut s = sample();
    s.open(Page::Center);
    s.dispatch(Action::Open(Page::Focus), 0, |_| false);
    s.dispatch(Action::FocusApps(1), 0, |_| false);
    assert!(s.focus_apps.editing.is_some());
    s.dispatch(Action::Back, 0, |_| false);
    assert!(s.focus_apps.editing.is_none() && s.page == Page::Focus);
    s.open(Page::Focus);
    assert!(!s.back());
    s.dispatch(Action::FocusApps(1), 0, |_| false);
    assert!(s.back(), "Escape goes to the list first");
}

#[test]
fn a_bar_title_menu_has_no_back_to_a_list_never_opened() {
    let mut s = sample();
    s.open(Page::Apps);
    s.open_menu(0);
    assert!(!s.back() && s.path == [0]);
    s.menus[0].children[0].children = s.menus[0].children.clone();
    s.dispatch(Action::AppMenu(0), 0, |_| false);
    assert!(s.back());
    s.dispatch(Action::Back, 0, |_| false);
    assert!(!s.back() && s.path == [0]);
    s.open(Page::Apps);
    s.dispatch(Action::AppMenu(0), 0, |_| false);
    assert!(s.back(), "opened from the list");
}

#[test]
fn a_wifi_password_can_be_pasted() {
    let mut s = sample();
    s.join = Some(crate::state::Join {
        ssid: "n".into(),
        security: "WPA2-Personal",
        key: glass_sys::controls::Secret::new(),
        show: false,
        waiting: false,
        error: "old",
    });
    s.page = Page::Join;
    s.paste(Some("pass word\r\n".into()));
    let j = s.join.as_ref().expect("batch");
    assert_eq!((j.key.reveal(), j.error), ("pass word", ""));
    // Ctrl+V itself reaches the clipboard reader (never run here).
    assert!(include_str!("state.rs").contains("self.paste(glass_sys::lyrics_paste::read())"));
}

#[test]
fn the_date_menu_shows_events_dots_join_and_clocks() {
    const HOUR: i64 = 36_000_000_000;
    let ui = Ui::new().expect("batch");
    let now = glass_sys::notifications::now();
    let (y, m, d) = glass_sys::widget_data::local_date(now).expect("batch");
    let today = Date::new(y as u16, m as u16, d as u16);
    let mut s = sample();
    s.today = today;
    s.calendar.selected = today;
    s.calendar.week = false;
    s.open(Page::Calendar);
    let f = draw(&ui, &s);
    assert!(
        hit(&f, |a| matches!(a, Action::Launch(Launch::Glass))).is_some(),
        "setup hint"
    );
    let event = |start, join: Option<&str>| glass_sys::agenda::Event {
        id: 1,
        title: "Standup".into(),
        start,
        end: start + HOUR,
        join: join.map(Into::into),
        reminder: false,
    };
    s.set_calendar_events(
        vec![
            event(now, Some("https://meet.google.com/abc-defg-hij")),
            event(now + 48 * HOUR, None),
        ],
        now,
    );
    let f = draw(&ui, &s);
    assert!(hit(&f, |a| matches!(a, Action::Launch(Launch::Glass))).is_none());
    assert!(hit(&f, |a| matches!(a, Action::Launch(Launch::Join(0)))).is_some());
    let cell = today.day as usize - 1;
    let offset = (Date::new(today.year, today.month, 1).weekday() + 7 - s.calendar.first) % 7;
    assert!(find(&f.tree, 4302 + (cell + offset as usize) * 10).is_some());
    assert!(
        find(&f.tree, 4303 + (cell + offset as usize) * 10).is_some(),
        "dot"
    );
    assert!(find(&f.tree, 51_000).is_some() && find(&f.tree, 51_010).is_some());
    // Picked: the day view keeps the Join button.
    s.dispatch(Action::Date(today), 0, |_| false);
    assert!(
        hit(&draw(&ui, &s), |a| matches!(
            a,
            Action::Launch(Launch::Join(0))
        ))
        .is_some()
    );
    // Preview never opens a meeting.
    s.dispatch(Action::Launch(Launch::Join(0)), 0, |_| panic!());
    assert_eq!(s.message, "Preview only");
    assert_eq!(
        crate::calendar::clocks_line("Dubai|London|Cairo|Nowhere", 23 * 3600, |c| {
            match c {
                "" | "Cairo" => Some(0),
                "Dubai" => Some(4 * 3600),
                "London" => Some(-3600),
                _ => None,
            }
        }),
        "Dubai 03:00 +1  ·  London 22:00"
    );
}

#[test]
fn a_narrow_tray_widens_for_a_note() {
    let mut s = State::new(
        crate::grid::Grid::parse(""),
        crate::calendar::Date::new(2026, 12, 1),
    );
    s.page = Page::Tray;
    s.tray = vec![tray::Icon {
        key: String::new(),
        tip: String::new(),
        exe: String::new(),
        image: None,
        inverted: None,
    }];
    let narrow = crate::render::tray_cols(&s);
    s.message = "Opening\u{2026}";
    assert_eq!(crate::render::tray_cols(&s), narrow);
    s.message = "That app didn't answer";
    assert_eq!(crate::render::tray_cols(&s), 5);
}

#[test]
fn the_plate_keeps_its_key_when_the_page_changes_height() {
    let ui = Ui::new().expect("batch");
    let mut s = sample();
    s.open(Page::Center);
    let plate = |s: &State| {
        let f = draw(&ui, s);
        (f.tree.children()[1].key(), f.tree.size().1)
    };
    let home = plate(&s);
    sent(&mut s, Action::Open(Page::Sound), 0);
    let page = plate(&s);
    assert_ne!(home.1, page.1);
    assert_eq!(home.0, page.0);
}

#[test]
fn the_sound_icons_follow_the_mute() {
    let ui = Ui::new().expect("batch");
    let mut s = sample();
    s.data.outputs = vec![item("Speakers", true), item("Headset", false)];
    let mut icons = |muted| {
        s.data.muted = Some(muted);
        let mut out = vec![];
        for (page, key) in [
            (Page::Center, crate::render::tile_id(Tile::Sound) + 2),
            (Page::Sound, 30_003),
            (Page::Sound, 30_103),
        ] {
            s.open(page);
            let icon = find(&draw(&ui, &s).tree, key).expect("icon").clone();
            out.push(ui.offscreen(&icon, 100).expect("icon"));
        }
        out
    };
    let (on, muted) = (icons(false), icons(true));
    assert_ne!(on[0], muted[0], "the tile");
    assert_ne!(on[1], muted[1], "the output in use");
    assert_eq!(on[2], muted[2], "another output");
}
#[test]
fn a_sound_with_no_known_app_gets_no_row() {
    use glass_sys::panel_data::App;
    let mut s = sample();
    let app = |pid, name: &str| App {
        pid,
        name: name.into(),
        ..Default::default()
    };
    let mut data = s.data.clone();
    data.apps = vec![app(0, "System sounds"), app(7, "App"), app(8, "Music")];
    s.absorb(data, std::time::Instant::now());
    let names: Vec<_> = s.data.apps.iter().map(|a| a.name.as_str()).collect();
    assert_eq!(names, ["System sounds", "Music"]);
}
/// A tile's plate, title and slider are one layer that slides: none of them is judged in or
/// out of sight on its own, so none can run ahead of the others.
#[test]
fn a_tile_moves_as_one_layer() {
    let ui = Ui::new().expect("batch");
    let mut s = sample();
    s.open(Page::Center);
    fn parents(n: &glass_ui::Node, of: Option<usize>, out: &mut Vec<(usize, Option<usize>)>) {
        for c in n.children() {
            out.extend(c.key().map(|k| (k, of)));
            parents(c, c.key(), out);
        }
    }
    for page in [Page::Center, Page::Focus, Page::Sound] {
        if page != Page::Center {
            sent(&mut s, Action::Open(page), 0);
        }
        let f = draw(&ui, &s);
        let mut all = vec![];
        parents(&f.tree, None, &mut all);
        let parent = |key| all.iter().find(|p| p.0 == key).expect("part").1;
        for tile in [Tile::Sound, Tile::Glass] {
            let k = crate::render::tile_id(tile);
            for part in [k + 3, k + 10, k + 11, k + 12] {
                assert_eq!(parent(part), parent(k), "{page:?} {part}");
            }
            assert_ne!(parent(k), Some(crate::render::ROWS));
        }
    }
}
#[test]
fn a_page_under_its_tile_does_not_repeat_the_tiles_slider() {
    let ui = Ui::new().expect("batch");
    let mut s = sample();
    let count = |f: &Frame, level: Level| {
        f.hits
            .iter()
            .filter(|h| matches!(h.action, Action::Level(l) if l == level))
            .count()
    };
    s.data.volume = Some(34);
    s.data.brightness = Some(40);
    s.data.outputs = vec![item("speakers", true), item("headset", false)];
    for (page, level) in [(Page::Sound, Level::Sound), (Page::Display, Level::Display)] {
        s.open(Page::Center);
        sent(&mut s, Action::Open(page), 0);
        let f = draw(&ui, &s);
        assert_eq!(count(&f, level), 1, "{page:?}");
    }
    // Opened from the bar's own icon there is no tile: the page keeps its one slider.
    for (page, level) in [(Page::Sound, Level::Sound), (Page::Display, Level::Display)] {
        s.open(page);
        let f = draw(&ui, &s);
        assert_eq!(count(&f, level), 1, "{page:?}");
    }
}

#[test]
fn the_power_tile_names_the_mode_as_the_plan_list_does() {
    let ui = Ui::new().expect("batch");
    let mut s = sample();
    s.open(Page::Center);
    s.data.plans = vec![glass_sys::panel_data::Plan {
        id: 0,
        name: "Gaming".into(),
        active: true,
    }];
    let f = draw(&ui, &s);
    let key = crate::render::tile_id(Tile::Power) + 1;
    let shown = find(&f.tree, key).map(Node::size);
    let wide = WIDTH;
    let want = ui
        .label("Gaming", 13., 600, wide, true, 0xffffffff)
        .expect("label")
        .size();
    assert_eq!(shown, Some(want));
}

#[test]
fn the_network_in_use_keeps_its_speeds_on_their_own_line() {
    let ui = Ui::new().expect("batch");
    let mut s = sample();
    s.data.wifi = Some(true);
    s.data.networks = vec![item("home", true)];
    s.data.networks[0].detail = "2.4 GHz · 2402 Mbps · ↓ 999 KB/s  ↑ 999 KB/s".into();
    s.open(Page::Wifi);
    let f = draw(&ui, &s);
    assert!(find(&f.tree, 30000 + 8).is_some(), "a third line");
}
