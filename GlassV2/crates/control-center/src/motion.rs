//! Per-feature compositor transitions. Drag samples bypass these until release.
use crate::{
    grid::Tile,
    render::{ROWS, SWITCH, TITLE, TITLE_BACK, tile_id, tile_key},
    state::State,
    ui::{Action, Frame, Level, Page, Result},
};
use glass_ui::{Accent, Appear, Curve, Host, Motion, Node, Preset, Transform};
use std::collections::HashMap;
/// What a press scales and how deep: toggles 0.85 (owner pick), rows and buttons 0.96.
/// The layers are siblings in the canvas, so each scales about its own centre.
pub(crate) fn press_targets(id: usize, action: Action) -> (Vec<usize>, f32) {
    let tile = tile_key(id) && id % 1000 == 6;
    let tile_disc = tile_key(id) && id % 1000 == 7;
    match action {
        // Only the face moves. The gauge hit area and label stay fixed.
        Action::Date(_) => (vec![id - 1], 0.94),
        Action::Gauge(_) => (vec![id + 1, id + 2, id + 3, id + 4], 0.96),
        Action::Level(_) | Action::TrayIcon(..) => (vec![], 1.),
        // The Wi-Fi/Bluetooth page switch stretches its knob instead (Canvas::switch).
        Action::Wifi | Action::Bluetooth if id == 2000 => (vec![], 1.),
        // So does a switch on the Display page.
        Action::Hdr | Action::Toggle(_) if id >= 30_000 && id % 100 == SWITCH => (vec![], 1.),
        // A split tile's disc (Focus, Studio): the disc and its glyph.
        Action::Studio(_) | Action::FocusMode(_) if tile_disc => (vec![id - 6, id - 5], 0.85),
        // A detail row (Studio effects, Focus, power modes, an app's glass): its disc and glyph.
        Action::Studio(_)
        | Action::FocusMode(_)
        | Action::Plan(_)
        | Action::Toggle(_)
        | Action::AppGlass(_)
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
        Action::Toggle(_) | Action::Presenter | Action::Open(_) | Action::Launch(_) if tile => {
            (vec![id - 5, id - 4], 0.85)
        }
        // Round glyph buttons: circle and glyph.
        Action::Wifi | Action::Bluetooth | Action::Media(_) | Action::Back | Action::Close => {
            (vec![id + 1, id + 2], 0.85)
        }
        // "Only" beside an app's name: the pill with its word.
        Action::Only(_) => (vec![id + 1], 0.9),
        // A tile's round buttons (Quick actions row): disc and glyph.
        Action::Open(_)
        | Action::Toggle(_)
        | Action::Appearance(_)
        | Action::Keyboard(_)
        | Action::Launch(_)
            if tile_key(id) && id.is_multiple_of(10) =>
        {
            (vec![id + 1, id + 2], 0.85)
        }
        // A choice beside others: its word is there twice, the second on the drop (render.rs
        // choices).
        Action::Rate(_)
        | Action::Scale(_)
        | Action::StudioLevel(..)
        | Action::KeepAwake(_)
        | Action::Appearance(_)
        | Action::Keyboard(_)
            if !tile_key(id) =>
        {
            (vec![id, id + 1, id + 2, id + 6], 0.96)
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
        if s.page == Page::AppGlass {
            return (crate::render::LOOKS.iter()).position(|l| l.0 == s.app_glass.look);
        }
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
    /// Edit: where the tiles stood last, across.
    columns: Option<Vec<(Tile, u32)>>,
    /// The Sound page's app rows sunk by "Only", and the row it is on.
    hushed: Vec<usize>,
    only: Option<usize>,
    /// The page shown last and what its glass drops lay under.
    picks: Option<(Page, Vec<(usize, usize)>)>,
    /// The rows' soft top and bottom. `Lanes` owns the clip and leaves them their place.
    fade: Option<glass_ui::fade::Fade>,
    fog: Option<Fogged>,
}
/// The fog on this opening's plate: the plate's key, and how many children it had with it (a
/// plate that is mounted again has lost the fog).
struct Fogged {
    plate: usize,
    children: i32,
    fog: glass_ui::fog::Fog,
}
/// How tall the rows' soft edge is (DIP).
const SOFT: f32 = 16.;
/// How a tile in Edit shows on its way to the other column.
const DIP: [(f32, f32); 3] = [(0.2, 0.), (0.45, 0.), (1., 1.)];
/// How much of a silenced app's row still shows.
const HUSHED: f32 = 0.42;
/// One property through `keys` (part of the time, value), eased, `delay` ms late, from what shows.
/// Reduced motion: only the dimming, as a short fade, with no wait (`Host::ease`).
fn late(
    host: &Host,
    id: usize,
    name: &str,
    keys: &[(f32, f32)],
    ms: f32,
    delay: f32,
    motion: Motion,
) -> Result<()> {
    let Some(&(_, last)) = keys.last() else {
        return Ok(());
    };
    if motion.instant || motion.fade {
        return Ok(host.ease(id, name, last, ms, Curve::Out, motion)?);
    }
    let layer = host.layer(id)?;
    let c = layer.Compositor()?;
    let a = c.CreateScalarKeyFrameAnimation()?;
    let [x1, y1, x2, y2] = Curve::Out.bezier().unwrap_or([0., 0., 1., 1.]);
    let (mut p1, mut p2) = (layer.Size()?, layer.Size()?);
    (p1.X, p1.Y, p2.X, p2.Y) = (x1, y1, x2, y2);
    let out = c.CreateCubicBezierEasingFunction(p1, p2)?;
    for &(part, value) in keys {
        a.InsertKeyFrameWithEasingFunction(part, value, &out)?;
    }
    let speed = motion.speed.clamp(0.5, 2.);
    let mut time = a.Duration()?;
    time.Duration = (10_000. * ms / speed) as i64;
    a.SetDuration(time)?;
    time.Duration = (10_000. * delay / speed) as i64;
    a.SetDelayTime(time)?;
    Ok(layer.StartAnimation(&name.into(), &a)?)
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
    /// The soft edges' height in that clip (px, `Fade::inset`), and the rows' final lower edge.
    soft: f32,
    foot: f32,
    /// The open page, and what ties its clip again once it leaves.
    drawer: Option<(usize, Tie)>,
}
/// Old and new cannot share a place: the page under a tile shows only between the tiles above
/// and below it, a tile only below the one above it, and all of it only inside the glass. The
/// compositor reads the edges from the layers where they are right now, so this holds for any
/// spring, any speed and any interruption.
impl Lanes {
    /// `soft`: the height at both ends of the rows that their soft edges draw (px); `foot`: the
    /// rows' final lower edge on the panel (px). Their layer glides there, but has its new
    /// height at once.
    /// True when the page under a tile was not there before.
    fn tie(&mut self, host: &Host, frame: &Frame, soft: f32, foot: f32) -> Result<bool> {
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
            let tile = |k: &usize| tile_key(*k) && k % 1000 == TILE;
            if let Some(k) = n.key().filter(|k| tile(k) || DRAWERS.contains(k)) {
                let y = n.origin().1;
                shown.push((k, y, y + n.size().1));
            }
        }
        let scrolls = frame.max_scroll > 0;
        // (a device that came back has lost the clips)
        let tied = |k: usize| host.layer(k).is_ok_and(|v| v.Clip().is_ok());
        // In Edit tiles change places and pass each other: none may cut another away.
        let editing = (frame.hits.iter()).any(|h| matches!(h.action, Action::Pick(_)));
        if shown == self.shown
            && scrolls == self.scrolls
            && (soft, foot) == (self.soft, self.foot)
            && shown.iter().all(|&(k, ..)| tied(k) != editing)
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
            clip.SetTop(soft)?;
            clip.SetRight(FAR)?;
            // The soft edge at the foot takes over where the glass has come that far: while it
            // still grows, the rows go on to its live edge as before.
            let edge = v.Compositor()?.CreateExpressionAnimationWithExpression(
                &if soft > 0. {
                    "Min(p.Offset.Y + p.Size.Y - gap, foot - soft) - v.Offset.Y"
                } else {
                    "p.Offset.Y + p.Size.Y - gap - v.Offset.Y"
                }
                .into(),
            )?;
            if soft > 0. {
                edge.SetScalarParameter(&"soft".into(), soft)?;
                edge.SetScalarParameter(&"foot".into(), foot)?;
            }
            edge.SetReferenceParameter(&"p".into(), p)?;
            edge.SetReferenceParameter(&"v".into(), v)?;
            edge.SetScalarParameter(&"gap".into(), 7. * s)?;
            clip.StartAnimation(&"Bottom".into(), &edge)?;
            v.SetClip(&clip)?;
        }
        let was = self.drawer.take();
        let mut opened = false;
        for &(k, top, bottom) in &shown {
            let v = host.layer(k)?;
            // (There is no page under a tile in Edit. No clip at all: one that cuts nothing may
            // have drawn a streak over the panel as the sway began.)
            if editing {
                if let Ok(clip) = v.Clip() {
                    // (`None` of the clip's type, which this crate cannot name)
                    v.SetClip(false.then_some(&clip))?
                }
                continue;
            }
            let c = v.Compositor()?;
            let clip = c.CreateRectangleClip()?;
            clip.SetLeft(-FAR)?;
            clip.SetTop(-FAR)?;
            clip.SetRight(FAR)?;
            clip.SetBottom(FAR)?;
            let tiles = || shown.iter().filter(|t| !DRAWERS.contains(&t.0));
            let above = tiles().filter(|t| t.2 <= top).max_by_key(|t| t.2);
            if let Some(above) = above {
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
        (self.shown, self.scrolls, self.soft, self.foot) = (shown, scrolls, soft, foot);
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
    /// "Only this app": the silenced rows sink and dim one after another, away from the row that
    /// plays, and come back the same way.
    fn only(&mut self, host: &Host, s: &State, motion: Motion) -> Result<()> {
        let rows = if s.page == Page::Sound {
            0..s.data.apps.len()
        } else {
            0..0
        };
        let at = |j: usize| ROW + 100 * (s.data.outputs.len() + j) + crate::render::WHOLE;
        let there = |k: &usize| host.layer(*k).is_ok();
        let hushed: Vec<usize> = (rows.clone().filter(|&j| s.hushed(j)).map(at))
            .filter(there)
            .collect();
        let only = rows.clone().find(|&j| s.only(j)).map(at).filter(there);
        let from = only.or(self.only);
        for k in rows.map(at).filter(there) {
            let down = hushed.contains(&k);
            if down == self.hushed.contains(&k) {
                continue;
            }
            let away = from.map_or(0, |f| k.abs_diff(f) / 100).min(8);
            host.anchored(k, [0.5, 0.5])?;
            let delay = away as f32 * 35.;
            let (ms, dim, keys): (f32, f32, &[(f32, f32)]) = if down {
                (320., HUSHED, &[(0.5, 0.94), (1., 0.97)])
            } else {
                (240., 1., &[(0.6, 1.012), (1., 1.)])
            };
            late(host, k, "Opacity", &[(1., dim)], ms, delay, motion)?;
            for axis in ["Scale.X", "Scale.Y"] {
                late(host, k, axis, keys, ms, delay, motion)?
            }
        }
        if let Some(k) = only.filter(|k| only != self.only && !self.hushed.contains(k)) {
            host.anchored(k, [0.5, 0.5])?;
            for axis in ["Scale.X", "Scale.Y"] {
                late(host, k, axis, &[(0.35, 1.02), (1., 1.)], 320., 0., motion)?
            }
        }
        (self.hushed, self.only) = (hushed, only);
        Ok(())
    }
    /// Another choice: the glass drop lifts while it slides there, and what it covers now
    /// swells with it. Never as a page opens, nor on a redraw with the same choice.
    fn drops(
        &mut self,
        host: &Host,
        frame: &Frame,
        page: Page,
        motion: &impl Fn(Preset, &str) -> Motion,
    ) -> Result<()> {
        // Every time: a layer that mounted anew has lost its clip.
        for &(pill, _) in &frame.picks {
            if pill != crate::render::PICKED {
                host.clip_to_layer(pill + 1, pill)?
            }
        }
        let was = self.picks.replace((page, frame.picks.clone()));
        let Some((_, was)) = was.filter(|w| w.0 == page) else {
            return Ok(());
        };
        for &(pill, word) in &frame.picks {
            if was.iter().any(|w| w.0 == pill && w.1 != word) {
                host.swell(pill, [1.12, 1.18], motion(Preset::Snappy, "cc_toggles"))?;
                host.swell(word, [1.06, 1.06], motion(Preset::Press, "cc_toggles"))?;
            }
        }
        Ok(())
    }
    /// Edit: a tile that changes column glides there as the others do, but unseen while it is
    /// between the two, so its words never lie on another's.
    fn crossing(&mut self, host: &Host, frame: &Frame, s: &State, motion: Motion) -> Result<()> {
        // (The tile on the pointer is not one of them, nor when it lands.)
        let held = |tile| s.held.as_ref().is_some_and(|h| h.tile == tile);
        let now = s.editing.then(|| {
            let there = frame.slots.iter().filter(|p| !held(p.tile));
            there.map(|p| (p.tile, p.x)).collect::<Vec<_>>()
        });
        let was = std::mem::replace(&mut self.columns, now);
        // (Reduced motion: nothing glides.)
        if motion.instant || motion.fade {
            return Ok(());
        }
        let (was, now) = (was.unwrap_or_default(), self.columns.iter().flatten());
        for (tile, _) in now.filter(|(t, x)| was.iter().any(|w| w.0 == *t && w.1 != *x)) {
            let k = tile_id(*tile);
            for id in [k + crate::render::TILE, k + 90, k + 91] {
                if host.layer(id).is_ok() {
                    late(host, id, "Opacity", &DIP, 350., 0., motion)?
                }
            }
        }
        Ok(())
    }
    /// The rows' soft edges, made again when the list or its frame is another one.
    fn edges(&mut self, host: &Host) -> Result<()> {
        use crate::render::VIEWPORT;
        if host.layer(VIEWPORT).is_err() || host.layer(ROWS).is_err() {
            self.fade = None;
        } else if !matches!(&self.fade, Some(f) if f.fits(host, VIEWPORT, ROWS)) {
            // The old one goes first.
            self.fade = None;
            self.fade = Some(glass_ui::fade::Fade::strips(host, VIEWPORT, ROWS, SOFT)?);
        }
        Ok(())
    }
    /// Fog on the panel's glass, once per opening, and again on a plate that mounted anew.
    fn fog(&mut self, host: &Host, frame: &Frame, s: &State) -> Result<()> {
        // (After its shadow.)
        let plate = frame.tree.children().get(1).filter(|_| s.fog);
        let Some((id, size)) = plate.and_then(|p| Some((p.key()?, p.size()))) else {
            self.fog = None;
            return Ok(());
        };
        let children = || Ok::<_, Box<dyn std::error::Error>>(host.layer(id)?.Children()?.Count()?);
        let now = children()?;
        if matches!(&self.fog, Some(f) if f.plate == id && now >= f.children) {
            return Ok(());
        }
        self.fog = None;
        if crate::state::fog_allowed() {
            let size = [size.0 as f32, size.1 as f32];
            let fog = glass_ui::fog::Fog::attach(host, id, size)?;
            self.fog = Some(Fogged {
                plate: id,
                children: children()?,
                fog,
            });
        }
        Ok(())
    }
    /// The panel has fog: its host reports every pointer move, also over the bare plate
    /// (`Input::report_moves`, `Input::report_bare_moves`), and hands them to [`Self::wipe`].
    pub fn foggy(&self) -> bool {
        self.fog.is_some()
    }
    /// The pointer at `at` (`Input::position`) rubs the fog away there.
    pub fn wipe(&self, at: [f32; 2]) -> Result<()> {
        match &self.fog {
            Some(f) => Ok(f.fog.wipe(at)?),
            None => Ok(()),
        }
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
        self.edges(host)?;
        let view = (frame.tree.children().iter())
            .find(|n| n.key() == Some(crate::render::VIEWPORT))
            .map_or(0, |v| v.origin().1 + v.size().1);
        let foot = (view as f32 * host.scale()).round();
        // (The strip at the foot shows only where the glass already is.)
        if let Some(fade) = &self.fade
            && let Some(plate) = frame.tree.children().get(1).and_then(|p| p.key())
        {
            fade.keep_inside_foot(host.layer(plate)?, foot)?;
        }
        let soft = self.fade.as_ref().map_or(0., |f| f.inset());
        let opened = self.lanes.tie(host, frame, soft, foot)?;
        self.crossing(host, frame, s, motion(Preset::Default, "settings_page"))?;
        self.fog(host, frame, s)?;
        self.drops(host, frame, s.page, &motion)?;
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
        let rows: Vec<usize> = parts.iter().map(|p| p.0).collect();
        let was = self.rows.replace((s.page, rows));
        let m = motion(Preset::Default, "menus");
        for (id, fresh) in parts {
            let kept = |(page, ids): &(Page, Vec<usize>)| *page != s.page && ids.contains(&id);
            if first || fresh || was.as_ref().is_some_and(kept) {
                host.transition(id, rise(id, s).unwrap_or(Appear::ENTER), false, m)?;
                self.hushed.retain(|&k| k != id);
            }
        }
        self.only(host, s, motion(Preset::Smooth, "volume"))?;
        let wobble = s.page == Page::Center && s.editing && motion(Preset::Default, "cc_edit").live;
        if wobble || self.wobbling != 0 {
            for (i, tile) in crate::grid::TILES.into_iter().enumerate() {
                // The whole tile sways: its words and slider stay on its plate.
                let key = tile_id(tile) + crate::render::TILE;
                let bit = 1 << i;
                let mounted = host.layer(key).is_ok();
                // (The place of the one on the pointer stands still.)
                let on = wobble && mounted && s.held.as_ref().is_none_or(|h| h.tile != tile);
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
/// Hidden proof: "Only" on a row sinks and dims the silenced rows, the near one before the far
/// one, leaves the owner's rows that play alone, and all of them come back. Nothing runs after.
#[test]
fn only_this_app_ripples_through_the_other_rows() -> Result<()> {
    use crate::{
        only::tests::{page, until},
        render::render,
        ui::Theme,
    };
    use glass_ui::{Input, diagnostics::Observer};
    use std::time::{Duration, Instant};
    let ui = glass_ui::Ui::new_proof()?;
    let m = |p, id: &str| Motion::resolve(p, id, |_| None, true, false, false);
    let (mut s, _sound, _fake) = page();
    let draw = |s: &State| render(&ui, s, Theme::new(false, Default::default()), 900);
    let f = draw(&s)?;
    let first = ROW + 100 * s.data.outputs.len();
    let at = |j: usize| f.tree.rect_of(first + 100 * j + crate::render::WHOLE);
    let rows: Vec<_> = (0..5).map(at).collect::<Option<_>>().ok_or("rows")?;
    let mut host = ui.host(glass_ui::Kind::Bar, &f.tree, 100, false)?;
    let mut fx = Effects::default();
    fx.apply(&host, &f, &s, None, 30, m)?;
    let mut o = Observer::proof(&host)?;
    let dir = std::env::var_os("GLASS_PICTURES").map(std::path::PathBuf::from);
    // The light in each row's words, picture by picture.
    let mut watch = |name: &str| -> Result<Vec<(u128, Vec<u64>)>> {
        let (mut out, start) = (vec![], Instant::now());
        while start.elapsed() < Duration::from_millis(1100) {
            Input::pump(&mut [])?;
            glass_ui::flush_frame()?;
            let ms = start.elapsed().as_millis();
            let file = dir.as_ref().map(|d| d.join(format!("{name}-{ms:04}.png")));
            o.inspect_fixture(file.as_deref(), |wide, _, px| {
                let light = |&[x, y, w, h]: &[u32; 4]| -> u64 {
                    (y..y + h.min(56))
                        .flat_map(|y| {
                            (x..x + w * 3 / 5).map(move |x| ((y * wide + x) * 4) as usize)
                        })
                        .filter_map(|i| px.get(i..i + 3)?.iter().max())
                        .map(|&v| u64::from(v.saturating_sub(110)))
                        .sum()
                };
                out.push((ms, rows.iter().map(light).collect()));
            })?;
        }
        Ok(out)
    };
    let rest = watch("open")?.pop().ok_or("no picture")?.1;
    assert!(rest.iter().all(|v| *v > 1000), "{rest:?}");
    let dim = |now: &[u64], j: usize| now[j] * 10 < rest[j] * 7;
    s.toggle_only(0);
    s.toggle_only(1);
    until(&mut s, |s| s.only(1));
    let mut turn = |s: &State, name: &str| -> Result<Vec<(u128, Vec<u64>)>> {
        let f = draw(s)?;
        host.animate_tree(f.tree.clone(), m(Preset::Default, "menus"))?;
        fx.apply(&host, &f, s, None, 30, m)?;
        watch(name)
    };
    let run = turn(&s, "only")?;
    let (last, end) = run.last().ok_or("no picture")?;
    assert!(
        [2, 3, 4].iter().all(|&j| dim(end, j)),
        "{end:?} of {rest:?}"
    );
    assert!(!dim(end, 0) && !dim(end, 1), "system and the one: {end:?}");
    assert!(*last < 1000, "still drawing at {last} ms");
    let when = |j| run.iter().find(|f| dim(&f.1, j)).map(|f| f.0);
    assert!(when(2) <= when(4), "{:?} {:?}", when(2), when(4));
    // Drawn again with nothing new: they stay as they are.
    let same = turn(&s, "same")?;
    assert!(same.iter().all(|f| dim(&f.1, 3)));
    s.toggle_only(1);
    until(&mut s, |s| !s.only(1));
    let back = turn(&s, "back")?.pop().ok_or("no picture")?.1;
    assert!(
        (0..5).all(|j| back[j] * 10 > rest[j] * 9),
        "{back:?} of {rest:?}"
    );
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
            picks: vec![],
            max_scroll: bottom - seen,
            reveal: 0,
            top: TOP,
            slots: vec![],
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
        lanes.tie(&host, &first, 0., 0.)?;
        let mut o = Observer::proof(&host)?;
        let (mut shared, mut page, mut third) = (0, 0, 0);
        for (open, ms) in round {
            let f = frame(open, last, glass)?;
            host.animate_tree(f.tree.clone(), m)?;
            lanes.tie(&host, &f, 0., 0.)?;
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
    // Scrolled, as the bar does it: nothing slides up over the header, and what goes past either
    // end melts away over the last 16.
    let long = frame(true, false, false)?;
    let host = ui.host(glass_ui::Kind::Bar, &long.tree, 100, false)?;
    let mut input = Input::default();
    input.viewport(&host, TOP, Some((VIEWPORT, ROWS)))?;
    let fade = glass_ui::fade::Fade::strips(&host, VIEWPORT, ROWS, SOFT)?;
    assert_eq!(fade.inset(), SOFT * host.scale());
    let foot = (TOP + 290) as f32 * host.scale();
    Lanes::default().tie(&host, &long, fade.inset(), foot)?;
    let mut o = Observer::proof(&host)?;
    let scroll = input.scroller().ok_or("scroll")?;
    scroll.drag_to(40. * host.scale())?;
    let header = (TOP as f32 * host.scale()) as usize;
    let (mut over, mut seen) = (0, 0);
    // The red of the tile at the top and the green of the one at the foot, line by line.
    let (mut top, mut foot) = (vec![], vec![]);
    let lines = header..header + (290. * host.scale()) as usize;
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
            let line = |y: usize, x: usize, c: usize| px[(y * wide as usize + x) * 4 + c];
            top = lines.clone().map(|y| line(y, 90, 2)).collect();
            foot = lines.clone().rev().map(|y| line(y, 130, 1)).collect();
        })?;
    }
    for edge in [&top, &foot] {
        let edge = &edge[..20];
        assert!(edge[0] < 40 && edge[18] > 240, "{edge:?}");
        assert!(edge[..16].is_sorted(), "a smooth step up: {edge:?}");
    }
    assert!(seen > 0 && scroll.position()? > 30., "{seen}");
    assert_eq!(over, 0, "rows of pixels over the header");
    Ok(())
}
/// The soft edges follow the page: there while its rows scroll, with the clip leaving them their
/// place, and gone where all of it fits.
#[test]
fn the_soft_edges_come_and_go_with_the_scrolling() -> Result<()> {
    use crate::{fixtures::sample, render::render, ui::Theme};
    let ui = glass_ui::Ui::new_proof()?;
    let m = |p, id: &str| Motion::resolve(p, id, |_| None, true, false, false);
    let mut s = sample();
    s.open(Page::Center);
    let draw = |s: &State, room| render(&ui, s, Theme::new(false, Default::default()), room);
    let f = draw(&s, 4000)?;
    let mut host = ui.host(glass_ui::Kind::Bar, &f.tree, 100, false)?;
    let mut fx = Effects::default();
    fx.apply(&host, &f, &s, None, 30, m)?;
    let soft = |fx: &Effects| (fx.fade.as_ref().map(|f| f.inset()), fx.lanes.soft);
    assert_eq!(soft(&fx), (Some(0.), 0.), "all of it fits");
    let remove = Action::Change(Tile::Presenter, crate::grid::Edit::Remove);
    for (action, room) in [
        (Action::Open(Page::Buttons), 500),
        (Action::Back, 420),
        (remove, 420),
        (Action::Back, 4000),
    ] {
        s.dispatch(action, 0, |_| false);
        let f = draw(&s, room)?;
        host.animate_tree(f.tree.clone(), m(Preset::Default, action.motion()))?;
        fx.apply(&host, &f, &s, Some(action), 30, m)?;
        let want = if f.max_scroll > 0 { SOFT } else { 0. };
        assert_eq!(f.max_scroll > 0, room < 4000, "{room}");
        assert_eq!(soft(&fx), (Some(want), want), "{room}");
    }
    // A page of its own that fits has no scrolled rows at all.
    s.open(Page::Calendar);
    let f = draw(&s, 4000)?;
    host.set_tree(f.tree.clone())?;
    fx.apply(&host, &f, &s, None, 30, m)?;
    assert!(fx.fade.is_none());
    Ok(())
}
/// Fog comes once per opening, only on the plate, again on a plate that mounted anew, and never
/// on solid glass. The clip of the rows and the soft edges are as without it.
#[test]
fn fog_stays_on_the_plate_it_came_on() -> Result<()> {
    use crate::{fixtures::sample, render::render, ui::Theme};
    let ui = glass_ui::Ui::new_proof()?;
    let m = |p, id: &str| Motion::resolve(p, id, |_| None, true, false, false);
    let mut s = sample();
    s.open(Page::Center);
    let draw = |s: &State| render(&ui, s, Theme::new(false, Default::default()), 500);
    let f = draw(&s)?;
    let plate = f.tree.children()[1].key().ok_or("plate")?;
    let mut host = ui.host(glass_ui::Kind::Bar, &f.tree, 100, false)?;
    let on = |host: &Host| -> Result<i32> { Ok(host.layer(plate)?.Children()?.Count()?) };
    let mut fx = Effects::default();
    fx.apply(&host, &f, &s, None, 30, m)?;
    let (bare, soft) = (on(&host)?, fx.lanes.soft);
    assert!(!fx.foggy(), "a dry warm day");
    fx.wipe([40., 40.])?;
    s.fog = true;
    glass_sys::tint::force_switches(Some(glass_sys::tint::SOLID));
    fx.apply(&host, &f, &s, None, 30, m)?;
    glass_sys::tint::force_switches(Some(0));
    assert!(!fx.foggy(), "solid glass");
    if !crate::state::fog_allowed() {
        // This laptop is in Energy Saver now.
        fx.apply(&host, &f, &s, None, 30, m)?;
        assert!(!fx.foggy());
        return Ok(());
    }
    for _ in 0..2 {
        fx.apply(&host, &f, &s, None, 30, m)?;
        assert!(fx.foggy());
        assert_eq!(on(&host)?, bare + 1, "one group, once");
        assert_eq!(fx.lanes.soft, soft);
        fx.wipe([40., 40.])?;
    }
    // Another page: the same plate, the same fog.
    s.dispatch(Action::Open(Page::Wifi), 0, |_| false);
    let g = draw(&s)?;
    host.animate_tree(g.tree.clone(), m(Preset::Default, "menus"))?;
    fx.apply(&host, &g, &s, None, 30, m)?;
    assert!(fx.foggy() && on(&host)? == bare + 1);
    // Mounted anew, as a theme change does it: the fog went with the old glass.
    host.layer(plate)?.Children()?.RemoveAll()?;
    fx.apply(&host, &g, &s, None, 30, m)?;
    assert!(fx.foggy());
    assert_eq!(on(&host)?, 1);
    s.fog = false;
    fx.apply(&host, &g, &s, None, 30, m)?;
    assert!(!fx.foggy());
    assert_eq!(on(&host)?, 0, "nothing left behind");
    glass_sys::tint::force_switches(None);
    Ok(())
}
/// B86, B89: from the back to the front a hover plate, its word, the drop, the words on it. The
/// words never change colour by themselves: those on the drop are cut to it and show with it.
#[cfg(test)]
fn words_ride_the_drop(host: &Host, f: &Frame, pill: usize, theme: crate::ui::Theme) {
    use glass_ui::Paint;
    fn beside(n: &Node, key: usize) -> Option<&[Node]> {
        let all = n.children();
        if all.iter().any(|c| c.key() == Some(key)) {
            return Some(all);
        }
        all.iter().find_map(|c| beside(c, key))
    }
    let all = beside(&f.tree, pill).expect("drop");
    let at = |key| all.iter().position(|n| n.key() == Some(key)).expect("part");
    let ink = |all: &[Node], key| {
        let n = all.iter().find(|n| n.key() == Some(key)).expect("word");
        match n.paint() {
            Paint::Text { argb, .. } => *argb,
            _ => panic!("{key} is no word"),
        }
    };
    let Paint::Rect { argb: fill, .. } = *all[at(pill)].paint() else {
        panic!("drop")
    };
    let strip = &all[at(pill + 1)];
    let chosen = f.picks.iter().find(|p| p.0 == pill).expect("pick").1;
    let options = (0..9).filter(|i| f.find(pill + 10 + 10 * i).is_some());
    let mut on = false;
    for k in options.map(|i| pill + 10 + 10 * i) {
        assert!(at(k) < at(k + 2) && at(k + 2) < at(pill) && at(pill) < at(pill + 1));
        assert_eq!(ink(all, k + 2), theme.ink);
        assert_eq!(ink(strip.children(), k + 6), crate::ui::on_ink(fill));
        on |= chosen == k + 6;
        let hit = f.find(k).expect("hit");
        assert!(press_targets(k, hit.action).0.contains(&(k + 6)), "{k}");
    }
    assert!(on, "the word on the drop swells");
    assert!(host.layer(pill + 1).is_ok_and(|l| l.Clip().is_ok()));
}
/// The drop keeps its layer and lifts only when the choice is another one: not as its page
/// opens, not on a redraw.
#[test]
fn the_drop_lifts_only_for_another_choice() -> Result<()> {
    use crate::{fixtures::sample, render::render, ui::Theme};
    use glass_sys::tint::AppLook;
    let ui = glass_ui::Ui::new_proof()?;
    let mut s = sample();
    let asked = std::cell::RefCell::new(0);
    // (Snappy is asked for by the drop alone when nothing is clicked.)
    let m = |p: Preset, id: &str| {
        *asked.borrow_mut() += usize::from(p == Preset::Snappy);
        Motion::resolve(p, id, |_| None, true, false, false)
    };
    let draw = |s: &State| render(&ui, s, Theme::new(false, Default::default()), 900);
    type Pick = fn(&mut State);
    let pages: [(Page, usize, Pick, Pick); 3] = [
        (
            Page::Display,
            30_010,
            |s| s.dispatch(Action::Rate(120), 0, |_| false),
            |s| s.dispatch(Action::Rate(60), 0, |_| false),
        ),
        (
            Page::Buttons,
            41_400,
            |s| s.system.awake_mode = 0,
            |s| s.system.awake_mode = 3,
        ),
        (
            Page::AppGlass,
            crate::render::PICKED,
            |s| s.app_glass.look = AppLook::Same,
            |s| s.dispatch(Action::AppGlass(AppLook::Hidden), 0, |_| false),
        ),
    ];
    for (page, pill, first, second) in pages {
        s.open(page);
        first(&mut s);
        let f = draw(&s)?;
        let was = f.tree.rect_of(pill).ok_or("no drop")?;
        let mut host = ui.host(glass_ui::Kind::Bar, &f.tree, 100, false)?;
        let layer = host.layer(pill)?.clone();
        let mut fx = Effects::default();
        let mut show = |s: &State, fx: &mut Effects| -> Result<usize> {
            let f = draw(s)?;
            host.animate_tree(f.tree.clone(), m(Preset::Default, "menus"))?;
            let before = *asked.borrow();
            fx.apply(&host, &f, s, None, 30, m)?;
            assert!(*host.layer(pill)? == layer, "the same drop");
            if pill != crate::render::PICKED {
                words_ride_the_drop(&host, &f, pill, Theme::new(false, Default::default()));
            }
            Ok(*asked.borrow() - before)
        };
        assert_eq!(show(&s, &mut fx)?, 0, "{page:?} opens");
        assert_eq!(show(&s, &mut fx)?, 0, "{page:?} drawn again");
        second(&mut s);
        assert!(show(&s, &mut fx)? > 0, "{page:?} another choice");
        assert_eq!(show(&s, &mut fx)?, 0, "{page:?} at rest");
        let now = draw(&s)?.tree.rect_of(pill).ok_or("no drop")?;
        assert_ne!(was[..2], now[..2], "{page:?}: it moved");
    }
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
        (
            "remove",
            Action::Change(Tile::Presenter, crate::grid::Edit::Remove),
            500,
        ),
    ] {
        let draw = |s: &State| render(&ui, s, Theme::new(true, Default::default()), room);
        let mut s = sample();
        s.open(Page::Center);
        if name != "remove" {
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
        input.viewport(&host, f.top, ids(&f))?;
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
        input.viewport(&host, g.top, ids(&g))?;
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
        if name != "remove" {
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
    // All of it just fits: Edit's strip pushes the last rows past the foot.
    let mut s = sample();
    s.open(Page::Center);
    let exact = render(&ui, &s, Theme::new(true, Default::default()), 4000)?;
    let exact = exact.tree.size().1;
    // (room, scrolled to the end, More just folded)
    for (name, room, down, more) in [
        ("exact", exact, false, false),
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
            input.viewport(host, g.top, ids(&g))?;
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
            // (In a low panel Edit's strip takes half the room.)
            assert!(was > 30 && end > 30, "{name} {step}: {was} {end}");
            assert!(
                seen.iter().all(|n| *n > was.min(end) / 3),
                "{name} {step}: a heap or an empty panel {seen:?}"
            );
            // B92: words or pictures down to the glass's lower edge in every frame.
            if name == "exact" {
                let lit = |l: &[u8]| {
                    let dark = |p: &&[u8; 4]| p[..3].iter().all(|v| *v < 120);
                    let line = l[40 * 4..340 * 4].as_chunks::<4>().0;
                    line.iter().filter(dark).count() > 3
                };
                let foot = room as usize - 30;
                let empty: Vec<_> = (after.iter())
                    .map(|px| {
                        let lines = px[..foot * wide].chunks_exact(wide);
                        lines.rev().position(lit).unwrap_or(foot)
                    })
                    .collect();
                assert!(empty.iter().all(|e| *e < 90), "{step}: {empty:?}");
            }
        }
    }
    Ok(())
}
/// B96: in Edit no tile has a clip, not even one that cuts nothing; after it each has its own
/// again. A draw that changes nothing ties nothing anew.
#[test]
fn tiles_have_no_clip_in_edit() -> Result<()> {
    use crate::{
        fixtures::sample,
        render::{TILE, VIEWPORT, render},
        ui::Theme,
    };
    let ui = glass_ui::Ui::new_proof()?;
    let m = |p, id: &str| Motion::resolve(p, id, |_| None, true, false, false);
    let mut s = sample();
    s.open(Page::Center);
    let draw = |s: &State| render(&ui, s, Theme::new(true, Default::default()), 700);
    let f = draw(&s)?;
    let mut host = ui.host(glass_ui::Kind::Bar, &f.tree, 100, false)?;
    let mut fx = Effects::default();
    fx.apply(&host, &f, &s, None, 30, m)?;
    for clipped in [true, false, true] {
        if s.editing == clipped {
            s.dispatch(Action::Edit, 0, |_| false);
            let f = draw(&s)?;
            host.animate_tree(f.tree.clone(), m(Preset::Default, "settings_page"))?;
            fx.apply(&host, &f, &s, Some(Action::Edit), 30, m)?;
        }
        let f = draw(&s)?;
        let rows = host.layer(VIEWPORT)?.Clip()?;
        fx.apply(&host, &f, &s, None, 30, m)?;
        assert!(host.layer(VIEWPORT)?.Clip()? == rows, "tied again");
        for slot in &f.slots {
            let clip = host.layer(tile_id(slot.tile) + TILE)?.Clip();
            assert_eq!(clip.is_ok(), clipped, "{:?}", slot.tile);
        }
    }
    Ok(())
}
/// Hidden proof, B94: Mirror from the tray goes to the right place of the Live Captions row.
/// Camera makes room in the other column and cannot be read between the two.
#[test]
fn a_tile_that_changes_column_is_unseen_on_the_way() -> Result<()> {
    use crate::{
        fixtures::sample,
        render::{HELD, render},
        ui::Theme,
    };
    use glass_ui::{Input, diagnostics::Observer};
    use std::time::{Duration, Instant};
    let ui = glass_ui::Ui::new_proof()?;
    let m = |p, id: &str| Motion::resolve(p, id, |_| None, true, false, false);
    // (No sway: only the drag moves.)
    let still = |p, id: &str| Motion::resolve(p, id, |_| None, id != "cc_edit", false, false);
    let draw = |s: &State| render(&ui, s, Theme::new(true, Default::default()), 1400);
    let mut s = sample();
    s.open(Page::Center);
    s.editing = true;
    let f = draw(&s)?;
    let wide = f.tree.size().0 as usize * 4;
    let mut host = ui.host(glass_ui::Kind::Bar, &f.tree, 100, false)?;
    let mut fx = Effects::default();
    fx.apply(&host, &f, &s, None, 30, still)?;
    let mut o = Observer::proof(&host)?;
    let mut watch = |ms: u64| -> Result<Vec<Vec<u8>>> {
        let (mut out, start) = (vec![], Instant::now());
        while start.elapsed() < Duration::from_millis(ms) {
            Input::pump(&mut [])?;
            glass_ui::flush_frame()?;
            o.inspect_fixture(None, |_, _, px| out.push(px.to_vec()))?;
        }
        Ok(out)
    };
    let slot = |f: &Frame| {
        let s = f.slots.iter().find(|p| p.tile == Tile::Camera);
        s.map(|s| [s.x, s.y].map(|v| v as i32)).ok_or("slot")
    };
    let from = slot(&f)?;
    let rest = watch(400)?.pop().ok_or("no frame")?;
    let dark = |px: &[u8], x: i32, y: i32| {
        let p = &px[y as usize * wide + x as usize * 4..][..3];
        p[0].max(p[1]).max(p[2]) < 110
    };
    let ink: Vec<_> = (8..56)
        .flat_map(|y| (8..158).map(move |x| (x, y)))
        .filter(|(x, y)| dark(&rest, from[0] + x, from[1] + y))
        .collect();
    assert!(ink.len() > 40, "{}", ink.len());
    let read = |px: &[u8], [x, y]: [i32; 2]| {
        let there = ink.iter().filter(|p| dark(px, x + p.0, y + p.1)).count();
        there * 100 / ink.len()
    };
    let add = |a: &Action| matches!(a, Action::Change(Tile::Mirror, crate::grid::Edit::Add));
    let cell = *f.hits.iter().find(|h| add(&h.action)).ok_or("tray")?;
    let at = [cell.r.x + 34, cell.r.y + 30].map(|v| v as f32);
    assert!(s.pick_up(&f, cell.id, at, 0.));
    let g = draw(&s)?;
    host.animate_tree(g.tree.clone(), m(Preset::Default, "settings_page"))?;
    fx.apply(&host, &g, &s, None, 30, still)?;
    watch(200)?;
    let to = [from[0] + 83, from[1] + 32].map(|v| v as f32);
    // (The drag is by its middle, whatever part of the cell he pressed.)
    let by = s.lifted([0.; 2]).ok_or("held")?;
    let [hx, hy] = [0, 1].map(|i| by[i] + crate::render::HELD_AT[i] as f32);
    let drag = [to[0] - hx - 83., to[1] - hy - 32.];
    assert!(s.drag_to(&g, drag, to, 0.));
    let g = draw(&s)?;
    let end = slot(&g)?;
    assert_ne!(from[0], end[0], "it changes column");
    host.animate_tree(g.tree.clone(), m(Preset::Default, "settings_page"))?;
    // (Its copy stays off the way: nothing is hidden by it.)
    host.carry(HELD, by)?;
    fx.apply(&host, &g, &s, None, 30, still)?;
    let seen = watch(900)?;
    let way: Vec<_> = (seen.iter())
        .map(|px| {
            let at = |t: i32| [0, 1].map(|i| from[i] + (end[i] - from[i]) * t / 100);
            (30..75).map(|t| read(px, at(t))).max()
        })
        .collect();
    assert!(seen.len() > 10);
    assert!(way.iter().all(|n| n.is_some_and(|n| n < 40)), "{way:?}");
    let last = read(seen.last().ok_or("no frame")?, end);
    assert!(last > 80, "whole at the end: {last}");
    Ok(())
}
/// Hidden proof: a tile taken in Edit does not jump, follows the pointer, and when he lets go it
/// goes on from there to its place: no frame without it, none a cut.
#[test]
fn a_dragged_tile_lands_from_the_pointer() -> Result<()> {
    use crate::{
        fixtures::sample,
        render::{HELD, LANDED, render},
        ui::Theme,
    };
    use glass_ui::{Input, diagnostics::Observer};
    use std::time::{Duration, Instant};
    let pictures = std::env::var_os("CC_EDIT_PICTURES").map(std::path::PathBuf::from);
    let ui = glass_ui::Ui::new_proof()?;
    let m = |p, id: &str| Motion::resolve(p, id, |_| None, true, false, false);
    // (No sway: only the drag moves.)
    let still = |p, id: &str| Motion::resolve(p, id, |_| None, false, false, false);
    let draw = |s: &State| render(&ui, s, Theme::new(true, Default::default()), 1400);
    let mut s = sample();
    s.open(Page::Center);
    s.editing = true;
    let f = draw(&s)?;
    let mut host = ui.host(glass_ui::Kind::Bar, &f.tree, 100, false)?;
    let mut fx = Effects::default();
    fx.apply(&host, &f, &s, None, 30, still)?;
    let mut o = Observer::proof(&host)?;
    let mut shown: Option<Vec<u8>> = None;
    let mut watch = |ms: u64, name: &str| -> Result<Vec<Vec<u8>>> {
        let (mut out, start) = (vec![], Instant::now());
        while start.elapsed() < Duration::from_millis(ms) {
            Input::pump(&mut [])?;
            glass_ui::flush_frame()?;
            let mut size = (0, 0);
            o.inspect_fixture(None, |w, h, px| {
                size = (w, h);
                out.push(px.to_vec());
            })?;
            if let (Some(dir), Some(px)) = (pictures.as_ref().filter(|_| size.0 > 0), out.last()) {
                std::fs::create_dir_all(dir)?;
                let at = start.elapsed().as_millis();
                let path = dir.join(format!("drag-{name}-{at:03}ms.png"));
                glass_ui::diagnostics::png(&path, size.0, size.1, px.clone())?;
            }
        }
        // (a still panel sends no new frame)
        out.extend(shown.take().filter(|_| out.is_empty()));
        shown = out.last().cloned();
        Ok(out)
    };
    let wide = f.tree.size().0 as usize * 4;
    // The dark marks on the tile at `at`: the volume icon and its words.
    let marks = |px: &[u8], at: [f32; 2]| {
        let [x, y] = at.map(|v| v.round() as usize);
        (y + 8..y + 56)
            .flat_map(|y| px[y * wide + (x + 8) * 4..][..320 * 4].as_chunks::<4>().0)
            .filter(|p| p[0].max(p[1]).max(p[2]) < 110)
            .count()
    };
    watch(300, "0")?;
    let slot = *(f.slots.iter())
        .find(|p| p.tile == Tile::Sound)
        .ok_or("slot")?;
    let home = [slot.x as f32, slot.y as f32];
    let press = [home[0] + 170., home[1] + 32.];
    let before = watch(20, "0")?;
    let whole = marks(before.last().ok_or("no frame")?, home);
    assert!(whole > 40, "{whole}");
    assert!(s.pick_up(&f, tile_id(Tile::Sound) + 93, press, 0.));
    let g = draw(&s)?;
    host.animate_tree(g.tree.clone(), m(Preset::Default, "settings_page"))?;
    host.carry(HELD, s.lifted([0.; 2]).ok_or("held")?)?;
    fx.apply(&host, &g, &s, None, 30, still)?;
    let taken = watch(250, "1-taken")?;
    let least = taken.iter().map(|px| marks(px, home)).min();
    assert!(
        least.is_some_and(|n| n * 10 > whole * 7),
        "{least:?} {whole}"
    );
    // Past the last tile, in steps, as a hand does.
    let last = g.slots.iter().max_by_key(|p| p.y).ok_or("last")?;
    let far = last.y as f32 - home[1] - 20.;
    let mut f = g;
    for step in 1..=8 {
        let drag = [6., far * step as f32 / 8.];
        host.carry(HELD, s.lifted(drag).ok_or("held")?)?;
        if s.drag_to(&f, drag, [press[0], press[1] + drag[1]], 0.) {
            f = draw(&s)?;
            host.animate_tree(f.tree.clone(), m(Preset::Default, "settings_page"))?;
            fx.apply(&host, &f, &s, None, 30, still)?;
        }
        watch(30, &format!("2-step{step}"))?;
    }
    watch(500, "3-held")?;
    let drag = [6., far];
    let hand = [home[0] + drag[0], home[1] + drag[1]];
    let held = watch(20, "3-held")?;
    let there = marks(held.last().ok_or("no frame")?, hand);
    assert!(there * 10 > whole * 7, "on the pointer: {there} of {whole}");
    assert!(s.let_go(drag));
    let g = draw(&s)?;
    host.animate_tree(g.tree.clone(), m(Preset::Default, "settings_page"))?;
    let (layers, from) = s.landing(&g, 0.).ok_or("landing")?;
    for id in layers.into_iter().chain([LANDED]) {
        host.land(id, from, m(Preset::Default, "settings_page"))?;
    }
    let out = m(Preset::Smooth, "menus");
    let fade = |host: &Host| host.ease(LANDED, "Opacity", 0., 200., glass_ui::Curve::Leave, out);
    fade(&host)?;
    s.settled();
    fx.apply(&host, &g, &s, None, 30, still)?;
    let after = watch(900, "4-landed")?;
    let slot = *(g.slots.iter())
        .find(|p| p.tile == Tile::Sound)
        .ok_or("slot")?;
    let place = [slot.x as f32, slot.y as f32];
    assert!(from[0].abs() + from[1].abs() > 5., "{from:?}");
    let first = marks(after.first().ok_or("no frame")?, hand);
    assert!(first * 10 > whole * 5, "it starts on the pointer: {first}");
    let end = marks(after.last().ok_or("no frame")?, place);
    assert!(
        end * 10 > whole * 9,
        "it ends in its place: {end} of {whole}"
    );
    // One in the middle, taken and let go where it is: its shadow, in the gap under it, fades and
    // is not cut. (Under the last row the glass's edge cuts it.)
    let mid = *(g.slots.iter())
        .find(|p| p.tile == Tile::Display)
        .ok_or("slot")?;
    let f = draw(&s)?;
    host.animate_tree(f.tree.clone(), m(Preset::Default, "settings_page"))?;
    let rest = watch(300, "5-rest")?;
    let rest = rest.last().ok_or("no frame")?;
    let at = [mid.x, mid.y].map(|v| v as f32 + 32.);
    assert!(s.pick_up(&f, tile_id(mid.tile) + 93, at, 0.));
    host.animate_tree(draw(&s)?.tree, m(Preset::Default, "settings_page"))?;
    host.carry(HELD, s.lifted([0.; 2]).ok_or("held")?)?;
    let shade = |px: &[u8]| -> u32 {
        let [x, y] = [mid.x as usize + 40, (mid.y + mid.h) as usize];
        let line = |y: usize| (y * wide + x * 4)..(y * wide + (x + 200) * 4);
        let lines = (y + 1..y + 6).flat_map(|y| rest[line(y)].iter().zip(&px[line(y)]));
        lines.map(|(was, now)| u32::from(was.abs_diff(*now))).sum()
    };
    let held = shade(watch(250, "6-held")?.last().ok_or("no frame")?);
    assert!(held > 1000, "{held}");
    s.let_go([0.; 2]);
    host.animate_tree(draw(&s)?.tree, m(Preset::Default, "settings_page"))?;
    host.land(LANDED, [0.; 2], out)?;
    fade(&host)?;
    s.settled();
    // B91: the pointer lies on another tile now, so the panel is drawn again at once.
    let mut fading = watch(30, "7-fade")?;
    s.hover = Some(tile_id(Tile::Sound) + 93);
    host.animate_tree(draw(&s)?.tree, m(Preset::Default, "settings_page"))?;
    fading.extend(watch(600, "7-fade-hover")?);
    s.hover = None;
    let seen: Vec<_> = fading.iter().map(|px| shade(px)).collect();
    let part = |n: &&u32| (held / 10..held * 9 / 10).contains(n);
    assert!(seen.iter().filter(part).count() >= 3, "{held} {seen:?}");
    assert!(
        seen.windows(2).all(|w| w[1] <= w[0] + held / 20),
        "{seen:?}"
    );
    assert!(seen.last().is_some_and(|n| *n < held / 50), "{seen:?}");
    // A redraw later has nothing of it, and nothing comes back.
    host.animate_tree(draw(&s)?.tree, m(Preset::Default, "settings_page"))?;
    let after = watch(150, "8-after")?;
    assert!(after.iter().all(|px| shade(px) < held / 50));
    // B90: carried two rows up, and Esc there: its words are with it all the way home. (Its
    // place had moved under it, so its own layer was already on another way.)
    let still_there = after.last().map_or(rest, |px| px);
    let [x0, y0] = place.map(|v| v as usize);
    let dark = |px: &[u8], x: usize, y: usize| {
        let p = &px[y * wide + x * 4..][..3];
        p[0].max(p[1]).max(p[2]) < 110
    };
    let ink: Vec<_> = (y0 + 8..y0 + 56)
        .flat_map(|y| (x0 + 8..x0 + 328).map(move |x| (x, y)))
        .filter(|&(x, y)| dark(still_there, x, y))
        .collect();
    let up = 144;
    let words = |px: &[u8]| {
        let at = |dy: usize| ink.iter().filter(|(x, y)| dark(px, *x, y - dy)).count();
        (0..=up).map(at).max().unwrap_or(0) * 100 / ink.len()
    };
    let press = [place[0] + 170., place[1] + 32.];
    let mut f = draw(&s)?;
    assert!(s.pick_up(&f, tile_id(Tile::Sound) + 93, press, 0.));
    let was = s.held.as_ref().and_then(|h| h.at);
    for step in 0..=6 {
        let drag = [0., -(up as f32) * step as f32 / 6.];
        let moved = s.drag_to(&f, drag, [press[0], press[1] + drag[1]], 0.);
        if moved || step == 0 {
            f = draw(&s)?;
            host.animate_tree(f.tree.clone(), m(Preset::Default, "settings_page"))?;
            fx.apply(&host, &f, &s, None, 30, still)?;
        }
        host.carry(HELD, s.lifted(drag).ok_or("held")?)?;
        watch(30, &format!("9-up{step}"))?;
    }
    assert!(s.held.as_ref().and_then(|h| h.at) != was, "the gap moved");
    watch(500, "9-held")?;
    s.put_back([0., -(up as f32)]);
    let f = draw(&s)?;
    host.animate_tree(f.tree.clone(), m(Preset::Default, "settings_page"))?;
    let (layers, from) = s.landing(&f, 0.).ok_or("landing")?;
    assert_eq!(from, [0., -(up as f32)]);
    for id in layers.into_iter().chain([LANDED]) {
        host.land(id, from, m(Preset::Default, "settings_page"))?;
    }
    fade(&host)?;
    s.settled();
    fx.apply(&host, &f, &s, None, 30, still)?;
    let seen: Vec<_> = (watch(900, "9-esc")?.iter()).map(|px| words(px)).collect();
    assert!(seen.len() > 10 && ink.len() > 40, "{}", seen.len());
    assert!(seen.iter().all(|n| *n > 40), "{seen:?}");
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
    // A choice beside others sinks with its word, also with the one on the drop.
    assert_eq!(
        press_targets(41_420, Action::KeepAwake(1)),
        (vec![41_420, 41_421, 41_422, 41_426], 0.96)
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
