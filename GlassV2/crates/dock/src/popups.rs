use super::*;
use glass_core::dock::Fixed;
use glass_sys::click_away;
use glass_sys::desktop::{
    Thumbnail,
    dock::{AppWindow, shell},
};
use glass_ui::{Appear, Curve, Done, Material, MenuFocus, Paint, Tone};
use std::time::Instant;
pub mod lift;
mod look;
pub mod text;
const HOVER: Duration = Duration::from_millis(450);
const HOLD: Duration = Duration::from_millis(400);
const PAGE: usize = 12;
const IDLE: Duration = Duration::from_secs(86400);
const FOOTER: usize = 30;
const MENU: usize = 40;
const BACK: usize = 31;
const ON: usize = 32;
/// The lit page dot, and the first of the others.
const LIT: usize = 50;
const DOT: usize = 51;
/// How the stack leaves for Quick Look and back: gone early, so nothing is left under the picture
/// that crosses it.
const QUICK: Appear = Appear {
    curve: Curve::Out,
    ..Appear::EXIT
};
/// The words over the grid, and the light under the chosen file.
const TITLE: usize = 60;
const LIGHT: usize = 800;
/// The footer row's height under a stack, and the header's over a grid.
const FOOT: u32 = 40;
const HEAD: u32 = 36;
/// The stack's window: the widest card (the grid) by its tallest (header, three rows, footer),
/// so a download that lands while it is open never needs a bigger one. It stands inside the room
/// of a look (`look::BIG`), at the place it would have alone.
const ROOM: [u32; 2] = [400, 370];
/// How large a file's picture is in the grid (a fan's is a little smaller).
const COVER: u32 = 50;
/// So long after the last pop-up has gone, what is kept for the next one goes too.
const REST: Duration = Duration::from_secs(30);
const MENU_ROWS: [&str; 4] = ["Open", "Quick Look", "Show in Folder", "Copy"];
/// A click on the tile whose stack is up (or still loading) only closes it.
fn toggles_off(open: Option<usize>, loading: Option<usize>, id: usize) -> bool {
    open == Some(id) || loading == Some(id)
}
/// How much of the hover wait is already over: all of it when sliding from a preview.
fn waited(was_preview: bool, has_windows: bool) -> Duration {
    if was_preview && has_windows {
        HOVER
    } else {
        Duration::ZERO
    }
}
/// A press outside a panel closes it, unless the pointer is on the tile that owns it (the
/// Dock's own hover, which follows magnification): that click's release closes it.
fn dismisses(pressed: bool, hover: Option<usize>, owner: Option<usize>) -> bool {
    pressed && (owner.is_none() || hover != owner)
}
/// What a stack card says about the whole folder; the files drawn are one page of it.
#[derive(Default)]
struct Head<'a> {
    title: &'a str,
    total: usize,
    page: usize,
    /// The page's pictures are still being read.
    reading: bool,
    /// How many times a picture has grown (`Panel::grow`).
    turn: usize,
}
fn count_text(n: usize) -> String {
    format!("{n} item{}", if n == 1 { "" } else { "s" })
}
/// The pages whose dots show: at most seven, `page` always one of them.
fn dot_window(page: usize, pages: usize) -> std::ops::Range<usize> {
    let max = pages.min(7);
    let first = page.saturating_sub(max / 2).min(pages - max);
    first..first + max
}
#[test]
fn the_dots_slide_with_the_page() {
    assert_eq!((dot_window(0, 1), dot_window(6, 7)), (0..1, 0..7));
    assert_eq!((dot_window(0, 8), dot_window(7, 8)), (0..7, 1..8));
    for page in 0..40 {
        let shown = dot_window(page, 40);
        assert!(shown.contains(&page) && shown.len() == 7 && shown.end <= 40);
    }
    assert_eq!(
        (count_text(1), count_text(34)),
        ("1 item".into(), "34 items".into())
    );
}
fn tile_label(title: Option<String>, app: &str) -> String {
    title.unwrap_or_else(|| app.into())
}
/// The layers of a stack that take the pointer and the keyboard, as it is showing.
fn panel_keys(files: usize, total: usize, menu: bool) -> Vec<usize> {
    if menu {
        return (MENU..MENU + MENU_ROWS.len()).collect();
    }
    let mut keys: Vec<_> = (10..10 + files).collect();
    keys.push(FOOTER);
    if total > PAGE {
        keys.extend([BACK, ON]);
    }
    keys
}
#[test]
fn stack_and_preview_decisions() {
    assert!(toggles_off(Some(8), None, 8) && toggles_off(None, Some(8), 8));
    assert!(!toggles_off(Some(8), None, 16) && !toggles_off(None, None, 8));
    assert_eq!(waited(true, true), HOVER);
    assert_eq!(waited(true, false), Duration::ZERO);
    assert_eq!(waited(false, true), Duration::ZERO);
    assert!(dismisses(true, None, Some(8)) && dismisses(true, Some(16), Some(8)));
    assert!(dismisses(true, None, None) && dismisses(true, Some(8), None));
    assert!(!dismisses(true, Some(8), Some(8)) && !dismisses(false, None, Some(8)));
    assert_eq!(
        tile_label(Some("Notes - Editor".into()), "Editor"),
        "Notes - Editor"
    );
    assert_eq!(tile_label(None, "Editor"), "Editor");
}
const PLATE_RADIUS: f32 = 19.;
thread_local! {
    /// The look of the pop-up being drawn: dark with white words, or light with dark ones.
    static WORN: std::cell::Cell<Tone> = const { std::cell::Cell::new(Tone::Dark) };
}
/// Draw in this look from here on; every pop-up puts its own on before it is drawn again.
pub(super) fn wear(tone: Tone) {
    WORN.set(tone)
}
pub(super) fn pick(dark: u32, light: u32) -> u32 {
    if WORN.get() == Tone::Dark {
        dark
    } else {
        light
    }
}
/// Words and signs.
fn ink() -> u32 {
    pick(0xffffffff, Tone::Light.ink())
}
/// Quieter words (a count, an app's name over its windows); still readable on either look.
fn soft() -> u32 {
    ink() & 0xffffff | 0xc8000000
}
/// Put on the look for what lies behind a pop-up about to open at `rect` (physical).
/// True: it is another one than was drawn, so draw it again before it shows.
fn dress(rect: [i32; 4], scale: f32) -> bool {
    // (a test never reads the screen)
    let tone = if cfg!(test) {
        WORN.get()
    } else {
        glass_ui::tone_at(rect, scale)
    };
    WORN.replace(tone) != tone
}
fn plate_paint(radius: f32, dark: u32) -> Paint {
    Paint::Rect {
        argb: pick(dark, 0xda000000 | LIGHT_PLATE),
        radius,
        border: Some(pick(0x46ffffff, 0x8cffffff)),
    }
}
pub(super) const LIGHT_PLATE: u32 = 0xf4f5f8;
fn plate_material() -> Material {
    Material {
        wash: pick(0xa4222328, 0xa4000000 | LIGHT_PLATE),
        squircle: true,
        active: true,
        frosted: true,
    }
}
pub(super) fn plate(w: u32, h: u32) -> Result<Node> {
    Ok(Node::leaf(w, h, plate_paint(PLATE_RADIUS, 0xda25282c))?
        .continuous(true)
        .keyed(1)
        .material(plate_material())
        .colour_fill())
}
fn fan_anchor(mut target: [i32; 4], edge: Edge, fan: bool) -> [i32; 4] {
    if fan && edge == Edge::Bottom {
        target[0] -= (121 * preview::display().percent / 100) as i32;
    }
    target
}
/// What `popup_origin` leaves between its target and the pop-up, in physical pixels.
const HANG: i32 = 24;
fn popup_origin([w, h]: [i32; 2], target: [i32; 4], edge: Edge) -> [i32; 2] {
    let d = preview::display();
    let [x, y, a, b] = target;
    let (x, y) = match edge {
        Edge::Bottom => (x + (a - w) / 2, y - h - HANG),
        Edge::Left => (x + a + HANG, y + (b - h) / 2),
        Edge::Right => (x - w - HANG, y + (b - h) / 2),
    };
    let gap = if preview::in_shell() { 8 } else { 120 };
    let bottom = preview::screen_height() as i32 - (gap * d.percent / 100) as i32;
    [
        x.clamp(0, (d.pixels - w).max(0)),
        y.clamp(0, (bottom - h).max(0)),
    ]
}
/// Both menus get their glass here and only here, and the thread's own surface comes back.
#[test]
fn both_dock_menus_stand_on_the_menus_glass() -> Result<()> {
    use glass_sys::tint::{Surface, draw_as, drawing};
    let ui = Ui::new_proof()?;
    // (whatever the thread draws next to them)
    let before = draw_as(Some(Surface::Dock));
    let shown = [true; 6];
    let icon = || menu::card(&ui, &menu::rows(None, &[], shown), None);
    let own = || switches(&ui, shown);
    let cards: [&dyn Fn() -> Result<Node>; 2] = [&icon, &own];
    for card in cards {
        let (host, _) = menu_host(&ui, [800, 900, 96, 96], Edge::Bottom, || {
            assert_eq!(
                drawing(),
                Some(Surface::Menus),
                "one piece of glass: the picture behind, blurred and bent at the rim"
            );
            card()
        })?;
        assert!(!host.visible());
        assert_eq!(drawing(), Some(Surface::Dock));
    }
    draw_as(before);
    let source = include_str!("popups.rs");
    let through = concat!("let (host, at) = menu_", "host(ui, target, edge");
    assert_eq!(source.matches(through).count(), 2);
    Ok(())
}
/// While another card goes the menu is already committed, and `show_menu` shows that frame first:
/// it must be clear, not the whole card.
#[test]
fn a_waiting_menu_is_clear_until_it_rises() -> Result<()> {
    let ui = Ui::new_proof()?;
    let mut motion = Motion::resolve(Preset::Default, "layout", |_| None, true, false, false);
    motion.instant = true;
    let icon = || menu::card(&ui, &menu::rows(None, &[], [true; 6]), None);
    let own = || switches(&ui, [true; 6]);
    let cards: [(usize, &dyn Fn() -> Result<Node>); 2] = [(2, &icon), (1, &own)];
    for (key, card) in cards {
        let (host, _) = menu_host(&ui, [800, 900, 96, 96], Edge::Bottom, card)?;
        assert_eq!(root(&host), key, "the layer `rise` brings in");
        assert_eq!(host.layer(key)?.Opacity()?, 0.);
        host.transition(key, opening(Edge::Bottom, 0.92, 180., 0.), false, motion)?;
        assert_eq!(host.layer(key)?.Opacity()?, 1.);
    }
    let source = include_str!("popups.rs");
    let rise = source.split(concat!("fn ", "rise(")).nth(1).ok_or("rise")?;
    let rise = rise.split("\n    }\n").next().ok_or("rise")?;
    let steps: Vec<_> = (rise.match_indices(".transition(").map(|m| (m.0, 't')))
        .chain(rise.match_indices(".show_menu(").map(|m| (m.0, 's')))
        .collect::<std::collections::BTreeMap<_, _>>()
        .into_values()
        .collect();
    assert_eq!(steps, ['t', 's', 't', 's']);
    Ok(())
}
/// A menu's window at its place, still hidden: `Popups::rise` shows it, in the look for what lies
/// behind it by then. The card is clear until its entrance (`transition`) runs, for a window shows
/// the last committed frame first: run one before showing it.
fn menu_host<'a>(
    ui: &'a Ui,
    target: [i32; 4],
    edge: Edge,
    card: impl Fn() -> Result<Node>,
) -> Result<(Host<'a>, [i32; 4])> {
    let was = glass_sys::tint::draw_as(Some(glass_sys::tint::Surface::Menus));
    let host = (|| {
        let mut host = ui.host(Kind::Popup, &card()?, 0, false)?;
        let at = place(&mut host, target, edge)?;
        host.seed(root(&host), 1., 0.)?;
        Ok((host, at))
    })();
    glass_sys::tint::draw_as(was);
    host
}
/// Where the window went, in physical pixels.
fn place(host: &mut Host, target: [i32; 4], edge: Edge) -> Result<[i32; 4]> {
    let [w, h] = host.window_extent()?;
    let [x, y] = popup_origin([w, h], target, edge);
    host.place([x, y], 0., 0)?;
    Ok([x, y, w, h])
}
/// A popover opens from the dock: rises a few DIP toward its anchor while it scales up.
/// `delay`: until a card in its place has gone.
fn opening(edge: Edge, scale: f32, ms: f32, delay: f32) -> Appear {
    let d = 8.;
    Appear {
        ms,
        delay,
        offset: match edge {
            Edge::Bottom => [0., d],
            Edge::Left => [-d, 0.],
            Edge::Right => [d, 0.],
        },
        scale,
        curve: Curve::Out,
    }
}
/// A stack card's root layer; the empty "No items" card is just its plate.
fn root(host: &Host) -> usize {
    if host.layer(2).is_ok() { 2 } else { 1 }
}
/// Between the plate and a card (a menu, a stack, a window preview), and a name, in DIP.
const CARD_GAP: f32 = 18.;
const NAME_GAP: f32 = 6.;
/// Where tile `id`'s pop-up hangs (for `popup_origin`): over the middle of its resting place,
/// `gap` DIP clear of the plate as it stands once magnified. One rule for every pop-up, so none
/// lies on the Dock or on the icon that grew under the pointer.
fn stand(s: &Scene, id: usize, edge: Edge, gap: f32) -> Option<[i32; 4]> {
    let mut t = *s.targets.get(&id)?;
    // From the middle of the tile, which is the middle of the resting plate.
    let out = (s.size + 18.) / 2. + s.grow * s.size + gap;
    let px = (out * s.host.scale()).round() as i32 - HANG;
    match edge {
        Edge::Bottom => t[1] -= px - t[3] / 2,
        Edge::Left => t[0] += px - t[2] / 2,
        Edge::Right => t[0] -= px - t[2] / 2,
    }
    Some(t)
}
/// In the gap beside an icon the name, the click and the right-click go by the same strip.
#[test]
fn a_divider_answers_as_itself_to_everything() -> Result<()> {
    let ui: &'static Ui = Box::leak(Box::new(Ui::new_proof()?));
    let fixed = |f| glass_core::dock::Item {
        key: Key::Fixed(f),
        pinned: true,
        windows: vec![],
    };
    let items: Vec<_> = glass_core::dock::FIXED.into_iter().map(fixed).collect();
    let mut motion = Motion::resolve(Preset::Default, "layout", |_| None, true, false, false);
    motion.instant = true;
    for edge in [Edge::Bottom, Edge::Left, Edge::Right] {
        let slots = Cache::default().slots(items.clone(), &HashMap::new());
        let style = (48, Material::default(), 0x182233);
        let mut s = Scene::present(ui, None, slots, style, edge, motion, true)?;
        let axis = usize::from(edge != Edge::Bottom);
        let i = (s.slots.iter())
            .position(|v| v.item.key == Key::Fixed(Fixed::Downloads))
            .ok_or("Downloads")?;
        let (tile, before) = (s.keys[i], s.keys[i - 1]);
        // At rest and with the icons spread: the strip rides along.
        for sweep in [None, Some(s.centers[i])] {
            s.fx.sweep = sweep;
            s.tick(motion, true, edge)?;
            let line = s.areas[i].1;
            let at = |off: i32| {
                let mut p = [line[0] + line[2] / 2, line[1] + line[3] / 2];
                p[axis] = (line[axis] as i32 + off) as u32;
                let on = |r: &[u32; 4]| (0..2).all(|k| (r[k]..r[k] + r[k + 2]).contains(&p[k]));
                s.spots().into_iter().find(|(_, r)| on(r)).map(|v| v.0)
            };
            assert_eq!(at(-6), Some(before));
            assert_eq!([at(-5), at(0), at(4)], [Some(draw::SPLIT + tile); 3]);
            assert_eq!(at(5), Some(tile));
        }
        assert!(s.hits.contains(&(draw::SPLIT + tile)) && s.hits.starts_with(&s.keys));
        // Hovered: the name of the icon beside it goes, none comes.
        let mut pop = Popups {
            timer: Some((before, Instant::now())),
            ..Default::default()
        };
        let event = Some((0, Event::Hover(Some(draw::SPLIT + tile))));
        pop.event(ui, &mut s, event, edge, false, motion)?;
        assert!(pop.timer.is_none() && pop.tip.is_none());
    }
    Ok(())
}
#[test]
fn every_pop_up_stands_clear_of_the_magnified_dock() -> Result<()> {
    let ui = Ui::new_proof()?;
    let item = |i| glass_core::dock::Item {
        key: Key::App(glass_sys::desktop::dock::Identity::Exe(format!(
            r"c:\test\{i}.exe"
        ))),
        pinned: true,
        windows: vec![],
    };
    let motion = Motion::resolve(Preset::Default, "layout", |_| None, true, false, false);
    // Straight to its full size.
    let mut motion = super::Motions::from(motion);
    motion.magnify.instant = true;
    // The last one is crowded: its tiles are smaller than asked for.
    for (size, count) in [(36, 5), (48, 5), (72, 5), (72, 40)] {
        for edge in [Edge::Bottom, Edge::Left, Edge::Right] {
            let slots = Cache::default().slots((0..count).map(item).collect(), &HashMap::new());
            let style = (size, Material::default(), 0x182233);
            let mut s = Scene::present(&ui, None, slots, style, edge, motion, true)?;
            s.fx.sweep = Some(s.centers[2]);
            s.tick(motion, true, edge)?;
            assert!(s.fx.magnified());
            let id = s.keys[2];
            let [x, y, w, h] = s.areas[2].1.map(|v| (v as f32 * s.host.scale()) as i32);
            let (x, y) = (x + s.origin[0], y + s.origin[1]);
            for gap in [CARD_GAP, NAME_GAP] {
                let card = [200, 100];
                let at = popup_origin(card, stand(&s, id, edge, gap).ok_or("tile")?, edge);
                let clear = match edge {
                    Edge::Bottom => y - (at[1] + card[1]),
                    Edge::Left => at[0] - (x + w),
                    Edge::Right => x - (at[0] + card[0]),
                } as f32
                    / s.host.scale();
                assert!((clear - gap).abs() <= 1.5, "{size} {count}: {clear}");
                assert!(h > 0);
            }
        }
    }
    Ok(())
}
const TIP_WIDTH: u32 = 304;
// One transparent strip, with a bounded page of pre-rasterized labels.
// The visible layer's offset and visibility are the only changes on a sweep.
// As on the Dock, the holder has the resting place and its glide, the pill what the wave adds.
const TIP_PAGE: usize = 20;
const TIP_HOLD: usize = 2 + 2 * TIP_PAGE;
struct TipStrip {
    edge: Edge,
    span: u32,
    names: Vec<String>,
    /// Each name's own pill, and the middle of its icon at rest.
    pills: Vec<Node>,
    centers: Vec<u32>,
    active: Option<usize>,
    /// The look its names were drawn in.
    tone: Tone,
}
impl TipStrip {
    fn build<'s>(
        ui: &Ui,
        edge: Edge,
        span: u32,
        names: impl Iterator<Item = (&'s str, u32)>,
    ) -> Result<(Self, Node)> {
        let (mut pills, mut centers) = (Vec::new(), Vec::new());
        let mut labels = Vec::new();
        for (i, (name, center)) in names.take(TIP_PAGE).enumerate() {
            let label = ui.label(name, 13., 500, 280, false, ink())?;
            let (w, h) = label.size();
            let pill = Node::leaf(
                w + 24,
                h + 12,
                plate_paint((h + 12) as f32 / 2., 0xe02a2c31),
            )?
            .continuous(true)
            .keyed(2 + i)
            .material(plate_material())
            .colour_fill()
            .with_children(vec![(12, 6, label.keyed(2 + TIP_PAGE + i))])?;
            pills.push(pill);
            centers.push(center);
            labels.push(name.to_owned());
        }
        let strip = Self {
            edge,
            span,
            names: labels,
            pills,
            centers,
            active: None,
            tone: WORN.get(),
        };
        let tree = strip.tree()?;
        Ok((strip, tree))
    }
    /// Every pill at its own icon: glass shows what lies behind its place in the tree, so a pill
    /// left at the start of the strip and only moved by its layer wore the screen's corner.
    fn tree(&self) -> Result<Node> {
        let height = self.pills.iter().map(|p| p.size().1).max().unwrap_or(0);
        let (w, h) = if self.edge == Edge::Bottom {
            (self.span, height)
        } else {
            (TIP_WIDTH, self.span)
        };
        let children = (self.pills.iter().zip(&self.centers).enumerate())
            .map(|(i, (pill, center))| {
                let (w, h) = pill.size();
                let (x, y) = self.at((w, h), *center);
                let holder = Node::leaf(w, h, Paint::Empty)?
                    .transparent()
                    .keyed(TIP_HOLD + i)
                    .with_children(vec![(0, 0, pill.clone())])?;
                Ok((x, y, holder))
            })
            .collect::<Result<_>>()?;
        Ok(Node::leaf(w, h, Paint::Empty)?
            .transparent()
            .keyed(1)
            .with_children(children)?)
    }
    /// Where a pill of this size lies in the strip, its middle at `center` along the Dock.
    fn at(&self, (w, h): (u32, u32), center: u32) -> (u32, u32) {
        let align = |extent| {
            center
                .saturating_sub(extent / 2)
                .min(self.span.saturating_sub(extent))
        };
        match self.edge {
            Edge::Bottom => (align(w), 0),
            Edge::Left => (0, align(h)),
            Edge::Right => (TIP_WIDTH.saturating_sub(w), align(h)),
        }
    }
    /// The icons' resting places moved along the Dock since the strip was drawn.
    fn moved(&mut self, s: &Scene) -> bool {
        let mut moved = false;
        for (name, center) in self.names.iter().zip(&mut self.centers) {
            if let Some(i) = s.slots.iter().position(|a| a.name == *name) {
                let now = s.middle(i);
                moved |= std::mem::replace(center, now) != now;
            }
        }
        moved
    }
    fn page(ui: &Ui, s: &Scene, edge: Edge, span: u32, index: usize) -> Result<(Self, Node)> {
        let start = index
            .saturating_sub(TIP_PAGE / 2)
            .min(s.slots.len().saturating_sub(TIP_PAGE));
        Self::build(
            ui,
            edge,
            span,
            (s.slots.iter().enumerate().skip(start)).map(|(i, a)| (a.name.as_str(), s.middle(i))),
        )
    }
    fn lookup(&self, edge: Edge, span: u32, name: &str) -> Option<usize> {
        if self.edge != edge || self.span != span {
            return None;
        }
        self.names.iter().position(|n| n == name)
    }
    /// Shows name `index` with its middle at `center`: DIPs along the screen, not rounded.
    fn select(&mut self, host: &Host, index: usize, center: f32) -> Result<()> {
        let layer = host.layer(2 + index)?;
        let size = layer.Size()?;
        let (scale, rest) = (host.scale(), self.rest(host, index)?);
        // Whole pixels keep the words crisp; both ends stay on the screen.
        let along = |extent: f32| {
            let end = (self.span as f32 * scale - extent).max(0.);
            (center * scale - extent / 2.).round().clamp(0., end)
        };
        let [x, y] = match self.edge {
            Edge::Bottom => [along(size.X) - rest[0], 0.],
            _ => [0., along(size.Y) - rest[1]],
        };
        let mut p = layer.Offset()?;
        if self.active == Some(index) && (p.X, p.Y) == (x, y) {
            return Ok(());
        }
        (p.X, p.Y) = (x, y);
        layer.SetOffset(p)?;
        if let Some(old) = self.active {
            if old != index {
                host.layer(2 + old)?.SetIsVisible(false)?;
            }
        } else {
            for other in 0..self.names.len() {
                if other != index {
                    host.layer(2 + other)?.SetIsVisible(false)?;
                }
            }
        }
        layer.SetIsVisible(true)?;
        self.active = Some(index);
        self.pivot(host)
    }
    /// Where the holder of name `index` lies in the strip (or glides to), in physical pixels.
    fn rest(&self, host: &Host, index: usize) -> Result<[f32; 2]> {
        let pill = self.pills.get(index).ok_or("no name")?;
        let (x, y) = self.at(pill.size(), self.centers[index]);
        Ok([x, y].map(|v| (v as f32 * host.scale()).round()))
    }
    /// Name `index` as it shows in the strip, [x, y, w, h] in physical pixels.
    fn shown(&self, host: &Host, index: usize) -> Result<[f32; 4]> {
        let layer = host.layer(2 + index)?;
        let ([x, y], at, size) = (self.rest(host, index)?, layer.Offset()?, layer.Size()?);
        Ok([x + at.X, y + at.Y, size.X, size.Y])
    }
    /// The visible pill of a strip whose window is at `origin`, in physical pixels.
    fn pill_at(&self, host: &Host, origin: [i32; 2]) -> Result<[i32; 4]> {
        let [x, y, w, h] =
            (self.shown(host, self.active.ok_or("no name")?)?).map(|v| v.round() as i32);
        Ok([origin[0] + x, origin[1] + y, w, h])
    }
    // Opening and closing still scale about the visible pill, never the strip.
    fn pivot(&self, host: &Host) -> Result<()> {
        if let Some(index) = self.active {
            let [x, y, w, h] = self.shown(host, index)?;
            let strip = host.layer(1)?;
            let mut p = strip.CenterPoint()?;
            (p.X, p.Y) = (x + w / 2., y + h / 2.);
            strip.SetCenterPoint(p)?;
        }
        Ok(())
    }
}

