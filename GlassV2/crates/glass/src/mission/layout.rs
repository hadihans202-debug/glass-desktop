use super::*;
use glass_ui::{Material, Node, Paint};

pub(super) const ROOT: usize = 1;
const COVER: usize = 12;
pub(super) type Box4 = [i32; 4];
#[derive(Clone, Copy)]
pub(super) struct Slot {
    pub index: usize,
    pub bounds: [u32; 4],
    pub shelf: bool,
}
/// Everything a tile's look depends on (window id, hover parts, place, name, closable, its
/// icon has arrived).
pub(super) type TileKey = (usize, bool, [u32; 4], bool, usize, String, bool, bool);
pub(super) struct Frame {
    pub tree: Node,
    pub slots: Vec<Slot>,
    pub keys: Vec<usize>,
}
pub(super) fn key(index: usize) -> usize {
    1000 + index * 64
}
pub(super) fn rect(w: u32, h: u32, argb: u32, r: f32, border: Option<u32>) -> Result<Node> {
    Ok(Node::leaf(
        w,
        h,
        Paint::Rect {
            argb,
            radius: r,
            border,
        },
    )?
    .continuous(true))
}
pub(super) fn badge(ui: &Ui, s: &Source, n: u32, accent: u32) -> Result<Node> {
    if let Some(icon) = &s.icon {
        return Ok(Node::leaf(
            n,
            n,
            Paint::Image {
                width: icon.width,
                height: icon.height,
                bgra: icon.pixels.clone(),
            },
        )?);
    }
    let letter = ui.label(
        &s.name
            .chars()
            .next()
            .unwrap_or('?')
            .to_uppercase()
            .to_string(),
        n as f32 * 0.55,
        700,
        n,
        false,
        0xffffffff,
    )?;
    let (a, b) = letter.size();
    Ok(
        rect(n, n, accent, n as f32 * 0.24, Some(0x45ffffff))?.with_children(vec![(
            n.saturating_sub(a) / 2,
            n.saturating_sub(b) / 2,
            letter,
        )])?,
    )
}
const ACCENTS: [u32; 6] = [
    0xff4678d4, 0xff437e73, 0xffaf6953, 0xff7866ab, 0xff437f9a, 0xffb5567c,
];
/// Only the fixture draws synthetic content. Live thumbnails stay entirely in DWM.
fn sample(w: u32, h: u32, i: usize) -> Result<Node> {
    let color = ACCENTS[i % 6];
    let mut layers = vec![];
    if w >= 80 && h >= 40 {
        let pad = w / 28;
        let side = w / 4;
        layers.push((0, 0, rect(side, h, color, 7., None)?));
        for k in 0..3 {
            layers.push((
                pad,
                6 + k * 7,
                rect(side - 2 * pad, 3, 0x77ffffff, 1., None)?,
            ));
        }
        let x = side + pad;
        let width = w - x - pad;
        layers.push((x, 6, rect(width * 2 / 3, 4, color, 2., None)?));
        for k in 0..3 {
            let a = width / 3;
            layers.push((
                x + k * a,
                14,
                rect(
                    a - 2,
                    h / 3,
                    (color & 0xffffff) | (0x54000000 + k * 0x20000000),
                    3.,
                    None,
                )?,
            ));
        }
        for k in 0..h.saturating_sub(h / 3 + 22) / 9 {
            layers.push((
                x,
                18 + h / 3 + k * 9,
                rect(width - k % 3 * width / 7, 4, 0xffc9cfda, 2., None)?,
            ));
        }
    }
    Ok(rect(w, h, 0xfff4f6fa, 8., None)?.with_children(layers)?)
}
fn dims(n: usize, w: u32, h: u32) -> (u32, u32) {
    let n = n.max(1) as u32;
    let columns = (1..=n)
        .max_by_key(|&c| {
            let a = (w / c).saturating_sub(24);
            let b = (h / n.div_ceil(c)).saturating_sub(60);
            a.min(b * 16 / 10)
        })
        .unwrap_or(1);
    (columns, n.div_ceil(columns))
}
pub(super) fn slots(sources: &[Source], query: &str, [w, h]: [u32; 2], page: usize) -> Vec<Slot> {
    let mut normal = vec![];
    let mut small = vec![];
    let q = query.to_lowercase();
    for (i, s) in sources.iter().enumerate() {
        if s.app.tucked
            || !(q.is_empty()
                || s.name.to_lowercase().contains(&q)
                || s.title.to_lowercase().contains(&q))
        {
            continue;
        }
        if s.app.minimized {
            small.push(i)
        } else {
            normal.push(i)
        }
    }
    let top = 112;
    let bottom = if small.is_empty() { 24 } else { 188 };
    let space = h.saturating_sub(top + bottom);
    let width = w.saturating_sub(48);
    let count = ((width / 156).max(1) * (space / 145).max(1)).min(40) as usize;
    let shelf_count = (width / 124).max(1) as usize;
    let page_of = |v: Vec<usize>, count: usize| {
        let offset = page.min(v.len().saturating_sub(1) / count) * count;
        v.into_iter().skip(offset).take(count).collect::<Vec<_>>()
    };
    let normal = page_of(normal, count);
    let small = page_of(small, shelf_count);
    let (cols, rows) = dims(normal.len(), width, space);
    let cw = width / cols;
    let ch = space / rows;
    let mut cards = Vec::new();
    for (i, index) in normal.iter().copied().enumerate() {
        let j = i as u32;
        let row = j / cols;
        let used = cols.min(normal.len() as u32 - row * cols);
        let home = sources[index].home;
        let scale = (1. - 0.065 * j as f32).max(0.74);
        // The window's own shape, however tall or wide (above zero: no division by it).
        let aspect = (home[2] as f32 / home[3].max(1) as f32).max(0.01);
        let a = (cw.saturating_sub(32) as f32).min(ch.saturating_sub(68) as f32 * aspect) * scale;
        let b = a / aspect;
        // (Wide enough for the close button to stay clear of the app icon.)
        let a = (a as u32).max(62);
        let b = (b as u32).max(34);
        let x = (w - used * cw) / 2 + j % cols * cw + (cw - a) / 2;
        let y = top + row * ch + (ch - 44 - b) / 2;
        cards.push(Slot {
            index,
            bounds: [x, y, a, b],
            shelf: false,
        });
    }
    let pitch = (width / small.len().max(1) as u32).min(172);
    let start = (w - pitch * small.len() as u32) / 2;
    for (i, index) in small.into_iter().enumerate() {
        cards.push(Slot {
            index,
            bounds: [start + pitch * i as u32 + 6, h - 146, pitch - 12, 96],
            shelf: true,
        });
    }
    cards
}
/// A minimised window's picture in its shelf cell: its own shape, as large as fits, centred.
pub(super) fn picture([x, y, w, h]: [u32; 4], [a, b]: [i32; 2]) -> [u32; 4] {
    let (a, b) = (a.max(1), b.max(1));
    let k = (w as f32 / a as f32).min(h as f32 / b as f32);
    let [a, b] = [(a, w), (b, h)].map(|(v, room)| ((v as f32 * k).round() as u32).clamp(1, room));
    [x + (w - a) / 2, y + (h - b) / 2, a, b]
}
/// What tile `i` is called: the window's own title where another window has the same app name,
/// so the two are told apart. Never while others see the screen (`private`).
fn caption(sources: &[Source], i: usize, private: bool) -> &str {
    let s = &sources[i];
    let twin = (sources.iter().enumerate()).any(|(j, other)| j != i && other.name == s.name);
    if twin && !private && !s.title.is_empty() {
        &s.title
    } else {
        &s.name
    }
}
/// The hover parts every tile carries, clear until hovered (`Pane::light` fades them),
/// so a hover changes no tree: lit card, shadow, close button.
pub(super) const LIT: [usize; 3] = [7, 3, 1];
/// A shelf cell's big icon, standing in for a picture.
pub(super) const STAND_IN: usize = 9;
/// `parts`: carry the hover parts (always on screen; a still picture only for the lit tile).
fn tile(
    ui: &Ui,
    s: &Source,
    name: &str,
    slot: Slot,
    fixture: bool,
    parts: bool,
    k: usize,
) -> Result<Node> {
    let [_, _, w, h] = slot.bounds;

    let c = ACCENTS[slot.index % 6];
    let n = if slot.shelf { 18 } else { 30 };
    // On the shelf the name stands beside its small icon and leaves the end for the button.
    let room = if slot.shelf {
        w.saturating_sub(n + 6 + 26)
    } else {
        w
    };
    let label = ui
        .label(name, 12., 600, room, false, 0xfffafbff)?
        .keyed(k + 6);
    let (lw, lh) = label.size();
    let mut children = vec![];
    let y = if slot.shelf {
        // This big icon shows only while there is no picture (see `Pane::cover`).
        let big = 36;
        let at = (6 + (w - big) / 2, 6 + (h - big) / 2);
        children.push((at.0, at.1, badge(ui, s, big, c)?.keyed(k + STAND_IN)));
        if fixture {
            let [x, y, a, b] = picture([6, 6, w, h], [s.home[2], s.home[3]]);
            children.push((x, y, sample(a, b, slot.index)?.keyed(k + 4)));
        }
        children.push((6, h + 13, badge(ui, s, n, c)?.keyed(k + 5)));
        let y = h + 13 + n.saturating_sub(lh) / 2;
        children.push((6 + n + 6, y, label));
        y
    } else {
        if fixture {
            children.push((6, 6, sample(w, h, slot.index)?.keyed(k + 4)));
        }
        children.push((6 + (w - n) / 2, 6 + h, badge(ui, s, n, c)?.keyed(k + 5)));
        children.push((6 + w.saturating_sub(lw) / 2, h + 37, label));
        h + 37
    };
    // The resting card stays; the lit card, shadow and close button fade in 100 ms
    // and out 200 ms (spec hover) on their own layers.
    let still = |n: Node| n.entering(glass_ui::Appear::NONE);
    if parts {
        children.insert(
            0,
            (
                2,
                2,
                still(rect(w + 8, h + 8, 0xa53374bf, 10., Some(0xffa3d7ff))?.keyed(k + 7)),
            ),
        );
    }
    children.insert(
        0,
        (
            2,
            2,
            rect(w + 8, h + 8, 0x4c172132, 10., Some(0x52ffffff))?.keyed(k + 2),
        ),
    );
    if parts {
        children.insert(
            0,
            (
                0,
                4,
                still(rect(w + 12, h + 10, 0x4c000000, 13., None)?.keyed(k + 3)),
            ),
        );
    }
    if parts {
        let mark = ui
            .label(
                "×",
                14.,
                600,
                20,
                false,
                if s.interactive {
                    0xffffffff
                } else {
                    0xffbcbfcb
                },
            )?
            .keyed(k + 8);
        let (a, b) = mark.size();
        let close = rect(
            22,
            22,
            if s.interactive {
                0xffe54447
            } else {
                0xff545863
            },
            11.,
            Some(0x55ffffff),
        )?
        .keyed(k + 1)
        .accessible(
            if s.interactive {
                "Close window"
            } else {
                "Close unavailable. Use the app’s own controls."
            },
            glass_ui::Role::Button,
        )
        .with_children(vec![(
            22u32.saturating_sub(a) / 2,
            22u32.saturating_sub(b) / 2,
            mark,
        )])?;
        // DWM draws the live picture over everything of ours: beside the icon (on the shelf at the
        // end of the name), under the picture, the button is seen whole.
        let at = if slot.shelf {
            (6 + w - 22, h + 11)
        } else {
            (
                ((w.saturating_sub(n)) / 2).saturating_sub(16).min(6),
                h + 10,
            )
        };
        children.push((at.0, at.1, still(close)));
    }
    let end = if slot.shelf { h + 35 } else { h + 14 };
    Ok(Node::leaf(w + 12, (y + lh + 1).max(end), Paint::Empty)?
        .keyed(k)
        .accessible(name, glass_ui::Role::Button)
        .with_children(children)?)
}
pub(super) fn frame(ui: &Ui, model: &Model, wall: Option<&str>) -> Result<Frame> {
    let [w, h] = model.size;
    if w < 480 || h < 420 {
        return Err("mission extent".into());
    }
    let slots = slots(&model.sources, &model.query, model.size, model.page);
    let mut nodes = vec![];
    if let Some(name) = wall {
        let base = if name == "bright" {
            0xffc0dff7
        } else {
            0xff172039
        };
        nodes.push((0, 0, rect(w, h, base, 0., None)?));
        if name == "striped" {
            for j in 0..12 {
                let x = j * w / 12;
                nodes.push((
                    x,
                    0,
                    rect(
                        (j + 1) * w / 12 - x,
                        h,
                        [0xffc7e2ff, 0xfff5c7b4, 0xfff5e5d9][j as usize % 3],
                        0.,
                        None,
                    )?,
                ));
            }
        }
    }
    nodes.push((0, 0, rect(w, h, 0x870c1424, 0., None)?.keyed(4)));
    if model.loaded {
        // The real windows lie under this one; their tiles stand for them now, so they are
        // covered before the tiles have left them (and show again at the end of the close).
        let cover = rect(w, h, 0xf00c1424, 0., None)?.keyed(COVER);
        nodes.push((
            0,
            0,
            cover.entering(glass_ui::Appear {
                ms: 90.,
                offset: [0.; 2],
                scale: 1.,
                ..glass_ui::Appear::ENTER
            }),
        ));
    }
    let title = ui
        .label("Mission Control", 22., 650, 230, false, 0xffffffff)?
        .keyed(5);
    let mut keys = vec![];
    if model.ribbon.enabled() && model.origin == [0, 0] {
        nodes.push(
            model
                .ribbon
                .draw(ui, w, model.origin, wall.is_none(), &mut keys)?,
        );
    }
    if w >= 900 || !model.ribbon.enabled() || model.origin != [0, 0] {
        nodes.push((28, 28, title));
    }
    let search = if model.query.is_empty() {
        "Type to filter windows"
    } else {
        &model.query
    };
    let sw = (w / 3).min(340);
    let field = ui
        .label(search, 13., 500, sw - 38, false, 0xffe3e8f5)?
        .keyed(7);
    let field_h = field.size().1;
    nodes.push((
        w - sw - 26,
        23,
        rect(sw, 40, 0xab242e42, 20., Some(0x48ffffff))?
            .keyed(6)
            .material(Material::default())
            .with_children(vec![(18, 40u32.saturating_sub(field_h) / 2, field)])?,
    ));

    if slots.iter().any(|s| s.shelf) {
        let plate = rect(w - 32, 170, 0x89303e51, 23., Some(0x45ffffff))?
            .keyed(8)
            .material(Material::default());
        nodes.push((16, h - 180, plate));
        nodes.push((
            34,
            h - 172,
            ui.label("Minimized", 13., 600, 180, false, 0xffe7edff)?
                .keyed(9),
        ));
    }
    if slots.is_empty() && model.loaded {
        let text = ui
            .label("No windows", 19., 600, w - 32, false, 0xffffffff)?
            .keyed(10);
        nodes.push(((w - text.size().0) / 2, h / 2, text));
    }
    let mut built = HashMap::new();
    let private = glass_sys::presenter::active();
    for slot in &slots {
        let i = slot.index;
        let on = model.selected == Some(i);
        let [x, y, ..] = slot.bounds;
        let s = &model.sources[i];
        let parts = wall.is_none() || on;
        let name = caption(&model.sources, i, private);
        let key = (
            model.id(i),
            parts,
            slot.bounds,
            slot.shelf,
            i,
            name.to_owned(),
            s.interactive,
            s.icon.is_some(),
        );
        let cached = model.tiles.borrow().get(&key).cloned();
        let node = match cached {
            Some(node) => node,
            None => tile(ui, s, name, *slot, model.fixture, parts, model.id(i))?,
        };
        built.insert(key, node.clone());
        nodes.push((x - 6, y - 6, node));
        keys.push(model.id(i));
        if on {
            let close = model.id(i) + 1;
            keys.push(close);
            if model.close_hint == Some(close) && !model.sources[i].interactive {
                let hint = ui.label(
                    "Close unavailable · Use the app’s controls",
                    12.,
                    500,
                    272,
                    false,
                    0xffffffff,
                )?;
                let width = hint.size().0 + 20;
                nodes.push((
                    x.saturating_sub(6).min(w.saturating_sub(width)),
                    y.saturating_sub(39),
                    rect(width, 28, 0xf0272930, 8., Some(0x4affffff))?
                        .keyed(close + 9)
                        .with_children(vec![(10, 6, hint)])?,
                ));
            }
        }
    }
    keys.push(ROOT);
    *model.tiles.borrow_mut() = built;
    let tree = Node::leaf(w, h, Paint::Empty)?
        .transparent()
        .keyed(ROOT)
        .with_children(nodes)?;
    Ok(Frame { tree, slots, keys })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn shelf_filter_and_density() {
        let mut data = fixtures(24);
        data[1].app.tucked = true;
        for size in [[480, 420], [1280, 760], [1920, 1080]] {
            let cards = slots(&data, "", size, 0);
            for slot in &cards {
                let [x, y, w, h] = slot.bounds;
                assert!(x >= 6 && y >= 6 && x + w <= size[0] && y + h <= size[1]);
                assert_ne!(slot.index, 1);
                assert_eq!(data[slot.index].app.minimized, slot.shelf);
            }
            assert!(cards.iter().any(|s| s.shelf));
        }
        assert!(slots(&data, "unmatched", [1280, 760], 0).is_empty());
        assert!(
            slots(&data, "window 1", [1280, 760], 0)
                .iter()
                .any(|s| s.index == 0)
        );
    }
    /// DWM draws the live picture over our own content: a button under it is not seen.
    #[test]
    fn the_close_button_is_clear_of_the_live_picture() -> Result<()> {
        let ui = Ui::new()?;
        let data = fixtures(4);
        for w in [62, 74, 300] {
            let slot = Slot {
                index: 0,
                bounds: [20, 20, w, 200],
                shelf: false,
            };
            let node = tile(&ui, &data[0], &data[0].name, slot, false, true, ROOT + 100)?;
            let [x, y, close, _] = node.rect_of(ROOT + 101).expect("close button");
            assert!(y >= 6 + 200, "under the picture");
            assert!(x + close <= 6 + (w - 30) / 2, "beside the icon");
        }
        for w in [100, 160] {
            let slot = Slot {
                index: 0,
                bounds: [20, 20, w, 96],
                shelf: true,
            };
            let node = tile(&ui, &data[0], &data[0].name, slot, false, true, ROOT + 100)?;
            let [x, y, a, b] = node.rect_of(ROOT + 101).expect("close button");
            assert!(y >= 6 + 96, "under the picture");
            assert!(x + a <= node.size().0 && y + b <= node.size().1);
            let [name, _, wide, _] = node.rect_of(ROOT + 106).expect("name");
            assert!(name + wide <= x, "the name is never under the button");
        }
        Ok(())
    }
    #[test]
    fn a_tall_or_wide_window_keeps_its_shape() {
        let mut data = fixtures(6);
        for (i, [w, h]) in [[520, 1300], [4000, 1000], [200, 1400]]
            .into_iter()
            .enumerate()
        {
            data[i].home = [0, 0, w, h];
        }
        let cards = slots(&data, "", [1280, 760], 0);
        let slot = |i| cards.iter().find(|s| s.index == i).expect("slot").bounds;
        for (i, shape) in [(0, 0.4), (1, 4.)] {
            let [_, _, w, h] = slot(i);
            let is = w as f32 / h as f32;
            assert!((is / shape - 1.).abs() < 0.05, "{w} x {h}");
        }
        // Too thin for the smallest slot: the picture stands in it in its true shape.
        let [x, y, w, h] = slot(2);
        assert!(w >= 44 && x + w <= 1280 && y + h <= 760);
        let [_, _, a, b] = picture(slot(2), [200, 1400]);
        assert!((a as f32 / b as f32 * 7. - 1.).abs() < 0.05, "{a} x {b}");
    }
    #[test]
    fn two_windows_of_one_app_are_told_apart() -> Result<()> {
        let ui = Ui::new_proof()?;
        let mut data = fixtures(3);
        for (s, [name, title]) in data.iter_mut().zip([
            ["GlassTest", "GT One"],
            ["GlassTest", "GT Tall"],
            ["Calculator", "Calculator window"],
        ]) {
            (s.name, s.title) = (name.into(), title.into());
        }
        let said = |data: &[Source], private| {
            (0..3)
                .map(|i| caption(data, i, private).to_owned())
                .collect::<Vec<_>>()
        };
        assert_eq!(said(&data, false), ["GT One", "GT Tall", "Calculator"]);
        assert_eq!(said(&data, true), ["GlassTest", "GlassTest", "Calculator"]);
        data[1].title.clear();
        assert_eq!(said(&data, false), ["GT One", "GlassTest", "Calculator"]);
        // A new title makes a new tile.
        let mut model = synthetic(3);
        model.update(data);
        frame(&ui, &model, None)?;
        model.sources[0].title = "GT Two".into();
        frame(&ui, &model, None)?;
        let now = caption(&model.sources, 0, glass_sys::presenter::active());
        assert!(model.tiles.borrow().keys().any(|k| k.5 == now));
        Ok(())
    }
    #[test]
    fn a_shelf_picture_keeps_the_shape_of_its_window() {
        let cell = [20, 40, 148, 96];
        for shape in [[2560, 1440], [500, 1500], [900, 900], [4000, 400], [0, 0]] {
            let [x, y, w, h] = picture(cell, shape);
            assert!(x >= 20 && y >= 40 && x + w <= 168 && y + h <= 136);
            assert!(w == 148 || h == 96, "as large as fits");
            assert!((2 * x + w).abs_diff(2 * 20 + 148) <= 1, "centred");
            assert!((2 * y + h).abs_diff(2 * 40 + 96) <= 1);
            if shape[0] > 0 {
                let (is, was) = (w as f32 / h as f32, shape[0] as f32 / shape[1] as f32);
                assert!((is / was - 1.).abs() < 0.05, "{shape:?}: {w} x {h}");
            }
        }
    }
    /// The shelf, looked at: `GLASS_SHOTS=<folder>` keeps the picture.
    #[test]
    fn the_shelf_stands_on_its_plate() -> Result<()> {
        let ui = Ui::new_proof()?;
        let mut model = synthetic(9);
        let size = model.size;
        for s in &mut model.sources[6..] {
            s.app.minimized = true;
        }
        model.sources[7].home = [0, 0, 500, 900];
        model.selected = Some(6);
        let frame = frame(&ui, &model, Some("dark"))?;
        let [px, py, pw, ph] = frame.tree.rect_of(8).expect("plate");
        for slot in frame.slots.iter().filter(|s| s.shelf) {
            let [x, y, w, h] = (frame.tree.rect_of(model.id(slot.index))).expect("cell");
            assert!(x >= px && y >= py && x + w <= px + pw && y + h <= py + ph);
        }
        if let Some(dir) = std::env::var_os("GLASS_SHOTS") {
            let path = Path::new(&dir).join("mission-shelf.png");
            let shot = ui.offscreen(&frame.tree, 100)?;
            diagnostics::png(&path, size[0], size[1], shot)?;
        }
        Ok(())
    }
}
