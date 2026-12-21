//! Per-feature compositor transitions. Drag samples bypass these until release.
use crate::{
    grid::Tile,
    render::tile_id,
    state::State,
    ui::{Action, Frame, Level, Page, Result},
};
use glass_ui::{Accent, Appear, Curve, Host, Motion, Preset, Transform};
/// What a press scales and how deep: toggles 0.85 (owner pick), rows and buttons 0.96.
/// The layers are siblings in the canvas, so each scales about its own centre.
pub(crate) fn press_targets(id: usize, action: Action) -> (Vec<usize>, f32) {
    let tile = (10_000..30_000).contains(&id) && id % 1000 == 6;
    let tile_disc = (10_000..30_000).contains(&id) && id % 1000 == 7;
    match action {
        // Only the face moves. The gauge hit area and label stay fixed.
        Action::Date(_) => (vec![id - 1], 0.94),
        Action::Gauge(_) => (vec![id + 1, id + 2, id + 3, id + 4], 0.96),
        Action::Level(_) | Action::TrayIcon(..) => (vec![], 1.),
        // The Wi-Fi/Bluetooth page switch stretches its knob instead (Canvas::switch).
        Action::Wifi | Action::Bluetooth if id == 2000 => (vec![], 1.),
        // A split tile's disc (Focus, Studio): the disc and its glyph.
        Action::Studio(_) | Action::FocusMode(_) if tile_disc => (vec![id - 6, id - 5], 0.85),
        // A detail row (Studio effects, Focus, power modes): its disc and glyph.
        Action::Studio(_) | Action::FocusMode(_) | Action::Plan(_) | Action::Toggle(_)
            if id >= 30_000 =>
        {
            (vec![id - 4, id - 3], 0.85)
        }
        // A logo-menu action (targets 60 + 3 j in a card row): its disc or icon and glyph,
        // drawn at face key 10 + 4 j of that card (render.rs logo_page).
        Action::Launch(_) | Action::Confirm(_) | Action::Power(_) | Action::Open(Page::Recent)
            if id >= 30_000 && (id % 100).checked_sub(60).is_some_and(|j| j % 3 == 0) =>
        {
            let face = id - id % 100 + 10 + (id % 100 - 60) / 3 * 4;
            (vec![face, face + 1], 0.85)
        }
        // A tile's round button and glyph; the tile's whole-area target stays put.
        Action::Toggle(_) | Action::Open(_) if tile => (vec![id - 5, id - 4], 0.85),
        // Round glyph buttons: circle and glyph.
        Action::Wifi
        | Action::Bluetooth
        | Action::Media(_)
        | Action::Back
        | Action::Close
        | Action::NextTile => (vec![id + 1, id + 2], 0.85),
        // A tile's round buttons (Quick actions row): disc and glyph.
        Action::Open(_)
        | Action::Toggle(_)
        | Action::Appearance(_)
        | Action::Keyboard(_)
        | Action::Launch(_)
            if (10_000..30_000).contains(&id) && id.is_multiple_of(10) =>
        {
            (vec![id + 1, id + 2], 0.85)
        }
        _ => (vec![id, id + 1, id + 2], 0.96),
    }
}
/// Detail rows rise in one after another: (row index, sub-key) for keys 30000 + 100 i + j.
const ROW: usize = 30_000;
#[derive(Default)]
pub struct Effects {
    waves: Option<Accent>,
    equalizer: Option<(bool, u32)>,
    wobbling: u32,
    wobble_fps: u32,
    pending: Option<Page>,
    pressed: Option<usize>,
    /// Layers held down by the current press, and whether they are toggles.
    held: Vec<Transform>,
    toggle: bool,
    connected: Vec<usize>,
    rows: Option<(Page, usize)>,
    expanded: Option<Page>,
    tray_count: usize,
    // Hover, press and release share the same spring and its current velocity.
    tray_lift: Option<(usize, bool, Transform)>,
    focus: Option<bool>,
    playing: Option<bool>,
}
impl Effects {
    pub fn apply(
        &mut self,
        host: &Host,
        frame: &Frame,
        s: &State,
        action: Option<Action>,
        fps: u32,
        motion: impl Fn(Preset, &str) -> Motion,
    ) -> Result<()> {
        let bounce = |id: usize, name: &str, peak: [f32; 2]| -> Result<()> {
            if host.layer(id).is_ok() {
                host.swell(id, peak, motion(Preset::Bouncy, name))?
            }
            Ok(())
        };
        if self.pressed != s.pressed {
            self.pressed = s.pressed;
            // Held down on the press spring until release; toggles land on a bouncy spring.
            let up = motion(
                if self.toggle {
                    Preset::Bouncy
                } else {
                    Preset::Press
                },
                "cc_toggles",
            );
            for mut t in self.held.drain(..) {
                t.press(1., up)?
            }
            if let Some(hit) = s.pressed.and_then(|id| frame.find(id)) {
                let (layers, depth) = press_targets(hit.id, hit.action);
                self.toggle = depth < 0.9;
                for id in layers {
                    if host.layer(id).is_ok() {
                        let mut t = host.anchored(id, [0.5, 0.5])?;
                        t.press(depth, motion(Preset::Press, "cc_toggles"))?;
                        self.held.push(t)
                    }
                }
            }
        }
        if s.page == Page::Logo && !s.essentials {
            use crate::ui::{BLUE, GREEN, PURPLE, RED};
            let m = motion(Preset::Default, "menus");
            for (i, v) in s.system.meters.iter().enumerate() {
                let key = crate::render::gauge_id(i);
                let fill = v.fraction.unwrap_or(0.).clamp(0., 1.);
                let color = match i {
                    0 if fill > 0.9 => RED,
                    0 => BLUE,
                    1 => PURPLE,
                    _ if fill <= 0.2 => RED,
                    _ => GREEN,
                };
                let selected = s.gauge == i;
                let ring = |progress, argb| glass_ui::Ring {
                    progress,
                    argb,
                    width: if selected { 4. } else { 2.5 },
                    ms: 240.,
                    curve: Curve::Out,
                };
                host.ring(key + 2, ring(1., 0x48868e9d), m)?;
                host.ring(
                    key + 3,
                    ring(
                        fill,
                        if selected {
                            color
                        } else {
                            (color & 0xffffff) | 0xa0000000
                        },
                    ),
                    m,
                )?;
            }
        }
        // Focus: the glyph turns sun -> moon (or back) with one spin when it changes.
        let focus = !s.focus_mode.is_empty();
        if (s.page == Page::Center || s.inline()) && host.layer(tile_id(Tile::Focus) + 2).is_ok() {
            if self.focus.is_some_and(|f| f != focus) {
                let glyph = tile_id(Tile::Focus) + 2;
                host.anchored(glyph, [0.5, 0.5])?;
                let turn = if focus { std::f32::consts::TAU } else { 0. };
                host.ease(
                    glyph,
                    "RotationAngle",
                    turn,
                    450.,
                    Curve::Standard,
                    motion(Preset::Default, "cc_toggles"),
                )?;
            }
            self.focus = Some(focus);
        }
        // Reuse the same glyph through open, reversal and close. Composition
        // starts the replacement curve at the angle currently on screen.
        let expanded = s.inline().then_some(s.page);
        if self.expanded != expanded {
            for page in [self.expanded, expanded].into_iter().flatten() {
                let Some(tile) = page.source() else { continue };
                let id = tile_id(tile)
                    + match page {
                        Page::Wifi => 16,
                        Page::Bluetooth => 36,
                        Page::Power => 2,
                        Page::Buttons => 52,
                        _ => 5,
                    };
                if host.layer(id).is_ok() {
                    host.anchored(id, [0.5, 0.5])?;
                    let open = expanded == Some(page);
                    let turn = if !open {
                        0.
                    } else if page == Page::Buttons {
                        std::f32::consts::PI
                    } else {
                        std::f32::consts::FRAC_PI_2
                    };
                    host.ease(
                        id,
                        "RotationAngle",
                        turn,
                        if open { 200. } else { 140. },
                        Curve::Out,
                        motion(Preset::Default, "menus"),
                    )?;
                }
            }
            self.expanded = expanded;
        }
        let tray_count = if s.page == Page::Tray {
            s.tray.len()
        } else {
            0
        };
        if tray_count > self.tray_count {
            let m = motion(Preset::Default, "menus");
            for i in self.tray_count..tray_count {
                let id = (1 << 26) + 3 * i + 1;
                if host.layer(id).is_ok() {
                    host.transition(
                        id,
                        Appear {
                            ms: 180.,
                            delay: (i / 6).min(4) as f32 * 28.,
                            offset: [0., 4.],
                            scale: 1.,
                            curve: Curve::Out,
                        },
                        false,
                        m,
                    )?;
                }
            }
        }
        self.tray_count = tray_count;
        if tray_count > 0 || self.tray_lift.is_some() {
            let m = motion(Preset::Press, "menus");
            let active = s
                .pressed
                .or(s.hover)
                .filter(|_| tray_count > 0 && m.live)
                .and_then(|id| frame.find(id))
                .filter(|h| matches!(h.action, Action::TrayIcon(..)))
                .map(|h| (h.id + 1, s.pressed == Some(h.id)));
            if self.tray_lift.as_ref().map(|(id, down, _)| (*id, *down)) != active {
                if let Some((old, _, mut t)) = self
                    .tray_lift
                    .take_if(|(old, _, _)| active.is_none_or(|(id, _)| id != *old))
                    && host.layer(old).is_ok()
                {
                    t.press(1., m)?;
                    host.ease(old, "RotationAngle", 0., 190., Curve::Out, m)?;
                }
                if let Some((id, down)) = active
                    && let Ok(layer) = host.layer(id)
                {
                    let mut t = match self.tray_lift.take() {
                        Some((_, _, t)) => t,
                        None => host.anchored(id, [0.5, 0.5])?,
                    };
                    let mut axis = layer.RotationAxis()?;
                    axis.X = 0.8;
                    axis.Y = -0.6;
                    axis.Z = 0.;
                    layer.SetRotationAxis(axis)?;
                    t.press(if down { 0.94 } else { 1.08 }, m)?;
                    host.ease(
                        id,
                        "RotationAngle",
                        if down { 0. } else { 0.24 },
                        110.,
                        Curve::Out,
                        m,
                    )?;
                    self.tray_lift = Some((id, down, t));
                }
            }
        }

        // Rows of a detail page (Wi-Fi, Bluetooth, Sound, plans) rise in 30 ms apart;
        // rows a scan adds later follow the same way, only the new ones.
        let count = (0..200)
            .take_while(|i| (1..=6).any(|j| host.layer(ROW + 100 * i + j).is_ok()))
            .count();
        let start = match self.rows {
            Some((page, n)) if page == s.page => n,
            _ => 0,
        };
        if s.page != Page::Center && count > start {
            let m = motion(Preset::Default, "menus");
            for i in start..count {
                let rise = Appear {
                    ms: 220.,
                    delay: (i - start).min(8) as f32 * 30.,
                    offset: [0., 10.],
                    scale: 1.,
                    curve: Curve::Out,
                };
                for j in 1..=6 {
                    let id = ROW + 100 * i + j;
                    if host.layer(id).is_ok() {
                        host.transition(id, rise, false, m)?
                    }
                }
            }
        }
        self.rows = Some((s.page, count));
        let wobble = s.page == Page::Center && s.editing && motion(Preset::Default, "cc_edit").live;
        if wobble || self.wobbling != 0 {
            for (i, tile) in crate::grid::TILES.into_iter().enumerate() {
                let key = tile_id(tile);
                let bit = 1 << i;
                let mounted = host.layer(key).is_ok();
                let on = wobble && mounted;
                if mounted && (on != (self.wobbling & bit != 0) || fps != self.wobble_fps) {
                    host.repeat(key, glass_ui::Loop::Wobble, i as f32 * 0.125, fps, on)?;
                }
                if on {
                    self.wobbling |= bit
                } else {
                    self.wobbling &= !bit
                }
            }
            self.wobble_fps = fps;
        }
        // Play <-> pause: the new glyph crossfades in with a 4 px rise (glyph swap, 150 ms).
        let glyph = tile_id(Tile::Media) + 22;
        if (s.page == Page::Center || s.inline()) && host.layer(glyph).is_ok() {
            if self.playing.is_some_and(|p| p != s.playing) {
                let swap = Appear {
                    ms: 150.,
                    delay: 0.,
                    offset: [0., 4.],
                    scale: 1.,
                    curve: Curve::Out,
                };
                host.transition(glyph, swap, false, motion(Preset::Default, "menus"))?;
            }
            self.playing = Some(s.playing);
        } else {
            self.playing = None;
        }
        let eq = tile_id(Tile::Media) + 4;
        if (s.page == Page::Center || s.inline()) && host.layer(eq).is_ok() {
            let on = s.playing && s.eq_running && motion(Preset::Default, "now_bars").live;
            if self.equalizer != Some((on, fps)) {
                // The owner's music bars: four periods (450-680 ms), as on the island.
                for (i, period) in [0.45, 0.53, 0.61, 0.68].into_iter().enumerate() {
                    host.cycle(
                        eq + i,
                        glass_ui::Loop::Height,
                        i as f32 * 0.31,
                        period,
                        fps,
                        on,
                    )?;
                }
                self.equalizer = Some((on, fps));
            }
        } else {
            self.equalizer = None;
        }
        let pending = (!frame.pulse.is_empty()).then_some(s.page);
        if pending != self.pending {
            self.pending = pending;
            for &id in &frame.pulse {
                let sweep = id == 2030;
                let effect = if sweep { "wifi_search" } else { "bt_search" };
                host.searching(
                    id,
                    (!sweep).then_some((id - 2030) as f32 * 0.5),
                    fps,
                    motion(Preset::Default, effect),
                )?;
            }
        }
        let connected = if s.page == Page::Bluetooth {
            s.data
                .devices
                .iter()
                .enumerate()
                .filter_map(|(i, d)| d.connected.then_some(i))
                .collect()
        } else {
            vec![]
        };
        for &i in &connected {
            if !self.connected.contains(&i) {
                bounce(30002 + 100 * i, "bt_connected", [1.16, 1.16])?
            }
        }
        self.connected = connected;
        let Some(action) = action else { return Ok(()) };
        self.waves = None;
        match action {
            Action::Wifi | Action::Bluetooth => {
                let on = if matches!(action, Action::Bluetooth) {
                    s.data.bluetooth
                } else {
                    s.data.wifi
                };
                // The press already dipped to 0.85 and sprang back on a bouncy spring;
                // only turning on adds the glyph's small pop.
                if s.page == Page::Center && on == Some(true) {
                    let k = tile_id(Tile::Connections)
                        + if matches!(action, Action::Bluetooth) {
                            30
                        } else {
                            10
                        };
                    bounce(k + 2, "bt_on", [1.08, 1.08])?
                }
            }
            Action::Studio(i) => {
                // The box already popped on its press release; the tick draws in.
                let key = 30003 + i * 100;
                if host.layer(key + 1).is_ok() {
                    host.draw_mark(key + 1, motion(Preset::Bouncy, "checkbox"))?
                }
            }
            Action::Level(Level::Display | Level::Glass) => {}
            Action::Level(level) => {
                if let Some(hit) = frame
                    .hits
                    .iter()
                    .find(|hit| matches!(hit.action,Action::Level(l) if l==level))
                {
                    let value = match level {
                        Level::Sound => s.data.volume,
                        Level::Display => s.data.brightness,
                        Level::Output(i) => s.data.outputs.get(i).and_then(|v| v.level),
                        Level::App(i) => s.data.apps.get(i).map(|a| a.volume),
                        Level::Glass => Some(s.glass),
                    }
                    .unwrap_or_default();
                    {
                        self.waves = host.waves(
                            hit.id + 1,
                            value as f32 / 100.,
                            motion(Preset::Snappy, "volume"),
                        )?
                    }
                }
            }
            Action::Plan(_) => bounce(2999, "power_plan", [1.03, 0.88])?,
            Action::Open(Page::Power) => bounce(tile_id(Tile::Power), "power_mode", [1.04, 0.92])?,
            // Page change: the new title and subtitle slide 16 px in from the side they
            // come from and fade in; the old page's rows leave on the engine's exit.
            Action::Open(_) | Action::Back | Action::AppMenu(_) => {
                let side = if matches!(action, Action::Back) {
                    -16.
                } else {
                    16.
                };
                for (i, id) in [910, 920].into_iter().enumerate() {
                    if host.layer(id).is_ok() {
                        let a = Appear {
                            ms: 220.,
                            delay: i as f32 * 30.,
                            offset: [side, 0.],
                            scale: 1.,
                            curve: Curve::Out,
                        };
                        host.transition(id, a, false, motion(Preset::Default, "settings_page"))?
                    }
                }
            }
            _ => {}
        }
        Ok(())
    }
}
#[test]
fn interruption() -> Result<()> {
    use crate::{fixtures::sample, render::render, ui::Theme};
    let ui = glass_ui::Ui::new()?;
    let mut s = sample();
    let mut fx = Effects::default();
    let m = |preset, id: &str| Motion::resolve(preset, id, |_| None, true, false, false);
    let frame = |s: &State| render(&ui, s, Theme::new(false, Default::default()), 760);
    let mut host = ui.host(glass_ui::Kind::Bar, &frame(&s)?.tree, 100, false)?;
    for (page, action) in [
        (Page::Center, Action::Bluetooth),
        (Page::Studio, Action::Studio(0)),
        (Page::Wifi, Action::Wifi),
        (Page::Bluetooth, Action::Bluetooth),
        (Page::Sound, Action::Level(Level::Sound)),
        (Page::Display, Action::Level(Level::Display)),
        (Page::Battery, Action::Plan(1)),
        (Page::Center, Action::Back),
    ] {
        s.page = page;
        s.busy = true;
        s.plans = true;
        let f = frame(&s)?;
        host.animate_tree(f.tree.clone(), m(Preset::Default, action.motion()))?;
        fx.apply(&host, &f, &s, Some(action), 30, m)?;
        assert!(!host.visible());
    }
    // Hover, press, release, then leave. The icon moves, the target and
    // six-column grid must remain unchanged, even across a quick reversal.
    s.open(Page::Tray);
    let initial = frame(&s)?;
    let first = initial
        .hits
        .iter()
        .find(|h| matches!(h.action, Action::TrayIcon(..)))
        .ok_or("missing tray icon")?;
    let id = first.id;
    for (over, down) in [(true, false), (true, true), (true, false), (false, false)] {
        s.hover = over.then_some(id);
        s.pressed = down.then_some(id);
        let f = frame(&s)?;
        host.animate_tree(f.tree.clone(), m(Preset::Default, "menus"))?;
        fx.apply(&host, &f, &s, None, 30, m)?;
        let r = f.find(id).ok_or("lost tray target")?.r;
        assert_eq!((r.x, r.y, r.w, r.h), (first.r.x, first.r.y, 40, 40));
        assert_eq!(initial.tree.size(), f.tree.size());
        assert_eq!(
            fx.tray_lift.as_ref().map(|(key, p, _)| (*key, *p)),
            over.then_some((id + 1, down))
        );
    }
    // A logo-menu press reaches the icon inside its card (nested keys get layers too).
    s.page = Page::Logo;
    let f = frame(&s)?;
    host.animate_tree(f.tree.clone(), m(Preset::Default, "menus"))?;
    let updates =
        |h: &&crate::ui::Hit| matches!(h.action, Action::Launch(crate::ui::Launch::Updates));
    let hit = f.hits.iter().find(updates).ok_or("no Updates tile")?;
    let (layers, _) = press_targets(hit.id, hit.action);
    for id in layers {
        host.layer(id)?;
    }
    s.open(Page::Logo);
    for i in [0, 1, 2, 0] {
        let hit = frame(&s)?
            .find(crate::render::gauge_id(i))
            .ok_or("missing gauge")?;
        s.dispatch(hit.action, 0, |_| {
            panic!("selecting a gauge must not launch anything")
        });
        assert_eq!(s.gauge, i);
        let f = frame(&s)?;
        host.animate_tree(f.tree.clone(), m(Preset::Default, "menus"))?;
        fx.apply(&host, &f, &s, Some(hit.action), 30, m)?;
        host.layer(9541)?;
        assert!(
            f.hits
                .iter()
                .any(|h| matches!(h.action, Action::Launch(crate::ui::Launch::About)))
        );
    }
    s.dispatch(Action::Essentials, 0, |_| panic!("unexpected command"));
    assert!(frame(&s)?.find(crate::render::gauge_id(0)).is_none());
    s.open(Page::Calendar);
    for action in [
        Action::Today,
        Action::Date(s.today.add_days(if s.today.day == 1 { 1 } else { -1 })),
        Action::Today,
    ] {
        s.dispatch(action, 0, |_| {
            panic!("date selection cannot launch anything")
        });
        let f = frame(&s)?;
        host.animate_tree(f.tree.clone(), m(Preset::Default, "menus"))?;
        if matches!(action, Action::Date(_)) {
            assert!(f.hits.iter().any(|h| matches!(h.action, Action::Back)));
            s.dispatch(Action::Back, 0, |_| panic!());
            host.animate_tree(frame(&s)?.tree, m(Preset::Default, "menus"))?;
        }
        host.layer(4200)?;
        host.layer(4201)?;
        for hit in f
            .hits
            .iter()
            .filter(|h| matches!(h.action, Action::Date(_)))
        {
            for layer in press_targets(hit.id, hit.action).0 {
                host.layer(layer)?;
            }
        }
    }
    Ok(())
}
#[test]
fn press_depths() {
    use crate::{grid::Tile, ui::Page};
    let tile = tile_id(Tile::Focus) + 6;
    // Owner pick: toggles dip to 0.85 and the tile's whole-area target never scales.
    assert_eq!(
        press_targets(tile, Action::Open(Page::Focus)),
        (vec![tile - 5, tile - 4], 0.85)
    );
    assert_eq!(
        press_targets(tile, Action::Toggle(glass_sys::controls::Toggle::Camera)).1,
        0.85
    );
    let wifi = tile_id(Tile::Connections) + 10;
    assert_eq!(
        press_targets(wifi, Action::Wifi),
        (vec![wifi + 1, wifi + 2], 0.85)
    );
    assert_eq!(
        press_targets(30_106, Action::Studio(1)),
        (vec![30_102, 30_103], 0.85)
    );
    // Split tiles: the disc's own target presses the disc and glyph.
    assert_eq!(
        press_targets(tile_id(Tile::Focus) + 7, Action::FocusMode(0)),
        (
            vec![tile_id(Tile::Focus) + 1, tile_id(Tile::Focus) + 2],
            0.85
        )
    );
    // Logo menu: row 1's third quick tile (Updates), row 3's Log Out; Confirm's buttons not.
    assert_eq!(
        press_targets(30_166, Action::Launch(crate::ui::Launch::Updates)),
        (vec![30_118, 30_119], 0.85)
    );
    let log_out = Action::Confirm(glass_sys::controls::Power::LogOut);
    assert_eq!(press_targets(30_366, log_out).0, vec![30_318, 30_319]);
    let shut = Action::Power(glass_sys::controls::Power::ShutDown);
    assert_eq!(press_targets(30_070, shut).0, vec![30_070, 30_071, 30_072]);
    assert_eq!(press_targets(30_206, Action::Device(2)).1, 0.96);
    assert_eq!(
        press_targets(930, Action::Edit),
        (vec![930, 931, 932], 0.96)
    );
    let quick = tile_id(Tile::Buttons) + 20;
    assert_eq!(
        press_targets(quick, Action::Toggle(glass_sys::controls::Toggle::Awake)),
        (vec![quick + 1, quick + 2], 0.85)
    );
    assert!(press_targets(2000, Action::Wifi).0.is_empty());
    assert!(
        press_targets(10_016, Action::Level(Level::Sound))
            .0
            .is_empty()
    );
}