fn tip_span(edge: Edge, scale: f32) -> u32 {
    let pixels = if edge == Edge::Bottom {
        preview::display().pixels
    } else {
        preview::screen_height() as i32
    };
    ((pixels as f32 / scale).floor() as u32).clamp(TIP_WIDTH, 8192)
}
/// Names with their icons 60 DIP apart, the first at 400.
#[cfg(test)]
fn named(names: &[String]) -> impl Iterator<Item = (&str, u32)> + Clone {
    (names.iter().enumerate()).map(|(i, n)| (n.as_str(), 400 + 60 * i as u32))
}
/// The glass of a name is read where the tree puts its pill: that is where it shows.
#[test]
fn a_name_lies_in_the_tree_where_it_shows() -> Result<()> {
    let ui = Ui::new_proof()?;
    let names = ["Apps", "Mission Control", "Games"].map(String::from);
    for edge in [Edge::Bottom, Edge::Left, Edge::Right] {
        let (mut strip, tree) = TipStrip::build(&ui, edge, 1440, named(&names))?;
        let host = ui.host(Kind::Overlay, &tree, 200, false)?;
        for (i, (_, center)) in named(&names).enumerate() {
            let [x, y, w, h] = tree.rect_of(2 + i).ok_or("pill")?;
            let along = if edge == Edge::Bottom {
                x + w / 2
            } else {
                y + h / 2
            };
            assert!(along.abs_diff(center) <= 1, "{along} for {center}");
            // Its words start past the bent rim, and its ends are half circles.
            let words = tree.rect_of(2 + TIP_PAGE + i).ok_or("words")?;
            assert!(words[0] - x == 12 && h < 34, "{h}");
            strip.select(&host, i, center as f32)?;
            let at = strip.shown(&host, i)?;
            let px = |v: u32| (v as f32 * host.scale()).round();
            // (an odd width has its middle half a DIP further)
            assert!((at[0] - px(x)).abs() <= 1. && (at[1] - px(y)).abs() <= 1.);
            let holder = host.layer(TIP_HOLD + i)?.Offset()?;
            assert_eq!([holder.X, holder.Y], strip.rest(&host, i)?);
        }
    }
    Ok(())
}
/// The name stays over the middle of its icon in every frame: while the wave moves it, while an
/// app joins the Dock, and while the name fades out.
#[test]
fn a_name_follows_its_icon_in_every_frame() -> Result<()> {
    let ui: &'static Ui = Box::leak(Box::new(Ui::new_proof()?));
    let item = |i| glass_core::dock::Item {
        key: Key::App(glass_sys::desktop::dock::Identity::Exe(format!(
            r"c:\test\{i}.exe"
        ))),
        pinned: true,
        windows: vec![],
    };
    let motion = Motion::resolve(Preset::Default, "layout", |_| None, true, false, false);
    let style = (48, Material::default(), 0x182233);
    for edge in [Edge::Bottom, Edge::Left, Edge::Right] {
        let slots = Cache::default().slots((0..9).map(item).collect(), &HashMap::new());
        let mut s = Scene::present(ui, None, slots.clone(), style, edge, motion, true)?;
        let axis = usize::from(edge != Edge::Bottom);
        let (scale, id) = (s.host.scale(), s.keys[7]);
        let (mut strip, card) = TipStrip::page(ui, &s, edge, tip_span(edge, scale), 7)?;
        let host = ui.host(Kind::Overlay, &card, 200, false)?;
        strip.select(&host, 7, s.center(id).ok_or("icon")?)?;
        let mut pop = Popups {
            tip: Some((id, host)),
            named: id,
            strip: Some(strip),
            ..Default::default()
        };
        // Pixels from the middle of the name to the middle of its icon, and the icon's own.
        let frames = |pop: &mut Popups,
                      s: &mut Scene,
                      n,
                      first: Option<(usize, Event)>|
         -> Result<Vec<f32>> {
            let mut seen = vec![];
            let mut event = first;
            for _ in 0..n {
                s.tick(motion, true, edge)?;
                pop.event(ui, s, event.take(), edge, false, motion)?;
                let host = (pop.tip.as_ref().map(|t| &t.1))
                    .or(pop.spare_tip.as_ref().map(|t| &t.0))
                    .ok_or("name")?;
                let strip = pop.strip.as_ref().ok_or("strip")?;
                let i = strip.active.ok_or("active")?;
                let shown = strip.shown(host, i)?;
                let area = s.areas.iter().find(|a| a.0 == id).ok_or("tile")?.1;
                let icon = s.origin[axis] as f32
                    + (area[axis] as f32 + area[axis + 2] as f32 / 2.) * scale;
                let off = shown[axis] + shown[axis + 2] / 2. - icon;
                // (the tile's area is in whole DIPs)
                assert!(
                    off.abs() <= 1.5 * scale,
                    "axis {axis}: {off} px beside its icon"
                );
                seen.push(icon);
                std::thread::sleep(Duration::from_millis(8));
            }
            Ok(seen)
        };
        // As in the recording: the pointer comes in on the far side of the icon and goes on.
        let rest = s.centers[7];
        s.fx.sweep = Some(rest - 0.4 * s.pitch);
        let mut seen = frames(&mut pop, &mut s, 12, None)?;
        s.fx.sweep = Some(rest + 0.4 * s.pitch);
        seen.extend(frames(&mut pop, &mut s, 25, None)?);
        let (lo, hi) = (seen.iter()).fold((f32::MAX, f32::MIN), |(l, h), v| (l.min(*v), h.max(*v)));
        assert!(hi - lo > 12. * scale / 2., "the icon moved: {lo} {hi}");
        // An app joins: every icon has another resting place.
        let more = Cache::default().slots((0..10).map(item).collect(), &HashMap::new());
        let mut next = slots;
        next.extend(more.into_iter().skip(9).map(|a| Slot { id: 99_000, ..a }));
        let mut s = Scene::present(ui, Some(s), next, style, edge, motion, true)?;
        frames(&mut pop, &mut s, 12, None)?;
        // The pointer leaves: the wave falls while the name fades.
        s.fx.sweep = None;
        let out = Some((0, Event::Hover(None)));
        frames(&mut pop, &mut s, 10, out)?;
        assert!(pop.tip.is_none() && pop.spare_tip.is_some());
    }
    Ok(())
}
#[test]
fn swapping_names_keeps_one_tooltip_surface() -> Result<()> {
    let ui = Ui::new_proof()?;
    use glass_core::dock::Fixed::*;
    let names = [Apps, Mission, Games, Downloads, Control, Trash].map(|k| title(&Key::Fixed(k)));
    let (mut strip, card) = TipStrip::build(&ui, Edge::Bottom, 1440, named(&names))?;
    let mut host = ui.host(Kind::Overlay, &card, 200, false)?;
    let extent = host.window_extent()?;
    strip.select(&host, 0, 720.)?;
    let counts = ui.counters();
    let mut times = Vec::with_capacity(100);
    for i in 1..=100 {
        let expected = i % names.len();
        let at = Instant::now();
        let j = strip
            .lookup(Edge::Bottom, 1440, &names[expected])
            .ok_or("missing tip")?;
        strip.select(&host, j, ((i * 103) % 1440) as f32)?;
        times.push(at.elapsed());
        assert_eq!(host.window_extent()?, extent);
        assert_eq!(ui.counters(), counts, "tooltip crossing rerasterized");
        for k in 0..names.len() {
            assert_eq!(host.layer(2 + k)?.IsVisible()?, k == expected);
        }
        let [x, _, w, _] = strip.shown(&host, j)?;
        assert!(x >= 0. && x + w <= 2880.);
    }
    times.sort_unstable();
    println!(
        "hidden tooltip 100 swaps us p50={} p95={} p99={} max={} late={}",
        times[49].as_micros(),
        times[94].as_micros(),
        times[98].as_micros(),
        times[99].as_micros(),
        times.iter().filter(|t| t.as_micros() > 8370).count()
    );
    assert!(strip.lookup(Edge::Left, 1440, &names[0]).is_none());
    assert!(strip.lookup(Edge::Bottom, 1400, &names[0]).is_none());
    assert!(strip.lookup(Edge::Bottom, 1440, "Renamed").is_none());

    if let Some(dir) = std::env::var_os("GLASS_TIP_PROOF") {
        let mut observer = glass_ui::diagnostics::Observer::proof(&host)?;
        let path = std::path::PathBuf::from(dir).join("tip-200.png");
        let mut saved = false;
        for _ in 0..60 {
            Input::pump(&mut [])?;
            glass_ui::flush_frame()?;
            if observer.save_fixture(&path)? {
                saved = true;
                break;
            }
        }
        assert!(saved);
    }
    // Side docks use the screen height. The pill hugs the dock and stays
    // inside both ends of the screen even for the last slot on a long dock.
    for edge in [Edge::Left, Edge::Right] {
        let (mut side, tree) =
            TipStrip::build(&ui, edge, 900, named(&names).cycle().take(TIP_PAGE + 1))?;
        assert_eq!(side.names.len(), TIP_PAGE);
        let h = ui.host(Kind::Overlay, &tree, 200, false)?;
        for (index, center) in [(0, 0.), (TIP_PAGE - 1, 900.)] {
            side.select(&h, index, center)?;
            let [x, y, w, tall] = side.shown(&h, index)?;
            assert_eq!(x, if edge == Edge::Right { 608. - w } else { 0. });
            assert_eq!(y, if center == 0. { 0. } else { 1800. - tall });
        }
    }
    // A normal exit can be interrupted; an instant exit parks immediately.
    // In both cases the same hidden overlay remains available for the next hover.
    let window = host.hwnd();
    let mut pop = Popups {
        strip: Some(strip),
        ..Default::default()
    };
    let mut motion = Motion::resolve(Preset::Default, "layout", |_| None, true, false, false);
    for instant in [false, true] {
        motion.instant = instant;
        pop.tip = Some((42, host));
        pop.close_tip(motion);
        let (saved, done) = pop.spare_tip.take().ok_or("lost tooltip")?;
        assert_eq!(saved.hwnd(), window);
        assert_eq!(done.is_none(), instant);
        host = saved;
    }
    Ok(())
}
/// Going from one icon to the next, or to its menu, never lays two cards on each other.
#[test]
fn a_card_waits_for_the_one_it_replaces() {
    let mut pop = Popups::default();
    assert!(pop.hold().is_zero(), "nothing to wait for");
    let mut motion = Motion::resolve(Preset::Default, "layout", |_| None, true, false, false);
    pop.leaves(motion);
    let hold = pop.hold();
    assert!(hold > Duration::from_millis(60) && hold <= Duration::from_millis(121));
    // The speed setting shortens the exit and the wait alike.
    let delay = delay_ms(hold, motion);
    let next = opening(Edge::Bottom, 0.94, 160., delay);
    assert!((next.delay / motion.speed - hold.as_secs_f32() * 1000.).abs() < 0.1);
    assert_eq!(next.ms, 160., "its own entrance is as long as ever");
    motion.instant = true;
    pop.leaves(motion);
    assert!(pop.hold().is_zero());
}
const PREVIOUS: usize = 2;
const NEXT: usize = 3;
#[derive(Clone, Copy, PartialEq, Eq, Default)]
struct PreviewPage {
    index: usize,
    pages: usize,
}
impl PreviewPage {
    fn window(total: usize, limit: usize, index: usize) -> (Self, usize) {
        let pages = total.div_ceil(limit);
        let index = index.min(pages.saturating_sub(1));
        // Overlap the last page to keep the strip and buttons under the pointer.
        let offset = (index * limit).min(total.saturating_sub(limit));
        (Self { index, pages }, offset)
    }
    fn step(self, forward: bool) -> usize {
        if forward {
            (self.index + 1).min(self.pages.saturating_sub(1))
        } else {
            self.index.saturating_sub(1)
        }
    }
}
struct Preview<'a> {
    page: PreviewPage,
    handles: mpsc::Receiver<Vec<Thumbnail>>,
    thumbs: Vec<Thumbnail>,
    host: Host<'a>,
    sources: Vec<AppWindow>,
    input: Input,
    keys: Vec<usize>,
    hot: Option<usize>,
    leave: Option<Instant>,
    /// Runs until the compositor has started the plate's fade; the pictures wait for it.
    card: Option<Done>,
    /// When the pictures' own fade began, and how far it is (0..=1).
    opened: Instant,
    visible: f32,
    scales: [f32; 5],
    last: Option<Instant>,
}
/// How long the plate's open/close fade runs, so the DWM thumbnails can follow it.
fn fade_ms(ms: f32, motion: Motion) -> f32 {
    if motion.instant {
        0.
    } else {
        (if motion.fade { 150. } else { ms }) / motion.speed
    }
}
/// A wait of `hold` as an `Appear::delay`, which the speed setting shortens again.
fn delay_ms(hold: Duration, motion: Motion) -> f32 {
    hold.as_secs_f32() * 1000. * motion.speed
}
/// Done once the compositor has begun an entrance that waits `delay`, set in this same commit:
/// our own clock runs ahead of a new window's first frame. `key` is fully drawn and stays so.
fn starts(host: &mut Host, key: usize, delay: f32, motion: Motion) -> Result<Done> {
    // (reduced motion fades at once, without the wait)
    let ms = if motion.fade { 0. } else { delay };
    let motion = Motion {
        fade: false,
        ..motion
    };
    Ok(host.batched(|h| h.ease(key, "Opacity", 1., ms, Curve::Linear, motion))?)
}
/// DWM thumbnails can't join a compositor fade: step their opacity once per frame.
fn fade(thumbs: &[Thumbnail], visible: f32) {
    for t in thumbs {
        let _ = t.set_opacity((visible.clamp(0., 1.) * 255.).round() as u8);
    }
}
const TILE: usize = 10;
const CLOSE: usize = 20;
/// Over each close button: the same one under the pointer, red with a white cross.
const HOT: usize = 30;
/// Around the preview's tiles, on every side.
const PAD: u32 = 12;
/// Where the window pictures begin, under the row of the label and the close button.
const PICTURE: u32 = PAD + 34;
fn cross_rest() -> u32 {
    pick(0x24ffffff, 0x2418203a)
}
const CROSS_HOT: u32 = 0xffce3045;
/// The red ones of a fresh `preview_card` are out of sight until the pointer comes.
fn rest_crosses(host: &Host, tiles: usize) -> Result<()> {
    for i in 0..tiles {
        host.seed(HOT + i, 1., 0.)?;
    }
    Ok(())
}
/// The red one of the close button `id` comes or goes.
fn heat_cross(host: &Host, id: usize, hot: bool, motion: Motion) -> Result<()> {
    let (to, ms) = if hot { (1., 100.) } else { (0., 180.) };
    Ok(host.ease(id - CLOSE + HOT, "Opacity", to, ms, Curve::Out, motion)?)
}
const BRIDGE: Duration = Duration::from_millis(320);

fn preview_action(key: usize, count: usize) -> Option<(usize, glass_sys::desktop::dock::Command)> {
    use glass_sys::desktop::dock::Command;
    let (i, command) = if key >= CLOSE {
        (key - CLOSE, Command::Close)
    } else {
        (key.checked_sub(TILE)?, Command::Restore)
    };
    (i < count).then_some((i, command))
}

#[test]
fn all_windows_reachable_and_close_tracks_the_displayed_page() {
    for limit in 1..=5 {
        for total in 1..=23 {
            let mut reached = vec![false; total];
            let mut index = 0;
            loop {
                let (page, offset) = PreviewPage::window(total, limit, index);
                reached[offset..(offset + limit).min(total)].fill(true);
                if page.step(true) == index {
                    break;
                }
                index = page.step(true);
            }
            assert!(reached.into_iter().all(|item| item));
        }
    }
    let mut windows = [1, 2, 3, 4, 5, 6];
    let (page, start) = PreviewPage::window(6, 5, 1);
    let snapshot = windows[start..].to_vec();
    windows.reverse();
    let (index, _) = preview_action(CLOSE + 4, snapshot.len()).expect("close");
    assert_eq!(snapshot[index], 6);
    assert_ne!(windows[start + index], snapshot[index]);
    assert_eq!(page.step(false), 0);
    assert_eq!(PreviewPage::window(5, 5, page.index).1, 0);
}
#[test]
fn preview_actions_target_exact_sibling_and_ignore_padding() {
    use glass_sys::desktop::dock::Command;
    for n in 1..=5 {
        for i in 0..n {
            assert!(preview_action(TILE + i, n) == Some((i, Command::Restore)));
            assert!(preview_action(CLOSE + i, n) == Some((i, Command::Close)));
        }
        assert!(preview_action(1, n).is_none());
        assert!(preview_action(CLOSE + n, n).is_none());
        assert!(preview_action(TILE + n, n).is_none());
    }
}

