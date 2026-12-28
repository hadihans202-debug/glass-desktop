use crate::{
    calendar::Date,
    grid::{DEFAULT, Grid},
    state::State,
    ui::Page,
};
use glass_sys::{
    app_menus::Menu,
    controls::studio_levels::Level as Choice,
    panel_data::{App, Item, Plan, Snapshot},
};
/// A 32 px tinted square standing in for an app icon.
fn tint(i: u8) -> glass_sys::pilot_data::Image {
    let c = [
        [230, 110, 40, 255],
        [60, 180, 90, 255],
        [70, 90, 220, 255],
        [200, 60, 170, 255],
    ][usize::from(i) % 4];
    glass_sys::pilot_data::Image {
        width: 32,
        height: 32,
        pixels: c.repeat(32 * 32).into(),
    }
}
fn system_sample() -> glass_sys::controls::system::Status {
    use glass_sys::controls::system::{Meter, Recent, Status};
    let meter = |v: f32, d: &str| Meter {
        fraction: Some(v),
        detail: d.into(),
    };
    Status {
        picker: Some("fixture".into()),
        awake_mode: 0,
        appearance: 0,
        keyboard: Some(2),
        toggles: [
            Some(false),
            Some(false),
            Some(true),
            Some(false),
            Some(true),
            Some(false),
            Some(false),
            Some(true),
        ],
        staged: true,
        device: "Zephyrus G14".into(),
        line: "Windows 11 \u{b7} up 3h 12m".into(),
        meters: [
            meter(0.62, "310 of 500 GB"),
            meter(0.48, "7.7 of 16 GB"),
            meter(0.82, "Charging"),
        ],
        recent: [
            "Design notes for the winter release.txt",
            "Budget.xlsx",
            "Trip.pdf",
            "Photo.png",
            "Draft.docx",
            "Song.mp3",
        ]
        .iter()
        .enumerate()
        .map(|(i, n)| Recent {
            when: String::new(),
            name: (*n).into(),
            path: format!("C:\\Users\\Public\\{n}"),
            icon: Some(tint(i as u8)),
        })
        .collect(),
        unsaved: vec!["Notes.txt \u{2013} Notepad".into()],
        display: Some(glass_sys::display::Display {
            hz: 120,
            rates: vec![60, 120],
            hdr: Some(Default::default()),
            scale: Some(glass_sys::display::Scale {
                now: 200,
                best: 200,
                choices: vec![150, 175, 200, 225],
            }),
            warmth: Some(48),
            auto: Default::default(),
        }),
    }
}
pub fn sample() -> State {
    let mut s = State::new(Grid::parse(DEFAULT), Date::new(2026, 12, 17));
    s.charge = Some(82);
    s.charging = true;
    s.playing = true;
    s.eq_running = true;
    s.accent = Some(0xffd35d83);
    let mut bgra = Vec::with_capacity(7744);
    for y in 0..44i32 {
        for x in 0..44i32 {
            let edge = |v: i32| (v - 36).max(7 - v).max(0);
            let inside = edge(x).pow(2) + edge(y).pow(2) <= 49;
            let ridge = y > 29 - (x - 16).abs() / 2;
            bgra.extend(if !inside {
                [0, 0, 0, 0]
            } else if ridge {
                [79, 35, 58, 255]
            } else {
                [155, 61 + y as u8 * 3, 220, 255]
            });
        }
    }
    s.cover = glass_ui::Node::leaf(
        crate::render::COVER,
        crate::render::COVER,
        glass_ui::Paint::Image {
            width: 44,
            height: 44,
            bgra: bgra.into(),
        },
    )
    .ok();
    s.app_glass = crate::state::AppGlass {
        key: "photos.exe".into(),
        name: "Photos".into(),
        look: glass_sys::tint::AppLook::Same,
    };
    s.song = "Midnight Bloom".into();
    s.artist = "Nova Field".into();
    let rows = |names: [&str; 3]| {
        names
            .iter()
            .enumerate()
            .map(|(i, name)| Item {
                id: if i == 2 { String::new() } else { i.to_string() },
                name: name.to_string(),
                connected: i == 0,
                level: Some([68, 38, 72][i]),
                paired: i != 2,
                icon: glass_sys::panel_data::device_icon(name),
                ..Default::default()
            })
            .collect()
    };
    s.data = Snapshot {
        wifi: Some(true),
        bluetooth: Some(true),
        volume: Some(72),
        brightness: Some(57),
        muted: Some(false),
        mic_muted: Some(true),
        location_off: false,
        networks: rows(["Studio", "Loft", "Visitor"]),
        devices: rows(["Headphones", "Keyboard", "Mouse"]),
        outputs: rows(["Speakers", "Headphones", "Display audio"]),
        apps: vec![App {
            icon: Some(tint(2)),
            pid: 1,
            name: "Music".into(),
            volume: 34,
            muted: false,
        }],
        studio: [Some(true), Some(false), Some(true), None],
        plans: ["Silent", "Gaming", "Turbo", "Work", "Max Battery"]
            .into_iter()
            .enumerate()
            .map(|(i, name)| Plan {
                id: [2, 0, 1, 3, 4][i],
                name: name.into(),
                active: i == 1,
            })
            .collect(),
    };
    // (What the camera of the sample can do: a blur, a gaze, the rest on and off.)
    let choice = |label, flags, now| Choice { label, flags, now };
    s.studio_levels[0] = vec![
        choice("Off", 0, false),
        choice("Standard blur", 1, true),
        choice("Portrait blur", 2, false),
    ];
    s.studio_levels[1] = vec![
        choice("Off", 0, true),
        choice("Standard", 1, false),
        choice("Teleprompter", 2, false),
    ];
    s.studio_levels[2] = vec![choice("Off", 0, false), choice("On", 1, true)];
    for (n, security) in s
        .data
        .networks
        .iter_mut()
        .zip(["WPA2-Personal", "WPA3-Personal", "Open"])
    {
        n.security = security;
    }
    s.data.networks[0].detail = "5 GHz · 866 Mbps · ↓ 1.2 MB/s  ↑ 40 KB/s".into();
    s.menus = ["File", "Edit", "View", "Window", "Help"]
        .into_iter()
        .map(|label| Menu {
            enabled: true,
            label: label.into(),
            command: None,
            children: vec![
                Menu {
                    label: "New window".into(),
                    command: None,
                    enabled: true,
                    children: vec![],
                },
                Menu {
                    label: "Close".into(),
                    ..Default::default()
                },
            ],
        })
        .collect();
    s.system = system_sample();
    s.system_ready = true;
    s.focus_mode = "work".into();
    s.confirm = glass_sys::controls::Power::UpdateRestart;
    s.tray = (0..11)
        .map(|i| glass_sys::controls::tray::Icon {
            key: i.to_string(),
            tip: format!("App {i}"),
            exe: format!("C:\\app{i}.exe"),
            image: Some(tint(i)),
            inverted: None,
        })
        .collect();
    s.hidden = vec![Page::Bluetooth];
    s
}
pub fn review(
    ui: &glass_ui::Ui,
    host: &mut glass_ui::Host,
    check: &mut dyn FnMut() -> crate::ui::Result<()>,
) -> crate::ui::Result<()> {
    use crate::{
        render::render,
        ui::{Action, Theme},
    };
    let mut s = sample();
    let mut settle = || {
        check()?;
        let until = std::time::Instant::now() + std::time::Duration::from_millis(82);
        while std::time::Instant::now() < until {
            glass_ui::Input::pump(&mut [])?;
            std::thread::sleep(std::time::Duration::from_millis(5));
            check()?;
        }
        Ok(())
    };
    let check: &mut dyn FnMut() -> crate::ui::Result<()> = &mut settle;
    let theme = Theme::new(false, Default::default());
    check()?;
    if !host.visible() {
        return Err("Review panel hidden".into());
    }
    review_music(ui, host, check)?;
    println!("R11.7 edit mode keeps tile contents, removal badge, reduced motion and exit");
    println!("R11.10 Brightness and Glass drag releases keep the fill unclipped");
    println!("R11.5 cover and four EQ layers at 15/30 fps, paused bars flat");
    s.open(Page::Battery);
    let reported = glass_sys::panel_data::plans()?;
    if reported.iter().filter(|p| p.active).count() != 1
        || !reported.iter().all(|p| {
            matches!(
                (p.id, p.name.as_str()),
                (2, "Silent") | (0, "Gaming") | (1, "Turbo") | (3 | 4, "Work" | "Max Battery")
            )
        })
    {
        return Err("unrecognized G-Helper mode".into());
    }
    let fixture = std::mem::replace(&mut s.data.plans, reported);
    // The mode list always shows (no Change/Hide button since live fixes D).
    let panel = render(ui, &s, theme, 760)?;
    host.set_tree(panel.tree.clone())?;
    panel.install(host)?;
    check()?;
    host.layer(2310)?;
    if s.data.plans.iter().any(|p| p.active) {
        host.layer(2999)?;
    }
    if panel
        .hits
        .iter()
        .filter(|h| matches!(h.action, Action::Plan(_)))
        .count()
        != s.data.plans.len()
    {
        return Err("G-Helper mode count".into());
    }
    s.data.plans = fixture;
    s.focus = Some(30006);
    let compact = render(ui, &s, theme, 760)?;
    host.set_tree(compact.tree.clone())?;
    host.layer(998)?;
    s.focus = None;
    check_battery(host, 2340)?;
    println!("R11.6 quick row and Battery page show five segments and AC bolt");
    compact.install(host)?;
    check()?;
    let change = compact.find(2320).ok_or("missing Change")?;
    s.dispatch(change.action, 0, |_| false);
    let list = render(ui, &s, theme, 760)?;
    host.set_tree(list.tree.clone())?;
    list.install(host)?;
    check()?;
    if list
        .hits
        .iter()
        .filter(|h| matches!(h.action, Action::Plan(_)))
        .count()
        != 5
        || list.tree.size().1 <= compact.tree.size().1
    {
        return Err("mode list".into());
    }
    let mut submitted = false;
    s.dispatch(Action::Plan(2), 0, |_| {
        submitted = true;
        false
    });
    if submitted || !s.data.plans[2].active || s.data.plans[2].id != 1 {
        return Err("mode preview".into());
    }
    let selected = render(ui, &s, theme, 760)?;
    host.set_tree(selected.tree.clone())?;
    selected.install(host)?;
    check()?;
    host.layer(2999)?;
    review_shrink(ui, host, check)?;
    println!("R11.11 plan list and Back preserve previous extent until compositor landing");
    println!(
        "R11.3 read-only current mode and choices, five fixture slots, preview selection, writes=0"
    );
    Ok(())
}
fn review_shrink(
    ui: &glass_ui::Ui,
    host: &mut glass_ui::Host,
    check: &mut dyn FnMut() -> crate::ui::Result<()>,
) -> crate::ui::Result<()> {
    use crate::{
        render::render,
        ui::{Action, Theme},
    };
    let theme = Theme::new(false, Default::default());
    let motion = glass_ui::Motion::resolve(
        glass_ui::Preset::Default,
        "menus",
        |_| None,
        true,
        false,
        false,
    );
    // From the Power page Back to a smaller Control Center (the mode list no longer folds).
    {
        let mut state = sample();
        state.grid = Grid::parse("power:s,focus:s");
        state.dispatch(Action::Open(Page::Power), 0, |_| false);
        let expanded = render(ui, &state, theme, 760)?;
        host.set_tree(expanded.tree.clone())?;
        expanded.install(host)?;
        check()?;
        let wide = host.window_extent()?;
        state.dispatch(Action::Back, 0, |_| false);
        let small = render(ui, &state, theme, 760)?;
        host.animate_tree(small.tree.clone(), motion)?;
        small.install(host)?;
        if host.window_extent()? != wide {
            return Err("window trimmed before landing".into());
        }
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(3);
        while host.window_extent()? == wide {
            check()?;
            glass_ui::Input::pump(&mut [])?;
            host.sync_dpi()?;
            if std::time::Instant::now() > deadline {
                return Err("window failed to trim".into());
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        if host.window_extent()?[1] != (small.tree.size().1 as f32 * host.scale()).round() as i32 {
            return Err("bad trimmed height".into());
        }
    }
    Ok(())
}
fn check_battery(host: &glass_ui::Host, key: usize) -> crate::ui::Result<()> {
    for i in [0, 1, 2, 3, 4, 10, 11, 12] {
        host.layer(key + i)?;
    }
    Ok(())
}
fn review_music(
    ui: &glass_ui::Ui,
    host: &mut glass_ui::Host,
    check: &mut dyn FnMut() -> crate::ui::Result<()>,
) -> crate::ui::Result<()> {
    use crate::{
        grid::Tile,
        render::{render, tile_id},
        ui::Theme,
    };
    let mut s = sample();
    s.grid = Grid::parse("media:w,buttons:w,display:w,glass:w");
    let mut effects = crate::motion::Effects::default();
    for (edit, reduce) in [(true, false), (true, true), (false, false)] {
        s.editing = edit;
        let f = render(ui, &s, Theme::new(false, Default::default()), 760)?;
        host.set_tree(f.tree.clone())?;
        f.install(host)?;
        effects.apply(host, &f, &s, None, 30, |p, id| {
            glass_ui::Motion::resolve(p, id, |_| None, !reduce, false, false)
        })?;
        check()?;
        let k = tile_id(Tile::Media);
        host.layer(k + 2)?;
        let badge = f.find(k + 92);
        if badge.is_some() != edit
            || (edit
                && f.hits.iter().any(|h| {
                    matches!(
                        h.action,
                        crate::ui::Action::Level(_) | crate::ui::Action::Media(_)
                    )
                }))
        {
            return Err("edit targets".into());
        }
        if (!edit || reduce) && host.layer(k + crate::render::TILE)?.RotationAngle()? != 0. {
            return Err("wobble cleanup".into());
        }
    }
    for level in [crate::ui::Level::Display, crate::ui::Level::Glass] {
        let theme = Theme::new(true, Default::default());
        let f = render(ui, &s, theme, 760)?;
        let hit = f
            .hits
            .iter()
            .find(|h| matches!(h.action,crate::ui::Action::Level(l) if l==level))
            .ok_or("missing slider")?;
        host.set_tree(f.tree.clone())?;
        f.install(host)?;
        for v in [0, 37, 92, 100, 63] {
            host.fill_track(hit.id + 1, v as f32 / 100.)?;
            s.dispatch(hit.action, v, |_| false);
        }
        let released = render(ui, &s, theme, 760)?;
        host.set_tree(released.tree.clone())?;
        effects.apply(host, &released, &s, Some(hit.action), 30, |p, id| {
            glass_ui::Motion::resolve(p, id, |_| None, true, false, false)
        })?;
        check()?;
        if host
            .layer(hit.id + 1)?
            .Children()?
            .First()?
            .Current()?
            .Clip()
            .is_ok()
        {
            return Err("unexpected slider reveal".into());
        }
    }
    for (playing, fps) in [(true, 15), (false, 15), (true, 30)] {
        s.playing = playing;
        let f = render(ui, &s, Theme::new(false, Default::default()), 760)?;
        host.set_tree(f.tree.clone())?;
        f.install(host)?;
        effects.apply(host, &f, &s, None, fps, |p, id| {
            glass_ui::Motion::resolve(p, id, |_| None, true, false, false)
        })?;
        check()?;
        // The quick row's first round button (disc and glyph).
        host.layer(tile_id(Tile::Buttons) + 11)?;
        host.layer(tile_id(Tile::Buttons) + 12)?;
        let key = tile_id(Tile::Media);
        host.layer(key + 2)?;
        let h = host.layer(key + 4)?.Size()?.Y;
        for i in 1..4 {
            let height = host.layer(key + 4 + i)?.Size()?.Y;
            if (h == height) == playing {
                return Err("EQ geometry".into());
            }
        }
    }
    Ok(())
}
#[test]
fn media_layers() -> crate::ui::Result<()> {
    let ui = glass_ui::Ui::new()?;
    let f = crate::render::render(
        &ui,
        &sample(),
        crate::ui::Theme::new(false, Default::default()),
        760,
    )?;
    let mut host = ui.host(glass_ui::Kind::Bar, &f.tree, 100, false)?;
    review_music(&ui, &mut host, &mut || Ok(()))?;
    review_shrink(&ui, &mut host, &mut || Ok(()))
}
#[test]
fn only_live_selection_requests_a_mode_switch() {
    use crate::ui::Action;
    let mut s = sample();
    s.dispatch(Action::Plan(0), 0, |_| panic!("preview write"));
    s.live = true;
    s.dispatch(Action::Plan(0), 0, |_| panic!("repeated selection"));
    let mut commands = vec![];
    s.dispatch(Action::Plan(2), 0, |cmd| {
        commands.push(cmd);
        true
    });
    assert!(commands == [glass_sys::controls::Command::PowerPlan(1)]);
}
pub const PAGES: [Page; 16] = [
    Page::Center,
    Page::Wifi,
    Page::Bluetooth,
    Page::Sound,
    Page::Battery,
    Page::Display,
    Page::Power,
    Page::Studio,
    Page::Calendar,
    Page::Apps,
    Page::Focus,
    Page::Logo,
    Page::Recent,
    Page::Confirm,
    Page::Tray,
    Page::AppGlass,
];

#[test]
fn hidden_panels() -> crate::ui::Result<()> {
    use crate::{
        render::render,
        ui::{Action, Theme},
    };
    use glass_ui::{Kind, Ui};
    let ui = Ui::new()?;
    let mut s = sample();
    for page in PAGES.into_iter().chain([Page::Center]) {
        let editing = page == Page::Center && s.busy;
        s.open(page);
        s.editing = editing;
        s.plans = true;
        s.busy = true;
        for max in [350, 750] {
            let f = render(&ui, &s, Theme::new(max == 350, Default::default()), max)?;
            assert!(f.tree.size().1 <= max);
            let host = ui.host(Kind::Bar, &f.tree, 100, false)?;
            assert!(!host.visible());
            let keys = f.install(&host)?;
            for hit in f.hits {
                assert_eq!(keys.iter().filter(|&&k| k == hit.id).count(), 1);
                assert!(hit.r.w >= 24 && hit.r.h >= 24);
                if matches!(hit.action, Action::Level(_)) {
                    host.fill_track(hit.id + 1, 0.42)?
                }
            }
        }
    }
    Ok(())
}
/// On screen (V2's own test panel, ~3 s): Wi-Fi toggle press/release and Focus on/off,
/// timed from WGC frames, then still shots into `CC_SHOTS`.
#[test]
#[ignore = "on screen: shows a test Control Center; run by hand"]
fn on_screen_press_and_focus() -> crate::ui::Result<()> {
    use crate::{
        grid::Tile,
        motion::Effects,
        render::render,
        ui::{Action, Theme},
    };
    use glass_ui::{Kind, Motion, Preset, Ui, diagnostics::Observer};
    let out = std::path::PathBuf::from(std::env::var("CC_SHOTS")?);
    let ui = Ui::new()?;
    let base = Motion::resolve(
        Preset::Default,
        "layout",
        |_| None,
        glass_ui::windows_motion()?,
        false,
        false,
    );
    let m = |p: Preset, _: &str| Motion { preset: p, ..base };
    let theme = Theme::new(false, Default::default());
    let mut s = sample();
    let mut fx = Effects::default();
    let frame = render(&ui, &s, theme, 900)?;
    let mut host = ui.host(Kind::Overlay, &frame.tree, 0, false)?;
    host.place([80, 80], 0., 0)?;
    host.show_inactive()?;
    fx.apply(&host, &frame, &s, None, 30, m)?;
    let wifi = frame
        .hits
        .iter()
        .find(|h| matches!(h.action, Action::Wifi))
        .ok_or("wifi")?
        .id;
    let focus = frame
        .hits
        .iter()
        .find(|h| h.id == crate::render::tile_id(Tile::Focus) + 6)
        .ok_or("focus")?
        .id;
    let wait = |ms: u64, o: &mut Option<&mut Observer>, frames: &mut Vec<i64>| {
        let end = std::time::Instant::now() + std::time::Duration::from_millis(ms);
        while std::time::Instant::now() < end {
            glass_ui::Input::pump(&mut [])?;
            glass_ui::flush_frame()?;
            if let Some(o) = o {
                while let Some((t, _)) = o.sample(0.1)? {
                    frames.push(t)
                }
            }
        }
        crate::ui::Result::Ok(())
    };
    // One step: new state -> render -> FLIP -> effects, as the bar host does.
    let mut step = |s: &crate::state::State,
                    host: &mut glass_ui::Host,
                    action: Option<Action>|
     -> crate::ui::Result<()> {
        let frame = render(&ui, s, theme, 900)?;
        host.animate_tree(frame.tree.clone(), base)?;
        fx.apply(host, &frame, s, action, 30, m)
    };
    let mut frames = vec![];
    wait(400, &mut None, &mut frames)?;
    let mut observer = Observer::new(&host)?;
    let before = glass_ui::diagnostics::presentation_counts()?;
    for (target, action) in [(wifi, Action::Wifi), (focus, Action::FocusMode(0))] {
        s.pressed = Some(target);
        step(&s, &mut host, None)?;
        wait(180, &mut Some(&mut observer), &mut frames)?;
        s.pressed = None;
        if matches!(action, Action::Wifi) {
            s.data.wifi = s.data.wifi.map(|v| !v);
        } else {
            s.focus_mode = if s.focus_mode.is_empty() {
                "dnd".into()
            } else {
                String::new()
            };
        }
        step(&s, &mut host, Some(action))?;
        wait(650, &mut Some(&mut observer), &mut frames)?;
    }
    let after = glass_ui::diagnostics::presentation_counts()?;
    drop(observer);
    let mut gaps: Vec<f64> = frames
        .windows(2)
        .map(|w| (w[1] - w[0]) as f64 / 1e4)
        .filter(|g| *g < 100.)
        .collect();
    gaps.sort_by(f64::total_cmp);
    let pick = |q: f64| gaps[((gaps.len() as f64 * q) as usize).min(gaps.len().saturating_sub(1))];
    let report = format!(
        "frames={} avg_ms={:.3} p99_ms={:.3} worst_ms={:.3} late={} missed={} dropped={}",
        frames.len(),
        gaps.iter().sum::<f64>() / gaps.len().max(1) as f64,
        pick(0.99),
        pick(1.),
        gaps.iter().filter(|g| **g > 12.5).count(),
        after.0 - before.0,
        after.1 - before.1,
    );
    println!("cc {report}");
    std::fs::write(out.join("cc-frames.txt"), &report)?;
    let shot = |host: &glass_ui::Host, name: &str| -> crate::ui::Result<()> {
        let mut o = Observer::new(host)?;
        for _ in 0..30 {
            glass_ui::flush_frame()?;
            if o.save_fixture(&out.join(name))? {
                return Ok(());
            }
        }
        Err(format!("shot {name}").into())
    };
    s.pressed = Some(wifi);
    step(&s, &mut host, None)?;
    wait(200, &mut None, &mut frames)?;
    shot(&host, "cc-pressed-toggle.png")?;
    s.pressed = None;
    step(&s, &mut host, None)?;
    wait(400, &mut None, &mut frames)?;
    s.focus_mode = "dnd".into();
    step(&s, &mut host, Some(Action::FocusMode(0)))?;
    wait(160, &mut None, &mut frames)?;
    shot(&host, "cc-focus-mid-spin.png")?;
    wait(600, &mut None, &mut frames)?;
    shot(&host, "cc-focus.png")
}

/// One page at 200 % on a plain backdrop.
#[cfg(test)]
fn picture(
    ui: &glass_ui::Ui,
    path: &std::path::Path,
    s: &State,
    light: bool,
) -> crate::ui::Result<()> {
    use glass_ui::{Node, Paint};
    let tree =
        crate::render::render(ui, s, crate::ui::Theme::new(light, Default::default()), 850)?.tree;
    let (w, h) = tree.size();
    let bg = Node::leaf(
        w,
        h,
        Paint::Rect {
            argb: if light { 0xffb8c4d6 } else { 0xff1d2633 },
            radius: 0.,
            border: None,
        },
    )?;
    let root = Node::leaf(w, h, Paint::Empty)?.with_children(vec![(0, 0, bg), (0, 0, tree)])?;
    glass_ui::diagnostics::png(path, w * 2, h * 2, ui.offscreen(&root, 200)?)?;
    Ok(())
}
/// P10 M4: the newer pages (logo, Recent, power confirm, tray) to check their spacing, into
/// `M4_PICTURES` (the Wi-Fi join page: `wifi_pictures`).
#[test]
#[ignore = "writes pictures; run by hand with M4_PICTURES set"]
fn page_pictures() -> crate::ui::Result<()> {
    let dir = std::path::PathBuf::from(std::env::var("M4_PICTURES")?);
    std::fs::create_dir_all(&dir)?;
    let ui = glass_ui::Ui::new()?;
    for (page, name) in [
        (Page::Center, "center"),
        (Page::Buttons, "more"),
        (Page::Focus, "focus"),
        (Page::Studio, "studio"),
        (Page::Power, "power"),
        (Page::Sound, "sound"),
        (Page::Logo, "logo"),
        (Page::Recent, "recent"),
        (Page::Confirm, "confirm"),
        (Page::Tray, "tray"),
        (Page::AppGlass, "app-glass"),
    ] {
        let mut s = sample();
        s.grid = Grid::parse(&DEFAULT.replace("buttons:w", "saver:s,nearby:s,buttons:w"));
        s.presenting = true;
        s.running = "2 downloads \u{b7} call".into();
        s.open(page);
        picture(&ui, &dir.join(format!("cc-{name}.png")), &s, false)?;
        if page == Page::Focus {
            s.root = Page::Center;
            picture(&ui, &dir.join("cc-inline-focus.png"), &s, false)?;
            s.focus_apps.open(1, false);
            picture(&ui, &dir.join("cc-allowed.png"), &s, false)?;
        }
    }
    // The Display page, Edit, and a tile on the pointer.
    use crate::{render::render, ui::Action};
    let shot = |name: &str, s: &State, light| picture(&ui, &dir.join(name), s, light);
    let mut s = sample();
    s.open(Page::Display);
    let night = glass_sys::controls::Toggle::NightLight;
    for _ in 0..2 {
        s.dispatch(Action::Toggle(night), 0, |_| false);
        let on = s.system.get(night) == Some(true);
        shot(&format!("cc-display-night-{on}.png"), &s, on)?;
    }
    s.open(Page::Center);
    s.dispatch(Action::Open(Page::Display), 0, |_| false);
    if let Some(d) = &mut s.system.display {
        d.auto = glass_sys::display::Auto::ModePicker;
        d.rates = vec![60, 75, 120, 144, 165];
        d.warmth = None;
        d.hdr = Some(glass_sys::display::Hdr {
            wanted: true,
            active: false,
        });
    }
    shot("cc-inline-display.png", &s, false)?;
    s.open(Page::Center);
    s.grid = Grid::parse(&format!("{DEFAULT},mirror:s,teleprompter:s"));
    shot("cc-new-tiles.png", &s, false)?;
    s.grid = Grid::parse(DEFAULT);
    s.editing = true;
    for light in [false, true] {
        shot(&format!("cc-edit-{light}.png"), &s, light)?;
    }
    let theme = crate::ui::Theme::new(false, Default::default());
    let f = render(&ui, &s, theme, 850)?;
    let id = crate::render::tile_id(crate::grid::Tile::Sound) + 93;
    s.pick_up(&f, id, [100., 400.], 0.);
    s.drag_to(&f, [0., -90.], [100., 310.], 0.);
    shot("cc-edit-held.png", &s, false)?;
    Ok(())
}
/// Off-screen pictures of the Wi-Fi page and the join page (fixture names only) into `M2_PICTURES`.
#[test]
#[ignore = "writes pictures; run by hand with M2_PICTURES set"]
fn wifi_pictures() -> crate::ui::Result<()> {
    use crate::state::Join;
    let dir = std::path::PathBuf::from(std::env::var("M2_PICTURES")?);
    std::fs::create_dir_all(&dir)?;
    let ui = glass_ui::Ui::new()?;
    let shot = |name: &str, s: &State, light: bool| {
        picture(&ui, &dir.join(format!("wifi-{name}.png")), s, light)
    };
    let mut s = sample();
    s.open(Page::Wifi);
    s.live = true;
    s.tools = true;
    shot("tools", &s, false)?;
    shot("tools-light", &s, true)?;
    let mut join = Join {
        ssid: "Loft".into(),
        security: "WPA3-Personal",
        key: glass_sys::controls::Secret::new(),
        show: false,
        waiting: false,
        error: "",
    };
    s.page = Page::Join;
    s.join = Some(join.clone());
    shot("join-empty", &s, false)?;
    "hunter22".chars().for_each(|c| join.key.push(c));
    s.join = Some(join.clone());
    shot("join-dots", &s, false)?;
    shot("join-dots-light", &s, true)?;
    join.show = true;
    s.join = Some(join.clone());
    shot("join-shown", &s, false)?;
    join.show = false;
    join.waiting = true;
    s.join = Some(join.clone());
    shot("join-connecting", &s, false)?;
    join.waiting = false;
    join.error = "Wrong password. Check it and try again.";
    s.join = Some(join.clone());
    shot("join-wrong", &s, false)
}

/// Every state of a clicked row (hidden: nothing on screen), driven by made-up answers, on both
/// pages, alone and under the tile, dark and light, into `ROW_PICTURES`.
#[test]
#[ignore = "writes pictures; run by hand with ROW_PICTURES set"]
fn row_pictures() -> crate::ui::Result<()> {
    use crate::ui::Action;
    use glass_sys::controls::{Command, Failure};
    let dir = std::path::PathBuf::from(std::env::var("ROW_PICTURES")?);
    std::fs::create_dir_all(&dir)?;
    let ui = glass_ui::Ui::new()?;
    for (page, name) in [(Page::Wifi, "wifi"), (Page::Bluetooth, "bluetooth")] {
        let wifi = page == Page::Wifi;
        for (look, light, root) in [("dark", false, page), ("light", true, Page::Center)] {
            let start = || {
                let mut s = sample();
                s.live = true;
                s.data.devices[0].level = Some(80);
                s.open(root);
                if root != page {
                    s.dispatch(Action::Open(page), 0, |_| false);
                }
                s
            };
            let shot = |state: &str, s: &State| {
                picture(
                    &ui,
                    &dir.join(format!("{name}-{state}-{look}.png")),
                    s,
                    light,
                )
            };
            // Row 1 is known and not connected, row 0 is the one in use, row 2 is new.
            let click = |s: &mut State, i: usize| {
                let mut sent = None;
                let action = if wifi {
                    Action::Network(i)
                } else {
                    Action::Device(i)
                };
                s.dispatch(action, 0, |c| {
                    sent = Some(c);
                    true
                });
                sent.expect("sent")
            };
            let mut s = start();
            shot("idle", &s)?;
            let sent = click(&mut s, 1);
            shot("connecting", &s)?;
            s.settle(&sent, Ok(()));
            shot("connected", &s)?;
            for (why, e) in [
                ("no-answer", Failure::TimedOut),
                ("wont", Failure::Unavailable),
                ("out-of-range", Failure::OutOfRange),
            ] {
                let mut s = start();
                let sent = click(&mut s, 1);
                s.settle(&sent, Err(e));
                shot(why, &s)?;
            }
            let mut s = start();
            let sent = click(&mut s, 0);
            shot("disconnecting", &s)?;
            s.settle(&sent, Ok(()));
            shot("disconnected", &s)?;
            let mut s = start();
            let sent = click(&mut s, 2);
            // (A device pairs; an open network joins.)
            s.search(true, std::time::Instant::now());
            shot("new-while-searching", &s)?;
            assert!(wifi || matches!(sent, Command::PairDevice(_)));
            s.open(Page::Center);
            shot("tile-working", &s)?;
            s.settle(&sent, Err(Failure::TimedOut));
            shot("tile-failed", &s)?;
        }
    }
    Ok(())
}

/// Live fixes D (hidden: nothing on screen): pictures of the Control Center, Studio and Wi-Fi
/// pages, then frames of each page change into `LIVE_D_PICTURES`, to check the old page leaves.
#[test]
#[ignore = "writes pictures; run by hand with LIVE_D_PICTURES set"]
fn live_d_pictures() -> crate::ui::Result<()> {
    use crate::{
        motion::Effects,
        render::render,
        ui::{Action, Theme},
    };
    use glass_ui::{Input, Kind, Motion, Preset, Ui, diagnostics::Observer};
    use std::time::{Duration, Instant};
    let dir = std::path::PathBuf::from(std::env::var("LIVE_D_PICTURES")?);
    std::fs::create_dir_all(&dir)?;
    let ui = Ui::new_proof()?;
    let mut s = sample();
    s.grid = Grid::parse(&DEFAULT.replace("buttons:w", "saver:s,nearby:s,buttons:w"));
    for (page, name) in [
        (Page::Center, "center"),
        (Page::Studio, "studio"),
        (Page::Wifi, "wifi"),
        (Page::Power, "power"),
        (Page::Focus, "focus"),
        (Page::Bluetooth, "bluetooth"),
        (Page::Logo, "logo"),
    ] {
        s.open(page);
        picture(&ui, &dir.join(format!("cc-{name}.png")), &s, false)?;
    }
    s.glass = 8;
    s.open(Page::Center);
    picture(&ui, &dir.join("cc-center-glass8.png"), &s, false)?;
    s.glass = 60;
    let base = Motion::resolve(Preset::Default, "layout", |_| None, true, false, false);
    let m = |p: Preset, _: &str| Motion { preset: p, ..base };
    let theme = Theme::new(false, Default::default());
    let f = render(&ui, &s, theme, 760)?;
    let mut host = ui.host(Kind::Bar, &f.tree, 100, false)?;
    let mut fx = Effects::default();
    fx.apply(&host, &f, &s, None, 30, m)?;
    let mut o = Observer::proof(&host)?;
    for (page, name) in [
        (Page::Studio, "studio"),
        (Page::Wifi, "wifi"),
        (Page::Battery, "battery"),
    ] {
        for (action, way) in [(Action::Open(page), "in"), (Action::Back, "back")] {
            s.dispatch(action, 0, |_| false);
            let f = render(&ui, &s, theme, 760)?;
            host.animate_tree(f.tree.clone(), m(Preset::Default, action.motion()))?;
            fx.apply(&host, &f, &s, Some(action), 30, m)?;
            let start = Instant::now();
            for at in [40u64, 90, 160, 260, 600] {
                while start.elapsed() < Duration::from_millis(at) {
                    Input::pump(&mut [])?;
                    glass_ui::flush_frame()?;
                    while o.time()?.is_some() {}
                }
                glass_ui::flush_frame()?;
                let path = dir.join(format!("move-{name}-{way}-{at:03}ms.png"));
                for _ in 0..10 {
                    if o.save_fixture(&path)? {
                        break;
                    }
                    glass_ui::flush_frame()?;
                }
            }
        }
    }
    Ok(())
}
/// Missing G2 (hidden: nothing on screen): the Control Center with V1's quick actions row and
/// the Quick actions page (chips, switches), dark and light, into `MISSING_G2_PICTURES`.
#[test]
#[ignore = "writes pictures; run by hand with MISSING_G2_PICTURES set"]
fn missing_g2_pictures() -> crate::ui::Result<()> {
    let dir = std::path::PathBuf::from(std::env::var("MISSING_G2_PICTURES")?);
    std::fs::create_dir_all(&dir)?;
    let ui = glass_ui::Ui::new()?;
    let mut s = sample();
    s.grid = Grid::parse(&DEFAULT.replace("buttons:w", "saver:s,nearby:s,buttons:w"));
    s.appearance = 2;
    s.keyboard = Some(2);
    for light in [false, true] {
        let look = if light { "light" } else { "dark" };
        for (page, name) in [(Page::Center, "center"), (Page::Buttons, "quick-actions")] {
            s.open(page);
            picture(&ui, &dir.join(format!("cc-{name}-{look}.png")), &s, light)?;
        }
    }
    s.keyboard = Some(0);
    s.appearance = 0;
    s.open(Page::Center);
    picture(
        &ui,
        &dir.join("cc-center-keyboard-off-dark-mode.png"),
        &s,
        false,
    )?;
    Ok(())
}
/// CC battery (hidden: nothing on screen): the Battery page (charge limit, Loading / app rows) and
/// the Bluetooth page with a device battery, dark and light, into `CC_BATTERY_PICTURES`.
#[test]
#[ignore = "writes pictures; run by hand with CC_BATTERY_PICTURES set"]
fn cc_battery_pictures() -> crate::ui::Result<()> {
    use crate::state::Energy;
    let dir = std::path::PathBuf::from(std::env::var("CC_BATTERY_PICTURES")?);
    std::fs::create_dir_all(&dir)?;
    let ui = glass_ui::Ui::new()?;
    let mut s = sample();
    s.ac = true;
    s.charge_limit = Some(80);
    s.data.devices[0].level = Some(80);
    for light in [false, true] {
        let look = if light { "light" } else { "dark" };
        s.open(Page::Bluetooth);
        picture(&ui, &dir.join(format!("bluetooth-{look}.png")), &s, light)?;
        s.open(Page::Battery);
        *s.energy.lock().expect("lock") = Energy::Loading;
        picture(
            &ui,
            &dir.join(format!("battery-loading-{look}.png")),
            &s,
            light,
        )?;
        // Windows' own programs stand in for the apps; the last one has no icon.
        let _com = glass_sys::status::Worker::new();
        let icon = |exe: &str| glass_sys::pilot_data::icon(&format!(r"C:\Windows\{exe}")).ok();
        *s.energy.lock().expect("lock") = Energy::Ready(
            [
                ("Explorer", "34 %", icon("explorer.exe")),
                ("Registry", "21 %", icon("regedit.exe")),
                ("Tasks", "12 %", icon(r"System32\Taskmgr.exe")),
                ("No icon", "6 %", None),
            ]
            .map(|(name, share, icon)| crate::state::EnergyRow {
                name: name.into(),
                share: share.into(),
                icon,
            })
            .into(),
        );
        picture(&ui, &dir.join(format!("battery-{look}.png")), &s, light)?;
    }
    Ok(())
}

#[test]
fn panel_actions_and_spacing() -> crate::ui::Result<()> {
    use crate::ui::{Action, Launch, Theme};
    let ui = glass_ui::Ui::new()?;
    let mut s = sample();
    s.grid = Grid::parse(&DEFAULT.replace("buttons:w", "saver:s,nearby:s,buttons:w"));
    let frame =
        |s: &State| crate::render::render(&ui, s, Theme::new(false, Default::default()), 756);
    s.open(Page::Center);
    assert!(
        frame(&s)?
            .hits
            .iter()
            .any(|h| matches!(h.action, Action::Open(Page::Battery)))
    );
    let center = frame(&s)?;
    let slots: Vec<_> = center
        .hits
        .iter()
        .filter_map(|h| match h.action {
            Action::Plan(i) => Some(s.data.plans[i].id),
            _ => None,
        })
        .collect();
    assert_eq!(slots, [2, 0, 1]);
    assert!(
        center
            .hits
            .iter()
            .any(|h| matches!(h.action, Action::Open(Page::Studio)))
    );
    assert!(
        !center
            .hits
            .iter()
            .any(|h| matches!(h.action, Action::Studio(_)))
    );
    let now = std::time::Instant::now();
    assert!(!s.absorb(s.data.clone(), now));
    let status = glass_sys::controls::system::Status {
        keyboard: Some(2),
        ..Default::default()
    };
    assert!(s.absorb_system(status.clone(), now));
    assert!(!s.absorb_system(status, now));
    assert_eq!(s.keyboard, Some(2));
    s.open(Page::Buttons);
    let f = frame(&s)?;
    for mode in 0..4 {
        assert!(
            f.hits
                .iter()
                .any(|h| matches!(h.action, Action::KeepAwake(i) if i == mode))
        );
    }
    s.open(Page::Logo);
    let f = frame(&s)?;
    let recent = f
        .hits
        .iter()
        .filter(|h| matches!(h.action, Action::Launch(Launch::Recent(_))))
        .collect::<Vec<_>>();
    assert_eq!(recent.len(), 5);
    assert!(recent.iter().all(|h| h.r.w >= 300));
    assert!(recent.windows(2).all(|p| p[0].r.bottom() <= p[1].r.y));
    s.open(Page::Tray);
    let tray = frame(&s)?;
    assert_eq!(tray.tree.size().0, 256 + 2 * crate::ui::OUTER);
    let cells: Vec<_> = tray
        .hits
        .iter()
        .filter(|h| matches!(h.action, Action::TrayIcon(..)))
        .collect();
    assert_eq!(cells.len(), s.tray.len());
    assert!(cells.len() > 6);
    for (i, cell) in cells.iter().enumerate() {
        assert_eq!((cell.r.w, cell.r.h), (40, 40));
        assert_eq!(cell.r.x, cells[0].r.x + i as u32 % 6 * 40);
        assert_eq!(cell.r.y, cells[0].r.y + i as u32 / 6 * 40);
        assert!(
            matches!(tray.find(cell.id).expect("tray hit").action, Action::TrayIcon(index, false) if index == i)
        );
    }
    s.focus = Some(cells[6].id);
    frame(&s)?;
    s.open(Page::Sound);
    assert!(
        frame(&s)?
            .hits
            .iter()
            .any(|h| matches!(h.action, Action::Launch(Launch::Settings(Page::Sound))))
    );
    Ok(())
}

#[test]
fn inline_rows_and_focus() -> crate::ui::Result<()> {
    use crate::ui::{Action, Theme};
    let ui = glass_ui::Ui::new()?;
    let mut s = sample();
    s.open(Page::Center);
    let draw =
        |s: &State| crate::render::render(&ui, s, Theme::new(false, Default::default()), 850);
    let initial = draw(&s)?;
    let pos = |f: &crate::ui::Frame, page| {
        f.hits
            .iter()
            .find(|h| matches!(h.action,Action::Open(p) if p==page))
            .expect("tile")
            .r
            .y
    };
    for page in [
        Page::Focus,
        Page::Power,
        Page::Wifi,
        Page::Bluetooth,
        Page::Studio,
        Page::Display,
        Page::Sound,
        Page::Buttons,
    ] {
        s.dispatch(Action::Open(page), 0, |_| false);
        assert!(s.inline());
        let f = draw(&s)?;
        assert_eq!(pos(&f, page), pos(&initial, page));
        if page == Page::Focus {
            assert!(pos(&f, Page::Studio) > pos(&initial, Page::Studio));
            assert!(
                f.hits
                    .iter()
                    .any(|h| matches!(h.action, Action::FocusTimer(_)))
            );
        }
        let host = ui.host(glass_ui::Kind::Bar, &f.tree, 200, false)?;
        f.install(&host)?;
        s.dispatch(Action::Open(page), 0, |_| false);
        assert!(s.page == Page::Center);
    }
    s.focus_mode.clear();
    s.dispatch(Action::FocusTimer(0), 0, |_| false);
    assert_eq!(s.focus_mode, "dnd");
    let end = s.focus_until;
    s.dispatch(Action::FocusTimer(0), 0, |_| false);
    assert_eq!(s.focus_until, end + 1800 * glass_sys::notifications::SECOND);
    s.focus_until = crate::focus::now_ticks() - 1;
    assert!(s.expire_focus() && s.focus_mode.is_empty());
    Ok(())
}

#[test]
#[ignore = "reads real local system state, renders offscreen without actions"]
fn live_logo_v6() -> crate::ui::Result<()> {
    use crate::ui::{Action, Launch, Theme};
    let _worker = glass_sys::status::Worker::new()?;
    let ui = glass_ui::Ui::new_proof()?;
    let mut s = State::new(Grid::parse(""), Date::new(2026, 12, 20));
    s.system = glass_sys::controls::system::read(true);
    s.open(Page::Logo);
    let render = |s: &State, light| {
        crate::render::render(&ui, s, Theme::new(light, Default::default()), 850)
    };
    let count = s.system.recent.len().min(5);
    assert!(count > 0 && !s.system.device.is_empty());
    for light in [true, false] {
        for compact in [false, true] {
            assert_eq!(s.essentials, compact);
            let frame = render(&s, light)?;
            let (w, h) = frame.tree.size();
            let _ = ui.offscreen(&frame.tree, 200)?;
            assert_eq!(frame.max_scroll, 0);
            assert_eq!(
                frame
                    .hits
                    .iter()
                    .filter(|h| matches!(h.action, Action::FileOptions(_)))
                    .count(),
                count
            );
            for (i, h) in frame.hits.iter().enumerate() {
                let r = h.r;
                for other in &frame.hits[..i] {
                    let b = other.r;
                    assert!(
                        r.x + r.w <= b.x
                            || b.x + b.w <= r.x
                            || r.bottom() <= b.y
                            || b.bottom() <= r.y,
                        "overlap {} {}",
                        h.id,
                        other.id
                    );
                }
            }
            let act = |s: &mut State, a| s.dispatch(a, 0, |_| panic!("no external actions"));
            let gauges = frame
                .hits
                .iter()
                .filter(|h| matches!(h.action, Action::Gauge(_)))
                .count();
            assert_eq!(gauges, if compact { 0 } else { 3 });
            if !compact {
                use glass_ui::{Kind, Motion, Preset, diagnostics};
                let mut host = ui.host(Kind::Bar, &frame.tree, 200, false)?;
                let mut fx = crate::motion::Effects::default();
                let m =
                    |preset, id: &str| Motion::resolve(preset, id, |_| None, true, false, false);
                fx.apply(&host, &frame, &s, None, 30, m)?;
                for i in [1, 2, 0] {
                    let id = crate::render::gauge_id(i);
                    let hit = frame.find(id).ok_or("missing meter")?;
                    let (pressed, _) = crate::motion::press_targets(id, hit.action);
                    for layer in pressed {
                        host.layer(layer)?;
                    }
                    s.pressed = Some(id);
                    fx.apply(&host, &frame, &s, None, 30, m)?;
                    s.pressed = None;
                    act(&mut s, hit.action);
                    let next = render(&s, light)?;
                    assert_eq!(next.tree.size(), frame.tree.size());
                    assert_eq!(s.gauge, i);
                    host.animate_tree(next.tree.clone(), m(Preset::Default, "menus"))?;
                    fx.apply(&host, &next, &s, Some(hit.action), 30, m)?;
                    for (j, m) in s.system.meters.iter().enumerate() {
                        let ring = crate::render::gauge_id(j) + 3;
                        assert!(host.layer(ring)?.Children()?.Count()? > 0);
                        assert_eq!(
                            diagnostics::ring_target(&host, ring),
                            Some(m.fraction.unwrap_or(0.).clamp(0., 1.))
                        );
                        let pct = m
                            .fraction
                            .map_or_else(|| "—".to_owned(), |v| format!("{:.0}%", v * 100.));
                        let (em, weight, width) = if i == j {
                            (13., 600, 36)
                        } else {
                            (12., 400, 32)
                        };
                        for text in [pct.as_str(), "100%"] {
                            assert!(
                                ui.label(text, em, weight, 200, true, 0xffffffff)?.size().0
                                    <= width,
                                "meter percentage would clip"
                            );
                        }
                        if i == j {
                            let label = ["Storage", "Memory", "Battery"][i];
                            let detail = if m.detail.is_empty() {
                                "Unavailable"
                            } else {
                                m.detail.as_str()
                            };
                            assert!(
                                ui.label(
                                    &format!("{label} · {detail}"),
                                    12.,
                                    400,
                                    800,
                                    true,
                                    0xffffffff
                                )?
                                .size()
                                .0 <= 332
                            );
                            host.layer(9541)?;
                        }
                        assert_eq!(
                            host.layer(ring)?.Size()?.X,
                            if i == j { 120. } else { 112. }
                        );
                    }
                    if let Some(dir) = std::env::var_os("GLASS_V6_PROOF") {
                        // Only the three gauges and their shared detail are saved.
                        // Header, filenames and other rows are excluded before png().
                        let mut obs = diagnostics::Observer::proof(&host)?;
                        let begin = std::time::Instant::now();
                        let mut crop = None;
                        loop {
                            glass_ui::Input::pump(&mut [])?;
                            glass_ui::flush_frame()?;
                            if obs.inspect_fixture(None, |width, height, pixels| {
                                let y = hit.r.y * 2;
                                let h = 228;
                                assert_eq!(width, w * 2);
                                assert!(y + h <= height);
                                let pitch = width as usize * 4;
                                crop = Some((
                                    width,
                                    h,
                                    pixels[y as usize * pitch..(y + h) as usize * pitch].to_vec(),
                                ));
                            })? && begin.elapsed().as_millis() > 480
                            {
                                break;
                            }
                            if begin.elapsed().as_secs() >= 3 {
                                return Err("gauge proof timed out".into());
                            }
                        }
                        let (width, height, bgra) = crop.ok_or("empty gauge proof")?;
                        diagnostics::png(
                            &std::path::PathBuf::from(dir).join(format!("gauges-{i}-{light}.png")),
                            width,
                            height,
                            bgra,
                        )?;
                    }
                }
            }
            for hit in &frame.hits {
                if matches!(hit.action, Action::Confirm(_) | Action::FileOptions(_)) {
                    act(&mut s, hit.action);
                    let sub = render(&s, light)?;
                    if matches!(hit.action, Action::FileOptions(_)) {
                        assert!(
                            sub.hits
                                .iter()
                                .any(|h| matches!(h.action, Action::Launch(Launch::CopyPath)))
                        );
                    } else {
                        assert_eq!(s.page, Page::Confirm);
                    }
                    act(&mut s, Action::Back);
                    assert_eq!(s.page, Page::Logo);
                }
            }
            eprintln!(
                "V6 compact={compact} light={light} pixels={}x{} recents={count}",
                w * 2,
                h * 2
            );
            if let Some(dir) = std::env::var_os("GLASS_V6_PROOF") {
                // Never write filenames, paths or possible unsaved titles to proof images.
                let saved = s.system.recent.clone();
                for item in &mut s.system.recent {
                    item.name = "•".repeat(item.name.chars().count().min(16));
                }
                picture(
                    &ui,
                    &std::path::PathBuf::from(dir).join(format!("v6-{compact}-{light}.png")),
                    &s,
                    light,
                )?;
                s.system.recent = saved;
            }
            act(&mut s, Action::Essentials);
        }
    }
    Ok(())
}
