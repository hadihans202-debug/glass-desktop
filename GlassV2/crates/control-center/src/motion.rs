//! Per-feature compositor transitions. Drag samples bypass these until release.
use crate::{
    grid::Tile,
    render::{ROWS, TITLE, TITLE_BACK, tile_id},
    state::State,
    ui::{Action, Frame, Level, Page, Result},
};
use glass_ui::{Accent, Appear, Curve, Host, Motion, Node, Preset, Transform};
use std::collections::HashMap;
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
        Action::Toggle(_) | Action::Presenter | Action::Open(_) if tile => {
            (vec![id - 5, id - 4], 0.85)
        }
        // Round glyph buttons: circle and glyph.
        Action::Wifi | Action::Bluetooth | Action::Media(_) | Action::Back | Action::Close => {
            (vec![id + 1, id + 2], 0.85)
        }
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
/// Rows of a detail page (Wi-Fi, Bluetooth, Sound, plans) rise in 30 ms apart, each as one
/// piece: every key of the row, and the highlight of the mode in use with its row. Rows a scan
/// adds later follow the same way.
pub(crate) fn rise(key: usize, s: &State) -> Option<Appear> {
    let row = row(key, s)?;
    let delay = match s.page {
        // A mark or a word that comes to a row already there does not wait for the row's turn.
        Page::Wifi | Page::Bluetooth if row < crate::render::TOOL_ROWS => {
            let wifi = s.page == Page::Wifi;
            s.links.arrives(wifi, row, std::time::Instant::now())?
        }
        Page::Wifi => {
            let row = s.data.networks.len() + row - crate::render::TOOL_ROWS;
            row.min(8) as f32 * 30.
        }
        _ => row.min(8) as f32 * 30.,
    };
    Some(Appear {
        ms: 220.,
        delay,
        offset: [0., 10.],
        scale: 1.,
        curve: Curve::Out,
    })
}
/// The number of the detail row this key is part of.
fn row(key: usize, s: &State) -> Option<usize> {
    if key == crate::render::PICKED {
        return s.data.plans.iter().position(|p| p.active);
    }
    let radio = matches!(s.page, Page::Wifi | Page::Bluetooth);
    let row = key.checked_sub(ROW)? / 100;
    (row < if radio { 10_000 } else { 100 }).then_some(row)
}
/// The title and the header's button come in 16 px from the side of the page they belong to.
/// On the node, so they are unseen while they wait for the old title to go: a transition set
/// after the mount starts from what shows, which is already the whole new title.
pub(crate) fn slide(key: usize, deeper: bool) -> Option<Appear> {
    let i = match key {
        TITLE | TITLE_BACK => 0.,
        920 | 921 => 1.,
        _ => return None,
    };
    Some(Appear {
        ms: 220.,
        delay: i * 30.,
        offset: [if deeper { 16. } else { -16. }, 0.],
        scale: 1.,
        curve: Curve::Out,
    })
}
/// Its glyph, whether it is connected, and the click it answers.
type Said = (char, bool, Option<(crate::links::Doing, crate::links::End)>);
#[derive(Default)]
pub struct Effects {
    waves: Option<Accent>,
    equalizer: Option<(bool, u32)>,
    wobbling: u32,
    wobble_fps: u32,
    /// The page's waiting marks, and the rows' own, that already run.
    pulse: Option<(Page, Vec<usize>)>,
    spin: Vec<usize>,
    /// What each network or device row says, by its number, and what the radios' tile does.
    links: Option<(Page, HashMap<usize, Said>)>,
    tile: Option<[String; 2]>,
    pressed: Option<usize>,
    /// Layers held down by the current press, and whether they are toggles.
    held: Vec<Transform>,
    toggle: bool,
    /// The first page has been shown.
    opened: bool,
    /// The page shown last and its row layers.
    rows: Option<(Page, Vec<usize>)>,
    expanded: Option<Page>,
    tray_count: usize,
    // Hover, press and release share the same spring and its current velocity.
    tray_lift: Option<(usize, bool, Transform)>,
    focus: Option<bool>,
    playing: Option<bool>,
    lanes: Lanes,
    /// The title key shown last.
    titled: Option<usize>,
    /// The page shown last had the tiles on it.
    tiles: bool,
}
type Tie = Box<dyn Fn() -> Result<()>>;
/// How far a shorter page cuts the scroll. Another page starts at its top: it does not fall in
/// from where the last one was.
fn cut(tiles_stay: bool, scrolled: u32, max_scroll: u32) -> Option<f32> {
    (tiles_stay && scrolled > max_scroll).then(|| (scrolled - max_scroll) as f32)
}
#[test]
fn only_tiles_that_stay_glide_down() {
    assert_eq!(cut(true, 250, 0), Some(250.));
    assert_eq!(
        cut(false, 250, 0),
        None,
        "Battery opened from a scrolled page"
    );
    assert_eq!(cut(true, 250, 40), Some(210.), "also when it still scrolls");
    assert_eq!(cut(true, 0, 0), None);
}
/// What stands in the scrolled rows, as the last `Effects::lanes` tied it.
#[derive(Default)]
struct Lanes {
    /// (key, top, bottom) of the tiles and the open page.
    shown: Vec<(usize, u32, u32)>,
    scrolls: bool,
    /// The open page, and what ties its clip again once it leaves.
    drawer: Option<(usize, Tie)>,
}
/// Old and new cannot share a place: the page under a tile shows only between the tiles above
/// and below it, a tile only below the one above it, and all of it only inside the glass. The
/// compositor reads the edges from the layers where they are right now, so this holds for any
/// spring, any speed and any interruption.
impl Lanes {
    /// True when the page under a tile was not there before.
    fn tie(&mut self, host: &Host, frame: &Frame) -> Result<bool> {
        use crate::render::{DRAWERS, TILE, VIEWPORT};
        use crate::ui::{OUTER, WIDTH};
        let parts = frame.tree.children();
        let view = parts.iter().find(|n| n.key() == Some(VIEWPORT));
        let mut shown = Vec::new();
        for n in view
            .iter()
            .flat_map(|v| v.children())
            .flat_map(|r| r.children())
        {
            let tile = |k: &usize| (10_000..29_000).contains(k) && k % 1000 == TILE;
            if let Some(k) = n.key().filter(|k| tile(k) || DRAWERS.contains(k)) {
                let y = n.origin().1;
                shown.push((k, y, y + n.size().1));
            }
        }
        let scrolls = frame.max_scroll > 0;
        // (a device that came back has lost the clips)
        let tied = |k: usize| host.layer(k).is_ok_and(|v| v.Clip().is_ok());
        if shown == self.shown
            && scrolls == self.scrolls
            && shown.iter().all(|&(k, ..)| tied(k))
            && (view.is_none() || tied(VIEWPORT))
        {
            return Ok(false);
        }
        let s = host.scale();
        // The panel's glass (after its shadow): its layer has the size it shows at this moment.
        if view.is_some()
            && let Some(plate) = parts.get(1).and_then(Node::key)
        {
            let (v, p) = (host.layer(VIEWPORT)?, host.layer(plate)?);
            let clip = v.Compositor()?.CreateRectangleClip()?;
            clip.SetLeft(-FAR)?;
            // (it replaces the clip of `Scroll::attach`: rows never slide over the header)
            clip.SetTop(0.)?;
            clip.SetRight(FAR)?;
            let edge = v.Compositor()?.CreateExpressionAnimationWithExpression(
                &"p.Offset.Y + p.Size.Y - gap - v.Offset.Y".into(),
            )?;
            edge.SetReferenceParameter(&"p".into(), p)?;
            edge.SetReferenceParameter(&"v".into(), v)?;
            edge.SetScalarParameter(&"gap".into(), 7. * s)?;
            clip.StartAnimation(&"Bottom".into(), &edge)?;
            v.SetClip(&clip)?;
        }
        let was = self.drawer.take();
        let mut opened = false;
        // In Edit tiles change places and pass each other: none may cut another away.
        let editing = (frame.hits.iter()).any(|h| matches!(h.action, Action::Pick(_)));
        for &(k, top, bottom) in &shown {
            let v = host.layer(k)?;
            let c = v.Compositor()?;
            let clip = c.CreateRectangleClip()?;
            clip.SetLeft(-FAR)?;
            clip.SetTop(-FAR)?;
            clip.SetRight(FAR)?;
            clip.SetBottom(FAR)?;
            let tiles = || shown.iter().filter(|t| !DRAWERS.contains(&t.0));
            let above = tiles().filter(|t| t.2 <= top).max_by_key(|t| t.2);
            if let Some(above) = above.filter(|_| !editing) {
                let edge = c.CreateExpressionAnimationWithExpression(
                    &"a.Offset.Y + a.Size.Y - v.Offset.Y".into(),
                )?;
                edge.SetReferenceParameter(&"a".into(), host.layer(above.0)?)?;
                edge.SetReferenceParameter(&"v".into(), v)?;
                clip.StartAnimation(&"Top".into(), &edge)?;
            }
            if DRAWERS.contains(&k) {
                opened = was.as_ref().is_none_or(|w| w.0 != k);
                // The page's own plate: its lower corners stay round while the tiles move.
                clip.SetLeft((OUTER as f32 * s).round())?;
                clip.SetRight(((OUTER + WIDTH) as f32 * s).round())?;
                let mut round = clip.BottomLeftRadius()?;
                (round.X, round.Y) = (18. * s, 18. * s);
                clip.SetBottomLeftRadius(round)?;
                clip.SetBottomRightRadius(round)?;
                let mut leave: Tie = Box::new(|| Ok(()));
                if let Some(below) = tiles().filter(|t| t.1 >= bottom).min_by_key(|t| t.1) {
                    let edge = c.CreateExpressionAnimationWithExpression(
                        &"b.Offset.Y - gap - v.Offset.Y".into(),
                    )?;
                    edge.SetReferenceParameter(&"b".into(), host.layer(below.0)?)?;
                    edge.SetReferenceParameter(&"v".into(), v)?;
                    edge.SetScalarParameter(&"gap".into(), 7. * s)?;
                    clip.StartAnimation(&"Bottom".into(), &edge)?;
                    // A tile that was scrolled out of sight lands at once and waits unseen for
                    // the page to fade: until it shows, the page keeps its place.
                    edge.SetExpression(
                        &"b.Opacity < 0.01 ? v.Size.Y : b.Offset.Y - gap - v.Offset.Y".into(),
                    )?;
                    let clip = clip.clone();
                    leave = Box::new(move || Ok(clip.StartAnimation(&"Bottom".into(), &edge)?));
                }
                self.drawer = Some((k, leave));
            }
            v.SetClip(&clip)?;
        }
        if let Some((k, leave)) = was
            && shown.iter().all(|t| t.0 != k)
        {
            leave()?
        }
        (self.shown, self.scrolls) = (shown, scrolls);
        Ok(opened)
    }
}
/// Past any edge (px): a side that cuts nothing.
const FAR: f32 = 16_384.;
/// The rows of the page and, in a page that just opened under its tile, everything on it:
/// (key, in a page that just opened).
fn arriving(n: &Node, s: &State, opened: bool, fresh: bool, out: &mut Vec<(usize, bool)>) {
    use crate::render::{DRAWERS, TILE};
    for c in n.children() {
        let k = c.key().unwrap_or(0);
        if row(k, s).is_some() || (fresh && k >= 1000 && !(29_000..DRAWERS.start).contains(&k)) {
            out.push((k, fresh))
        } else if k % 1000 != TILE {
            arriving(c, s, opened, opened && DRAWERS.contains(&k), out)
        }
    }
}
impl Effects {
    /// The network and device rows, and their tile: a changed word or sign fades in with a 4 px
    /// rise; a row that connected swells once and its tick draws in.
    fn rows(&mut self, host: &Host, s: &State, motion: Motion) -> Result<()> {
        let swap = |id: usize| -> Result<()> {
            let rise = Appear {
                offset: [0., 4.],
                scale: 1.,
                ..Appear::ENTER
            };
            if host.layer(id).is_ok() {
                host.transition(id, rise, false, motion)?
            }
            Ok(())
        };
        let tile = [0, 1].map(|i| crate::render::radio_text(s, i));
        if s.page == Page::Center || s.inline() {
            for i in 0..2 {
                if self.tile.as_ref().is_some_and(|was| was[i] != tile[i]) {
                    swap(tile_id(Tile::Connections) + 15 + 20 * i)?
                }
            }
            self.tile = Some(tile);
        } else {
            self.tile = None;
        }
        let wifi = s.page == Page::Wifi;
        let items = match s.page {
            Page::Wifi => &s.data.networks,
            Page::Bluetooth => &s.data.devices,
            _ => {
                self.links = None;
                return Ok(());
            }
        };
        let said: HashMap<usize, Said> = (items.iter().enumerate())
            .map(|(i, item)| {
                let glyph = crate::render::row_glyph(wifi, item);
                let link = s.links.of(wifi, item);
                (s.links.slot(wifi, items, i), (glyph, item.connected, link))
            })
            .collect();
        let was = self.links.take().filter(|w| w.0 == s.page).map(|w| w.1);
        for (slot, now) in &said {
            let k = ROW + 100 * slot;
            let old = was.as_ref().and_then(|w| w.get(slot));
            if now.1 && old.is_none_or(|old| !old.1) && host.layer(k + 2).is_ok() {
                host.swell(k + 2, [1.16, 1.16], motion)?
            }
            let Some(old) = old else { continue };
            if old.0 != now.0 {
                swap(k + 3)?
            }
            if (old.1, old.2) != (now.1, now.2) {
                swap(k + 5)?;
                swap(k + 7)?;
                let tick = k + crate::render::TICK;
                if host.layer(tick).is_ok() {
                    host.draw_mark(tick, motion)?
                }
            }
        }
        self.links = Some((s.page, said));
        Ok(())
    }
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
                // A nearly full or nearly empty gauge stays red with "Colourful icons" off.
                let plain = |c| glass_sys::tint::hue(c, 0xff8e8e93);
                let color = match i {
                    0 if fill > 0.9 => RED,
                    0 => plain(BLUE),
                    1 => plain(PURPLE),
                    _ if fill <= 0.2 => RED,
                    _ => plain(GREEN),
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
                    motion(Preset::Default, "focus"),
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

        let titled = [TITLE, TITLE_BACK]
            .into_iter()
            .find(|&k| frame.tree.rect_of(k).is_some());
        let was_titled = std::mem::replace(&mut self.titled, titled);
        let opened = self.lanes.tie(host, frame)?;
        // A shorter page cuts the scroll position to its new end in one frame. The rows start
        // from where they stood and glide there on the spring that moves the tiles.
        let tiles = s.page == Page::Center || s.inline();
        let was_tiles = std::mem::replace(&mut self.tiles, tiles);
        if let Some(action) = action
            && host.layer(ROWS).is_ok()
            && let Some(up) = cut(was_tiles && tiles, s.scrolled, frame.max_scroll)
        {
            host.arrive(ROWS, [0., -up], motion(Preset::Default, action.motion()))?
        }
        // Rows rise as they mount (`rise`, render.rs). Three cases mount nothing by themselves:
        // a page the panel opens on (its rows are there from the first frame), one list page
        // straight after another (the same keys, so an old row would turn into the new one in
        // flight), and a page under its tile (its layer is what mounts, with all of it inside).
        let mut parts = Vec::new();
        if s.page != Page::Center {
            arriving(&frame.tree, s, opened, false, &mut parts);
        }
        let first = !std::mem::replace(&mut self.opened, true);
        let rows = parts.iter().map(|p| p.0).collect();
        let was = self.rows.replace((s.page, rows));
        let m = motion(Preset::Default, "menus");
        for (id, fresh) in parts {
            let kept = |(page, ids): &(Page, Vec<usize>)| *page != s.page && ids.contains(&id);
            if first || fresh || was.as_ref().is_some_and(kept) {
                host.transition(id, rise(id, s).unwrap_or(Appear::ENTER), false, m)?
            }
        }
        let wobble = s.page == Page::Center && s.editing && motion(Preset::Default, "cc_edit").live;
        if wobble || self.wobbling != 0 {
            for (i, tile) in crate::grid::TILES.into_iter().enumerate() {
                // The whole tile sways: its words and slider stay on its plate.
                let key = tile_id(tile) + crate::render::TILE;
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
        let pulse = Some((s.page, frame.pulse.clone()));
        if pulse != self.pulse {
            let was = std::mem::replace(&mut self.pulse, pulse);
            let runs = |id| {
                was.as_ref()
                    .is_some_and(|w| w.0 == s.page && w.1.contains(id))
            };
            for &id in frame.pulse.iter().filter(|id| !runs(id)) {
                host.searching(id, None, fps, motion(Preset::Default, "wifi_search"))?;
            }
        }
        for &id in frame.spin.iter().filter(|id| !self.spin.contains(id)) {
            let m = motion(Preset::Default, "bt_search");
            // (Reduced motion: the mark and its words stand still.)
            if host.layer(id).is_ok() && !m.fade && !m.instant {
                host.download(id, m)?
            }
        }
        self.spin.clone_from(&frame.spin);
        self.rows(host, s, motion(Preset::Bouncy, "bt_connected"))?;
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
                    let value = s.level_now(level).unwrap_or_default();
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
            // Page change: a new title and header button slide in as they mount (`slide`). From
            // one page to the next beside the same arrow only the words change: slide them too.
            Action::Open(_) | Action::Back | Action::AppMenu(_) if titled == was_titled => {
                if let Some(id) = titled {
                    let a = slide(id, !matches!(action, Action::Back)).unwrap_or(Appear::ENTER);
                    host.transition(id, a, false, motion(Preset::Default, "settings_page"))?
                }
            }
            _ => {}
        }
        Ok(())
    }
}
#[test]
fn focus_spin_reads_its_own_switch() -> Result<()> {
    use crate::{fixtures::sample, render::render, ui::Theme};
    let ui = glass_ui::Ui::new()?;
    let mut s = sample();
    (s.page, s.focus_mode) = (Page::Center, String::new());
    let asked = std::cell::RefCell::new(Vec::new());
    let m = |preset, id: &str| {
        asked.borrow_mut().push(id.to_owned());
        Motion::resolve(preset, id, |_| None, true, false, false)
    };
    let mut fx = Effects::default();
    let f = render(&ui, &s, Theme::new(false, Default::default()), 760)?;
    let host = ui.host(glass_ui::Kind::Bar, &f.tree, 100, false)?;
    fx.apply(&host, &f, &s, None, 30, m)?;
    asked.borrow_mut().clear();
    s.focus_mode = "work".into();
    fx.apply(&host, &f, &s, None, 30, m)?;
    assert!(asked.borrow().iter().any(|id| id == "focus"), "{asked:?}");
    Ok(())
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
/// Hidden proof: a page's rows are not readable before their turn, so never over the tiles
/// that still leave.
#[test]
fn new_rows_stay_unseen_until_their_turn() -> Result<()> {
    use crate::{fixtures::sample, render::render, ui::Theme};
    use glass_ui::{Input, Node, Paint, diagnostics::Observer};
    use std::time::{Duration, Instant};
    let ui = glass_ui::Ui::new_proof()?;
    let m = |p, id: &str| Motion::resolve(p, id, |_| None, true, false, false);
    let mut s = sample();
    s.open(Page::Center);
    let draw = |s: &State| render(&ui, s, Theme::new(false, Default::default()), 900);
    let tall = draw(&s)?.tree;
    let mut fx = Effects::default();
    s.dispatch(Action::Open(Page::Studio), 0, |_| false);
    let f = draw(&s)?;
    let last = ROW + 400 + 2;
    let row = f.tree.rect_of(last).ok_or("the fifth row")?;
    // The same window with nothing in it yet: only the rows can put words there.
    let (fw, fh) = f.tree.size();
    let rows = Node::leaf(fw, 8, Paint::Empty)?.keyed(crate::render::ROWS);
    let empty = Node::leaf(fw, fh.max(tall.size().1), Paint::Empty)?
        .keyed(crate::ui::SHELL)
        .transparent()
        .with_children(vec![(
            0,
            crate::render::TOP,
            rows.viewport(8)?.keyed(crate::render::VIEWPORT),
        )])?;
    let mut host = ui.host(glass_ui::Kind::Bar, &empty, 100, false)?;
    fx.opened = true;
    let mut o = Observer::proof(&host)?;
    let mut lit = |[x, y, w, h]: [u32; 4], ms: u64, from: Instant| -> Result<usize> {
        let mut most = 0;
        while from.elapsed() < Duration::from_millis(ms) {
            Input::pump(&mut [])?;
            glass_ui::flush_frame()?;
            let mut n = 0;
            o.inspect_fixture(None, |wide, _, px| {
                n = (y..y + h)
                    .flat_map(|y| (x..x + w).map(move |x| ((y * wide + x) * 4) as usize))
                    .filter(|&i| px.get(i..i + 3).is_some_and(|c| c.iter().all(|v| *v > 150)))
                    .count();
            })?;
            // (a sample a busy machine took too late says nothing)
            if from.elapsed() < Duration::from_millis(ms) {
                most = most.max(n);
            }
        }
        Ok(most)
    };
    lit(row, 200, Instant::now())?;
    host.animate_tree(f.tree.clone(), m(Preset::Default, "menus"))?;
    fx.apply(&host, &f, &s, Some(Action::Open(Page::Studio)), 30, m)?;
    let start = Instant::now();
    let early = lit(row, 90, start)?;
    let late = lit(row, 900, start)?;
    assert!(late > 10, "the row arrives ({late})");
    assert!(early < late / 4, "{early} of {late} lit before its turn");
    // Straight on to another list, which uses the same keys: they start from nothing too.
    s.dispatch(Action::Open(Page::Power), 0, |_| false);
    let f = draw(&s)?;
    let row = f.tree.rect_of(last).ok_or("the same key")?;
    host.animate_tree(f.tree.clone(), m(Preset::Default, "menus"))?;
    fx.apply(&host, &f, &s, Some(Action::Open(Page::Power)), 30, m)?;
    let start = Instant::now();
    let early = lit(row, 90, start)?;
    let late = lit(row, 900, start)?;
    assert!(late > 10, "the row arrives ({late})");
    assert!(early < late / 4, "{early} of {late}: the old row stayed up");
    Ok(())
}
/// Hidden proof: from the first frame to the last, opening, closing and turning round half
/// way, no row of pixels holds the page and a tile, or two tiles, or anything off the glass.
#[test]
fn a_page_and_the_tiles_never_share_a_place() -> Result<()> {
    use crate::render::{DRAWERS, ROWS, TILE, TOP, VIEWPORT};
    use glass_ui::{Input, Paint, diagnostics::Observer};
    use std::time::{Duration, Instant};
    let ui = glass_ui::Ui::new_proof()?;
    // Each in its own column, so a row that shows two of them is a shared place.
    let bar = |key, x, h, argb| -> Result<Node> {
        let paint = Paint::Rect {
            argb,
            radius: 0.,
            border: None,
        };
        let ink = Node::leaf(20, h, paint)?.keyed(key + 50_000);
        Ok(Node::leaf(200, h, Paint::Empty)?
            .with_children(vec![(x, 0, ink)])?
            .keyed(key))
    };
    let frame = |open: bool, last: bool, glass: bool| -> Result<Frame> {
        let mut parts = vec![(0, 0, bar(10_000 + TILE, 80, 64, 0xffff0000)?)];
        let mut y = 72;
        if open {
            let page = bar(DRAWERS.start, 40, 144, u32::MAX)?;
            parts.push((0, y, page.entering(Appear::NONE).leaving(Appear::EXIT)));
            y += 152;
        }
        if !last {
            parts.push((0, y, bar(11_000 + TILE, 80, 64, 0xffff0000)?));
            parts.push((0, y + 72, bar(12_000 + TILE, 120, 64, 0xff00ff00)?));
            y += 144;
        }
        let (bottom, seen) = (y - 8, (y - 8).min(290));
        let rows = Node::leaf(200, bottom, Paint::Empty)?
            .with_children(parts)?
            .keyed(ROWS);
        let plate = Paint::Rect {
            argb: 0xff0000ff,
            radius: 0.,
            border: None,
        };
        let mut plate = Node::leaf(180, TOP + seen - 2, plate)?.keyed(3);
        if glass {
            plate = plate.material(Default::default());
        }
        let tree = Node::leaf(200, TOP + seen + 18, Paint::Empty)?
            .keyed(crate::ui::SHELL)
            .transparent()
            .with_children(vec![
                (0, 0, Node::leaf(1, 1, Paint::Empty)?.keyed(2)),
                (10, 10, plate),
                (0, TOP, rows.viewport(seen)?.keyed(VIEWPORT)),
            ])?;
        Ok(Frame {
            tree,
            hits: vec![],
            pulse: vec![],
            spin: vec![],
            max_scroll: bottom - seen,
            reveal: 0,
            top: TOP,
            boxes: vec![],
        })
    };
    let m = Motion::resolve(Preset::Default, "menus", |_| None, true, false, false);
    let round = [
        (true, 700),
        (false, 700),
        (true, 120),
        (false, 60),
        (true, 500),
    ];
    for (last, glass) in [(false, false), (true, false), (true, true)] {
        let first = frame(false, last, glass)?;
        // The room for the tallest page, as the bar keeps it.
        let mut host = ui.host(glass_ui::Kind::Bar, &first.tree, 100, false)?;
        host.reserve([200, 400])?;
        let mut lanes = Lanes::default();
        lanes.tie(&host, &first)?;
        let mut o = Observer::proof(&host)?;
        let (mut shared, mut page, mut third) = (0, 0, 0);
        for (open, ms) in round {
            let f = frame(open, last, glass)?;
            host.animate_tree(f.tree.clone(), m)?;
            lanes.tie(&host, &f)?;
            let start = Instant::now();
            while start.elapsed() < Duration::from_millis(ms) {
                Input::pump(&mut [])?;
                glass_ui::flush_frame()?;
                o.inspect_fixture(None, |wide, _, px| {
                    // (past the glass's own bright rim)
                    for row in px.chunks_exact(wide as usize * 4).skip(16) {
                        let at = |x: usize, c: usize| row[x * 4 + c] > 60;
                        let (white, red, green) = (at(50, 1), at(90, 2), at(130, 1));
                        let any = white || red || green;
                        let twice = u8::from(white) + u8::from(red) + u8::from(green) > 1;
                        shared += usize::from(twice || (glass && any && !at(15, 0)));
                        page += usize::from(white);
                        third += usize::from(green);
                    }
                })?;
            }
        }
        assert!(page > 1000 && (last || third > 1000), "{page} {third}");
        assert_eq!(shared, 0, "rows of pixels with two things ({last} {glass})");
    }
    // Scrolled, as the bar does it: nothing slides up over the header.
    let long = frame(true, false, false)?;
    let host = ui.host(glass_ui::Kind::Bar, &long.tree, 100, false)?;
    let mut input = Input::default();
    input.viewport(&host, TOP, Some((VIEWPORT, ROWS)))?;
    Lanes::default().tie(&host, &long)?;
    let mut o = Observer::proof(&host)?;
    let scroll = input.scroller().ok_or("scroll")?;
    scroll.drag_to(60. * host.scale())?;
    let header = (TOP as f32 * host.scale()) as usize;
    let (mut over, mut seen) = (0, 0);
    let start = Instant::now();
    while start.elapsed() < Duration::from_millis(400) {
        Input::pump(&mut [])?;
        glass_ui::flush_frame()?;
        o.inspect_fixture(None, |wide, _, px| {
            for (y, row) in px.chunks_exact(wide as usize * 4).enumerate() {
                let tile = row[90 * 4 + 2] > 60;
                over += usize::from(tile && y < header);
                seen += usize::from(tile && y >= header);
            }
        })?;
    }
    assert!(seen > 0 && scroll.position()? > 50., "{seen}");
    assert_eq!(over, 0, "rows of pixels over the header");
    Ok(())
}
/// The new page's words wait until the old ones in their place are gone, there and back. Of
/// the title that is proved on the pixels: between the two there is a moment with neither.
#[test]
fn two_pages_are_never_readable_in_one_place() -> Result<()> {
    use crate::{fixtures::sample, render::*, ui::Theme};
    use glass_ui::{Input, diagnostics::Observer};
    use std::time::{Duration, Instant};
    let ui = glass_ui::Ui::new_proof()?;
    // Half speed: enough frames of the moment between the two.
    let m = |p, id: &str| Motion {
        speed: 0.5,
        ..Motion::resolve(p, id, |_| None, true, false, false)
    };
    let mut s = sample();
    s.open(Page::Center);
    let draw = |s: &State| render(&ui, s, Theme::new(false, Default::default()), 900);
    let f = draw(&s)?;
    let mut host = ui.host(glass_ui::Kind::Bar, &f.tree, 100, false)?;
    let mut fx = Effects::default();
    fx.apply(&host, &f, &s, None, 30, m)?;
    let mut o = Observer::proof(&host)?;
    let mut lit = |ms: u64| -> Result<Vec<usize>> {
        let (mut out, start) = (vec![], Instant::now());
        while start.elapsed() < Duration::from_millis(ms) {
            Input::pump(&mut [])?;
            glass_ui::flush_frame()?;
            o.inspect_fixture(None, |wide, _, px| {
                let at = |x: u32, y: u32| ((y * wide + x) * 4) as usize;
                // (past the arrow, and only as far as the shorter title)
                let title = (20..46).flat_map(|y| (58..100).map(move |x| at(x, y)));
                out.push(
                    title
                        .filter(|&i| px[i..i + 3].iter().all(|v| *v > 150))
                        .count(),
                );
            })?;
        }
        Ok(out)
    };
    lit(300)?;
    for (action, back, keys) in [
        (
            Action::Open(Page::Battery),
            true,
            [TITLE_BACK, 900, ROW + 4],
        ),
        (
            Action::Back,
            false,
            [TITLE, TITLE, tile_id(Tile::Connections) + TILE],
        ),
    ] {
        s.dispatch(action, 0, |_| false);
        let f = draw(&s)?;
        host.animate_tree(f.tree.clone(), m(Preset::Default, action.motion()))?;
        fx.apply(&host, &f, &s, Some(action), 30, m)?;
        let out = leaving(back);
        for key in keys {
            let left = 1. - out.curve.at(host.held(key) / out.ms);
            assert!(left < 0.05, "{key}: {left} of the old page is still there");
        }
        let seen = lit(900)?;
        let end = *seen.last().ok_or("no frame")?;
        let gap = *seen.iter().min().ok_or("no frame")?;
        assert!(
            end > 40 && gap < end * 2 / 3,
            "a title over a title: {seen:?}"
        );
    }
    Ok(())
}
/// A folding page fades as long as the tiles take to cover it. Where another page takes its place
/// no tile does: it goes as every page does, and the new one does not wait on an empty panel.
#[test]
fn the_password_page_does_not_wait_for_a_folding_one() -> Result<()> {
    use crate::{fixtures::sample, render::*, ui::Theme};
    let ui = glass_ui::Ui::new_proof()?;
    let m = Motion::resolve(Preset::Default, "menus", |_| None, true, false, false);
    let mut s = sample();
    s.open(Page::Center);
    s.dispatch(Action::Open(Page::Wifi), 0, |_| false);
    let draw = |s: &State| render(&ui, s, Theme::new(false, Default::default()), 900);
    let mut host = ui.host(glass_ui::Kind::Bar, &draw(&s)?.tree, 100, false)?;
    s.page = Page::Join;
    s.join = Some(crate::state::Join {
        ssid: "Loft".into(),
        security: "WPA2",
        key: Default::default(),
        show: false,
        waiting: false,
        error: "Wrong password",
    });
    host.animate_tree(draw(&s)?.tree, m)?;
    for key in [2601, 2641, 2651] {
        assert!(
            (1. ..=100.).contains(&host.held(key)),
            "{key}: {}",
            host.held(key)
        );
    }
    Ok(())
}
/// Hidden proof: a page that gets shorter while it is scrolled down starts from where its rows
/// stood (the scroller alone would cut to the new end in one frame). `CC_SCROLL_PICTURES` keeps
/// the frames.
#[test]
fn a_shorter_page_never_jumps_while_scrolled() -> Result<()> {
    use crate::{
        fixtures::sample,
        render::{TOP, VIEWPORT, render},
        ui::Theme,
    };
    use glass_ui::{Input, diagnostics::Observer};
    use std::time::{Duration, Instant};
    let pictures = std::env::var_os("CC_SCROLL_PICTURES").map(std::path::PathBuf::from);
    let ui = glass_ui::Ui::new_proof()?;
    let m = |p, id: &str| Motion::resolve(p, id, |_| None, true, false, false);
    for (name, action, room) in [
        // The tiles all fit: no scroller is left to carry the rows.
        ("less", Action::Open(Page::Buttons), 900),
        // The folded list still scrolls a little: the scroller glides to its new end.
        ("less-some", Action::Open(Page::Buttons), 500),
        ("pick", Action::Pick(Tile::Presenter), 500),
    ] {
        let draw = |s: &State| render(&ui, s, Theme::new(true, Default::default()), room);
        let mut s = sample();
        s.open(Page::Center);
        if name != "pick" {
            s.dispatch(Action::Open(Page::Buttons), 0, |_| false);
        } else {
            s.dispatch(Action::Edit, 0, |_| false);
        }
        let f = draw(&s)?;
        let mut host = ui.host(glass_ui::Kind::Bar, &f.tree, 100, false)?;
        host.reserve([f.tree.size().0, room + 40])?;
        let (mut fx, mut input) = (Effects::default(), Input::default());
        fx.apply(&host, &f, &s, None, 30, m)?;
        let ids = |f: &Frame| (f.max_scroll > 0).then_some((VIEWPORT, ROWS));
        input.viewport(&host, TOP, ids(&f))?;
        let end = input.scroller().ok_or("scroll")?.limit();
        input.scroller().ok_or("scroll")?.drag_to(end)?;
        let mut o = Observer::proof(&host)?;
        let mut watch = |ms: u64, name: &str| -> Result<Vec<Vec<u8>>> {
            let (mut out, start) = (vec![], Instant::now());
            let mut size = (0, 0);
            while start.elapsed() < Duration::from_millis(ms) {
                Input::pump(&mut [])?;
                glass_ui::flush_frame()?;
                o.inspect_fixture(None, |w, h, px| {
                    size = (w, h);
                    out.push((start.elapsed().as_millis(), px.to_vec()));
                })?;
            }
            if let Some(dir) = &pictures {
                std::fs::create_dir_all(dir)?;
                for (at, px) in &out {
                    let path = dir.join(format!("{name}-{at:03}ms.png"));
                    glass_ui::diagnostics::png(&path, size.0, size.1, px.clone())?;
                }
            }
            Ok(out.into_iter().map(|f| f.1).collect())
        };
        let before = watch(400, &format!("{name}-before"))?;
        let before = before.last().ok_or("no frame")?;
        s.scroll = f.max_scroll;
        s.dispatch(action, 0, |_| false);
        let g = draw(&s)?;
        assert!(g.max_scroll < f.max_scroll, "{name}: a shorter page");
        host.animate_tree(g.tree.clone(), m(Preset::Default, action.motion()))?;
        input.viewport(&host, TOP, ids(&g))?;
        if let (Action::Open(_), Some(scroll)) = (action, input.scroller()) {
            scroll.reveal_to(g.reveal as f32, m(Preset::Default, "menus"))?;
        }
        fx.apply(&host, &g, &s, Some(action), 30, m)?;
        let after = watch(900, name)?;
        // Changed pixels in the middle of the rows, clear of the header and the panel's edge.
        let wide = f.tree.size().0 as usize * 4;
        let differs = |a: &[u8], b: &[u8]| {
            let rows = (TOP as usize + 20) * wide..300 * wide;
            let (a, b) = (&a[rows.clone()], &b[rows]);
            a.iter()
                .zip(b)
                .filter(|(a, b)| a.abs_diff(**b) > 40)
                .count()
        };
        let steps: Vec<_> = std::iter::once(before)
            .chain(&after)
            .zip(&after)
            .map(|(a, b)| differs(a, b))
            .collect();
        // Glided through many frames, no frame a cut to somewhere else.
        if name != "pick" {
            assert_eq!(g.max_scroll > 0, name == "less-some", "{name}");
            let moved = steps.iter().filter(|n| **n > 5000).count();
            assert!(moved > 5, "{name}: {steps:?}");
        } else {
            assert!(steps.iter().all(|n| *n < 25_000), "{name}: {steps:?}");
        }
    }
    Ok(())
}
/// The moving line says "searching": nothing else on the page runs for it.
#[test]
fn a_search_shows_one_moving_line() -> Result<()> {
    use crate::{fixtures::sample, ui::Theme};
    let ui = glass_ui::Ui::new_proof()?;
    for page in [Page::Wifi, Page::Bluetooth] {
        let mut s = sample();
        s.open(page);
        s.busy = true;
        let f = crate::render::render(&ui, &s, Theme::new(true, Default::default()), 900)?;
        assert_eq!(f.pulse, [2030]);
    }
    Ok(())
}
/// Hidden proof: a page that opens in a panel already as tall as it may be moves the tiles
/// under it as one: the ones that go past the glass's edge slide with the ones that stay,
/// so its lower part is never empty. `CC_FOLD_PICTURES` keeps the frames.
#[test]
fn tiles_slide_past_the_edge_with_the_ones_above() -> Result<()> {
    use crate::{
        fixtures::sample,
        render::{TOP, render},
        ui::Theme,
    };
    use glass_ui::{Input, diagnostics::Observer};
    use std::time::{Duration, Instant};
    let pictures = std::env::var_os("CC_FOLD_PICTURES").map(std::path::PathBuf::from);
    let ui = glass_ui::Ui::new_proof()?;
    let m = |p, id: &str| Motion::resolve(p, id, |_| None, true, false, false);
    let mut s = sample();
    s.open(Page::Center);
    // Every tile fits, a page more does not.
    let full = render(&ui, &s, Theme::new(true, Default::default()), 4000)?;
    let room = full.tree.size().1;
    let draw = |s: &State| render(&ui, s, Theme::new(true, Default::default()), room);
    let f = draw(&s)?;
    let mut host = ui.host(glass_ui::Kind::Bar, &f.tree, 100, false)?;
    host.reserve([f.tree.size().0, room + 40])?;
    let (mut fx, mut input) = (Effects::default(), Input::default());
    fx.apply(&host, &f, &s, None, 30, m)?;
    let mut o = Observer::proof(&host)?;
    for (name, action) in [
        ("open", Action::Open(Page::Bluetooth)),
        ("fold", Action::Back),
        ("again", Action::Open(Page::Bluetooth)),
    ] {
        let glass = f.tree.size().1;
        s.dispatch(action, 0, |_| false);
        let g = draw(&s)?;
        assert_eq!(g.tree.size().1, glass, "{name}: the panel keeps its height");
        host.animate_tree(g.tree.clone(), m(Preset::Default, action.motion()))?;
        let ids = (g.max_scroll > 0).then_some((crate::render::VIEWPORT, ROWS));
        input.viewport(&host, TOP, ids)?;
        fx.apply(&host, &g, &s, Some(action), 30, m)?;
        let (mut out, start) = (vec![], Instant::now());
        let mut size = (0, 0);
        while start.elapsed() < Duration::from_millis(700) {
            Input::pump(&mut [])?;
            glass_ui::flush_frame()?;
            o.inspect_fixture(None, |w, h, px| {
                size = (w, h);
                out.push((start.elapsed().as_millis(), px.to_vec()));
            })?;
        }
        if let Some(dir) = &pictures {
            std::fs::create_dir_all(dir)?;
            for (at, px) in &out {
                let path = dir.join(format!("{name}-{at:03}ms.png"));
                glass_ui::diagnostics::png(&path, size.0, size.1, px.clone())?;
            }
        }
        // A page that folds: the longest stretch of bare glass anywhere down the panel.
        if name == "fold" {
            let bare: Vec<usize> = (out.iter())
                .map(|(_, px)| {
                    let (mut run, mut most) = (0, 0);
                    for y in 40..glass as usize - 30 {
                        let row = &px[y * size.0 as usize * 4..][40 * 4..340 * 4];
                        let px = row.as_chunks::<4>().0;
                        // (The glass lets a little through: a mark is darker than its own row.)
                        let ground = px.iter().map(|p| p[1]).max().unwrap_or(0);
                        let marks = px
                            .iter()
                            .filter(|p| p[1].saturating_add(20) < ground)
                            .count();
                        run = if marks > 3 { 0 } else { run + 1 };
                        most = most.max(run);
                    }
                    most
                })
                .collect();
            assert!(bare.iter().all(|e| *e < 70), "{name}: bare {bare:?}");
        }
        // The longest stretch without a word or a picture over the glass's lower edge.
        let bottom = glass as usize - 30;
        let empty: Vec<usize> = (out.iter())
            .map(|(_, px)| {
                let lit = |y: &usize| {
                    let row = &px[y * size.0 as usize * 4..][..size.0 as usize * 4];
                    row[40 * 4..340 * 4]
                        .as_chunks::<4>()
                        .0
                        .iter()
                        .filter(|p| p[..3].iter().all(|v| *v < 120))
                        .count()
                        > 3
                };
                bottom - (0..bottom).rev().find(lit).unwrap_or(0)
            })
            .collect();
        assert!(out.len() > 4, "{name}");
        assert!(empty.iter().all(|e| *e < 90), "{name}: {empty:?}");
    }
    Ok(())
}
/// Hidden proof: into Edit and out of it every tile starts where it stands and glides: no frame
/// throws them into a heap, none is empty. `CC_EDIT_PICTURES` keeps the frames.
#[test]
fn tiles_glide_into_edit_and_out() -> Result<()> {
    use crate::{
        fixtures::sample,
        render::{TOP, VIEWPORT, render},
        ui::Theme,
    };
    use glass_ui::{Input, diagnostics::Observer};
    use std::time::{Duration, Instant};
    let pictures = std::env::var_os("CC_EDIT_PICTURES").map(std::path::PathBuf::from);
    let ui = glass_ui::Ui::new_proof()?;
    let m = |p, id: &str| Motion::resolve(p, id, |_| None, true, false, false);
    // (room, scrolled to the end, More just folded)
    for (name, room, down, more) in [
        ("tall", 900, false, false),
        ("short", 500, false, false),
        ("scrolled", 500, true, false),
        ("more", 900, false, true),
    ] {
        let draw = |s: &State| render(&ui, s, Theme::new(true, Default::default()), room);
        let mut s = sample();
        s.open(Page::Center);
        if more {
            s.dispatch(Action::Open(Page::Buttons), 0, |_| false);
        }
        let mut f = draw(&s)?;
        let wide = f.tree.size().0 as usize * 4;
        let mut host = ui.host(glass_ui::Kind::Bar, &f.tree, 100, false)?;
        host.reserve([f.tree.size().0, room + 40])?;
        let (mut fx, mut input) = (Effects::default(), Input::default());
        fx.apply(&host, &f, &s, None, 30, m)?;
        let ids = |f: &Frame| (f.max_scroll > 0).then_some((VIEWPORT, ROWS));
        input.viewport(&host, TOP, ids(&f))?;
        let mut o = Observer::proof(&host)?;
        // (a still panel sends no new frame: the last one is what shows)
        let mut shown = None;
        let mut watch = |ms: u64, name: &str| -> Result<Vec<Vec<u8>>> {
            let (mut out, start, mut size) = (vec![], Instant::now(), (0, 0));
            out.extend(shown.take().map(|px| (0, px)));
            while start.elapsed() < Duration::from_millis(ms) {
                Input::pump(&mut [])?;
                glass_ui::flush_frame()?;
                o.inspect_fixture(None, |w, h, px| {
                    size = (w, h);
                    out.push((start.elapsed().as_millis(), px.to_vec()));
                })?;
            }
            shown = out.last().map(|f| f.1.clone());
            if let Some(dir) = pictures.as_ref().filter(|_| size.0 > 0) {
                std::fs::create_dir_all(dir)?;
                for (at, px) in &out {
                    let path = dir.join(format!("{name}-{at:03}ms.png"));
                    glass_ui::diagnostics::png(&path, size.0, size.1, px.clone())?;
                }
            }
            Ok(out.into_iter().map(|f| f.1).collect())
        };
        watch(300, &format!("{name}-0"))?;
        let mut go = |s: &mut State, action, host: &mut Host, input: &mut Input| -> Result<()> {
            s.scroll = if down { f.max_scroll } else { 0 };
            s.dispatch(action, 0, |_| false);
            let g = draw(s)?;
            host.animate_tree(g.tree.clone(), m(Preset::Default, action.motion()))?;
            input.viewport(host, TOP, ids(&g))?;
            fx.apply(host, &g, s, Some(action), 30, m)?;
            f = g;
            Ok(())
        };
        if more {
            go(&mut s, Action::Open(Page::Buttons), &mut host, &mut input)?;
            watch(60, "more-1-less")?;
        }
        for step in ["2-edit", "3-done"] {
            if down && let Some(scroll) = input.scroller() {
                scroll.drag_to(scroll.limit())?;
            }
            let before = watch(if more { 9 } else { 400 }, &format!("{name}-{step}-before"))?;
            go(&mut s, Action::Edit, &mut host, &mut input)?;
            let after = watch(900, &format!("{name}-{step}"))?;
            // How much of the panel's height has something colourful on it (discs, sliders).
            let filled = |px: &Vec<u8>| {
                let lines = px[(TOP as usize + 16) * wide..].chunks_exact(wide);
                let vivid = |p: &[u8; 4]| p[0].max(p[1]).max(p[2]) - p[0].min(p[1]).min(p[2]) > 90;
                lines
                    .filter(|l| l.as_chunks::<4>().0.iter().any(vivid))
                    .count()
            };
            let was = filled(before.last().ok_or("no frame")?);
            let seen: Vec<_> = after.iter().map(filled).collect();
            let end = *seen.last().ok_or("no frame")?;
            assert!(was > 100 && end > 100, "{name} {step}: {was} {end}");
            assert!(
                seen.iter().all(|n| *n > was.min(end) / 3),
                "{name} {step}: a heap or an empty panel {seen:?}"
            );
        }
    }
    Ok(())
}
/// A row arrives as one piece: its name, its line below, its buttons and its slider.
#[test]
fn every_part_of_a_row_has_its_turn_with_the_name() -> Result<()> {
    use crate::{fixtures::sample, render::render, ui::Theme};
    let ui = glass_ui::Ui::new_proof()?;
    for page in [
        Page::Focus,
        Page::Sound,
        Page::Power,
        Page::Wifi,
        Page::Bluetooth,
        Page::Buttons,
        Page::Studio,
    ] {
        let mut s = sample();
        s.open(Page::Center);
        s.dispatch(Action::Open(page), 0, |_| false);
        let f = render(&ui, &s, Theme::new(false, Default::default()), 900)?;
        let mut parts = vec![];
        arriving(&f.tree, &s, true, false, &mut parts);
        let delay = |k| rise(k, &s).map(|a| a.delay);
        let row = |k: &usize| (ROW..ROW + 100).contains(k);
        let keys: Vec<_> = parts.iter().map(|p| p.0).filter(row).collect();
        assert!(keys.len() > 2, "{page:?} {keys:?}");
        assert!(keys.iter().all(|&k| delay(k) == delay(ROW + 4)), "{keys:?}");
        assert!(parts.iter().all(|p| p.1), "all of a page that just opened");
        if page == Page::Power {
            use crate::render::PICKED;
            let on = s.data.plans.iter().position(|p| p.active).ok_or("mode")?;
            assert!(parts.iter().any(|p| p.0 == PICKED));
            assert_eq!(delay(PICKED), delay(ROW + 100 * on + 4), "with its words");
        }
        // `Lanes::tie` cuts the page to its plate: nothing on it may stand wider.
        fn drawer(n: &Node) -> Option<&Node> {
            let own = n.key().is_some_and(|k| crate::render::DRAWERS.contains(&k));
            own.then_some(n)
                .or_else(|| n.children().iter().find_map(drawer))
        }
        use crate::ui::{OUTER, WIDTH};
        let wide = |n: &Node| n.origin().0 < OUTER || n.origin().0 + n.size().0 > OUTER + WIDTH;
        assert!(!drawer(&f.tree).ok_or("page")?.children().iter().any(wide));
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
/// A clicked network or device says so on its own row in the next frame, before any answer, alone
/// and under its tile; the row and its turning mark keep their layers while the list changes.
#[test]
fn a_clicked_row_answers_on_the_row() -> Result<()> {
    use crate::{
        fixtures::sample,
        render::{SPINNER, TICK, render},
        ui::Theme,
    };
    use glass_sys::controls::Failure;
    let ui = glass_ui::Ui::new_proof()?;
    let m = |preset, id: &str| Motion::resolve(preset, id, |_| None, true, false, false);
    for (page, root) in [
        (Page::Wifi, Page::Wifi),
        (Page::Bluetooth, Page::Bluetooth),
        (Page::Wifi, Page::Center),
        (Page::Bluetooth, Page::Center),
    ] {
        let wifi = page == Page::Wifi;
        let mut s = sample();
        s.live = true;
        s.open(root);
        if root != page {
            s.dispatch(Action::Open(page), 0, |_| false);
        }
        let frame = |s: &State| render(&ui, s, Theme::new(false, Default::default()), 860);
        let f = frame(&s)?;
        let mut host = ui.host(glass_ui::Kind::Bar, &f.tree, 100, false)?;
        let mut fx = Effects::default();
        fx.apply(&host, &f, &s, None, 30, m)?;
        let k = ROW + 100;
        let (rest, row) = (f.tree.size(), f.find(k + 6).ok_or("row")?);
        let (row, action) = (row.r, row.action);
        let mut sent = None;
        s.dispatch(action, 0, |c| {
            sent = Some(c);
            true
        });
        let sent = sent.ok_or("sent")?;
        let mut show = |s: &State| -> Result<Frame> {
            let f = frame(s)?;
            host.animate_tree(f.tree.clone(), m(Preset::Default, "menus"))?;
            fx.apply(&host, &f, s, None, 30, m)?;
            for id in [k + 2, k + 6] {
                assert!(host.layer(id).is_ok());
            }
            assert_eq!(fx.spin, f.spin);
            Ok(f)
        };
        let f = show(&s)?;
        // On the row and seen: the mark in its right-hand end, no second line under the page.
        assert_eq!(f.spin, [k + SPINNER + 1]);
        let mark = f.tree.rect_of(k + SPINNER).ok_or("mark")?;
        let own = f.tree.rect_of(k + 6).ok_or("target")?;
        assert!(mark[0] > own[0] + own[2] / 2 && mark[0] + mark[2] <= own[0] + own[2]);
        assert!(mark[1] >= own[1] && mark[1] + mark[3] <= own[1] + own[3]);
        assert!(row.y + row.h <= 860, "in the part of the page on show");
        assert_eq!(f.tree.size(), rest, "nothing grows");
        // A new row arrives first in Windows' list: the clicked one stays where it is.
        let mut list = if wifi {
            s.data.networks.clone()
        } else {
            s.data.devices.clone()
        };
        let mut new = list[0].clone();
        (new.id, new.name, new.connected) = ("new".into(), "new".into(), false);
        list.insert(0, new);
        assert!(s.take_rows(wifi, list, std::time::Instant::now()));
        let f = show(&s)?;
        assert_eq!(f.spin, [k + SPINNER + 1]);
        assert_eq!(f.tree.rect_of(k + 6).map(|r| r[1]), Some(own[1]));
        s.settle(&sent, Err(Failure::TimedOut));
        let f = show(&s)?;
        assert!(
            f.spin.is_empty() && f.find(k + 6).is_some(),
            "can be tried again"
        );
        s.dispatch(action, 0, |c| c == sent);
        assert_eq!(show(&s)?.spin.len(), 1);
        s.settle(&sent, Ok(()));
        let f = show(&s)?;
        assert!(f.spin.is_empty() && f.tree.rect_of(k + TICK).is_some());
    }
    Ok(())
}