fn preview_card(
    ui: &Ui,
    apps: &[AppWindow],
    name: &str,
    page: PreviewPage,
) -> Result<(Node, Vec<usize>)> {
    let n = apps.len() as u32;
    // DWM pictures are a separate plane. Keep the buttons above their bounds.
    let mut parts = vec![];
    let mut keys = vec![1];
    // shortcut: titles are read as the card is built; a tab change while it is open shows on
    // the next open.
    for (i, app) in apps.iter().enumerate() {
        let text = tile_label(app.title(), name);
        let disc = |argb, ink, over: Option<Node>| -> Result<Node> {
            let cross = ui.symbol('\u{e711}', 12., ink)?;
            let (w, h) = cross.size();
            let paint = Paint::Rect {
                argb,
                radius: 14.,
                border: None,
            };
            let at = |v: u32| 28u32.saturating_sub(v) / 2;
            let mut parts = vec![(at(w), at(h), cross)];
            parts.extend(over.map(|n| (0, 0, n)));
            Ok(Node::leaf(28, 28, paint)?.with_children(parts)?)
        };
        let hot = disc(CROSS_HOT, 0xffffffff, None)?.keyed(HOT + i);
        let close = disc(cross_rest(), ink(), Some(hot))?
            .keyed(CLOSE + i)
            .accessible(
                &format!("Close {name} window {}", i + 1),
                glass_ui::Role::Button,
            );
        let color = if app.minimized { soft() } else { ink() };
        let label = ui.label(&text, 13., 600, 151, false, color)?;
        let y = 28u32.saturating_sub(label.size().1) / 2;
        let tile = Node::leaf(192, 142, Paint::Empty)?
            .keyed(TILE + i)
            .accessible(&text, glass_ui::Role::Button)
            .with_children(vec![(4, y, label), (164, 0, close)])?;
        parts.push((PAD + 202 * i as u32, PAD, tile));
        keys.extend([TILE + i, CLOSE + i]);
    }
    let width = 2 * PAD + 202 * n - 10;
    let height = if page.pages > 1 {
        let mid = width / 2;
        let caption = ui.label(
            &format!("{} / {}", page.index + 1, page.pages),
            12.,
            500,
            100,
            false,
            ink(),
        )?;
        parts.push((mid - caption.size().0 / 2, 163, caption));
        for (key, x, icon, name) in [
            (PREVIOUS, mid - 96, '\u{e76b}', "Previous windows"),
            (NEXT, mid + 60, '\u{e76c}', "Next windows"),
        ] {
            let enabled = page.step(key == NEXT) != page.index;
            let arrow = ui.symbol(
                icon,
                12.,
                if enabled {
                    ink()
                } else {
                    ink() & 0xffffff | 0xa6000000
                },
            )?;
            let button = Node::leaf(
                36,
                28,
                Paint::Rect {
                    argb: cross_rest(),
                    border: None,
                    radius: 14.,
                },
            )?
            .keyed(key)
            .accessible(name, glass_ui::Role::Button)
            .with_children(vec![(
                (36 - arrow.size().0) / 2,
                (28 - arrow.size().1) / 2,
                arrow,
            )])?;
            parts.push((x, 157, button));
            keys.push(key);
        }
        192
    } else {
        166
    };
    let tree = plate(width, height)?.with_children(parts)?;
    #[cfg(test)]
    for i in 0..apps.len() {
        let x = PAD as i32 + 202 * i as i32;
        assert_eq!(tree.hit(x + 178, 26, &keys), Some(CLOSE + i));
        assert_eq!(tree.hit(x + 90, 85, &keys), Some(TILE + i));
    }
    Ok((tree, keys))
}
#[allow(clippy::too_many_arguments)]
fn pictures<'a>(
    ui: &'a Ui,
    target: [i32; 4],
    edge: Edge,
    apps: Vec<AppWindow>,
    name: &str,
    motion: Motion,
    page: PreviewPage,
    hold: Duration,
) -> Result<Preview<'a>> {
    let (tree, keys) = preview_card(ui, &apps, name, page)?;
    // Interactive but never steal activation from the foreground application.
    let mut host = ui.host(Kind::Bar, &tree, 0, false)?;
    let at = place(&mut host, target, edge)?;
    if dress(at, host.scale()) {
        host.set_tree(preview_card(ui, &apps, name, page)?.0)?;
    }
    rest_crosses(&host, apps.len())?;
    host.clip_thumbnail_plate(PLATE_RADIUS)?;
    let owner = host.hwnd().0 as isize;
    let scale = host.scale();
    let (tx, rx) = mpsc::sync_channel(1);
    let sources = apps.clone();
    let wake = preview::wake();
    std::thread::spawn(move || {
        let live = apps
            .iter()
            .enumerate()
            .filter_map(|(index, app)| {
                shell::live(
                    owner,
                    app,
                    [(PAD + 202 * index as u32) as i32, PICTURE as i32, 192, 108]
                        .map(|p| (p as f32 * scale).round() as i32),
                )
                .ok()
            })
            .collect();
        if tx.send(live).is_ok() {
            wake();
        }
    });
    let delay = delay_ms(hold, motion);
    host.transition(1, opening(edge, 0.94, 160., delay), false, motion)?;
    let card = starts(&mut host, TILE, delay, motion)?;
    host.show_inactive()?;
    Ok(Preview {
        page,
        handles: rx,
        thumbs: vec![],
        host,
        sources,
        keys,
        input: Input::default(),
        hot: None,
        leave: None,
        card: Some(card),
        opened: Instant::now(),
        visible: 0.,
        scales: [1.; 5],
        last: None,
    })
}
struct Entry {
    path: PathBuf,
    image: Option<Image>,
}
fn read(folder: Option<PathBuf>, date: bool) -> Vec<Entry> {
    let Some(dir) = folder.or_else(|| shell::downloads().ok()) else {
        return vec![];
    };
    let Ok(entries) = std::fs::read_dir(dir) else {
        return vec![];
    };
    let mut files: Vec<_> = entries
        .flatten()
        .filter_map(|e| {
            use std::os::windows::fs::MetadataExt;
            let m = e.metadata().ok()?;
            // Hidden, system and unfinished downloads stay out (V1).
            let unfinished = e.path().extension().is_some_and(|x| {
                ["crdownload", "part", "tmp", "partial"]
                    .iter()
                    .any(|p| x.eq_ignore_ascii_case(p))
            });
            if m.file_attributes() & 6 != 0 || unfinished {
                return None;
            }
            Some((
                if date { m.last_write_time() } else { 0 },
                e.file_name().to_string_lossy().to_lowercase(),
                e.path(),
            ))
        })
        .collect();
    files.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.cmp(&b.1)));
    files
        .into_iter()
        .map(|(_, _, path)| Entry { path, image: None })
        .collect()
}

pub fn quick_look(ui: &Ui, path: &Path, image: Option<Image>) -> Result<Node> {
    let path = path.into();
    look::card(
        ui,
        (0, &Entry { path, image }),
        &Head {
            total: 1,
            ..Head::default()
        },
        look::Show::default(),
        0.,
        8000,
    )
}
fn pill(ui: &Ui, key: usize, text: &str, name: &str) -> Result<Node> {
    let label = ui.label(text, 12., 500, 160, false, ink())?;
    let (w, h) = label.size();
    let (pw, ph) = ((w + 24).max(32), 30);
    Ok(Node::leaf(
        pw,
        ph,
        Paint::Rect {
            argb: pick(0xb721252b, 0xb7000000 | LIGHT_PLATE),
            radius: 15.,
            border: Some(pick(0x54ffffff, 0x8cffffff)),
        },
    )?
    .keyed(key)
    .accessible(name, glass_ui::Role::Button)
    .material(Material::default())
    .colour_fill()
    .with_children(vec![((pw - w) / 2, ph.saturating_sub(h) / 2, label)])?)
}
/// Their ink is always white: at the clear end the dark tint still takes a third of a white
/// window behind them.
#[test]
fn pop_ups_keep_a_dark_fill_on_clear_glass() -> Result<()> {
    use glass_ui::{Input, diagnostics::Observer};
    let ui = Ui::new_proof()?;
    glass_sys::tint::force_liquid(Some(100));
    let white = Paint::Rect {
        argb: 0xffffffff,
        radius: 0.,
        border: None,
    };
    let (_, tip) = TipStrip::build(&ui, Edge::Bottom, 300, [("A long tip name", 0)].into_iter())?;
    for (what, node) in [
        ("plate", plate(300, 80)?),
        ("button", pill(&ui, FOOTER, "Open", "Open")?),
        ("tip", tip),
    ] {
        let tree = Node::leaf(320, 100, white.clone())?
            .keyed(900)
            .with_children(vec![(0, 0, node)])?;
        let host = ui.host(Kind::Bar, &tree, 100, false)?;
        let mut shot = Observer::proof(&host)?;
        let (start, mut seen) = (Instant::now(), 255);
        while start.elapsed() < Duration::from_millis(300) {
            Input::pump(&mut [])?;
            Input::wait(&host, Duration::from_millis(8))?;
            // Just inside the left end, half way down a button's height: no words there.
            shot.inspect_fixture(None, |w, _, px| seen = px[((15 * w + 7) * 4) as usize])?;
        }
        assert!(seen < 195, "{what}: {seen}");
    }
    glass_sys::tint::force_liquid(None);
    Ok(())
}
/// "Open folder" ending at `right` (V1) and, past one page, dots between two arrows at the left.
fn footer(
    ui: &Ui,
    [right, top]: [u32; 2],
    head: &Head,
    parts: &mut Vec<(u32, u32, Node)>,
) -> Result<()> {
    let open = pill(ui, FOOTER, "Open folder", "Open folder")?.leaving(QUICK);
    parts.push((right - open.size().0, top + 4, open));
    let pages = head.total.div_ceil(PAGE);
    if pages > 1 {
        let dot = |key, argb| -> Result<Node> {
            Ok(Node::leaf(
                8,
                8,
                Paint::Rect {
                    argb,
                    radius: 4.,
                    border: None,
                },
            )?
            .keyed(key)
            .leaving(QUICK))
        };
        let shown = dot_window(head.page, pages);
        let at = |n: usize| 58 + 22 * n as u32;
        for n in 0..shown.len() {
            parts.push((
                at(n),
                top + 15,
                dot(DOT + n, ink() & 0xffffff | 0x60000000)?,
            ));
        }
        // One node of its own: it glides to the next page's place.
        let page = head.page.clamp(shown.start, shown.end - 1);
        parts.push((at(page - shown.start), top + 15, dot(LIT, ink())?));
        let place = format!(", page {} of {pages}", page + 1);
        let end = at(shown.len()) - 4;
        parts.push((
            12,
            top + 4,
            pill(ui, BACK, "\u{2039}", &format!("Previous files{place}"))?.leaving(QUICK),
        ));
        parts.push((
            end,
            top + 4,
            pill(ui, ON, "\u{203a}", &format!("More files{place}"))?.leaving(QUICK),
        ));
    }
    Ok(())
}
/// The right-click menu of a stack file (V1), drawn in the stack's own window.
fn menu_card(ui: &Ui, name: &str, hot: Option<usize>) -> Result<Node> {
    const W: u32 = 220;
    let mut parts = vec![(
        16,
        10,
        ui.label(name, 13., 600, W - 32, false, menu::ink())?,
    )];
    for (i, title) in MENU_ROWS.into_iter().enumerate() {
        let label = ui.label(title, 14., 500, W - 40, false, menu::ink())?;
        let y = 32u32.saturating_sub(label.size().1) / 2;
        let row = Node::leaf(
            W - 16,
            32,
            Paint::Rect {
                argb: if hot == Some(MENU + i) { 0x994677da } else { 0 },
                radius: 10.,
                border: None,
            },
        )?
        .keyed(MENU + i)
        .accessible(title, glass_ui::Role::Button)
        .with_children(vec![(12, y, label)])?;
        parts.push((8, 36 + 32 * i as u32, row));
    }
    let h = 44 + 32 * MENU_ROWS.len() as u32;
    Ok(Node::leaf(W, h, Paint::Empty)?
        .transparent()
        .keyed(2)
        .with_children(vec![(0, 0, plate(W, h)?.with_children(parts)?)])?)
}
/// `files` is the page shown; the whole stack (`head.total`) picks fan or grid and the height,
/// so a short last page stays on the grid's glass panel and its buttons stay put.
fn card(
    ui: &Ui,
    files: &[Entry],
    head: &Head,
    selected: Option<usize>,
    look: bool,
) -> Result<Node> {
    if let Some((i, file)) = selected
        .and_then(|i| Some((i, files.get(i)?)))
        .filter(|_| look)
    {
        return look::card(ui, (i, file), head, look::Show::default(), 0., 0);
    }
    let mut parts = vec![];
    if files.is_empty() {
        let words = if head.title == "Downloads" {
            "No downloads yet"
        } else {
            "This folder is empty"
        };
        let sign = ui.symbol('\u{e896}', 26., soft())?;
        let words = ui.label(words, 14., 500, 240, false, ink())?;
        parts.push(((280 - sign.size().0) / 2, 22, sign));
        parts.push(((280 - words.size().0) / 2, 62, words));
        footer(ui, [268, 100], head, &mut parts)?;
        return Ok(plate(280, 100 + FOOT)?.with_children(parts)?);
    }
    let fan = head.total <= 4;
    let mut over = None;
    let (w, h) = if fan {
        (284, files.len() as u32 * 58)
    } else {
        (
            400,
            head.total.min(PAGE).div_ceil(4) as u32 * 94 + 12 + HEAD,
        )
    };
    for (i, file) in files.iter().enumerate() {
        let on = selected == Some(i);
        let j = i as u32;
        let (x, y, cw, ch) = if fan {
            (36 - 4 * j * j, h - 58 * (j + 1), 248, 58)
        } else {
            (10 + 95 * (j % 4), HEAD + 94 * (j / 4), 94, 90)
        };
        let name = file.path.file_name().unwrap_or_default().to_string_lossy();
        let label = ui.label(
            &name,
            12.,
            500,
            if fan { 176 } else { 84 },
            false,
            if fan && on { 0xffffffff } else { ink() },
        )?;
        let max = if fan { 42 } else { COVER };
        let icon = if let Some(img) = &file.image {
            let m = img.width.max(img.height);
            let size = [img.width, img.height].map(|v| (max * v / m).max(1));
            Some(look::art(Some(img), (i, 0, head.turn), size, None)?.leaving(QUICK))
        } else if head.reading {
            // Its picture is on the way: it fades in, with no page icon before it.
            None
        } else {
            Some(look::paper(
                ui,
                (i, 0, head.turn),
                if fan { 34. } else { 26. },
            )?)
        };
        let label = label.keyed(200 + i).leaving(QUICK);
        let (lw, lh) = label.size();
        // All of them lie side by side in the card: what stays in Quick Look moves on its own,
        // and the rest fades where it stood.
        let (lx, ly) = if fan {
            let pill = Node::leaf(
                lw + 20,
                32,
                Paint::Rect {
                    argb: if on {
                        0xd53772d2
                    } else {
                        pick(0xb721252b, 0xb7000000 | LIGHT_PLATE)
                    },
                    radius: 16.,
                    border: Some(pick(0x54ffffff, 0x8cffffff)),
                },
            )?
            .keyed(300 + i)
            .leaving(QUICK)
            .material(Material::default())
            .colour_fill();
            parts.push((x + 188 - lw - 10, y + 13, pill));
            (188 - lw, (ch - lh) / 2)
        } else {
            let light = Node::leaf(
                cw,
                ch,
                Paint::Rect {
                    argb: if on { 0x994677da } else { 0 },
                    radius: 12.,
                    border: None,
                },
            )?;
            parts.push((x, y, light.keyed(LIGHT + i).leaving(QUICK)));
            ((cw - lw) / 2, ch - lh - 8)
        };
        parts.push((x + lx, y + ly, label));
        if let Some(icon) = icon {
            let (iw, ih) = icon.size();
            let (ix, iy) = if fan {
                (206 + (42 - iw) / 2, (ch - ih) / 2)
            } else {
                ((cw - iw) / 2, 8 + (max - ih) / 2)
            };
            let icon = (x + ix, y + iy, icon);
            // The chosen one goes over all the others on its way to Quick Look and back.
            if on {
                over = Some(icon)
            } else {
                parts.push(icon)
            }
        }
        let cell = Node::leaf(cw, ch, Paint::Empty)?.transparent();
        parts.push((x, y, cell.keyed(10 + i)));
    }
    parts.extend(over);
    let top = h;
    let h = h + FOOT;
    // Over the grid: whose files these are and how many. The fan has no plate to write on;
    // its button ends where its name pills do.
    if !fan {
        let count = ui.label(&count_text(head.total), 12., 500, 100, false, soft())?;
        let y = |n: &Node| 10 + 20u32.saturating_sub(n.size().1) / 2;
        let title = ui.label(head.title, 13., 600, 260, false, ink())?;
        let (ty, cy) = (y(&title), y(&count));
        parts.push((16, ty, title.keyed(TITLE).leaving(QUICK)));
        let x = w - 16 - count.size().0;
        parts.push((x, cy, count.keyed(TITLE + 1).leaving(QUICK)));
    }
    footer(ui, [if fan { 234 } else { w - 12 }, top], head, &mut parts)?;
    if !fan {
        parts.insert(0, (0, 0, plate(w, h)?));
    }
    Ok(Node::leaf(w, h, Paint::Empty)?
        .transparent()
        .keyed(2)
        .with_children(parts)?)
}
/// The stack panel never moves or resizes while open, so nothing jumps under a running
/// FLIP (Quick Look, page change): its window holds the largest card it can show and the
/// card sits against the dock inside it. Also returns the card's rectangle in it.
fn framed(card: Node, inset: [u32; 2], edge: Edge) -> Result<(Node, [u32; 4])> {
    let (w, h) = card.size();
    let ([rw, rh], [bw, bh]) = (ROOM, look::BIG);
    let (x, y) = match edge {
        Edge::Bottom => ((rw as i32 - w as i32) / 2, rh as i32 - h as i32),
        Edge::Left => (0, (rh as i32 - h as i32) / 2),
        Edge::Right => (rw as i32 - w as i32, (rh as i32 - h as i32) / 2),
    };
    // A card larger than the stack grows evenly round it, as far as the window goes.
    let within = |at: i32, inset: u32, card: u32, room: u32| {
        (at + inset as i32).clamp(0, room.saturating_sub(card) as i32) as u32
    };
    let (x, y) = (within(x, inset[0], w, bw), within(y, inset[1], h, bh));
    let frame = Node::leaf(bw.max(w), bh.max(h), Paint::Empty)?
        .transparent()
        .keyed(7)
        .with_children(vec![(x, y, card)])?;
    Ok((frame, [x, y, w, h]))
}
/// Where the stack's room lies in a window with nothing in its way.
fn resting(edge: Edge) -> [u32; 2] {
    let [w, h] = [0, 1].map(|i| look::BIG[i] - ROOM[i]);
    match edge {
        Edge::Bottom => [w / 2, h],
        Edge::Left => [0, h / 2],
        Edge::Right => [w, h / 2],
    }
}
/// The same with the screen's edges in the way: the stack stands where it would in a window of
/// its own size, wherever the larger window had to go.
fn inset(target: [i32; 4], edge: Edge, scale: f32) -> [u32; 2] {
    let at = |room: [u32; 2]| {
        let room = room.map(|v| (v as f32 * scale).round() as i32);
        popup_origin(room, target, edge)
    };
    let (own, big) = (at(ROOM), at(look::BIG));
    [0, 1].map(|i| {
        let off = ((own[i] - big[i]) as f32 / scale).round() as i32;
        off.clamp(0, (look::BIG[i] - ROOM[i]) as i32) as u32
    })
}
struct Panel<'a> {
    tone: Tone,
    focus: Option<MenuFocus>,
    /// The card's rectangle in the room: only it takes clicks (the spare room passes
    /// them to whatever is underneath). While it changes size both rectangles do,
    /// until the compositor reports the change landed.
    card: [u32; 4],
    reshaping: Option<Done>,
    host: Host<'a>,
    input: Input,
    keys: Vec<usize>,
    files: Vec<Entry>,
    offset: usize,
    choice: Option<usize>,
    /// The footer button the keyboard is on (Space presses it, not the chosen file), and
    /// the one under the pointer.
    button: Option<usize>,
    over: Option<usize>,
    look: bool,
    /// The words of the file in the look, and where its keys asked to go in them.
    reader: Option<text::Reader>,
    go: Option<text::Go>,
    /// What is lifted out of the picture in the look, and where that picture lies.
    lift: lift::Lift,
    spot: Option<[u32; 4]>,
    /// The file whose picture was read large for the look, with its small one; and a large one
    /// on its way.
    large: Option<(PathBuf, Option<Image>)>,
    larger: Option<(PathBuf, mpsc::Receiver<Image>)>,
    /// Where the window stands (px).
    at: [i32; 2],
    /// The video or sound in the look, the way its card slid in, and its scrubber's place.
    reel: Option<look::Reel>,
    slide: f32,
    bar: Option<[u32; 4]>,
    start: look::Start,
    /// Where the stack's room lies in the window.
    inset: [u32; 2],
    /// The right-click menu: its file (on this page) and the row under the pointer.
    menu: Option<(usize, Option<usize>)>,
    held: bool,
    down: Option<(usize, Instant)>,
    clicked: Option<(usize, Instant)>,
    edge: Edge,
    images: mpsc::Receiver<(usize, Image)>,
    reading: bool,
    /// The picture on its way to Quick Look or back, and how many have gone.
    growth: Option<look::Growth>,
    turns: usize,
    /// The folder shown (the footer opens it) and, while it is watched, its newer listings.
    folder: Option<PathBuf>,
    title: String,
    fresh: mpsc::Receiver<Vec<Entry>>,
    _watch: Option<preview::Changes>,
}
impl<'a> Panel<'a> {
    fn new(
        ui: &'a Ui,
        target: [i32; 4],
        edge: Edge,
        files: Vec<Entry>,
        motion: Motion,
        (title, folder): Folder,
        date: bool,
    ) -> Result<Self> {
        let count = files.len().min(PAGE);
        let head = Head {
            title: &title,
            total: files.len(),
            reading: true,
            ..Head::default()
        };
        let node = card(ui, &files[..count], &head, None, false)?;
        let mut host = ui.host(
            Kind::Popup,
            &framed(node.clone(), resting(edge), edge)?.0,
            0,
            false,
        )?;
        let target = fan_anchor(target, edge, (1..=4).contains(&count));
        let s = host.scale();
        let inset = inset(target, edge, s);
        let (frame, rect) = framed(node, inset, edge)?;
        if inset != resting(edge) {
            host.set_tree(frame)?;
        }
        host.hit_area(&[rect])?;
        let [x, y, ..] = place(&mut host, target, edge)?;
        let [cx, cy, cw, ch] = rect.map(|v| (v as f32 * s).round() as i32);
        if dress([x + cx, y + cy, cw, ch], s) {
            let node = card(ui, &files[..count], &head, None, false)?;
            host.set_tree(framed(node, inset, edge)?.0)?;
        }
        // Menu class: scale 0.92 -> 1 from the dock with a fade, 180 ms (owner pick).
        host.transition(root(&host), opening(edge, 0.92, 180., 0.), false, motion)?;
        let focus = Some(host.show_menu()?);
        let mut input = Input::default();
        input.separate_space();
        let (_, images) = mpsc::channel();
        let (tx, fresh) = mpsc::channel();
        // A download that finishes while the stack is open shows up in it.
        let _watch = folder.as_deref().and_then(|dir| {
            let (path, wake) = (dir.to_path_buf(), preview::wake());
            preview::Changes::names(dir, move || {
                let _ = tx.send(read(Some(path.clone()), date));
                wake();
            })
            .ok()
        });
        let mut p = Self {
            tone: WORN.get(),
            focus,
            card: rect,
            reshaping: None,
            host,
            input,
            keys: vec![],
            files,
            offset: 0,
            choice: None,
            button: None,
            over: None,
            look: false,
            reader: None,
            go: None,
            lift: lift::Lift::default(),
            spot: None,
            large: None,
            larger: None,
            at: [x, y],
            reel: None,
            slide: 0.,
            bar: None,
            start: look::windows,
            inset,
            menu: None,
            held: false,
            down: None,
            clicked: None,
            edge,
            images,
            reading: true,
            growth: None,
            turns: 0,
            folder,
            title,
            fresh,
            _watch,
        };
        p.load();
        Ok(p)
    }
    fn load(&mut self) {
        let (tx, rx) = mpsc::channel();
        (self.images, self.reading) = (rx, true);
        let paths: Vec<_> = self
            .files
            .iter()
            .enumerate()
            .skip(self.offset)
            .take(PAGE)
            .map(|(i, f)| (i, f.path.clone()))
            .collect();
        self.rekey();
        // (a page turned from the keyboard keeps the arrow)
        self.button = self.button.filter(|b| self.keys.contains(b));
        self.input.set_navigation_focus(self.button);
        let wake = preview::wake();
        // As large as a tile shows it: twelve of them at 256 grew the shell's graphics memory,
        // which Windows never gave back.
        let side = ((COVER as f32 * self.host.scale()).ceil() as u32).clamp(16, 256);
        std::thread::spawn(move || {
            if let Ok(_com) = status::Worker::new() {
                for (index, path) in paths {
                    if let Ok(img) = pilot_data::file_preview(&path, side) {
                        if tx.send((index, img)).is_err() {
                            return;
                        }
                        wake()
                    }
                }
            }
            // The end of the reading: a file with no picture gets its page icon now.
            drop(tx);
            wake()
        });
    }
    /// The file in the look gets a picture as large as it lies there; the one before it goes back
    /// to its small one. True: the card changes with it.
    fn enlarge(&mut self) -> bool {
        let want = (self.look && self.menu.is_none())
            .then(|| self.files.get(self.offset + self.choice?))
            .flatten()
            // (over a text it is only a sign beside the name)
            .filter(|f| f.path.is_absolute() && !self.reads())
            .map(|f| f.path.clone());
        // (closing, it keeps the large one: it still shrinks into its tile)
        let Some(want) = want else {
            return false;
        };
        if self.large.as_ref().is_some_and(|l| l.0 == want) {
            return false;
        }
        if let Some((path, small)) = self.large.take()
            && let Some(f) = self.files.iter_mut().find(|f| f.path == path)
        {
            f.image = small;
        }
        if self.larger.as_ref().is_none_or(|l| l.0 != want) {
            let (tell, news) = mpsc::channel();
            let (path, wake) = (want.clone(), preview::wake());
            std::thread::spawn(move || {
                let Ok(_com) = status::Worker::new() else {
                    return;
                };
                let big = if lift::lifts(&path) {
                    lift::large(&path)
                } else {
                    pilot_data::file_preview(&path, 256).ok()
                };
                if let Some(big) = big {
                    let _ = tell.send(big);
                    wake()
                }
            });
            self.larger = Some((want, news));
            return false;
        }
        let big = self.larger.as_ref().and_then(|l| l.1.try_recv().ok());
        let Some((big, f)) = big.zip(self.files.iter_mut().find(|f| f.path == want)) else {
            return false;
        };
        self.large = Some((want, f.image.replace(big)));
        self.larger = None;
        true
    }
    /// The look shows words, or will in a moment.
    fn reads(&self) -> bool {
        self.reader.as_ref().is_some_and(text::Reader::expects)
    }
    /// With only the small pictures: a large one is for the look.
    fn small(mut self) -> Self {
        if let Some((path, small)) = self.large.take()
            && let Some(f) = self.files.iter_mut().find(|f| f.path == path)
        {
            f.image = small;
        }
        self
    }
    /// Files on the page shown.
    fn count(&self) -> usize {
        self.files.len().saturating_sub(self.offset).min(PAGE)
    }
    fn rekey(&mut self) {
        self.keys = match self.choice.filter(|_| self.look && self.menu.is_none()) {
            Some(file) => look::keys(file),
            None => panel_keys(self.count(), self.files.len(), self.menu.is_some()),
        };
    }
    /// The next or previous page; the slide it enters with, if it moved.
    fn turn(&mut self, forward: bool) -> Option<f32> {
        let old = self.offset;
        if forward && self.offset + PAGE < self.files.len() {
            self.offset += PAGE
        } else if !forward {
            self.offset = self.offset.saturating_sub(PAGE)
        }
        if old == self.offset {
            return None;
        }
        // (the first page keeps its pictures: about 0.5 MB, back at once, and for the next opening)
        if old > 0 {
            for f in self.files.iter_mut().skip(old).take(PAGE) {
                f.image = None
            }
        }
        self.choice = None;
        self.down = None;
        self.clicked = None;
        self.load();
        Some(if self.offset > old { 16. } else { -16. })
    }
    /// A newer listing of the folder: the pictures already read and the chosen file stay.
    fn refresh(&mut self, mut files: Vec<Entry>) -> bool {
        if files
            .iter()
            .map(|f| &f.path)
            .eq(self.files.iter().map(|f| &f.path))
        {
            return false;
        }
        let chosen = self
            .choice
            .and_then(|i| self.files.get(self.offset + i))
            .map(|f| f.path.clone());
        let mut old: HashMap<_, _> = self
            .files
            .drain(..)
            .filter_map(|f| Some((f.path, f.image?)))
            .collect();
        for f in &mut files {
            f.image = old.remove(&f.path);
        }
        self.files = files;
        self.offset = self
            .offset
            .min(self.files.len().saturating_sub(1) / PAGE * PAGE);
        // A look follows its file to another page: a new download must not stop a film.
        if self.look
            && let Some(at) = chosen
                .as_ref()
                .and_then(|p| self.files.iter().position(|f| f.path == *p))
        {
            self.offset = at / PAGE * PAGE;
        }
        self.choice = chosen.and_then(|path| {
            let page = self.files.iter().skip(self.offset).take(PAGE);
            page.map(|f| &f.path).position(|p| *p == path)
        });
        if self.choice.is_none() {
            (self.look, self.menu) = (false, None);
        }
        // An open menu belongs to its file, wherever that moved.
        self.menu = self.menu.and_then(|(_, hot)| self.choice.map(|i| (i, hot)));
        (self.down, self.clicked) = (None, None);
        // A page icon that shows stays until its picture is there.
        let reading = self.reading;
        self.load();
        self.reading = reading;
        true
    }
    /// The window as it is now, and the card's place in it.
    fn frame(&mut self, ui: &Ui) -> Result<(Node, [u32; 4])> {
        let shown = &self.files[self.offset..self.offset + self.count()];
        let head = Head {
            title: &self.title,
            total: self.files.len(),
            page: self.offset / PAGE,
            reading: self.reading,
            turn: self.turns,
        };
        let chosen = self.choice.and_then(|i| Some((i, shown.get(i)?)));
        let tree = match (self.menu, chosen) {
            (Some((i, hot)), _) if i < shown.len() => {
                let name = shown[i].path.file_name().unwrap_or_default();
                menu_card(ui, &name.to_string_lossy(), hot)?
            }
            (_, Some(file)) if self.look => {
                let show = look::Show {
                    reel: self.reel.as_ref(),
                    text: self.reader.as_ref(),
                    lift: Some(&self.lift),
                };
                look::card(ui, file, &head, show, self.slide, 0)?
            }
            _ => card(ui, shown, &head, self.choice, false)?,
        };
        let framed = framed(tree, self.inset, self.edge)?;
        self.bar = framed.0.rect_of(look::SEEK);
        let pictured = self.look && self.menu.is_none() && self.reel.is_none();
        self.spot = (self.choice.filter(|_| pictured))
            .filter(|_| !self.reads())
            .and_then(|i| framed.0.rect_of(look::PLACE + i));
        Ok(framed)
    }
    /// The chosen file's menu row: true closes the stack.
    fn run_row(&mut self, row: usize, file: usize) -> bool {
        let Some(path) = self.files.get(self.offset + file).map(|f| f.path.clone()) else {
            return false;
        };
        self.menu = None;
        match row {
            0 => {
                let _ = shell::open_file(&path);
                return true;
            }
            1 => (self.look, self.choice) = (true, Some(file)),
            2 => {
                glass_sys::search::reveal(&path);
                return true;
            }
            _ => {
                let _ = glass_sys::desktop::dock::copy_files(self.host.hwnd(), &[path]);
            }
        }
        false
    }
    /// A key for the text in the look, which scrolls; what it is for the stack else. Up and Left
    /// say the same to `Input`, so they are told apart before it sees them.
    fn typed(&mut self) -> Option<Event> {
        let reader = self.reader.as_mut().filter(|r| r.ready())?;
        let (vk, ..) = glass_sys::apps::key(self.host.hwnd())?;
        let file = 10 + self.choice?;
        match vk {
            13 => Some(Event::Activate(file)),
            27 => Some(Event::Close),
            32 => reader.space(Instant::now()).then_some(Event::Character(32)),
            37 => Some(Event::Focus(BACK)),
            39 => Some(Event::Focus(ON)),
            vk => {
                self.go = text::key(vk);
                None
            }
        }
    }
    fn event(&mut self, ui: &Ui, event: Option<Event>, motion: Motion) -> Result<Option<Duration>> {
        let mut changed = false;
        let was_preview = self.look;
        let mut page = 0.;
        if self.focus.as_ref().is_some_and(MenuFocus::lost) {
            return Ok(None);
        }
        let seat = self.seat();
        loop {
            match self.images.try_recv() {
                Ok((i, img)) => {
                    // (the one kept from the last time is mostly the same)
                    let same = |old: &Image| old.width == img.width && old.pixels == img.pixels;
                    if let Some(f) = self.files.get_mut(i)
                        && !f.image.as_ref().is_some_and(same)
                    {
                        f.image = Some(img);
                        changed = true
                    }
                }
                Err(mpsc::TryRecvError::Disconnected) if self.reading => {
                    self.reading = false;
                    let mut page = self.files.iter().skip(self.offset).take(PAGE);
                    changed |= page.any(|f| f.image.is_none());
                }
                Err(_) => break,
            }
        }
        while let Ok(files) = self.fresh.try_recv() {
            if self.refresh(files) {
                self.set_down(motion)?;
                changed = true;
            }
        }
        let count = self.count();
        let file = |id: usize| (10..10 + count).contains(&id);
        if let Some(to) = self.go.take() {
            self.read_on(to, motion)?;
        }
        if let Some(i) = self.choice {
            changed |= (self.lift).poll(&mut self.host, look::lifted(i), 100 + i, motion)?;
        }
        let event = match event {
            None if (self.reader.as_mut()).is_some_and(|r| r.spaced(Instant::now())) => {
                Some(Event::Character(32))
            }
            event => event,
        };
        let event = match (self.menu, event) {
            (None, Some(Event::Context(id))) if !self.look && file(id) => {
                self.menu = Some((id - 10, None));
                (self.choice, self.down, changed) = (Some(id - 10), None, true);
                None
            }
            (None, event) => event,
            (Some((chosen, hot)), event) => {
                match event {
                    Some(Event::Close | Event::Context(_)) => (self.menu, changed) = (None, true),
                    Some(Event::Hover(over)) => {
                        let over = over.filter(|k| (MENU..MENU + MENU_ROWS.len()).contains(k));
                        if over != hot {
                            (self.menu, changed) = (Some((chosen, over)), true);
                        }
                    }
                    Some(Event::Activate(key)) if key >= MENU => {
                        if self.run_row(key - MENU, chosen) {
                            return Ok(None);
                        }
                        changed = true;
                    }
                    _ => {}
                }
                None
            }
        };
        let event = if self.look && self.menu.is_none() {
            self.looking(ui, event, &mut changed, motion)?
        } else {
            event
        };
        let on_page = |id: usize| [FOOTER, BACK, ON].contains(&id);
        match event {
            Some(Event::Hover(over)) => {
                self.over = over.filter(|id| on_page(*id));
                if over.is_some_and(file) {
                    self.button = None;
                }
            }
            Some(Event::Press(id) | Event::Focus(id)) => {
                self.button = Some(id).filter(|id| on_page(*id));
                // The arrow keys chose a file: Space is for it, wherever the pointer rests.
                if file(id) {
                    self.over = None;
                }
            }
            _ => {}
        }
        let event = match event {
            Some(Event::Character(32)) if !self.look && self.button.is_some() => {
                self.button.map(Event::Activate)
            }
            Some(Event::Character(32)) if !self.look && self.over.is_some() => None,
            event => event,
        };
        match event {
            Some(Event::Close) if self.look => {
                self.look = false;
                changed = true
            }
            Some(Event::Close) => return Ok(None),
            Some(Event::Hover(Some(id))) if !self.look && self.down.is_none() && file(id) => {
                let next = Some(id - 10);
                changed |= self.choice != next;
                self.choice = next;
            }
            Some(Event::Press(id) | Event::Focus(id)) if file(id) => {
                self.choice = Some(id - 10);
                if matches!(event, Some(Event::Press(_))) {
                    self.held = false;
                    self.down = Some((id, Instant::now()))
                }
                changed = true
            }
            Some(Event::Character(32) | Event::Context(_)) => {
                // (a right click reaches here only to leave Quick Look)
                if count > 0 && (self.look || matches!(event, Some(Event::Character(_)))) {
                    self.choice.get_or_insert(0);
                    self.look = !self.look;
                    changed = true
                }
            }
            Some(Event::Activate(FOOTER)) => {
                if let Some(folder) = &self.folder {
                    let _ = shell::open_file(folder);
                }
                return Ok(None);
            }
            Some(Event::Activate(key @ (BACK | ON))) => {
                if let Some(slide) = self.turn(key == ON) {
                    (page, changed) = (slide, true)
                }
            }
            Some(Event::Activate(id)) if file(id) => {
                let mouse = self.down.take().is_some();
                if std::mem::take(&mut self.held) {
                    return Ok(Some(IDLE));
                }
                if self.look {
                    self.look = false;
                    changed = true
                } else if !mouse
                    || self
                        .clicked
                        .is_some_and(|(key, t)| id == key && t.elapsed() < HOLD)
                {
                    let _ = shell::open_file(&self.files[self.offset + id - 10].path);
                    return Ok(None);
                } else {
                    self.clicked = Some((id, Instant::now()))
                }
            }
            Some(Event::Wheel(_, delta)) if !self.look && self.menu.is_none() && delta != 0 => {
                if let Some(slide) = self.turn(delta < 0) {
                    (page, changed) = (slide, true)
                }
            }
            Some(Event::Drag(id, _, _)) if self.down.take().is_some() && file(id) => {
                let _ = shell::drag(self.host.hwnd(), &self.files[self.offset + id - 10].path);
                return Ok(None);
            }
            Some(Event::Release(_) | Event::Cancel) => self.down = None,
            _ => {}
        }
        let mut wait = IDLE;
        if let Some((_, start)) = self.down {
            wait = HOLD.saturating_sub(start.elapsed());
            if wait.is_zero() {
                self.down = None;
                self.held = true;
                self.look = true;
                changed = true
            }
        }
        if was_preview && !self.look {
            self.clicked = None;
            self.input.set_navigation_focus(self.choice.map(|i| 10 + i));
        }
        if !self.look || self.menu.is_some() {
            self.set_down(motion)?;
        }
        changed |= self.thread_text(ui)?;
        changed |= self.enlarge();
        changed |= self.thread_reel(!cfg!(test) && glass_sys::screen::off());
        if changed {
            wear(self.tone);
            self.rekey();
            let (mut frame, rect) = self.frame(ui)?;
            // The same file in the look and in its tile: its picture grows from one to the other.
            let s = self.host.scale();
            let place = |frame: &Node, i| {
                let [_, _, w, h] = frame.rect_of(i)?;
                Some([w, h].map(|v| v as f32 * s))
            };
            let grown = seat
                .filter(|(i, _)| self.choice == Some(*i % 100) && (was_preview || self.look))
                .and_then(|(i, was)| Some((i, was, place(&frame, i)?)))
                .filter(|(_, was, now)| was != now && !motion.fade && !motion.instant);
            if grown.is_some() {
                self.turns += 1;
                (frame, _) = self.frame(ui)?;
            }
            let rest = if self.slide == 0. {
                None
            } else {
                self.slide = 0.;
                Some(self.frame(ui)?.0)
            };
            let text = self.choice.and_then(|i| frame.rect_of(look::text(i)));
            let done = self.host.batched(|h| {
                h.animate_tree(frame, motion)?;
                if let Some(rest) = rest {
                    // Slid in with a step, it leaves in its place when the look closes.
                    h.animate_tree(rest, motion)?;
                }
                if self.look && h.held(1) > 0. {
                    // Over a fan the glass is new, and the engine lets it wait for the files that
                    // leave. The picture grows at once, so its card comes at once too.
                    h.seed(1, Appear::ENTER.scale, 0.)?;
                    for key in ["Opacity", "Scale.X", "Scale.Y"] {
                        h.ease(1, key, 1., Appear::ENTER.ms, Appear::ENTER.curve, motion)?;
                    }
                }
                if page != 0. {
                    // The next page of the stack slides up into place (the previous one down).
                    let slide = Appear {
                        ms: 220.,
                        offset: [0., page],
                        scale: 1.,
                        ..Appear::ENTER
                    };
                    h.transition(root(h), slide, false, motion)?;
                }
                Ok(())
            })?;
            if let Some((i, was, now)) = grown {
                self.grow((i, was), now, motion)?;
            }
            if let Some(i) = self.choice.filter(|_| self.look && self.menu.is_none()) {
                if let (Some(r), Some([_, top, ..])) = (&self.reader, text) {
                    r.attach(&self.host, &mut self.input, top, look::text(i))?;
                }
                (self.lift).drawn(&mut self.host, look::lifted(i), 100 + i, motion)?;
            }
            if rect != self.card {
                self.host.hit_area(&[self.card, rect])?;
                self.card = rect;
                self.reshaping = Some(done);
            }
        }
        if self.look && self.menu.is_none() {
            // The arrows step from the file, and Space is for it, whatever was clicked last.
            self.button = None;
            self.input.set_navigation_focus(self.choice.map(|i| 10 + i));
            wait = wait.min(self.roll(ui, motion)?).min(self.lift.wait());
            if let Some(r) = &self.reader {
                wait = wait.min(r.wait());
            }
            if let Some((i, [x, y, ..])) = self.choice.zip(self.spot)
                && self.lift.ready()
            {
                let s = self.host.scale();
                let to = |v: u32| ((v as f32 - lift::MARGIN as f32) * s).round() as i32;
                let corner = [self.at[0] + to(x), self.at[1] + to(y)];
                let keys = (look::lifted(i), 100 + i);
                (self.lift).carry(ui, &mut self.host, keys, corner, motion)?;
                // The button came up in the drag, maybe elsewhere.
                self.input = Input::default();
                self.input.separate_space();
                (self.down, self.held, wait) = (None, false, Duration::ZERO);
            }
        }
        if let Some(done) = &self.reshaping {
            if done.finished() {
                self.host.hit_area(&[self.card])?;
                self.reshaping = None;
            } else {
                wait = wait.min(done.left());
            }
        }
        Ok(Some(wait))
    }
}
const SWITCHES: [usize; 6] = [20, 21, 22, 23, 24, 25];
struct FixedPanel<'a> {
    tone: Tone,
    focus: Option<MenuFocus>,
    /// As a `DockMenu`'s.
    waits: Option<[i32; 4]>,
    host: Host<'a>,
    input: Input,
    shown: [bool; 6],
}
fn visibility(s: &Scene) -> [bool; 6] {
    glass_core::dock::FIXED.map(|f| s.slots.iter().any(|slot| slot.item.key == Key::Fixed(f)))
}
pub(super) fn switches(ui: &Ui, shown: [bool; 6]) -> Result<Node> {
    let top = menu::PAD_Y + 34;
    let mut parts = vec![(
        16,
        menu::PAD_Y + 2,
        ui.label("Show in Dock", 15., 600, 210, false, menu::ink())?,
    )];
    for (i, fixed) in glass_core::dock::FIXED.iter().enumerate() {
        let name = title(&Key::Fixed(*fixed));
        let y = top + i as u32 * 36;
        let on = shown[i];
        let track = Node::leaf(
            40,
            24,
            Paint::Rect {
                argb: if on { 0xff0764c4 } else { 0xff5a5f6b },
                radius: 12.,
                border: None,
            },
        )?
        .keyed(40 + i);
        let knob = Node::leaf(
            20,
            20,
            Paint::Rect {
                argb: 0xffffffff,
                radius: 10.,
                border: Some(0x1f000000),
            },
        )?
        .keyed(60 + i);
        parts.push((
            10,
            y,
            Node::leaf(222, 36, Paint::Empty)?
                .keyed(SWITCHES[i])
                .accessible(&name, glass_ui::Role::CheckBox)
                .with_children(vec![
                    (6, 8, ui.label(&name, 14., 500, 160, false, menu::ink())?),
                    (176, 6, track),
                    (if on { 194 } else { 178 }, 8, knob),
                ])?,
        ));
    }
    plate(242, top + 6 * 36 + menu::PAD_Y)?
        .with_children(parts)
        .map_err(Into::into)
}
/// A stack's name and where its folder is.
type Folder = (String, Option<PathBuf>);
#[derive(Default)]
pub(super) struct Popups<'a> {
    menu: Option<DockMenu<'a>>,
    picked: Option<(actions::Ask, usize)>,
    /// The tile and the look clicked in its picker since the loop last asked.
    looked: Option<(usize, Worn)>,
    pub(super) fading: bool,
    timer: Option<(usize, Instant)>,
    preview: Option<Preview<'a>>,
    panel: Option<Panel<'a>>,
    fixed: Option<FixedPanel<'a>>,
    loading: Option<(usize, Folder, mpsc::Receiver<Vec<Entry>>)>,
    /// The tile whose stack is up.
    owner: Option<usize>,
    /// Sees a press elsewhere (the bar, the empty Dock) while a panel is up.
    away: Option<click_away::Watcher>,
    tip: Option<(usize, Host<'a>)>,
    /// The tile the last name belongs to, also while that name fades out.
    named: usize,
    strip: Option<TipStrip>,
    // One overlay, either showing above or here while fading out / parked.
    spare_tip: Option<(Host<'a>, Option<Done>)>,
    /// Popovers running their exit (with any live thumbnails fading alongside); each
    /// window is freed when the compositor reports its exit landed.
    closing: Vec<Closing<'a>>,
    /// The files of the last stack with their pictures (one page, about 0.5 MB): it opens with
    /// them again for a while, and what changed since fades in.
    last: Vec<Entry>,
    /// When the last pop-up had gone: `REST` later nothing of it is kept.
    gone: Option<Instant>,
    /// When the last card or name that left is gone: the next card waits for it, so two
    /// never lie on each other.
    clear: Option<Instant>,
}
/// The open right-click menu of a tile (menu.rs).
struct DockMenu<'a> {
    tone: Tone,
    /// None until it is shown, and in a test, whose window never is.
    focus: Option<MenuFocus>,
    /// Its place on the screen while it is not shown yet (`Popups::rise`).
    waits: Option<[i32; 4]>,
    host: Host<'a>,
    input: Input,
    rows: Vec<menu::Row>,
    keys: Vec<usize>,
    hot: Option<usize>,
    /// The cell of the folder picker under the held button.
    pressed: Option<usize>,
    ask: actions::Ask,
}
impl DockMenu<'_> {
    /// A colour or symbol gives in under the finger. (The engine's own press is made for larger
    /// buttons: on a sign this small it is a single pixel.)
    fn press(&mut self, event: Event, motion: Motion) -> Result<()> {
        let next = match event {
            Event::Press(key) => Some(key),
            Event::Activate(_) | Event::Release(_) | Event::Cancel | Event::Drag(..) => None,
            _ => return Ok(()),
        };
        if let Some(key) = std::mem::replace(&mut self.pressed, next) {
            self.host.press(key, false, 1., motion)?;
        }
        if let Some(key) = next {
            self.host.press(key, true, 0.85, motion)?;
        }
        Ok(())
    }
    /// A cell of the folder picker was clicked: its tile and new look, None when it had that one.
    fn pick(&mut self, ui: &Ui, key: usize, motion: Motion) -> Result<Option<(usize, Worn)>> {
        let Some((look, _)) = &mut self.ask.look else {
            return Ok(None);
        };
        let next = folder::choose(*look, key - menu::KEY);
        if next == *look {
            return Ok(None);
        }
        *look = next;
        wear(self.tone);
        self.host.animate_tree(self.card(ui)?, motion)?;
        Ok(Some((self.ask.slot, next)))
    }
    /// The volume follows the pointer, or plus and minus while it is lit. True: `event` was the
    /// slider's, and the menu stays.
    fn turn(&mut self, ui: &Ui, event: Event, motion: Motion) -> Result<bool> {
        let Some(i) = self.rows.iter().position(|r| r.level.is_some()) else {
            return Ok(false);
        };
        let slider = menu::KEY + i;
        let now = self.rows[i].level.unwrap_or_default();
        let there = |input: &Input| menu::level_at(input.position()[0]);
        let (to, glide) = match event {
            Event::Press(key) if key == slider => (there(&self.input), true),
            Event::Drag(key, ..) if key == slider => (there(&self.input), false),
            // + and = (the same key), then -
            Event::Character(43 | 61) if self.hot == Some(slider) => (now + 0.05, true),
            Event::Character(45) if self.hot == Some(slider) => (now - 0.05, true),
            Event::Activate(key) | Event::Release(key) => return Ok(key == slider),
            _ => return Ok(false),
        };
        let to = (to.clamp(0., 1.) * 100.).round() / 100.;
        if to == now {
            return Ok(true);
        }
        self.rows[i].level = Some(to);
        if let Some(own) = &self.ask.sound {
            own.volume(to);
        }
        if glide {
            self.host
                .fill_track_to(menu::LEVEL, to, 120., Curve::Out, motion)?;
        } else {
            self.host.fill_track(menu::LEVEL, to)?;
        }
        wear(self.tone);
        self.host.replace(menu::PERCENT, menu::percent(ui, to)?)?;
        Ok(true)
    }
    fn card(&self, ui: &Ui) -> Result<Node> {
        match self.ask.look {
            Some((look, usual)) => menu::looks(ui, look, usual, self.hot),
            None => menu::card(ui, &self.rows, self.hot),
        }
    }
}
struct Closing<'a> {
    _host: Host<'a>,
    done: Done,
    thumbs: Vec<Thumbnail>,
    /// How visible the pictures were when it began to leave.
    from: f32,
    /// Set by the first `pump` after it: that is what hands the plate's exit to the compositor.
    start: Option<Instant>,
    ms: f32,
}
impl<'a> Popups<'a> {
    fn hold(&self) -> Duration {
        self.clear.map_or(Duration::ZERO, |at| {
            at.saturating_duration_since(Instant::now())
        })
    }
    fn leaves(&mut self, motion: Motion) {
        let ms = fade_ms(Appear::EXIT.ms, motion);
        self.clear = Some(Instant::now() + Duration::from_secs_f32(ms / 1000.));
    }
    fn retire(&mut self, host: Host<'a>, key: usize, motion: Motion) {
        self.retire_with(host, key, (vec![], 0.), motion)
    }
    fn retire_with(
        &mut self,
        mut host: Host<'a>,
        key: usize,
        (thumbs, from): (Vec<Thumbnail>, f32),
        motion: Motion,
    ) {
        let exit = Appear {
            scale: 0.96,
            ..Appear::EXIT
        };
        if motion.instant {
            return;
        }
        let Ok(done) = host.batched(|h| h.transition(key, exit, true, motion)) else {
            return;
        };
        self.closing.push(Closing {
            _host: host,
            done,
            thumbs,
            from,
            start: None,
            ms: fade_ms(exit.ms, motion),
        });
        self.leaves(motion);
    }
    /// macOS's "poof" where a tile was dragged off the Dock (V1 `Puff`, 360 ms): seven
    /// puffs bloom outward from the pointer and fade.
    pub fn poof(&mut self, ui: &'a Ui, at: [i32; 2], motion: Motion) {
        const SIZE: u32 = 110;
        // A fixed spread (V1 used random jitter): angle, distance (DIP), radius (DIP).
        let puff = |n: usize| {
            let a = n as f32 * std::f32::consts::TAU / 7. + (n % 3) as f32 * 0.17;
            (a, 16. + (n * 3 % 10) as f32, 13 + n as u32 * 5 % 8)
        };
        if motion.instant || motion.fade {
            return;
        }
        let _ = (|| -> Result<()> {
            let mut puffs = vec![];
            for n in 0..7 {
                let (a, d, r) = puff(n);
                // Drawn at its final 1.2x size and place; the bloom starts at 0.4x in the middle.
                let side = r * 12 / 5;
                let ball = Node::leaf(
                    side,
                    side,
                    Paint::Rect {
                        argb: 0xd7ebebf0,
                        radius: side as f32 / 2.,
                        border: None,
                    },
                )?
                .keyed(100 + n);
                let c = SIZE as f32 / 2. - side as f32 / 2.;
                puffs.push((
                    (c + a.cos() * d) as u32,
                    (c + a.sin() * d) as u32,
                    Node::leaf(side, side, Paint::Empty)?
                        .transparent()
                        .keyed(10 + n)
                        .with_children(vec![(0, 0, ball)])?,
                ));
            }
            let tree = Node::leaf(SIZE, SIZE, Paint::Empty)?
                .transparent()
                .keyed(1)
                .with_children(puffs)?;
            let mut host = ui.host(Kind::Overlay, &tree, 0, false)?;
            let half = (SIZE as f32 * host.scale() / 2.) as i32;
            host.place([at[0] - half, at[1] - half], 0., 0)?;
            host.show_inactive()?;
            let done = host.batched(|h| {
                for n in 0..7 {
                    let (a, d, _) = puff(n);
                    let bloom = Appear {
                        ms: 360.,
                        delay: 0.,
                        offset: [-a.cos() * d, -a.sin() * d],
                        scale: 0.33,
                        curve: Curve::Out,
                    };
                    h.transition(10 + n, bloom, false, motion)?;
                    let vanish = Appear {
                        ms: 360.,
                        offset: [0., 0.],
                        scale: 1.,
                        ..Appear::EXIT
                    };
                    h.transition(100 + n, vanish, true, motion)?;
                }
                Ok(())
            })?;
            self.closing.push(Closing {
                _host: host,
                done,
                thumbs: vec![],
                from: 0.,
                start: None,
                ms: 0.,
            });
            Ok(())
        })();
    }
    fn close_preview(&mut self, motion: Motion) {
        if let Some(Preview {
            thumbs,
            visible,
            host,
            ..
        }) = self.preview.take()
        {
            // The live pictures fade out with the plate, one DWM step per frame, from where
            // they are: over a plate still waiting to come in they stay clear.
            self.retire_with(host, 1, (thumbs, visible), motion)
        }
    }
    fn close_panel(&mut self, motion: Motion) {
        if let Some(Panel {
            focus, host, files, ..
        }) = self.panel.take().map(Panel::small)
        {
            drop(focus);
            let seen = files.into_iter().filter(|f| f.image.is_some());
            self.last = seen.take(PAGE).collect();
            let key = root(&host);
            self.retire(host, key, motion)
        }
    }
    /// A modal menu opens: no tooltip or window preview stays drawn over it.
    pub fn quiet(&mut self, motion: Motion) {
        self.timer = None;
        self.close_preview(motion);
        self.close_tip(motion);
    }
    /// Everything goes (the Dock hid): only the stack's pictures are kept.
    pub(super) fn reset(&mut self) {
        let last = std::mem::take(&mut self.last);
        *self = Self::default();
        self.last = last;
        self.gone = Some(Instant::now());
    }
    fn close_tip(&mut self, motion: Motion) {
        let Some((_, mut host)) = self.tip.take() else {
            return;
        };
        let done = if motion.instant {
            host.park();
            None
        } else {
            let exit = Appear {
                scale: 0.96,
                ..Appear::EXIT
            };
            let Ok(done) = host.batched(|h| h.transition(1, exit, true, motion)) else {
                return;
            };
            if let Some(strip) = &self.strip {
                let _ = strip.pivot(&host);
            }
            self.leaves(motion);
            Some(done)
        };
        self.spare_tip = Some((host, done));
    }
    /// Create the cloaked overlay once, outside the pointer path. Like the
    /// other popups it is dropped when the Dock hides or a game takes over.
    fn warm_tip(&mut self, ui: &'a Ui, edge: Edge, s: &Scene) -> Result<()> {
        if s.slots.is_empty() {
            return Ok(());
        }
        let (mut strip, card) = TipStrip::page(ui, s, edge, tip_span(edge, s.host.scale()), 0)?;
        let host = ui.host(Kind::Overlay, &card, 0, false)?;
        strip.select(&host, 0, TIP_WIDTH as f32 / 2.)?;
        host.park();
        self.strip = Some(strip);
        self.spare_tip = Some((host, None));
        Ok(())
    }

    /// Step the live thumbnails' opacity with their plate's fade; true while any is fading.
    pub(super) fn fade_thumbnails(&mut self, motion: Motion, position: f32) -> bool {
        let mut moving = false;
        if let Some(p) = &mut self.preview {
            // A slow registration can finish after the plate has landed; a quick one waits
            // for the plate, which waits for the card before it.
            if p.card.as_ref().is_some_and(Done::finished) {
                p.card = None;
                p.opened = Instant::now();
            }
            if let Ok(live) = p.handles.try_recv() {
                p.thumbs = live;
                p.opened = Instant::now();
            }
            // Scrubbing across a running tile highlights its corresponding
            // window. Keep every neighbour visible and its resting centre fixed.
            if p.thumbs.len() > 1 {
                let count = p.thumbs.len();
                let hot = p
                    .hot
                    .and_then(|key| preview_action(key, count))
                    .map_or_else(
                        || ((position * count as f32) as usize).min(count - 1),
                        |(i, _)| i,
                    );
                let now = Instant::now();
                let dt = p
                    .last
                    .map_or(1. / 120., |last| now.duration_since(last).as_secs_f32());
                let gain = motion::follow_gain(dt, motion.speed);
                for (i, (thumb, scale)) in p.thumbs.iter().zip(&mut p.scales).enumerate() {
                    let target = if motion.fade || motion.instant || i == hot {
                        1.
                    } else {
                        0.73
                    };
                    if *scale != target {
                        motion::follow(scale, target, gain, &mut moving);
                        let _ = thumb.fit_fraction(*scale);
                    }
                }
                p.last = moving.then_some(now);
            }
            let ms = fade_ms(160., motion);
            let t = if ms > 0. {
                p.opened.elapsed().as_secs_f32() * 1000. / ms
            } else {
                1.
            };
            if !p.thumbs.is_empty() && p.card.is_none() && p.visible < 1. {
                // Same curve and length as the plate's opening fade.
                p.visible = if t < 1. { Curve::Out.at(t) } else { 1. };
                fade(&p.thumbs, p.visible);
                moving |= t < 1.;
            }
        }
        for c in &mut self.closing {
            if c.thumbs.is_empty() {
                continue;
            }
            let since = c.start.map_or(Duration::ZERO, |start| start.elapsed());
            let t = since.as_secs_f32() * 1000. / c.ms.max(1.);
            fade(&c.thumbs, c.from * (1. - Curve::Leave.at(t)));
            if t >= 1. {
                c.thumbs.clear();
            } else {
                moving = true;
            }
        }
        moving
    }
    /// The name stays over its icon in every frame the wave moves it, also on its way out. Right
    /// after `Scene::tick`, so both go to the compositor in one commit.
    fn follow_icon(&mut self, s: &Scene, motion: Motion) -> Result<()> {
        let host = match (&mut self.tip, &mut self.spare_tip) {
            (Some((_, host)), _) | (None, Some((host, Some(_)))) => host,
            _ => return Ok(()),
        };
        let (Some(strip), Some(center)) = (&mut self.strip, s.center(self.named)) else {
            return Ok(());
        };
        // An app came or went: the name glides to the new place on the icons' own spring.
        if strip.moved(s) {
            host.animate_tree(strip.tree()?, motion)?;
        }
        strip
            .active
            .map_or(Ok(()), |i| strip.select(host, i, center))
    }
    fn show_tip(
        &mut self,
        ui: &'a Ui,
        s: &Scene,
        id: usize,
        edge: Edge,
        motion: Motion,
    ) -> Result<()> {
        let Some((i, slot)) = s.slots.iter().enumerate().find(|(_, v)| v.id == id) else {
            return Ok(());
        };
        let scale = s.host.scale();
        let axis = usize::from(edge != Edge::Bottom);
        if self.tip.as_ref().is_some_and(|(shown, _)| *shown == id) {
            return Ok(());
        }
        let target = stand(s, id, edge, NAME_GAP).ok_or("tile")?;
        let center = s.center(id).ok_or("tile")?;
        self.named = id;
        let span = tip_span(edge, scale);
        let mut label = self
            .strip
            .as_ref()
            .and_then(|strip| strip.lookup(edge, span, &slot.name));
        let mut fresh = None;
        if label.is_none() || (self.tip.is_none() && self.spare_tip.is_none()) {
            if let Some(strip) = &self.strip {
                wear(strip.tone);
            }
            let (strip, tree) = TipStrip::page(ui, s, edge, span, i)?;
            label = strip.lookup(edge, span, &slot.name);
            self.strip = Some(strip);
            fresh = Some(tree);
        } else if let Some(strip) = &mut self.strip
            && strip.moved(s)
        {
            fresh = Some(strip.tree()?);
        }
        let strip = self.strip.as_mut().ok_or("missing tooltip strip")?;
        let index = label.ok_or("missing tooltip label")?;
        if let Some((shown, host)) = &mut self.tip {
            if let Some(card) = fresh {
                host.set_tree(card)?;
            }
            strip.select(host, index, center)?;
            *shown = id;
            return Ok(());
        }
        let mut host = if let Some((mut host, _)) = self.spare_tip.take() {
            host.sync_dpi()?;
            if let Some(card) = fresh {
                host.set_tree(card)?;
            }
            host
        } else {
            ui.host(Kind::Overlay, &fresh.ok_or("missing tooltip")?, 0, false)?
        };
        let mut origin = popup_origin(host.window_extent()?, target, edge);
        origin[axis] = 0;
        host.place(origin, 0., 0)?;
        strip.active = None;
        strip.select(&host, index, center)?;
        wear(strip.tone);
        if dress(strip.pill_at(&host, origin)?, scale) {
            let (next, tree) = TipStrip::page(ui, s, edge, span, i)?;
            let index = next.lookup(edge, span, &slot.name);
            host.set_tree(tree)?;
            *strip = next;
            strip.select(&host, index.ok_or("missing tooltip label")?, center)?;
        }
        host.transition(1, opening(edge, 0.96, 150., 0.), false, motion)?;
        strip.pivot(&host)?;

        host.show_inactive()?;
        self.tip = Some((id, host));
        Ok(())
    }
    #[cfg(test)]
    pub fn tip_host(&self) -> Option<&Host<'a>> {
        self.tip.as_ref().map(|(_, h)| h)
    }
    /// A preview or stack panel is up (the Dock stays while it is).
    pub fn open(&self) -> bool {
        self.panel.is_some()
            || self.fixed.is_some()
            || self.preview.is_some()
            || self.menu.is_some()
    }
    fn close_fixed(&mut self, motion: Motion) {
        if let Some(FixedPanel {
            focus, host, waits, ..
        }) = self.fixed.take()
        {
            drop(focus);
            // (one that never came up has nothing to fade)
            if waits.is_none() {
                self.retire(host, 1, motion);
            }
        }
    }
    fn close_menu(&mut self, motion: Motion) {
        if let Some(DockMenu {
            focus, host, waits, ..
        }) = self.menu.take()
        {
            drop(focus);
            if waits.is_none() {
                self.retire(host, 2, motion);
            }
        }
    }
    /// The right-click menu: a glass card clear of the Dock and its magnified icons.
    pub fn open_menu(
        &mut self,
        ui: &'a Ui,
        s: &Scene,
        (ask, mut rows): (actions::Ask, Vec<menu::Row>),
        edge: Edge,
        motion: Motion,
    ) -> Result<()> {
        self.close_panel(motion);
        self.close_fixed(motion);
        self.close_menu(motion);
        self.loading = None;
        // The press that asked for this menu must not dismiss it.
        if let Some(away) = &self.away {
            away.watch(None);
        }
        let Some(target) = stand(s, ask.slot, edge, CARD_GAP) else {
            return Ok(());
        };
        let scale = s.host.scale();
        let screen = (preview::screen_height() as f32 / scale) as u32;
        menu::fit(&mut rows, screen.saturating_sub(s.size as u32 + 72));
        let (host, at) = menu_host(ui, target, edge, || match ask.look {
            Some((look, usual)) => menu::looks(ui, look, usual, None),
            None => menu::card(ui, &rows, None),
        })?;
        let cells = if ask.look.is_some() {
            0..folder::CELLS
        } else {
            0..rows.len()
        };
        let keys = cells
            .filter(|&i| rows.get(i).is_none_or(|r| r.id != 0))
            .map(|i| menu::KEY + i)
            .collect();
        self.menu = Some(DockMenu {
            tone: WORN.get(),
            focus: None,
            waits: Some(at),
            host,
            input: Input::default(),
            rows,
            keys,
            hot: None,
            pressed: None,
            ask,
        });
        Ok(())
    }
    /// A card or a name of ours is still on its way out.
    fn going(&self) -> bool {
        // (the poof lies on the Dock, clear of every card)
        self.closing.iter().any(|c| c.ms > 0.)
            || self.spare_tip.as_ref().is_some_and(|(_, d)| d.is_some())
    }
    /// Shows the menu that was asked for once nothing of ours is left in its place: no two texts
    /// lie on each other, and the glass sees what is really behind it, from its first frame on.
    fn rise(&mut self, ui: &Ui, edge: Edge, motion: Motion) -> Result<()> {
        if self.going() {
            return Ok(());
        }
        // Menu class, as the stack: 0.92 (0.94) -> 1 from the dock with a fade, 180 ms.
        if let Some(m) = &mut self.menu
            && let Some(at) = m.waits.take()
        {
            wear(m.tone);
            if dress(at, m.host.scale()) {
                m.tone = WORN.get();
                let card = m.card(ui)?;
                m.host.set_tree(card)?;
            }
            (m.host).transition(2, opening(edge, 0.92, 180., 0.), false, motion)?;
            m.focus = Some(m.host.show_menu()?);
        }
        if let Some(p) = &mut self.fixed
            && let Some(at) = p.waits.take()
        {
            wear(p.tone);
            if dress(at, p.host.scale()) {
                p.tone = WORN.get();
                p.host.set_tree(switches(ui, p.shown)?)?;
            }
            (p.host).transition(1, opening(edge, 0.94, 180., 0.), false, motion)?;
            p.focus = Some(p.host.show_menu()?);
        }
        Ok(())
    }
    /// The row picked in the menu since the last call.
    pub fn picked(&mut self) -> Option<(actions::Ask, usize)> {
        self.picked.take()
    }
    /// The look picked for a folder since the last call; its picker stays open for the next.
    pub fn looked(&mut self) -> Option<(usize, Worn)> {
        self.looked.take()
    }
    /// The Dock's own menu, over the divider `id` (`draw::SPLIT`).
    pub fn divider(
        &mut self,
        ui: &'a Ui,
        s: &Scene,
        id: usize,
        edge: Edge,
        motion: Motion,
    ) -> Result<()> {
        let Some(mut target) = stand(s, id - draw::SPLIT, edge, CARD_GAP) else {
            return Ok(());
        };
        let axis = usize::from(edge != Edge::Bottom);
        target[axis] -= (s.pitch / 2. * s.host.scale()) as i32;
        self.close_panel(motion);
        self.close_fixed(motion);
        self.close_menu(motion);
        self.loading = None;
        // The press that asked for this panel must not dismiss it.
        if let Some(away) = &self.away {
            away.watch(None);
        }
        let shown = visibility(s);
        let (host, at) = menu_host(ui, target, edge, || switches(ui, shown))?;
        self.fixed = Some(FixedPanel {
            tone: WORN.get(),
            focus: None,
            waits: Some(at),
            host,
            input: Input::default(),
            shown,
        });
        Ok(())
    }
    pub fn pump(&mut self, s: &mut Scene<'a>) -> Result<Option<(usize, Event)>> {
        let dock = (&mut s.input, &mut s.host, s.hits.as_slice());
        let event = if let Some(p) = &mut self.menu {
            Input::pump(&mut [dock, (&mut p.input, &mut p.host, &p.keys)])?
                .map(|(i, e)| (if i == 1 { 4 } else { i }, e))
        } else if let Some(p) = &mut self.fixed {
            Input::pump(&mut [dock, (&mut p.input, &mut p.host, &SWITCHES)])?
                .map(|(i, e)| (if i == 1 { 2 } else { i }, e))
        } else if let Some(p) = &mut self.panel {
            match p.typed() {
                Some(event) => Some((1, event)),
                None => Input::pump(&mut [dock, (&mut p.input, &mut p.host, &p.keys)])?,
            }
        } else if let Some(p) = &mut self.preview {
            Input::pump(&mut [dock, (&mut p.input, &mut p.host, &p.keys)])?
                .map(|(i, e)| (if i == 1 { 3 } else { i }, e))
        } else {
            Input::pump(&mut [dock])?
        };
        for c in &mut self.closing {
            c.start.get_or_insert_with(Instant::now);
        }
        Ok(event)
    }
    pub fn event(
        &mut self,
        ui: &'a Ui,
        s: &mut Scene,
        event: Option<(usize, Event)>,
        edge: Edge,
        date: bool,
        motion: Motion,
    ) -> Result<Duration> {
        self.fading = false;
        self.follow_icon(s, motion)
            .map_err(super::at("name follows"))?;
        // A divider has no name and no windows: a pointer on it is off every tile.
        let event = match event {
            Some((0, Event::Hover(Some(id)))) if id >= draw::SPLIT => Some((0, Event::Hover(None))),
            other => other,
        };
        if self.away.as_ref().is_some_and(click_away::Watcher::pressed)
            && dismisses(true, s.fx.hover, self.panel.as_ref().and(self.owner))
        {
            self.close_panel(motion);
            self.close_fixed(motion);
            self.close_menu(motion);
            self.loading = None;
        }
        let mut picked = None;
        if let Some(m) = &mut self.menu {
            let mut close = m.focus.as_ref().is_some_and(MenuFocus::lost)
                || matches!(event, Some((4, Event::Close)) | Some((0, Event::Press(_))));
            if let Some(hot) = menu::lit(event, m.hot) {
                m.hot = hot;
                // Enter runs the lit row, wherever the pointer or the arrows left it.
                m.input.set_navigation_focus(hot);
                wear(m.tone);
                m.host.animate_tree(m.card(ui)?, motion)?;
            }
            let turned = match event {
                Some((4, e)) => m.turn(ui, e, motion)?,
                _ => false,
            };
            if m.ask.look.is_some() {
                if let Some((4, e)) = event {
                    m.press(e, motion)?;
                }
                if let Some((4, Event::Activate(key))) = event {
                    self.looked = m.pick(ui, key, motion)?.or(self.looked.take());
                }
            } else if let Some((4, Event::Activate(key))) = event
                && !turned
            {
                picked = m.rows.get(key.wrapping_sub(menu::KEY)).map(|r| r.id);
                close = picked.is_some();
            }
            if close {
                // (one `if let` over both took the menu away also when no row was picked, so
                // Escape and a click elsewhere had nothing left to fade)
                if let Some(row) = picked
                    && let Some(m) = self.menu.take()
                {
                    drop(m.focus);
                    self.retire(m.host, 2, motion);
                    self.picked = Some((m.ask, row));
                } else {
                    self.close_menu(motion);
                }
            }
        }
        if let Some((host, pending)) = &mut self.spare_tip {
            if pending.as_ref().is_some_and(Done::finished) {
                host.park();
                *pending = None;
            }
        } else if self.tip.is_none() && event.is_none() && !s.away && s.host.visible() {
            let _ = self.warm_tip(ui, edge, s);
        }
        if let Some(p) = &mut self.fixed {
            if p.focus.as_ref().is_some_and(MenuFocus::lost)
                || matches!(event, Some((2, Event::Close)) | Some((0, Event::Press(_))))
            {
                self.close_fixed(motion);
            } else {
                // Only move a switch once the worker reports the changed slot.
                let next = visibility(s);
                if p.shown != next {
                    wear(p.tone);
                    let tree = switches(ui, next)?;
                    p.host.animate_tree(tree, motion)?;
                    p.shown = next;
                }
            }
        }
        let leaving = !self.closing.is_empty();
        self.closing.retain(|c| !c.done.finished());
        if self.open() || !self.closing.is_empty() {
            self.gone = None;
        } else if leaving {
            self.gone = Some(Instant::now());
        }
        let due = self.gone.map_or(IDLE, |t| REST.saturating_sub(t.elapsed()));
        if due.is_zero() && self.loading.is_none() {
            // Nobody opens another: its pictures go, and what Direct2D and the display driver
            // still hold of the closed windows.
            (self.gone, self.last) = (None, vec![]);
            ui.trim_closed_panel();
        }
        self.rise(ui, edge, motion).map_err(super::at("rise"))?;
        let mut wait = self
            .closing
            .iter()
            .map(|c| c.done.left())
            .min()
            .unwrap_or(IDLE)
            .min(if due.is_zero() { IDLE } else { due });
        // The pointer crosses a physical gap between Dock and preview. Keep
        // the original dwell timer alive so sibling changes still refresh.
        let crossing = matches!(event, Some((0, Event::Hover(None)))) && self.preview.is_some();
        // ... and back on the tile whose preview is still up: it just stays.
        let back = matches!(event, Some((0, Event::Hover(Some(id))))
            if self.timer.is_some_and(|(tile, _)| tile == id));
        let mut requested_page = None;
        if let Some(p) = &mut self.preview {
            if back {
                p.leave = None;
            }
            match event {
                Some((3, Event::Activate(key @ (PREVIOUS | NEXT)))) => {
                    requested_page = Some(p.page.step(key == NEXT))
                }
                Some((3, Event::Wheel(_, delta))) if delta != 0 => {
                    requested_page = Some(p.page.step(delta < 0))
                }
                Some((3, Event::Hover(key))) => {
                    p.leave = key.is_none().then(Instant::now);
                    for (id, hot) in [(p.hot, false), (key, true)] {
                        if let Some(id) = id.filter(|id| *id >= CLOSE) {
                            let _ = heat_cross(&p.host, id, hot, motion);
                        }
                    }
                    p.hot = key;
                }
                Some((3, Event::Activate(key))) => {
                    if let Some((index, command)) = preview_action(key, p.sources.len()) {
                        // Target the displayed snapshot, never a newly reordered slot.
                        // perform validates HWND, PID and executable before posting.
                        let app = &p.sources[index];
                        if command == glass_sys::desktop::dock::Command::Close {
                            glass_sys::mission::force::close_off_thread(vec![app.clone()]);
                        } else {
                            let _ = app.perform(command);
                        }
                        if key < CLOSE || p.sources.len() == 1 {
                            self.close_preview(motion);
                            self.timer = None;
                        }
                    }
                }
                Some((3, Event::Close)) => self.quiet(motion),
                _ if crossing && p.hot.is_none() => p.leave = Some(Instant::now()),
                _ => {}
            }
        }
        if let Some(start) = self.preview.as_ref().and_then(|p| p.leave) {
            let left = BRIDGE.saturating_sub(start.elapsed());
            if left.is_zero() {
                self.quiet(motion);
            } else {
                wait = wait.min(left);
            }
        }
        // Sliding on from an open preview shows the next one at once (V1).
        let was_preview = self.preview.is_some();
        // Same-slot motion drives magnification only. Resetting the dwell
        // timer here makes the name vanish and the preview never open.
        if let Some((0, ev)) = event
            && !crossing
            && !(back && was_preview)
            && !matches!(ev, Event::Move(_))
        {
            self.close_preview(motion);
            self.timer = None;
            if let Event::Hover(Some(id)) = ev
                && !self.open()
            {
                let has_windows = s
                    .slots
                    .iter()
                    .any(|v| v.id == id && v.item.windows.iter().any(|w| !w.tucked));
                let done = waited(was_preview, has_windows);
                self.timer = Some((id, Instant::now() - done));
                if done.is_zero() {
                    self.show_tip(ui, s, id, edge, motion)
                        .map_err(super::at("tip"))?;
                } else {
                    self.close_tip(motion);
                }
            } else {
                self.close_tip(motion);
            }
            if let Event::Activate(id) = ev {
                let again = toggles_off(
                    self.panel.as_ref().and(self.owner),
                    self.loading.as_ref().map(|l| l.0),
                    id,
                );
                self.close_panel(motion);
                self.loading = None;
                if !again
                    && let Some(slot) = s.slots.iter().find(|v| v.id == id)
                    && matches!(slot.item.key, Key::Folder(_) | Key::Fixed(Fixed::Downloads))
                {
                    let dir = match &slot.item.key {
                        Key::Folder(p) => Some(PathBuf::from(p)),
                        _ => shell::downloads().ok(),
                    };
                    let (tx, rx) = mpsc::channel();
                    let (wake, path) = (preview::wake(), dir.clone());
                    std::thread::spawn(move || {
                        let _ = tx.send(read(path, date));
                        wake()
                    });
                    self.loading = Some((id, (slot.name.clone(), dir), rx));
                }
            }
        }
        // A name shown while the files are read would lie on the stack: it goes first.
        if self.loading.is_some() {
            self.close_tip(motion)
        }
        // (as `rise`: not before what it replaces has gone)
        if !self.going()
            && let Some((id, dir, rx)) = &self.loading
            && let Ok(mut files) = rx.try_recv()
        {
            for old in std::mem::take(&mut self.last) {
                if let Some(f) = files.iter_mut().find(|f| f.path == old.path) {
                    f.image = old.image;
                }
            }
            let (id, dir) = (*id, dir.clone());
            if let Some(target) = stand(s, id, edge, CARD_GAP) {
                let panel = Panel::new(ui, target, edge, files, motion, dir, date);
                self.panel = Some(panel.map_err(super::at("stack"))?);
                self.owner = Some(id);
            }
            self.loading = None;
        }
        if let Some(panel) = &mut self.panel {
            self.timer = None;
            let e = event.and_then(|(i, e)| (i == 1).then_some(e));
            if let Some(delay) = panel
                .event(ui, e, motion)
                .map_err(super::at("stack event"))?
            {
                wait = wait.min(delay)
            } else {
                self.close_panel(motion)
            }
        }
        // The mouse hook is installed only while a panel is up.
        let watched = self
            .panel
            .as_ref()
            .map(|p| p.host.hwnd())
            .or_else(|| self.fixed.as_ref().map(|p| p.host.hwnd()))
            .or_else(|| self.menu.as_ref().map(|p| p.host.hwnd()));
        if watched.is_some() && self.away.is_none() {
            self.away = Some(click_away::Watcher::new(preview::wake()));
        }
        if let Some(away) = &self.away {
            away.watch(watched.map(|h| h.0 as isize));
        }
        let axis = usize::from(edge != Edge::Bottom);
        let fraction = self
            .timer
            .and_then(|(key, _)| s.areas.iter().find(|(id, _)| *id == key))
            .map_or(0., |(_, r)| {
                (s.input.position()[axis] - r[axis] as f32) / r[axis + 2].max(1) as f32
            });
        self.fading = self.fade_thumbnails(motion, fraction);
        if self.fading {
            wait = Duration::ZERO;
        }
        if let Some((id, start)) = self.timer {
            let elapsed = start.elapsed();
            if elapsed < HOVER {
                return Ok(wait.min(HOVER - elapsed));
            }
            if let Some(slot) = s.slots.iter().find(|v| v.id == id) {
                let max = (preview::display().width.saturating_sub(14) / 202).clamp(1, 5) as usize;
                // Compare borrowed identities. Only copy paths when a window
                // actually joins, leaves or changes order, not every frame.
                let visible = slot.item.windows.iter().filter(|w| !w.tucked);
                let index = requested_page
                    .unwrap_or_else(|| self.preview.as_ref().map_or(0, |p| p.page.index));
                let (page, offset) = PreviewPage::window(visible.clone().count(), max, index);
                let apps = visible.skip(offset).take(max);
                if apps.clone().next().is_none() {
                    if self.preview.is_some() {
                        self.timer = None;
                        self.close_preview(motion);
                    }
                } else if !self.preview.as_ref().is_some_and(|p| {
                    p.page == page
                        && p.sources
                            .iter()
                            .map(|a| (a.id, a.pid))
                            .eq(apps.clone().map(|a| (a.id, a.pid)))
                }) {
                    // The window previews replace the name tooltip.
                    self.close_tip(motion);
                    // Another page or window list: the card up now leaves like any other.
                    let held = self
                        .preview
                        .as_ref()
                        .is_some_and(|p| p.leave.is_some() || p.hot.is_some());
                    self.close_preview(motion);
                    let hold = self.hold();
                    let mut next = pictures(
                        ui,
                        stand(s, id, edge, CARD_GAP).ok_or("tile")?,
                        edge,
                        apps.cloned().collect(),
                        &slot.name,
                        motion,
                        page,
                        hold,
                    )
                    .map_err(super::at("previews"))?;
                    if held {
                        next.leave = Some(Instant::now());
                        wait = wait.min(BRIDGE);
                    }
                    self.preview = Some(next);
                }
            } else {
                self.close_preview(motion);
                self.timer = None
            }
        }
        if let Some((_, Some(done))) = &self.spare_tip {
            wait = wait.min(done.left());
        }
        if let Some(done) = self.preview.as_ref().and_then(|p| p.card.as_ref()) {
            wait = wait.min(done.left());
        }
        Ok(wait)
    }
}
pub fn live_proof<'a>(ui: &'a Ui, scene: &mut Scene<'a>, motion: Motion) -> Result<()> {
    let id = scene.keys[1];
    let app = &mut scene.slots[1].item.windows[0];
    app.id = scene.host.hwnd().0 as isize;
    app.pid = std::process::id();
    app.path = std::env::current_exe()?.to_string_lossy().into_owned();
    let mut pop = Popups::default();
    let start = Instant::now();
    let mut event = Some((0, Event::Hover(Some(id))));
    loop {
        let delay = pop.event(ui, scene, event.take(), Edge::Bottom, true, motion)?;
        if pop.preview.is_some() {
            break;
        }
        event = Some((0, Event::Move(id)));
        Input::wait(&scene.host, delay.min(Duration::from_millis(20)))?;
        Input::pump(&mut [(&mut scene.input, &mut scene.host, &scene.keys)])?;
        if start.elapsed() > Duration::from_secs(1) {
            return Err("preview timeout".into());
        }
    }
    let created = start.elapsed().as_millis();
    let thumbs = pop
        .preview
        .as_ref()
        .ok_or("preview")?
        .handles
        .recv_timeout(Duration::from_secs(1))?;
    let ready = start.elapsed().as_millis();
    let count = thumbs.len();
    // Keep the first registration alive while its group gains and loses a sibling.
    let sibling = ui.host(Kind::Popup, &plate(120, 80)?, 100, false)?;
    let mut second = scene.slots[1].item.windows[0].clone();
    second.id = sibling.hwnd().0 as isize;
    scene.slots[1].item.windows.push(second);
    pop.event(ui, scene, None, Edge::Bottom, true, motion)?;
    let pair = pop
        .preview
        .as_ref()
        .ok_or("missing group")?
        .handles
        .recv_timeout(Duration::from_secs(1))?;
    if pair.len() != 2 {
        return Err("group registration".into());
    }
    scene.slots[1].item.windows.pop();
    drop(sibling);
    pop.event(ui, scene, None, Edge::Bottom, true, motion)?;
    let remaining = pop
        .preview
        .as_ref()
        .ok_or("missing sibling")?
        .handles
        .recv_timeout(Duration::from_secs(1))?;
    if remaining.len() != 1 {
        return Err("stale preview".into());
    }
    drop((thumbs, pair, remaining));
    pop.event(
        ui,
        scene,
        Some((0, Event::Hover(None))),
        Edge::Bottom,
        true,
        motion,
    )?;
    if pop.preview.is_none() {
        return Err("lost preview crossing the gap".into());
    }
    pop.event(
        ui,
        scene,
        Some((3, Event::Hover(Some(CLOSE)))),
        Edge::Bottom,
        true,
        motion,
    )?;
    if pop.preview.as_ref().is_none_or(|p| p.leave.is_some()) {
        return Err("close button did not hold preview".into());
    }
    pop.event(
        ui,
        scene,
        Some((3, Event::Close)),
        Edge::Bottom,
        true,
        motion,
    )?;
    std::fs::write(
        "hover.txt",
        format!(
            "created_ms={created} ready_ms={ready} count={count} group=2,1 released={} END",
            pop.preview.is_none()
        ),
    )?;
    if pop.preview.is_some() || count != 1 || !(400..=500).contains(&ready) {
        return Err("hover".into());
    }
    Ok(())
}
fn downloads(total: usize, page: usize) -> Head<'static> {
    Head {
        title: "Downloads",
        total,
        page,
        ..Head::default()
    }
}
pub fn proof(ui: &Ui) -> Result<()> {
    let files: Vec<_> = (0..12)
        .map(|i| Entry {
            path: PathBuf::from(format!("Example {i}.txt")),
            image: None,
        })
        .collect();
    for (name, count, look) in [
        ("empty", 0, false),
        ("fan", 4, false),
        ("grid", 12, false),
        ("look", 1, true),
    ] {
        let tree = card(ui, &files[..count], &downloads(count, 0), Some(0), look)?;
        let (w, h) = tree.size();
        glass_ui::diagnostics::png(
            Path::new(&format!("dock-{name}.png")),
            w,
            h,
            ui.offscreen(&tree, 100)?,
        )?;
    }
    let motion = Motion::resolve(Preset::Default, "layout", |_| None, true, false, false);
    let tree = card(ui, &files, &downloads(files.len(), 0), None, false)?;
    let (frame, rect) = framed(tree, resting(Edge::Bottom), Edge::Bottom)?;
    let mut panel = Panel {
        tone: Tone::Dark,
        focus: None,
        card: rect,
        reshaping: None,
        host: ui.host(Kind::Popup, &frame, 100, false)?,
        input: Input::default(),
        keys: (10..22).collect(),
        files,
        offset: 0,
        choice: None,
        button: None,
        over: None,
        look: false,
        reader: None,
        go: None,
        lift: lift::Lift::default(),
        spot: None,
        large: None,
        larger: None,
        at: [0; 2],
        reel: None,
        slide: 0.,
        bar: None,
        start: look::windows,
        inset: resting(Edge::Bottom),
        menu: None,
        held: false,
        down: None,
        clicked: None,
        edge: Edge::Bottom,
        images: mpsc::channel().1,
        reading: false,
        growth: None,
        turns: 0,
        folder: None,
        title: "Downloads".into(),
        fresh: mpsc::channel().1,
        _watch: None,
    };
    for (ev, expected) in [
        (Event::Focus(10), false),
        (Event::Character(32), true),
        (Event::Focus(11), true),
        (Event::Close, false),
        (Event::Press(12), false),
    ] {
        let extent = panel.host.window_extent()?;
        panel.event(ui, Some(ev), motion)?;
        if panel.look != expected {
            return Err("look state".into());
        }
        // Quick Look grows inside a window that never moves or resizes under the FLIP.
        if panel.host.window_extent()? != extent {
            return Err("stack window resized".into());
        }
        // Only the card (or Quick Look) takes clicks; it sits against the dock.
        let [x, y, w, h] = panel.card;
        if x + w > look::BIG[0] || y + h != look::BIG[1] || (panel.look && w < 300) {
            return Err(format!("stack hit area {:?}", panel.card).into());
        }
    }

    panel.down = Some((12, Instant::now() - HOLD));
    panel.event(ui, None, motion)?;
    panel.event(ui, Some(Event::Activate(12)), motion)?;
    if !panel.look {
        return Err("hold release".into());
    }
    panel.files.truncate(4);
    panel.keys.truncate(4);
    panel.files[0].path = PathBuf::from("Long synthetic file name for clipping and ellipsis.txt");
    for reduced in [false, true] {
        let motion = Motion::resolve(Preset::Default, "layout", |_| None, !reduced, false, false);
        if reduced && !(motion.instant || motion.fade) {
            return Err("reduced".into());
        }
        for ev in [
            Event::Close,
            Event::Focus(10),
            Event::Character(32),
            Event::Close,
            Event::Context(13),
            // The menu's Quick Look row.
            Event::Activate(MENU + 1),
        ] {
            panel.event(ui, Some(ev), motion)?;
        }
        if !panel.look || panel.choice != Some(3) {
            return Err("fan".into());
        }
    }
    panel.event(ui, Some(Event::Close), motion)?;
    if panel.event(ui, Some(Event::Close), motion)?.is_some() {
        return Err("dismissal".into());
    }
    Ok(())
}

#[test]
fn partial_downloads_and_order() -> Result<()> {
    let dir = std::env::temp_dir().join(format!(
        "glass-dock-stack-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)?
            .as_nanos()
    ));
    std::fs::create_dir(&dir)?;
    let a = dir.join("a.txt");
    let z = dir.join("z.part");
    let file = std::fs::File::create(&a)?;

    file.set_modified(std::time::SystemTime::now() - Duration::from_secs(60))?;
    drop(file);
    std::fs::File::create(&z)?;
    assert!(read(Some(dir.clone()), false)[0].path == a);
    // Unfinished downloads are not listed (V1).
    for name in ["b.crdownload", "c.tmp", "d.partial"] {
        std::fs::File::create(dir.join(name))?;
    }
    let listed: Vec<_> = read(Some(dir.clone()), false)
        .into_iter()
        .map(|e| e.path)
        .collect();
    assert_eq!(listed, std::slice::from_ref(&a));
    for name in ["b.crdownload", "c.tmp", "d.partial"] {
        std::fs::remove_file(dir.join(name))?;
    }
    std::fs::remove_file(a)?;
    std::fs::remove_file(z)?;
    std::fs::remove_dir(dir)?;
    Ok(())
}

#[test]
#[ignore = "briefly opens two test-owned native windows, never targets external apps"]
fn live_close_only_our_second_window() -> Result<()> {
    let ui = Ui::new()?;
    let mut first = ui.host(Kind::Bar, &plate(120, 80)?, 0, false)?;
    let mut second = ui.host(Kind::Bar, &plate(120, 80)?, 0, false)?;
    first.show_inactive()?;
    second.show_inactive()?;
    let path = std::env::current_exe()?.to_string_lossy().into_owned();
    let apps = [&first, &second].map(|h| AppWindow {
        id: h.hwnd().0 as isize,
        pid: std::process::id(),
        path: path.clone(),
        aumid: None,
        minimized: false,
        foreground: false,
        tucked: false,
    });
    let motion = Motion::resolve(Preset::Default, "layout", |_| None, true, false, false);
    let mut preview = pictures(
        &ui,
        [1300, 1400, 80, 80],
        Edge::Bottom,
        apps.to_vec(),
        "Glass",
        motion,
        PreviewPage::window(2, 5, 0).0,
        Duration::ZERO,
    )?;
    let live = preview.handles.recv_timeout(Duration::from_secs(2))?;
    assert_eq!(live.len(), 2);
    if let Some(path) = std::env::var_os("DOCK_PREVIEW_PROOF") {
        fade(&live, 1.);
        std::thread::sleep(Duration::from_millis(350));
        let mut obs = glass_ui::diagnostics::Observer::new(&preview.host)?;
        let start = Instant::now();
        while !obs.save_fixture(std::path::Path::new(&path))? {
            Input::pump(&mut [(&mut preview.input, &mut preview.host, &[])])?;
            glass_ui::flush_frame()?;
            assert!(start.elapsed() < Duration::from_secs(2));
            std::thread::sleep(Duration::from_millis(10));
        }
    }
    let (i, cmd) = preview_action(CLOSE + 1, preview.sources.len()).ok_or("missing target")?;
    assert_eq!(preview.sources[i].id, second.hwnd().0 as isize);
    preview.sources[i].perform(cmd)?;
    let start = Instant::now();
    let mut a = Input::default();
    let mut b = Input::default();
    while second.visible() && start.elapsed() < Duration::from_secs(1) {
        Input::pump(&mut [(&mut a, &mut first, &[]), (&mut b, &mut second, &[])])?;
        std::thread::sleep(Duration::from_millis(5));
    }
    assert!(first.visible() && !second.visible());
    Ok(())
}

#[test]
fn a_short_last_page_keeps_the_glass_panel() -> Result<()> {
    let ui = Ui::new()?;
    let files: Vec<_> = (0..2)
        .map(|i| Entry {
            path: format!("file{i}").into(),
            image: None,
        })
        .collect();
    // The plate is the layer keyed 1.
    assert!(
        card(&ui, &files, &downloads(14, 1), None, false)?
            .rect_of(1)
            .is_some()
    );
    assert!(
        card(&ui, &files, &downloads(2, 0), None, false)?
            .rect_of(1)
            .is_none(),
        "a fan"
    );
    Ok(())
}

/// A stack in a hidden proof host: no window shown, no focus taken.
#[cfg(test)]
fn test_panel(ui: &Ui, count: usize) -> Result<Panel<'_>> {
    let files: Vec<_> = (0..count)
        .map(|i| Entry {
            path: PathBuf::from(format!("Example {i}.txt")),
            image: None,
        })
        .collect();
    let tree = card(
        ui,
        &files[..count.min(PAGE)],
        &downloads(count, 0),
        None,
        false,
    )?;
    let (frame, rect) = framed(tree, resting(Edge::Bottom), Edge::Bottom)?;
    Ok(Panel {
        tone: Tone::Dark,
        focus: None,
        card: rect,
        reshaping: None,
        host: ui.host(Kind::Popup, &frame, 100, false)?,
        input: Input::default(),
        keys: (10..10 + count.min(PAGE)).collect(),
        files,
        offset: 0,
        choice: None,
        button: None,
        over: None,
        look: false,
        reader: None,
        go: None,
        lift: lift::Lift::default(),
        spot: None,
        large: None,
        larger: None,
        at: [0; 2],
        reel: None,
        slide: 0.,
        bar: None,
        start: look::tests::fake,
        inset: resting(Edge::Bottom),
        menu: None,
        held: false,
        down: None,
        clicked: None,
        edge: Edge::Bottom,
        images: mpsc::channel().1,
        reading: false,
        growth: None,
        turns: 0,
        folder: None,
        title: "Downloads".into(),
        fresh: mpsc::channel().1,
        _watch: None,
    })
}
#[test]
fn a_stack_pages_and_takes_new_downloads_while_open() -> Result<()> {
    let ui = Ui::new_proof()?;
    let motion = Motion::resolve(Preset::Default, "layout", |_| None, false, false, false);
    let mut panel = test_panel(&ui, 14)?;
    panel.event(&ui, Some(Event::Activate(ON)), motion)?;
    assert_eq!((panel.offset, panel.count()), (12, 2));
    assert!(panel.keys.contains(&BACK) && panel.keys.contains(&FOOTER));
    let (tx, fresh) = mpsc::channel();
    panel.fresh = fresh;
    let one = vec![Entry {
        path: "new.txt".into(),
        image: None,
    }];
    tx.send(one)?;
    panel.event(&ui, None, motion)?;
    assert_eq!((panel.offset, panel.count(), panel.files.len()), (0, 1, 1));
    assert!(!panel.keys.contains(&BACK));
    Ok(())
}
/// File names, on the grid's plate and on the fan's pills, are drawn beside the glass.
#[test]
fn file_names_carry_their_halo() -> Result<()> {
    let ui = Ui::new_proof()?;
    for count in [2, 14] {
        let files: Vec<_> = (0..2)
            .map(|i| Entry {
                path: format!("file{i}").into(),
                image: None,
            })
            .collect();
        let tree = card(&ui, &files, &downloads(count, 0), None, false)?;
        let host = ui.host(Kind::Popup, &tree, 200, false)?;
        let layer = host.layer(200)?;
        let drawn = layer.Children()?.First()?.Current()?.Size()?.X;
        assert!(drawn > layer.Size()?.X, "{count} files");
    }
    Ok(())
}
#[test]
fn right_click_opens_a_menu_and_the_footer_is_always_there() -> Result<()> {
    let ui = Ui::new_proof()?;
    let motion = Motion::resolve(Preset::Default, "layout", |_| None, false, false, false);
    for count in [0, 3, 30] {
        let files: Vec<_> = (0..count.min(PAGE))
            .map(|i| Entry {
                path: format!("file{i}").into(),
                image: None,
            })
            .collect();
        let tree = card(&ui, &files, &downloads(count, 0), None, false)?;
        assert!(tree.rect_of(FOOTER).is_some(), "Open folder, {count} files");
    }
    let mut panel = test_panel(&ui, 3)?;
    panel.event(&ui, Some(Event::Context(11)), motion)?;
    assert!(
        panel.menu.is_some() && !panel.look,
        "a menu, not Quick Look"
    );
    // Quick Look is its second row.
    panel.event(&ui, Some(Event::Activate(MENU + 1)), motion)?;
    assert!(panel.menu.is_none() && panel.look && panel.choice == Some(1));
    panel.event(&ui, Some(Event::Close), motion)?;
    panel.event(&ui, Some(Event::Context(12)), motion)?;
    assert!(panel.event(&ui, Some(Event::Close), motion)?.is_some());
    assert!(
        panel.menu.is_none(),
        "Escape leaves the menu, not the stack"
    );
    // The footer is not a file.
    panel.event(&ui, Some(Event::Press(FOOTER)), motion)?;
    panel.event(&ui, Some(Event::Context(FOOTER)), motion)?;
    assert!(panel.choice != Some(FOOTER - 10) && panel.menu.is_none() && !panel.look);
    Ok(())
}
#[test]
fn an_open_menu_stays_on_its_file_when_the_folder_grows() -> Result<()> {
    let ui = Ui::new_proof()?;
    let motion = Motion::resolve(Preset::Default, "layout", |_| None, false, false, false);
    let mut panel = test_panel(&ui, 3)?;
    panel.event(&ui, Some(Event::Context(11)), motion)?;
    let files = ["new", "Example 0.txt", "Example 1.txt", "Example 2.txt"]
        .map(|p| Entry {
            path: p.into(),
            image: None,
        })
        .into();
    assert!(panel.refresh(files));
    let (file, _) = panel.menu.expect("still open");
    assert_eq!(panel.files[file].path, PathBuf::from("Example 1.txt"));
    Ok(())
}
/// Tab to a footer button, then Space: the button's own action, never Quick Look of a file.
#[test]
fn space_on_a_footer_button_is_not_quick_look() -> Result<()> {
    let ui = Ui::new_proof()?;
    let motion = Motion::resolve(Preset::Default, "layout", |_| None, false, false, false);
    // (`folder` is None in a test panel, so "Open folder" opens nothing and just closes.)
    for count in [0, 3, 14] {
        let mut panel = test_panel(&ui, count)?;
        panel.rekey();
        panel.event(&ui, Some(Event::Focus(FOOTER)), motion)?;
        let left = panel.event(&ui, Some(Event::Character(32)), motion)?;
        assert!(left.is_none() && !panel.look, "{count} files");
    }
    let mut panel = test_panel(&ui, 14)?;
    panel.rekey();
    panel.event(&ui, Some(Event::Focus(ON)), motion)?;
    panel.event(&ui, Some(Event::Character(32)), motion)?;
    assert!(!panel.look && panel.offset == PAGE, "the next page");
    // The pointer back on a file: Space looks at that file again.
    panel.event(&ui, Some(Event::Focus(FOOTER)), motion)?;
    panel.event(&ui, Some(Event::Hover(Some(11))), motion)?;
    panel.event(&ui, Some(Event::Character(32)), motion)?;
    assert!(panel.look && panel.choice == Some(1));
    Ok(())
}
/// The pointer on a footer button: Space is not for the file chosen before, nor for the first.
#[test]
fn space_over_a_footer_button_opens_no_quick_look() -> Result<()> {
    let ui = Ui::new_proof()?;
    let motion = Motion::resolve(Preset::Default, "layout", |_| None, false, false, false);
    for count in [0, 3, 14] {
        let mut panel = test_panel(&ui, count)?;
        panel.rekey();
        panel.event(&ui, Some(Event::Hover(Some(FOOTER))), motion)?;
        let left = panel.event(&ui, Some(Event::Character(32)), motion)?;
        assert!(
            left.is_some() && !panel.look && panel.choice.is_none(),
            "{count} files"
        );
        // The engine lights and presses the button.
        let feels = panel.host.feedback(FOOTER);
        assert!(matches!(feels, glass_ui::Feedback::Engine(_)), "{feels:?}");
    }
    // The arrow keys then choose a file while the pointer rests on the button.
    let mut panel = test_panel(&ui, 14)?;
    panel.rekey();
    panel.event(&ui, Some(Event::Hover(Some(FOOTER))), motion)?;
    panel.event(&ui, Some(Event::Focus(11)), motion)?;
    panel.event(&ui, Some(Event::Character(32)), motion)?;
    assert!(panel.look && panel.choice == Some(1));
    Ok(())
}
/// Header, dots and buttons: a short last page keeps the card's size and every button's
/// place, and only the lit dot moves.
#[test]
fn a_stack_says_what_it_shows_and_its_buttons_stay_put() -> Result<()> {
    let ui = Ui::new_proof()?;
    let files: Vec<_> = (0..PAGE)
        .map(|i| Entry {
            path: format!("file{i}").into(),
            image: None,
        })
        .collect();
    let first = card(&ui, &files, &downloads(14, 0), None, false)?;
    let last = card(&ui, &files[..2], &downloads(14, 1), None, false)?;
    assert_eq!(first.size(), last.size());
    assert_eq!(first.size(), (ROOM[0], ROOM[1]));
    for key in [FOOTER, BACK, ON, DOT, DOT + 1] {
        assert!(first.rect_of(key).is_some() && first.rect_of(key) == last.rect_of(key));
    }
    assert!(first.rect_of(LIT) != last.rect_of(LIT));
    assert!(last.rect_of(LIT) == last.rect_of(DOT + 1));
    // The most dots there are still end before "Open folder".
    let many = card(&ui, &files, &downloads(40 * PAGE, 20), None, false)?;
    let edge = |key| many.rect_of(key).expect("a button");
    assert!(edge(ON)[0] + edge(ON)[2] < edge(FOOTER)[0]);
    let one = card(&ui, &files[..5], &downloads(5, 0), None, false)?;
    assert!(one.rect_of(LIT).is_none() && one.rect_of(BACK).is_none());
    Ok(())
}
/// A preview on a hidden host, with one picture of a hidden window: nothing shows.
#[cfg(test)]
fn hidden_preview<'a>(ui: &'a Ui, delay: f32, motion: Motion) -> Result<Preview<'a>> {
    let tile = Node::leaf(192, 142, Paint::Empty)?.keyed(TILE);
    let tree = plate(216, 166)?.with_children(vec![(PAD, PAD, tile)])?;
    let mut host = ui.host(Kind::Popup, &tree, 200, false)?;
    let source = ui.host(Kind::Popup, &plate(120, 80)?, 100, false)?;
    let app = AppWindow {
        id: source.hwnd().0 as isize,
        pid: std::process::id(),
        path: std::env::current_exe()?.to_string_lossy().into_owned(),
        aumid: None,
        minimized: false,
        foreground: false,
        tucked: false,
    };
    let thumb = shell::live(host.hwnd().0 as isize, &app, [24, 92, 384, 216])?;
    let (tx, handles) = mpsc::sync_channel(1);
    tx.send(vec![thumb])?;
    host.transition(1, opening(Edge::Bottom, 0.94, 160., delay), false, motion)?;
    let card = starts(&mut host, TILE, delay, motion)?;
    Ok(Preview {
        page: PreviewPage::default(),
        handles,
        thumbs: vec![],
        host,
        sources: vec![],
        input: Input::default(),
        keys: vec![],
        hot: None,
        leave: None,
        card: Some(card),
        opened: Instant::now(),
        visible: 0.,
        scales: [1.; 5],
        last: None,
    })
}
/// The window picture is another plane than its card: it never shows while the card does not.
#[test]
fn a_window_picture_never_stands_without_its_card() -> Result<()> {
    let ui = Ui::new_proof()?;
    let mut motion = Motion::resolve(Preset::Default, "layout", |_| None, true, false, false);
    for fade in [false, true] {
        motion.fade = fade;
        let mut pop = Popups {
            preview: Some(hidden_preview(&ui, 120., motion)?),
            ..Default::default()
        };
        // A slow pass: the compositor has not even been handed the plate's entrance.
        std::thread::sleep(Duration::from_millis(200));
        pop.fade_thumbnails(motion, 0.);
        let p = pop.preview.as_ref().ok_or("preview")?;
        assert!(p.thumbs.len() == 1 && p.visible == 0., "{}", p.visible);
        // Its first frame starts the picture, which then fades in all the way.
        let start = Instant::now();
        let (mut began, mut seen) = (None, vec![]);
        while start.elapsed() < Duration::from_secs(2) {
            Input::pump(&mut [])?;
            pop.fade_thumbnails(motion, 0.);
            let p = pop.preview.as_ref().ok_or("preview")?;
            if p.card.is_none() {
                began.get_or_insert(start.elapsed());
                seen.push(p.visible);
            }
            if p.visible == 1. {
                break;
            }
            glass_ui::flush_frame()?;
        }
        let began = began.ok_or("the card never came")?.as_millis();
        assert!(began >= if fade { 0 } else { 110 }, "{began} ms");
        assert!(seen.is_sorted() && seen.len() > 5 && seen.last() == Some(&1.));
        // Leaving, it goes from where it was, and only once the plate's exit is on its way.
        pop.close_preview(motion);
        std::thread::sleep(Duration::from_millis(200));
        assert!(pop.fade_thumbnails(motion, 0.));
        let c = pop.closing.last().ok_or("closing")?;
        assert!(c.from == 1. && c.start.is_none() && c.thumbs.len() == 1);
    }
    // Left before the card came in: its picture never comes up either.
    motion.fade = false;
    let mut pop = Popups {
        preview: Some(hidden_preview(&ui, 120., motion)?),
        ..Default::default()
    };
    pop.fade_thumbnails(motion, 0.);
    pop.close_preview(motion);
    let c = pop.closing.last().ok_or("closing")?;
    assert!(c.thumbs.len() == 1 && c.from == 0.);
    Ok(())
}
/// Quick Look from a fan, which has no glass of its own: its card is there before the last of
/// the other files has gone, so the chosen one never floats alone on the desktop.
#[test]
fn quick_look_brings_its_card_with_the_picture() -> Result<()> {
    let ui = Ui::new_proof()?;
    let motion = Motion::resolve(Preset::Default, "layout", |_| None, true, false, false);
    let mut panel = test_panel(&ui, 3)?;
    panel.choice = Some(0);
    let mut observer = glass_ui::diagnostics::Observer::proof(&panel.host)?;
    let out = std::env::var_os("DOCK_LOOK_PROOF").map(PathBuf::from);
    // How much of the window is drawn at all, frame by frame.
    let mut watch = |ms, name: &str| -> Result<Vec<usize>> {
        let (start, mut seen) = (Instant::now(), vec![]);
        while start.elapsed() < Duration::from_millis(ms) {
            Input::pump(&mut [])?;
            let at = start.elapsed().as_millis();
            let path = out.as_ref().map(|d| d.join(format!("{name}-{at:03}.png")));
            observer.inspect_fixture(path.as_deref(), |_, _, px| {
                seen.push(px.as_chunks::<4>().0.iter().filter(|p| p[3] > 25).count());
            })?;
            glass_ui::flush_frame()?;
        }
        Ok(seen)
    };
    let fan = *watch(300, "fan")?.last().ok_or("no fan")?;
    panel.event(&ui, Some(Event::Character(32)), motion)?;
    assert!(panel.look);
    let look = watch(600, "look")?;
    assert!(look.len() > 5 && look.last().is_some_and(|n| *n > 2 * fan));
    // (its glass waited 7 or 8 frames before; it takes 1 or 2 to come up)
    let bare = look.iter().filter(|n| **n < 4 * fan).count();
    assert!(bare <= 4, "{fan}, then {look:?}");
    Ok(())
}
/// Every window has one text, its own: no line with the app's name over them. The tiles, their
/// pictures and their round close buttons stand the same way in from every side of the card.
#[test]
fn a_preview_says_one_thing_per_window() -> Result<()> {
    assert_eq!(tile_label(Some("Notes".into()), "Editor"), "Notes");
    assert_eq!(tile_label(None, "Editor"), "Editor");
    let ui = Ui::new_proof()?;
    let window = |minimized| AppWindow {
        id: 0,
        pid: 0,
        path: String::new(),
        aumid: None,
        minimized,
        foreground: false,
        tucked: false,
    };
    let out = std::env::var_os("DOCK_CARD_PROOF").map(PathBuf::from);
    let motion = Motion::resolve(Preset::Default, "layout", |_| None, true, false, false);
    for (n, pages) in [(1, 1), (2, 1), (2, 2)] {
        let page = PreviewPage { index: 0, pages };
        let apps = [window(false), window(true)];
        let (tree, _) = preview_card(&ui, &apps[..n], "Editor", page)?;
        let (w, h) = tree.size();
        assert_eq!(h, if pages > 1 { 192 } else { 166 });
        if pages == 1 {
            assert_eq!(tree.children().len(), n, "only the tiles");
        }
        let tile = tree.rect_of(TILE).ok_or("tile")?;
        assert_eq!([tile[0], tile[1]], [PAD, PAD], "no band over the tiles");
        let last = tree.rect_of(CLOSE + n - 1).ok_or("close")?;
        assert_eq!([last[1], w - last[0] - last[2]], [PAD, PAD], "even");
        assert!(last[1] + last[3] <= PICTURE, "over the picture");
        let node = tree.children().iter().find(|c| c.key() == Some(TILE));
        let node = node.ok_or("tile node")?;
        assert_eq!(node.children().len(), 2, "one label and the button");
        assert!(
            node.accessibility()
                .is_some_and(|(name, _)| name == "Editor")
        );
        // At rest, then with the pointer on the last close button.
        let Some(out) = &out else { continue };
        let host = ui.host(Kind::Popup, &tree, 200, false)?;
        rest_crosses(&host, n)?;
        let mut eye = glass_ui::diagnostics::Observer::proof(&host)?;
        for state in ["rest", "hover"] {
            if state == "hover" {
                heat_cross(&host, CLOSE + n - 1, true, motion)?;
            }
            let start = Instant::now();
            while start.elapsed() < Duration::from_millis(300) {
                Input::pump(&mut [])?;
                eye.save_fixture(&out.join(format!("card-{n}-{pages}-{state}.png")))?;
                glass_ui::flush_frame()?;
            }
        }
    }
    Ok(())
}
/// Under the pointer the close button is red with a white cross in both looks: no dark cross with
/// a pale halo is left on it. (`DOCK_CARD_PROOF` saves the pictures.)
#[test]
fn the_close_cross_is_white_on_red() -> Result<()> {
    let ui = Ui::new_proof()?;
    let motion = Motion::resolve(Preset::Default, "layout", |_| None, true, false, false);
    let app = AppWindow {
        id: 0,
        pid: 0,
        path: String::new(),
        aumid: None,
        minimized: false,
        foreground: false,
        tucked: false,
    };
    let out = std::env::var_os("DOCK_CARD_PROOF").map(PathBuf::from);
    let was = WORN.get();
    for tone in [Tone::Light, Tone::Dark] {
        wear(tone);
        let one = PreviewPage { index: 0, pages: 1 };
        let (tree, keys) = preview_card(&ui, std::slice::from_ref(&app), "Editor", one)?;
        let button = tree.rect_of(CLOSE).ok_or("close")?;
        assert!(tree.rect_of(HOT) == Some(button) && button[2..] == [28, 28]);
        assert!(!keys.contains(&HOT), "hits stay on the button");
        let host = ui.host(Kind::Popup, &tree, 200, false)?;
        rest_crosses(&host, 1)?;
        let mut eye = glass_ui::diagnostics::Observer::proof(&host)?;
        let [x, y, side, _] = button.map(|v| (v as f32 * host.scale()) as u32);
        // How many of the button's pixels are near white, dark, and red.
        let mut look = |name: &str| -> Result<[usize; 3]> {
            let (start, mut seen) = (Instant::now(), None);
            while start.elapsed() < Duration::from_millis(400) {
                Input::pump(&mut [])?;
                let path = (out.as_ref()).map(|d| d.join(format!("cross-{tone:?}-{name}.png")));
                eye.inspect_fixture(path.as_deref(), |w, _, px| {
                    let mut n = [0; 3];
                    for (i, p) in px.as_chunks::<4>().0.iter().enumerate() {
                        let at = [i as u32 % w, i as u32 / w];
                        // (its corners lie outside the circle)
                        let off = [at[0] as f32 - x as f32, at[1] as f32 - y as f32]
                            .map(|v| v + 0.5 - side as f32 / 2.);
                        if off[0].hypot(off[1]) > side as f32 / 2. - 2. {
                            continue;
                        }
                        n[0] += usize::from(p[..3].iter().all(|v| *v > 230));
                        n[1] += usize::from(p[..3].iter().all(|v| *v < 90));
                        n[2] += usize::from(p[2] > 180 && p[1] < 80 && p[0] < 100);
                    }
                    seen = Some(n);
                })?;
                glass_ui::flush_frame()?;
            }
            Ok(seen.ok_or("no frame")?)
        };
        let rest = look("rest")?;
        assert_eq!(rest[2], 0, "{tone:?} at rest: {rest:?}");
        heat_cross(&host, CLOSE, true, motion)?;
        let hot = look("hover")?;
        let most = (side * side / 2) as usize;
        assert!(
            hot[0] > 10 && hot[1] == 0 && hot[2] > most,
            "{tone:?}: {hot:?}"
        );
        heat_cross(&host, CLOSE, false, motion)?;
        assert_eq!(look("after")?, rest, "{tone:?}");
    }
    wear(was);
    Ok(())
}
/// A closed menu is seen going: it fades over several frames, and its window stays until then.
#[test]
fn a_dock_menu_fades_out() -> Result<()> {
    // The app's right-click menu (layer 2) and "Show in Dock" (layer 1).
    let ui = Ui::new_proof()?;
    for key in [2, 1] {
        fades_out(&ui, key)?;
    }
    Ok(())
}
#[cfg(test)]
fn fades_out(ui: &Ui, key: usize) -> Result<()> {
    let motion = Motion::resolve(Preset::Default, "layout", |_| None, true, false, false);
    let rows = &menu::rows(None, &[], [true; 6])[..3];
    let card = |hot| match key {
        2 => menu::card(ui, rows, hot),
        _ => switches(ui, [hot.is_none(); 6]),
    };
    let mut host = ui.host(Kind::Popup, &card(None)?, 200, false)?;
    host.transition(key, opening(Edge::Bottom, 0.92, 180., 0.), false, motion)?;
    let mut observer = glass_ui::diagnostics::Observer::proof(&host)?;
    let out = std::env::var_os("DOCK_FADE_PROOF").map(PathBuf::from);
    // (Frames are saved only when asked for: writing each one takes longer than the fade.)
    let png = |n: u128| {
        out.as_ref()
            .map(|dir| dir.join(format!("menu-{key}-{n:03}.png")))
    };
    // How much of the window is drawn, frame by frame.
    let mut watch = |pop: &mut Popups, name| -> Result<Vec<u64>> {
        let (start, mut seen) = (Instant::now(), vec![]);
        while start.elapsed() < Duration::from_millis(500) {
            Input::pump(&mut [])?;
            pop.closing.retain(|c| !c.done.finished());
            let at = png(name + start.elapsed().as_millis());
            observer.inspect_fading(at.as_deref(), |_, _, px| {
                seen.push(px.as_chunks::<4>().0.iter().map(|p| u64::from(p[3])).sum());
            })?;
            glass_ui::flush_frame()?;
        }
        Ok(seen)
    };
    let mut pop = Popups::default();
    let whole = *watch(&mut pop, 0)?.last().ok_or("no menu")?;
    // The pointer lights a row on its way out, then a click elsewhere closes it.
    host.animate_tree(card(Some(menu::KEY + 1))?, motion)?;
    pop.retire(host, key, motion);
    assert_eq!(pop.closing.len(), 1, "it stays for its own exit");
    let left = watch(&mut pop, 500)?;
    let between = |n: &&u64| **n > whole / 20 && **n < whole * 19 / 20;
    assert!(
        left.iter().filter(between).count() >= 3 && pop.closing.is_empty(),
        "{whole}, then {left:?}"
    );
    Ok(())
}

/// A Dock of one folder and the picker of its look, both in hidden windows.
#[cfg(test)]
fn picker_proof(ui: &'static Ui, motion: Motion) -> Result<(Scene<'static>, DockMenu<'static>)> {
    let item = glass_core::dock::Item {
        key: Key::Folder(r"c:\test\one".into()),
        pinned: true,
        windows: vec![],
    };
    let slots = Cache::default().slots(vec![item], &HashMap::new());
    let style = (48, Material::default(), 0x182233);
    let s = Scene::present(ui, None, slots, style, Edge::Bottom, motion, true)?;
    let (mut ask, _) = (actions::Actions::default().menu(&s, s.keys[0])).ok_or("menu")?;
    ask.look = Some((Worn::default(), '\u{e8b7}'));
    let first = menu::looks(ui, Worn::default(), '\u{e8b7}', None)?;
    let m = DockMenu {
        tone: Tone::Dark,
        focus: None,
        waits: None,
        pressed: None,
        host: ui.host(Kind::Popup, &first, 200, false)?,
        input: Input::default(),
        rows: vec![],
        keys: vec![],
        hot: None,
        ask,
    };
    Ok((s, m))
}
/// Escape in a Dock menu or in the picker: it is seen going, like after a click. And what comes
/// next waits, hidden, until it has gone.
#[test]
fn escape_fades_a_dock_menu_and_the_next_one_waits() -> Result<()> {
    let ui: &'static Ui = Box::leak(Box::new(Ui::new_proof()?));
    let motion = Motion::resolve(Preset::Default, "layout", |_| None, true, false, false);
    let (mut s, m) = picker_proof(ui, motion)?;
    let mut eye = glass_ui::diagnostics::Observer::proof(&m.host)?;
    let mut pop = Popups {
        menu: Some(m),
        ..Default::default()
    };
    // How much of the picker is drawn, pass by pass of the Dock's own loop.
    let mut watch =
        |pop: &mut Popups<'static>, s: &mut Scene<'static>, first: Option<(usize, Event)>| {
            let (start, mut seen, mut first) = (Instant::now(), vec![], first);
            while start.elapsed() < Duration::from_millis(400) {
                let event = pop.pump(s)?.or(first.take());
                pop.event(ui, s, event, Edge::Bottom, true, motion)?;
                eye.inspect_fading(None, |_, _, px| {
                    seen.push(px.as_chunks::<4>().0.iter().map(|p| u64::from(p[3])).sum());
                })?;
                glass_ui::flush_frame()?;
            }
            Ok::<Vec<u64>, Box<dyn std::error::Error>>(seen)
        };
    let whole = *watch(&mut pop, &mut s, None)?.last().ok_or("a picker")?;
    let left = watch(&mut pop, &mut s, Some((4, Event::Close)))?;
    let between = |n: &&u64| **n > whole / 20 && **n < whole * 19 / 20;
    assert!(pop.menu.is_none() && pop.closing.is_empty());
    assert!(
        left.iter().filter(between).count() >= 3,
        "{whole}: {left:?}"
    );
    // A menu that replaces another.
    let (_, old) = picker_proof(ui, motion)?;
    pop.retire(old.host, 2, motion);
    let (_, mut next) = picker_proof(ui, motion)?;
    next.waits = Some([0, 0, 200, 200]);
    pop.menu = Some(next);
    pop.event(ui, &mut s, None, Edge::Bottom, true, motion)?;
    assert!(pop.going() && pop.menu.as_ref().is_some_and(|m| m.waits.is_some()));
    // Its turn comes with the end of the old one. (A hidden test window is then refused.)
    let start = Instant::now();
    let came = loop {
        let event = pop.pump(&mut s)?;
        if let Err(e) = pop.event(ui, &mut s, event, Edge::Bottom, true, motion) {
            break e;
        }
        assert!(start.elapsed() < Duration::from_secs(1), "it never came");
        glass_ui::flush_frame()?;
    };
    drop(came);
    assert!(!pop.going() && pop.menu.is_some_and(|m| m.waits.is_none()));
    Ok(())
}
/// The colour under the held button visibly gives in, and comes back.
#[test]
fn a_colour_gives_in_under_the_finger() -> Result<()> {
    let ui: &'static Ui = Box::leak(Box::new(Ui::new_proof()?));
    let motion = Motion::resolve(Preset::Default, "layout", |_| None, true, false, false);
    let (_s, mut m) = picker_proof(ui, motion)?;
    let mut eye = glass_ui::diagnostics::Observer::proof(&m.host)?;
    let key = menu::KEY + 2;
    let area = menu::looks(ui, Worn::default(), '\u{e8b7}', None)?.rect_of(key);
    let area = area
        .ok_or("a colour")?
        .map(|v| (v as f32 * m.host.scale()) as u32);
    let mut blue = |ms| -> Result<usize> {
        let (start, mut seen) = (Instant::now(), 0);
        while start.elapsed() < Duration::from_millis(ms) {
            Input::pump(&mut [])?;
            eye.inspect_fading(None, |w, _, px| {
                let [x, y, tw, th] = area;
                let on = |(n, v): (usize, &[u8; 4])| {
                    let (px, py) = (n as u32 % w, n as u32 / w);
                    let inside = px >= x && px < x + tw && py >= y && py < y + th;
                    inside && v[0] > v[2].saturating_add(60)
                };
                seen = (px.as_chunks::<4>().0.iter().enumerate())
                    .filter(|p| on(*p))
                    .count();
            })?;
            glass_ui::flush_frame()?;
        }
        Ok(seen)
    };
    let rest = blue(300)?;
    m.press(Event::Press(key), motion)?;
    let down = blue(300)?;
    m.press(Event::Release(key), motion)?;
    let up = blue(300)?;
    assert!(rest > 100 && down * 100 < rest * 80, "{rest} {down}");
    assert!(up.abs_diff(rest) * 20 < rest, "{rest} {up}");
    Ok(())
}
/// An opening stack shows no page icon for a file whose picture is on its way: it starts with
/// the pictures of the last time, and only a file that has none gets the icon in the end.
#[test]
fn a_stack_never_starts_with_blank_page_icons() -> Result<()> {
    let ui = Ui::new_proof()?;
    let motion = Motion::resolve(Preset::Default, "layout", |_| None, true, false, false);
    let mut p = test_panel(&ui, 5)?;
    let (tx, images) = mpsc::channel();
    (p.images, p.reading) = (images, true);
    p.event(&ui, Some(Event::Focus(10)), motion)?;
    assert!(p.host.layer(700).is_err() && p.host.layer(look::PLACE).is_err());
    let img = Image {
        width: 4,
        height: 4,
        pixels: vec![255; 64].into(),
    };
    tx.send((0, img))?;
    p.event(&ui, None, motion)?;
    assert!(p.host.layer(look::PLACE).is_ok() && p.host.layer(701).is_err());
    drop(tx);
    p.event(&ui, None, motion)?;
    assert!(p.host.layer(700).is_err() && p.host.layer(701).is_ok());
    // A new download reads the page again: the icons that show stay meanwhile.
    let kept = |f: &Entry| Entry {
        path: f.path.clone(),
        image: None,
    };
    let mut newer: Vec<_> = p.files.iter().map(kept).collect();
    newer.push(Entry {
        path: "new.txt".into(),
        image: None,
    });
    assert!(p.refresh(newer) && !p.reading);
    // What was read is there for the next opening.
    let mut pop = Popups {
        panel: Some(p),
        ..Default::default()
    };
    pop.close_panel(motion);
    assert_eq!(pop.last.len(), 1);
    assert!(pop.last[0].image.is_some());
    Ok(())
}

/// Clicks in "Colour and symbol": each goes to the tile, the ring moves, the picker stays.
#[test]
fn a_pick_in_the_folder_picker_goes_to_its_tile() -> Result<()> {
    let ui = Ui::new_proof()?;
    let motion = Motion::resolve(Preset::Default, "layout", |_| None, true, false, false);
    let key = Key::Folder(r"c:\test\one".into());
    let item = glass_core::dock::Item {
        key,
        pinned: true,
        windows: vec![],
    };
    let slots = Cache::default().slots(vec![item], &HashMap::new());
    let style = (48, Material::default(), 0x182233);
    let s = Scene::present(&ui, None, slots, style, Edge::Bottom, motion, true)?;
    let id = s.keys[0];
    let (mut ask, _) = actions::Actions::default().menu(&s, id).ok_or("menu")?;
    ask.look = Some((Worn::default(), '\u{e8b7}'));
    let first = menu::looks(&ui, Worn::default(), '\u{e8b7}', None)?;
    let mut m = DockMenu {
        tone: Tone::Dark,
        focus: None,
        waits: None,
        pressed: None,
        host: ui.host(Kind::Popup, &first, 100, false)?,
        input: Input::default(),
        rows: vec![],
        keys: vec![],
        hot: None,
        ask,
    };
    let ocean = Worn { tint: 2, symbol: 0 };
    assert_eq!(m.pick(&ui, menu::KEY + 2, motion)?, Some((id, ocean)));
    assert_eq!(m.pick(&ui, menu::KEY + 2, motion)?, None, "it has that one");
    let star = Worn { tint: 2, symbol: 1 };
    assert_eq!(m.pick(&ui, menu::KEY + 10, motion)?, Some((id, star)));
    assert_eq!(m.pick(&ui, menu::KEY, motion)?.map(|p| p.1.tint), Some(0));
    assert!(!m.host.visible());
    Ok(())
}
/// The volume of an open menu, turned by a press, a drag and the keyboard: to 55% at the end.
#[cfg(test)]
pub(super) fn slider_proof(
    ui: &Ui,
    ask: actions::Ask,
    rows: Vec<menu::Row>,
    motion: Motion,
) -> Result<()> {
    let first = menu::card(ui, &rows, None)?;
    let slider = menu::KEY + 1;
    let [x, y, w, h] = first.rect_of(slider).ok_or("a slider")?;
    let mut m = DockMenu {
        tone: Tone::Dark,
        focus: None,
        waits: None,
        pressed: None,
        host: ui.host(Kind::Popup, &first, 100, false)?,
        input: Input::default(),
        keys: vec![menu::KEY, slider],
        rows,
        hot: None,
        ask,
    };
    // Both ends of the track lie inside what answers the pointer.
    assert_eq!(menu::level_at(x as f32), 0.);
    assert_eq!(menu::level_at((x + w) as f32), 1.);
    assert_eq!(menu::level_at((x + w / 2) as f32), 0.5);
    let level = |m: &DockMenu| m.rows[1].level;
    let px = |v: u32| (v as f32 * m.host.scale()) as u32;
    let (mx, my) = (px(x + w / 2), px(y + h / 2));
    // (posted to this hidden window only)
    use glass_ui::diagnostics::{Gesture, post_fixture};
    post_fixture(&m.host, Gesture::Hover, mx, my)?;
    let over = m.input.poll(&mut m.host, &m.keys)?;
    assert!(over == Some(Event::Hover(Some(slider))), "the track");
    assert!(m.turn(ui, Event::Press(slider), motion)?);
    assert_eq!(level(&m), Some(0.5));
    // Letting go is no pick: the menu stays. A click on "Mute" is one.
    assert!(m.turn(ui, Event::Activate(slider), motion)?);
    assert!(!m.turn(ui, Event::Activate(menu::KEY), motion)?);
    // Plus and minus, only while the slider is lit.
    assert!(!m.turn(ui, Event::Character(43), motion)?);
    m.hot = Some(slider);
    m.turn(ui, Event::Character(45), motion)?;
    assert_eq!(level(&m), Some(0.45));
    m.turn(ui, Event::Character(43), motion)?;
    m.turn(ui, Event::Character(61), motion)?;
    assert_eq!(level(&m), Some(0.55));
    // Lit again by the pointer, it is drawn where it stands.
    let again = m.card(ui)?;
    m.host.animate_tree(again, motion)?;
    assert!(!m.host.visible());
    Ok(())
}

/// A closed stack gives its pictures back once nobody opens another, with one wake for it.
#[test]
fn nothing_of_a_closed_stack_is_kept() -> Result<()> {
    let ui = Ui::new_proof()?;
    let motion = Motion::resolve(Preset::Default, "layout", |_| None, false, false, false);
    let mut s = rest_scene(&ui, None)?;
    let pixels: std::sync::Arc<[u8]> = vec![200; 64 * 64 * 4].into();
    let holders = || std::sync::Arc::strong_count(&pixels) - 1;
    let mut pop = Popups::default();
    for _ in 0..3 {
        let mut p = test_panel(&ui, 5)?;
        for f in &mut p.files {
            f.image = Some(Image {
                width: 64,
                height: 64,
                pixels: pixels.clone(),
            });
        }
        p.choice = Some(0);
        for e in [Event::Character(32), Event::Close] {
            p.event(&ui, Some(e), motion)?;
        }
        assert!(holders() > 5);
        pop.panel = Some(p);
        pop.close_panel(motion);
        let start = Instant::now();
        let mut wait = Duration::ZERO;
        while start.elapsed() < Duration::from_millis(500) {
            Input::pump(&mut [])?;
            wait = pop.event(&ui, &mut s, None, Edge::Bottom, true, motion)?;
            Input::wait(&s.host, Duration::from_millis(10))?;
        }
        // Its window has gone; the next opening within half a minute has its pictures.
        assert!(pop.closing.is_empty() && pop.last.len() == 5);
        assert_eq!(holders(), 5);
        assert!(wait <= REST && wait > REST / 2, "{wait:?}");
    }
    pop.gone = pop.gone.and_then(|t| t.checked_sub(REST));
    let wait = pop.event(&ui, &mut s, None, Edge::Bottom, true, motion)?;
    assert_eq!((holders(), pop.last.len(), wait), (0, 0, IDLE));
    // The Dock hid with a stack up: the same.
    pop.last = vec![Entry {
        path: "a".into(),
        image: None,
    }];
    pop.reset();
    assert!(pop.gone.is_some() && pop.last.len() == 1);
    Ok(())
}
