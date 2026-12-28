use crate::{
    calendar::Date,
    grid::{Edit, TILES, Tile},
    links::Doing,
    state::{Energy, State, charge_limit_text, connected_text, paused_text},
    ui::*,
};
use glass_sys::{controls::Tool, tint::AppLook};
use glass_ui::{Role, Ui};
const X: u32 = OUTER;
/// V1: 1 to 6 columns fitted to the icons; room for the hidden status row or the empty text.
pub(crate) fn tray_cols(s: &State) -> u32 {
    let least = if s.tray.is_empty() || !s.hidden.is_empty() || note_text(s).is_some() {
        5
    } else {
        1
    };
    (s.tray.len() as u32).clamp(least, 6)
}
fn page_width(s: &State) -> u32 {
    if s.page == Page::Tray {
        tray_cols(s) * 40 + 16
    } else {
        WIDTH
    }
}
/// The page's title, alone or beside the Back arrow.
pub(crate) const TITLE: usize = 910;
pub(crate) const TITLE_BACK: usize = 911;
pub const TOP: u32 = 56;
pub const VIEWPORT: usize = 822;
pub const ROWS: usize = 823;
/// Wi-Fi rows show their signal bars; Bluetooth rows the device's kind.
pub(crate) fn row_glyph(wifi: bool, item: &glass_sys::panel_data::Item) -> char {
    match (wifi, item.level) {
        (true, Some(0..=30)) => '\u{e872}',
        (true, Some(31..=55)) => '\u{e873}',
        (true, Some(56..=80)) => '\u{e874}',
        (true, _) => '\u{e701}',
        (false, _) if item.icon != '\0' => item.icon,
        (false, _) => '\u{e702}',
    }
}
#[test]
fn row_glyphs() {
    let item = |level, icon| glass_sys::panel_data::Item {
        level,
        icon,
        ..Default::default()
    };
    assert_eq!(row_glyph(true, &item(Some(20), '\0')), '\u{e872}');
    assert_eq!(row_glyph(true, &item(Some(70), '\0')), '\u{e874}');
    assert_eq!(row_glyph(true, &item(None, '\0')), '\u{e701}');
    assert_eq!(row_glyph(false, &item(None, '\u{e765}')), '\u{e765}');
    assert_eq!(row_glyph(false, &item(None, '\0')), '\u{e702}');
}
/// A selected tile keeps enough colour to read as selected on clear glass.
fn selected(tile: u32, g: u8) -> u32 {
    tile & 0x00ff_ffff | (glass_ui::inner(tile, g) >> 24).max(0x59) << 24
}
#[test]
fn tiles_and_plate_follow_the_one_glass_value() -> Result<()> {
    use glass_ui::{Node, Paint};
    let ui = Ui::new_proof()?;
    let s = crate::fixtures::sample();
    fn fills(n: &Node, out: &mut Vec<u32>) {
        if let Paint::Rect { argb, .. } = n.paint() {
            out.push(*argb);
        }
        n.children().iter().for_each(|c| fills(c, out));
    }
    for light in [false, true] {
        let t = Theme::new(light, glass_ui::Material::default());
        for g in [0, 50, 100] {
            glass_sys::tint::force_liquid(Some(g));
            let f = render(&ui, &s, t, 760)?;
            let mut all = vec![];
            fills(&f.tree, &mut all);
            // The tiles thin with the glass; the plate's colour stays, its strength is the engine's.
            assert!(all.contains(&glass_ui::inner(t.tile, g)), "{light} {g}");
            assert!(all.contains(&t.background), "{light} {g}");
            assert!(g == 0 || !all.contains(&t.tile), "{light} {g}");
        }
        // Reduce transparency: the designed tiles.
        glass_sys::tint::force_switches(Some(glass_sys::tint::SOLID));
        let f = render(&ui, &s, t, 760)?;
        glass_sys::tint::force_switches(None);
        let mut all = vec![];
        fills(&f.tree, &mut all);
        assert!(all.contains(&t.tile));
    }
    // The selected gauge's disc keeps its colour on clear glass.
    let mut s = s;
    s.open(Page::Logo);
    let t = Theme::new(true, glass_ui::Material::default());
    let f = render(&ui, &s, t, 760)?;
    glass_sys::tint::force_liquid(None);
    let mut all = vec![];
    fills(&f.tree, &mut all);
    assert!(all.contains(&selected(t.tile, 100)));
    assert_eq!(selected(0x45616a79, 100), 0x59616a79);
    Ok(())
}
/// The halo the next test counts on is really drawn: the panel's words sit beside its plate.
#[test]
fn the_panel_s_words_carry_their_halo() -> Result<()> {
    use glass_ui::{Node, Paint};
    fn words(n: &Node, out: &mut Vec<usize>) {
        if matches!(n.paint(), Paint::Text { .. }) {
            out.extend(n.key());
        }
        n.children().iter().for_each(|c| words(c, out));
    }
    let ui = Ui::new_proof()?;
    let t = Theme::new(false, glass_ui::Material::default());
    let f = render(&ui, &crate::fixtures::sample(), t, 760)?;
    let host = ui.host(glass_ui::Kind::Popup, &f.tree, 200, false)?;
    let mut keys = vec![];
    words(&f.tree, &mut keys);
    assert!(keys.contains(&910) && keys.len() > 8, "title and tiles");
    fn on_disc(n: &Node, key: usize) -> bool {
        let solid = |argb: u32| argb >> 24 >= 0xc0;
        (n.key() == Some(key) && matches!(n.paint(), Paint::Rect { argb, .. } if solid(*argb)))
            || n.children().iter().any(|c| on_disc(c, key))
    }
    for key in keys {
        let layer = host.layer(key)?;
        let halo = layer.Children()?.First()?.Current()?.Size()?.X > layer.Size()?.X;
        // A lit round button is opaque: its icon needs none.
        assert_eq!(halo, !on_disc(&f.tree, key - 1), "{key}");
    }
    Ok(())
}
/// The battery is drawn in shapes, which get no halo: an edge behind it instead.
#[test]
fn the_battery_shows_on_clear_glass() -> Result<()> {
    use glass_ui::{Material, Paint};
    let ui = Ui::new_proof()?;
    let s = crate::fixtures::sample();
    let behind = |light, solid| -> Result<u32> {
        glass_sys::tint::force_switches(solid);
        let mut c = Canvas::new(&ui, Theme::new(light, Material::default()), None, None);
        battery_icon(&mut c, &s, 2340, rect(20, 20, 38, 28))?;
        glass_sys::tint::force_switches(None);
        let first = &c.nodes[0].2;
        Ok(match first.paint() {
            Paint::Rect { argb, .. } if first.key() == Some(2349) => *argb,
            _ => 0,
        })
    };
    assert_eq!(behind(false, None)?, 0x94000000);
    assert_eq!(behind(true, None)?, 0x94ffffff);
    assert_eq!(behind(false, Some(glass_sys::tint::SOLID))?, 0, "solid");
    Ok(())
}
#[test]
fn menu_text_remains_readable_over_white_and_black() {
    fn over(bg: u32, fg: u32) -> u32 {
        glass_ui::over(fg, bg | 0xff00_0000)
    }
    for light in [false, true] {
        let t = Theme::new(light, glass_ui::Material::default());
        let halo = u32::from(glass_ui::halo_shade()) << 24 | if light { 0xffffff } else { 0 };
        for g in [0u8, 25, 50, 75, 100] {
            let strength = u32::from(glass_ui::plate_alpha(g, false));
            let plate = t.background & 0xffffff | strength << 24;
            let tile = glass_ui::inner(t.tile, g);
            for bg in [0, 0xffffff] {
                let plate = over(bg, plate);
                let tile = over(plate, tile);
                let on = over(plate, selected(t.tile, g));
                for surface in [plate, tile, on, over(tile, t.hover), over(plate, t.hover)] {
                    let edge = over(surface, halo);
                    for ink in [t.ink, t.muted] {
                        let a = glass_core::luminance(edge) + 0.05;
                        let b = glass_core::luminance(ink) + 0.05;
                        assert!(
                            a.max(b) / a.min(b) >= 4.5,
                            "{light} {g} {surface:x} {ink:x}"
                        );
                    }
                }
            }
        }
    }
}
pub fn render(ui: &Ui, s: &State, mut t: Theme, max_h: u32) -> Result<Frame> {
    // The plate's own strength is the engine's: only the tiles on it thin here.
    let g = (glass_ui::optical_mix() * 100.).round() as u8;
    t.on = selected(t.tile, g);
    t.tile = glass_ui::inner(t.tile, g);
    let mut c = Canvas::new(ui, t, s.hover, s.pressed);
    let back = s.back();
    let out = leaving(back);
    c.out = out;
    let width = page_width(s);
    // The tray panel has no header (V1): its icons start at the plate's edge.
    let tray = s.page == Page::Tray;
    let top = if tray {
        OUTER
    } else if s.page == Page::Center && s.editing {
        TOP + strip_height(s)
    } else {
        TOP
    };
    if back {
        c.glyph_button(
            900,
            rect(X, 18, 32, 30),
            '\u{e72b}',
            "Back",
            false,
            Action::Back,
        )?
    }
    let x = X + if back { 36 } else { 6 };
    let center = s.page == Page::Center;
    let logo = s.page == Page::Logo;
    let (day_title, over);
    let title = if s.page == Page::AppGlass {
        over = format!("Glass over {}", s.app_glass.name);
        over.as_str()
    } else if s.page == Page::Calendar && s.schedule.day.is_some() {
        let d = s.calendar.selected;
        let weekday = WEEKDAYS[d.weekday() as usize];
        day_title = format!("{weekday}, {} {}", d.day, d.name());
        &day_title
    } else if s.selected_file.is_some() {
        "Quick Look"
    } else if logo && !s.system.device.is_empty() {
        &s.system.device
    } else if s.page == Page::Confirm {
        s.confirm.question()
    } else if let (Page::Join, Some(j)) = (s.page, &s.join) {
        &j.ssid
    } else if s.page == Page::Apps && !s.path.is_empty() {
        let mut list = s.menus.as_slice();
        let mut name = "App menus";
        for &i in &s.path {
            if let Some(m) = list.get(i) {
                name = &m.label;
                list = &m.children
            }
        }
        name
    } else {
        s.page.name()
    };
    // One line, every page (owner: no status line). Results show under the page instead.
    let header_width: u32 = if center { 142 } else { 260 };
    if logo {
        c.shape(912, rect(X + 5, 18, 36, 24), 0xff263044, 4.)?;
        c.shape(
            913,
            rect(X + 7, 20, 32, 20),
            glass_sys::tint::hue(0xff6861d9, 0xff6c7079),
            2.,
        )?;
        c.shape(914, rect(X + 3, 43, 40, 3), t.muted, 1.5)?;
        c.icon(915, rect(X + 7, 20, 32, 20), '\u{e9d9}', 13., 0xffffffff)?;
        c.text(
            916,
            rect(X + 49, 31, 182, 19),
            s.system.line.split('·').next().unwrap_or("").trim(),
            false,
            t.muted,
            false,
        )?;
        c.text(910, rect(X + 49, 10, 182, 22), title, true, t.ink, false)?;
    } else if !tray {
        c.text(
            // Another title in another place: the old one leaves before the arrow and the new
            // one come, instead of sliding out from under the arrow.
            if back { TITLE_BACK } else { TITLE },
            rect(x, 18, header_width.min(X + width - 40 - x), 30),
            title,
            true,
            t.ink,
            false,
        )?;
    }
    let right = X + WIDTH - 64;
    if logo {
        // The laptop card: the same place as its About button.
        c.target(
            935,
            rect(X, 8, right - X - 8, 46),
            Action::Launch(Launch::About),
            "About this PC",
            Role::Button,
        )?;
        c.button(
            930,
            rect(right, 20, 64, 26),
            "About",
            false,
            Action::Launch(Launch::About),
        )?
    } else if center {
        if !s.editing && !s.grid.contains(Tile::Battery) {
            c.button(
                920,
                rect(right - 82, 20, 76, 26),
                "Battery",
                false,
                Action::Open(Page::Battery),
            )?;
        }
        c.button(
            930,
            rect(right, 20, 64, 26),
            if s.editing { "Done" } else { "Edit" },
            s.editing,
            Action::Edit,
        )?
    }
    // (Edit's strip above takes its part of a low screen.)
    let least = if top > TOP { 100 } else { 210 };
    let room = max_h.saturating_sub(top + 18).max(least);
    let mut reveal = if s.page == Page::Center { s.scroll } else { 0 };
    let bottom = match s.page {
        _ if s.inline() => center_page(&mut c, s, top, &mut reveal, room)?,
        Page::Center => center_page(&mut c, s, top, &mut reveal, room)?,
        Page::Calendar => calendar(&mut c, s, room)?.0,
        Page::Logo => logo_page(&mut c, s)?,
        Page::Recent => recent_page(&mut c, s)?,
        Page::Confirm => confirm_page(&mut c, s)?,
        Page::Tray => tray_page(&mut c, s)?,
        Page::Join => join_page(&mut c, s)?,
        Page::AppGlass => app_glass_page(&mut c, s)?,
        _ => details(&mut c, s, TOP)?,
    };
    // The password page takes the place of the Wi-Fi page under its tile: that page's layer
    // stays, empty, so its rows go as every page does and not as slowly as one that folds.
    if s.page == Page::Join
        && let Some((_, split)) = fold(&s.grid.pack(!s.song.is_empty()), s.page)
    {
        let was = glass_ui::Node::leaf(WIDTH + 2 * OUTER, 1, glass_ui::Paint::Empty)?.leaving(out);
        c.node(
            plate_id(TOP + split) + 100,
            0,
            (TOP + split).min(bottom - 1),
            was,
        );
    }
    let bottom = note(&mut c, s, bottom)?;
    if let Some(id) = s.focus
        && let Some(hit) = c.hits.iter().find(|h| h.id == id)
    {
        let r = hit.r;
        let (color, inner) = if t.ink == 0xff1c1d23 {
            (0xff004da8, 0xffffffff)
        } else {
            (0xff9ed5ff, 0xff0b0e15)
        };
        let radius = (r.h as f32 * 0.5).min(13.);
        let line = |inset: u32, color: u32| {
            glass_ui::Node::leaf(
                r.w - 2 * inset,
                r.h - 2 * inset,
                glass_ui::Paint::Rect {
                    argb: 0,
                    radius: radius - inset as f32,
                    border: Some(color),
                },
            )
        };
        // As Windows' own: 2 DIP in the ring's colour, then 1 against it, so it shows on a full
        // slider too.
        let ring = line(0, color)?.with_children(vec![
            (1, 1, line(1, color)?.keyed(997)),
            (2, 2, line(2, inner)?.keyed(996)),
        ])?;
        c.node(998, r.x, r.y, ring);
    }
    c.nodes = c
        .nodes
        .drain(..)
        .map(|(x, y, n)| (x, y, part(n, s, out, center)))
        .collect();
    let visible = bottom.min(top + room);
    let scroll = bottom - visible;
    if scroll > 0 || s.root == Page::Center {
        // Keep the same parent across folding and unfolding, even before overflow.
        // Keep full tiles under one moving layer. The header never moves.
        let (mut body, fixed): (Vec<_>, Vec<_>) =
            c.nodes.drain(..).partition(|(_, y, _)| *y >= top);
        c.nodes = fixed;
        // A tile let go goes home over the others, its plate and shadow right under it.
        if s.editing
            && let (None, Some((tile, ..))) = (&s.held, s.landed)
            && let Some(slot) = c.slots.iter().find(|p| p.tile == tile)
        {
            let layers = tile_layers(tile);
            body.sort_by_key(|(_, _, n)| n.key().is_some_and(|k| layers.contains(&k)));
            let under =
                body.partition_point(|(_, _, n)| n.key().is_none_or(|k| !layers.contains(&k)));
            let edge = glass_ui::SHADOW_REACH;
            // In the last row the shadow ends with the rows; the glass cuts it there anyway.
            let deep = slot.h.min(bottom - slot.y - edge - glass_ui::SHADOW_DROP);
            let h = (edge + slot.h).max(deep + 2 * edge + glass_ui::SHADOW_DROP);
            let keys = [LANDED + 1, LANDED + 2];
            let plate = glass_ui::Node::leaf(slot.w + 2 * edge, h, glass_ui::Paint::Empty)?
                .with_children(lifted_plate(t, [slot.w, slot.h], deep, keys)?.into())?
                .keyed(LANDED)
                .entering(glass_ui::Appear::NONE)
                .leaving(glass_ui::Appear {
                    ms: 200.,
                    offset: [0., 0.],
                    scale: 1.,
                    ..glass_ui::Appear::EXIT
                });
            body.insert(under, (slot.x - edge, slot.y - edge, plate));
        }
        let rows = glass_ui::Node::leaf(width + 2 * OUTER, bottom - top, glass_ui::Paint::Empty)?
            .with_children(body.into_iter().map(|(x, y, n)| (x, y - top, n)).collect())?
            .keyed(ROWS);
        c.node(VIEWPORT, 0, top, rows.viewport(visible - top)?);
    }
    held_copy(&mut c, s)?;
    let mut frame = c.finish(width, visible - OUTER, scroll)?;
    frame.reveal = reveal.min(scroll);
    frame.top = top;
    Ok(frame)
}
/// Page change (motion standard): the old page leaves in 100 ms, fading and drifting 8 px the way
/// it goes (left into a sub-page, right on Back), so none of it lingers.
pub(crate) fn leaving(back: bool) -> glass_ui::Appear {
    glass_ui::Appear {
        ms: 100.,
        offset: [if back { 8. } else { -8. }, 0.],
        scale: 1.,
        // The new page starts at 75 ms (glass-ui's hand-over): on this curve the old one is
        // below 5 % by then. The default exit still showed a third of it under the new text.
        curve: glass_ui::Curve::Standard,
        ..glass_ui::Appear::EXIT
    }
}
/// The tile a sub-page opens from, and where the page starts under that tile's packed row.
fn fold(slots: &[crate::grid::Slot], page: Page) -> Option<(&crate::grid::Slot, u32)> {
    let anchor = slots.iter().find(|slot| Some(slot.tile) == page.source())?;
    let mut split = anchor.y + anchor.h + 8;
    for slot in slots {
        if slot.y < split {
            split = split.max(slot.y + slot.h + 8);
        }
    }
    Some((anchor, split))
}
/// How a page under its tile folds away when a card below it is in sight: the tiles take most of
/// its room in this time and cover it as they come, so it fades with them and no bare glass opens
/// between. With none in sight nothing covers it, and it goes as every page does (`leaving`).
pub(crate) const FOLD_MS: f32 = 260.;
/// How a page's part arrives (its row's turn) and leaves.
fn part(n: glass_ui::Node, s: &State, out: glass_ui::Appear, center: bool) -> glass_ui::Node {
    // (A page's layer got its exit where it was built: `center_page`.)
    let n = if n.key().is_some_and(|k| DRAWERS.contains(&k)) {
        n
    } else {
        n.leaving(out)
    };
    if let Some(slide) = n
        .key()
        .and_then(|k| crate::motion::slide(k, out.offset[0] < 0.))
    {
        return n.entering(slide);
    }
    match n.key().and_then(|k| crate::motion::rise(k, s)) {
        Some(rise) if !center => n.entering(rise),
        _ => n,
    }
}
/// The plate of a sub-page that starts at `top`: a page that opens in another place of the
/// grid is another plate, so none flies across the tiles between. (Clear of every tile's keys.)
fn plate_id(top: u32) -> usize {
    29000 + (top.saturating_sub(TOP) / 72) as usize
}
/// The layer a sub-page lives in under its tile: only what the tiles leave free of it shows.
pub(crate) const DRAWERS: std::ops::Range<usize> = 29_100..29_200;
/// A result or hint under the page (the header has no second line): centred, muted, 12 DIP
/// clear of the plate's edges. The logo page shows Windows' line there when nothing else.
fn note_text(s: &State) -> Option<&str> {
    match s.message {
        // Answers on their way say nothing: a line for a blink made the panel jump.
        ""
        | "Applied"
        | "Applying\u{2026}"
        | "Turning on\u{2026}"
        | "Turning off\u{2026}"
        | "Opening\u{2026}" => None,
        m => Some(m),
    }
}
fn note(c: &mut Canvas<'_>, s: &State, bottom: u32) -> Result<u32> {
    let Some(text) = note_text(s) else {
        return Ok(bottom);
    };
    c.text(
        950,
        rect(X + 12, bottom + 8, page_width(s) - 24, 20),
        text,
        false,
        c.theme.muted,
        true,
    )?;
    Ok(bottom + 32)
}
/// A sub-page's section header row.
const SECTION: u32 = 34;
/// A quick action on its page: disc and name over its chips.
const CHIPS: u32 = 80;
const PALETTE_H: u32 = 108;
pub(crate) const KEY_COLORS: [(u32, &str); 12] = [
    (0xffa47aff, "Violet"),
    (0xff6e68fa, "Indigo"),
    (0xff208bff, "Blue"),
    (0xff32ccef, "Sky"),
    (0xff23c6ae, "Teal"),
    (0xff40ca67, "Green"),
    (0xffb1dc4a, "Lime"),
    (0xffffce42, "Gold"),
    (0xffff8c33, "Orange"),
    (0xffff494c, "Red"),
    (0xffff53a8, "Pink"),
    (0xfff4f6ff, "White"),
];
/// A sub-page row (V1/macOS): its glyph in a small disc (`on`: the feature's colour, else
/// grey), the name, and a second line under it. Keys k+2 disc, k+3 glyph, k+4 name,
/// k+7 detail; the caller adds k+5 (right side) and k+6 (target).
#[allow(clippy::too_many_arguments)]
fn list_row(
    c: &mut Canvas<'_>,
    k: usize,
    y: u32,
    h: u32,
    glyph: char,
    on: Option<u32>,
    name: &str,
    detail: &str,
) -> Result<()> {
    let t = c.theme;
    let a = rect(34, y + (h - 30) / 2, 30, 30);
    let on = on.map(|color| t.hue(color));
    c.disc(k + 2, a, on.unwrap_or(t.hover))?;
    c.icon(k + 3, a, glyph, 14., on.map_or(t.ink, on_ink))?;
    list_words(c, k, y, h, name, detail, 180, t.muted)
}
/// A row's name and its second line, `room` wide.
#[allow(clippy::too_many_arguments)]
fn list_words(
    c: &mut Canvas<'_>,
    k: usize,
    y: u32,
    h: u32,
    name: &str,
    detail: &str,
    room: u32,
    ink: u32,
) -> Result<()> {
    let t = c.theme;
    if detail.is_empty() {
        c.text(k + 4, rect(76, y, 180, h), name, false, t.ink, false)
    } else {
        c.text(
            k + 4,
            rect(76, y + h / 2 - 19, 180, 20),
            name,
            false,
            t.ink,
            false,
        )?;
        c.text(
            k + 7,
            rect(76, y + h / 2 + 1, room, 17),
            detail,
            false,
            ink,
            false,
        )
    }
}
/// The colour of a warning in the panel's words.
fn danger(t: Theme) -> u32 {
    if t.ink == 0xff1c1d23 {
        0xffaa1930
    } else {
        0xffffabb4
    }
}
/// The number the Network Tools rows start at, clear of every network's.
pub(crate) const TOOL_ROWS: usize = 9_000;
/// What a tile says about its radio: what it is doing, what it is connected to, else its switch.
pub(crate) fn radio_text(s: &State, i: usize) -> String {
    let d = &s.data;
    let value = [d.wifi, d.bluetooth][i];
    if s.switching[i].is_some() {
        return "◌  Switching".into();
    } else if s.last_switch == Some((i, false)) {
        return "Tap to retry".into();
    } else if value != Some(true) {
        let off = value.is_some();
        return if off { "Off" } else { "Unavailable" }.into();
    }
    match s.links.any(i == 0) {
        Some((doing, None)) => doing.text().into(),
        Some((Doing::Connect, _)) => "Didn't connect".into(),
        Some((Doing::Disconnect, _)) => "Still connected".into(),
        Some((Doing::Pair, _)) => "Didn't pair".into(),
        None => {
            link_name(if i == 0 { &d.networks } else { &d.devices }).unwrap_or_else(|| "On".into())
        }
    }
}
/// "5 GHz · 866 Mbps · ↓ …  ↑ …": the live speed gets its own line, so nothing is cut off.
fn traffic_line(detail: &str) -> (&str, Option<&str>) {
    match detail.split_once(" · ↓") {
        Some((link, _)) => (link, Some(&detail[link.len() + " · ".len()..])),
        None => (detail, None),
    }
}
/// The music tile's cover (the bar draws it at this size).
pub const COVER: u32 = 44;
/// What a radio is connected to: the one name, or how many. A headset Windows lists twice
/// (classic and LE) is one device.
fn link_name(items: &[glass_sys::panel_data::Item]) -> Option<String> {
    let mut names: Vec<&str> = items
        .iter()
        .filter(|i| i.connected)
        .map(|i| i.name.trim())
        .collect();
    names.sort_unstable();
    names.dedup();
    match names[..] {
        [] => None,
        [""] => Some("Connected".into()),
        [one] => Some(one.into()),
        _ => Some(format!("{} devices", names.len())),
    }
}
#[test]
fn a_tile_names_what_it_is_connected_to() {
    let item = |name: &str, connected| glass_sys::panel_data::Item {
        name: name.into(),
        connected,
        ..Default::default()
    };
    assert_eq!(link_name(&[item("Loft", false)]), None);
    let one = [item("Loft", false), item("Studio", true)];
    assert_eq!(link_name(&one).as_deref(), Some("Studio"));
    let two = [item("Mouse", true), item("Buds", true), item("Pad", false)];
    assert_eq!(link_name(&two).as_deref(), Some("2 devices"));
    // One headset in both of Bluetooth's lists.
    let twice = [item("Buds", true), item("Buds", true)];
    assert_eq!(link_name(&twice).as_deref(), Some("Buds"));
    assert_eq!(link_name(&[item("", true)]).as_deref(), Some("Connected"));
}
/// How much taller (the Wi-Fi network in use) or shorter (an output, which has no slider) a
/// sub-page's row is than the rest.
fn row_extra(s: &State, i: usize) -> i32 {
    let d = &s.data;
    match s.page {
        // (Kept free at once: the speed line follows a second after it connects.)
        Page::Wifi if d.networks.get(i).is_some_and(|n| n.connected) => 16,
        Page::Sound if i < d.outputs.len() => -12,
        Page::Studio if !choices_of(s, i).is_empty() => 36,
        // (Their room is kept until the first read says which effects have them.)
        Page::Studio if s.studio_reading() => {
            let some = glass_sys::controls::studio_levels::choices(i, 0, 0).len() > 2;
            if some { 36 } else { 0 }
        }
        _ => 0,
    }
}
/// The choices inside a Studio effect, when it has more than on and off.
fn choices_of(s: &State, i: usize) -> &[glass_sys::controls::studio_levels::Level] {
    let there = s.data.studio.get(i).is_some_and(Option::is_some);
    let levels = s.studio_levels.get(i).filter(|l| there && l.len() > 2);
    levels.map_or(&[], Vec::as_slice)
}
/// Side by side in `r`, one is lit by a glass drop that glides to another (`Effects::drops`
/// lifts it). Keys: `key` the drop, `key + 1` the words on it, then ten for each. `best`: the
/// one with the small dot.
fn choices(
    c: &mut Canvas<'_>,
    key: usize,
    r: Rect,
    color: u32,
    best: Option<usize>,
    all: &[(String, bool, Action)],
) -> Result<()> {
    let n = all.len().max(1) as u32;
    let w = (r.w - 6 * (n - 1)) / n;
    let at = |i: usize| rect(r.x + i as u32 * (w + 6), r.y, w, r.h);
    let round = r.h as f32 * 0.5;
    // Its word, and the small dot of the best one.
    let word = |c: &mut Canvas<'_>, i: usize, k: usize, ink: u32| -> Result<()> {
        let r = at(i);
        c.text(k, r.inset(3, 0), &all[i].0, false, ink, true)?;
        if best == Some(i) {
            c.shape(k + 1, rect(r.x + w / 2 - 2, r.y + 21, 4, 3), ink, 1.5)?;
        }
        Ok(())
    };
    for (i, (name, _, action)) in all.iter().enumerate() {
        let k = key + 10 + 10 * i;
        c.shape(k + 1, at(i), c.theme.hover, round)?;
        let mut said = name.clone();
        if best == Some(i) {
            said += ", recommended";
        }
        // Under the drop, or its hover fill would dull the chosen one.
        c.target(k, at(i), *action, &said, Role::Button)?;
        word(c, i, k + 2, c.theme.ink)?;
    }
    let Some(chosen) = all.iter().position(|a| a.1) else {
        return Ok(());
    };
    glass_drop(c, key, at(chosen), color, round)?;
    // The words once more in the drop's ink, cut to the drop (`Effects::drops`): each changes
    // colour where the gliding drop is, not when he clicks.
    let (from, boxes) = (c.nodes.len(), c.boxes.len());
    for i in 0..all.len() {
        word(c, i, key + 16 + 10 * i, on_ink(color))?;
    }
    c.boxes.truncate(boxes);
    let words = c.nodes.split_off(from).into_iter();
    let words = words.map(|(x, y, n)| (x - r.x, y - r.y, n)).collect();
    let strip = glass_ui::Node::leaf(r.w, r.h, glass_ui::Paint::Empty)?.with_children(words)?;
    c.node(key + 1, r.x, r.y, strip);
    c.picks.push((key, key + 16 + 10 * chosen));
    Ok(())
}
/// The drop under the chosen one: its colour and one rim round it.
fn glass_drop(c: &mut Canvas<'_>, key: usize, r: Rect, color: u32, radius: f32) -> Result<()> {
    let pill = glass_ui::drop_rim(crate::ui::shape(r, color, radius)?);
    c.node(key, r.x, r.y, pill);
    Ok(())
}
/// The Display page's lines that this screen has, from the top: (which, how tall).
fn display_rows(s: &State) -> Vec<(usize, u32)> {
    use glass_sys::{controls::Toggle, display::Auto};
    let mut rows = vec![];
    let d = s.system.display.as_ref();
    if let Some(d) = d.filter(|d| !d.rates.is_empty()) {
        let wide = if d.rates.len() > 4 { 30 } else { 0 };
        rows.push((0, 44 + wide + if d.auto == Auto::No { 0 } else { 20 }));
    }
    if d.is_some_and(|d| d.hdr.is_some()) {
        rows.push((1, 44))
    }
    let night = s.system.get(Toggle::NightLight);
    if night.is_some() {
        rows.push((2, 44))
    }
    if d.is_some() && night == Some(true) {
        rows.push((3, 44))
    }
    if d.and_then(|d| d.scale.as_ref())
        .is_some_and(|s| !s.choices.is_empty())
    {
        rows.push((4, 44))
    }
    rows
}
fn display_page(c: &mut Canvas<'_>, s: &State, mut y: u32) -> Result<()> {
    use glass_sys::{controls::Toggle, display::Auto};
    let t = c.theme;
    let d = s.system.display.as_ref();
    for (row, h) in display_rows(s) {
        let k = 30_000 + 100 * row;
        let name = |c: &mut Canvas<'_>, name: &str, w: u32| {
            c.text(k + 4, rect(32, y, w, 44), name, false, t.ink, false)
        };
        let switch = rect(302, y + 5, 42, 34);
        match (row, d) {
            (0, Some(d)) => {
                name(c, "Refresh rate", 90)?;
                // The eight fastest, and the one in use.
                let skip = d.rates.len().saturating_sub(8);
                let all: Vec<_> = (d.rates.iter().enumerate())
                    .filter(|(i, hz)| *i >= skip || **hz == d.hz)
                    .map(|(_, &hz)| (hz.to_string(), hz == d.hz, Action::Rate(hz)))
                    .collect();
                let wide = d.rates.len() > 4;
                let at = if wide {
                    rect(32, y + 42, 312, 26)
                } else {
                    chips_at(y, all.len())
                };
                choices(c, k + 10, at, BLUE, None, &all)?;
                if d.auto != Auto::No {
                    let who = if d.auto == Auto::ModePicker {
                        "ModePicker may change this by itself"
                    } else {
                        "G-Helper may change this by itself"
                    };
                    let at = rect(32, y + h - 22, 312, 18);
                    c.text(k + 5, at, who, false, t.muted, false)?;
                }
            }
            (1, Some(d)) => {
                name(c, "HDR", 50)?;
                let hdr = d.hdr.unwrap_or_default();
                if hdr.wanted && !hdr.active {
                    right_text(c, k + 5, 292, y, 44, "On, not active now", t.muted)?;
                }
                c.switch(k + SWITCH, switch, Some(hdr.wanted), "HDR", Action::Hdr)?;
            }
            (2, _) => {
                name(c, "Night light", 160)?;
                let night = Toggle::NightLight;
                c.switch(
                    k + SWITCH,
                    switch,
                    s.system.get(night),
                    "Night light",
                    Action::Toggle(night),
                )?;
            }
            (3, Some(d)) => {
                name(c, "Warmth", 80)?;
                if d.warmth.is_some() {
                    let at = rect(138, y + 7, 206, 30);
                    c.slider(k + SWITCH, at, Level::Warmth, "Warmth", d.warmth)?;
                } else {
                    c.button(
                        k + SWITCH,
                        rect(168, y + 9, 176, 26),
                        "Set warmth in Windows",
                        false,
                        Action::Launch(Launch::NightLight),
                    )?;
                }
            }
            (_, Some(d)) => {
                name(c, "Scale", 60)?;
                let Some(scale) = &d.scale else { continue };
                // Four round the one in use.
                let list = &scale.choices;
                let now = list.iter().position(|p| *p == scale.now).unwrap_or(0);
                let from = now.saturating_sub(2).min(list.len().saturating_sub(4));
                let list = &list[from..list.len().min(from + 4)];
                let all: Vec<_> = (list.iter())
                    .map(|&p| (format!("{p}%"), p == scale.now, Action::Scale(p)))
                    .collect();
                let best = list.iter().position(|p| *p == scale.best);
                choices(c, k + 10, chips_at(y, all.len()), BLUE, best, &all)?;
            }
            _ => {}
        }
        y += h;
    }
    Ok(())
}
/// Up to four chips at the right end of a line.
fn chips_at(y: u32, n: usize) -> Rect {
    let w = 54 * n as u32 - 6 * (n as u32).min(1);
    rect(344 - w, y + 9, w, 26)
}
/// A switch or slider in a line of the Display page, from its key.
pub(crate) const SWITCH: usize = 20;
/// In a network or device row, from its key: the turning mark while Windows works on it, and the
/// tick once it is connected.
pub(crate) const SPINNER: usize = 9;
pub(crate) const TICK: usize = 11;
/// In an app's row on the Sound page, from its key: the layer that carries the row, and its
/// "Only" (with the pill and the word after it).
pub(crate) const WHOLE: usize = 40;
pub(crate) const ONLY: usize = 20;
/// "Only": lit, it pops in beside the name, and a click ends it.
fn only_badge(c: &mut Canvas<'_>, key: usize, r: Rect, label: &str, row: usize) -> Result<()> {
    let pop = glass_ui::Appear {
        ms: 220.,
        scale: 0.4,
        ..glass_ui::Appear::ENTER
    };
    let color = c.theme.hue(BLUE);
    let word = c.ui.label("Only", 11., 600, r.w, false, on_ink(color))?;
    let (w, h) = word.size();
    let at = ((r.w - w.min(r.w)) / 2, (r.h - h.min(r.h)) / 2);
    let pill = crate::ui::shape(r, color, r.h as f32 * 0.5)?
        .with_children(vec![(at.0, at.1, word.keyed(key + 2))])?
        .entering(pop);
    c.node(key + 1, r.x, r.y, pill);
    c.target(key, r, Action::Only(row), label, Role::Button)
}
/// The highlight behind the G-Helper mode, or the app's glass, in use.
pub(crate) const PICKED: usize = 2999;
/// A colour as a soft row highlight (the selected row, in its tile's colour).
fn soft(color: u32) -> u32 {
    (color & 0x00ff_ffff) | 0x3000_0000
}
/// The layer that carries a tile, above its plate's own key.
pub(crate) const TILE: usize = 999;
pub(crate) fn tile_id(tile: Tile) -> usize {
    match tile {
        // 29000 and on are the pages' plates and rows.
        Tile::Mirror => 5000,
        Tile::Prompter => 6000,
        _ => 10000 + tile as usize * 1000,
    }
}
/// A key of a tile on the grid.
pub(crate) fn tile_key(k: usize) -> bool {
    (5_000..7_000).contains(&k) || (10_000..29_000).contains(&k)
}
/// Every layer of a tile in Edit: the tile, its minus and its target.
pub(crate) fn tile_layers(tile: Tile) -> [usize; 5] {
    let k = tile_id(tile);
    [k + TILE, k + 90, k + 91, k + 92, k + 93]
}
#[test]
fn every_tile_has_its_own_keys() {
    let ids: std::collections::HashSet<_> = TILES.into_iter().map(tile_id).collect();
    assert_eq!(ids.len(), TILES.len());
    assert!((ids.iter()).all(|k| tile_key(*k) && tile_key(k + TILE)));
}
/// The layer of the tile on the pointer in Edit (`Host::carry`); its parts have the keys before.
pub const HELD: usize = (1 << 25) + TILE;
/// The plate and shadow of that tile once it is let go, in the rows right under the tile itself:
/// they fade as it lands ([`State::settled`]) and stay, unseen, until the next change in Edit.
pub const LANDED: usize = HELD + 1;
/// Where the layout puts that tile.
pub const HELD_AT: [u32; 2] = [X, TOP];
/// Room above the first tiles in Edit: their minus stands over the corner.
pub(crate) const BADGE_ROOM: u32 = 12;
/// Edit's fixed part under the header: a line of tools and the tray of tiles not on the grid.
const TRAY_ROW: u32 = 66;
fn strip_height(s: &State) -> u32 {
    let missing = (TILES.iter()).filter(|t| !s.grid.contains(**t)).count();
    34 + (missing.div_ceil(5) as u32 * TRAY_ROW).max(30)
}
fn edit_strip(c: &mut Canvas<'_>, s: &State) -> Result<()> {
    let (t, y) = (c.theme, TOP);
    if let Some(tile) = s.picked {
        for (i, (text, action)) in [
            ("Earlier", Edit::Move(-1)),
            ("Later", Edit::Move(1)),
            ("Resize", Edit::Resize),
            ("Remove", Edit::Remove),
        ]
        .into_iter()
        .enumerate()
        {
            if i == 2 && !tile.resizable() {
                continue;
            }
            c.button(
                1000 + 10 * i,
                rect(X + i as u32 * 86, y, 82, 26),
                text,
                false,
                Action::Change(tile, action),
            )?
        }
    } else {
        let reset = Action::Change(Tile::Focus, Edit::Reset);
        c.button(1100, rect(X, y, 64, 26), "Reset", false, reset)?;
        let hint = match &s.held {
            Some(h) if h.at.is_none() && h.from.is_some() => "Let go to remove it",
            _ => "Drag to arrange",
        };
        c.text(1110, rect(X + 76, y, 252, 26), hint, false, t.muted, false)?;
    }
    let y = y + 34;
    let missing = TILES.into_iter().filter(|t| !s.grid.contains(*t));
    let mut none = true;
    for (i, tile) in missing.enumerate() {
        none = false;
        let k = 1200 + 10 * tile as usize;
        let i = i as u32;
        let cell = rect(X + i % 5 * 68, y + i / 5 * TRAY_ROW, 68, 62);
        let disc = rect(cell.x + 14, cell.y + 2, 40, 40);
        // On the pointer: its place here stays, faint.
        let taken = s.held.as_ref().is_some_and(|h| h.tile == tile);
        let soft = |ink: u32| {
            if taken {
                ink & 0xffffff | 0x66000000
            } else {
                ink
            }
        };
        c.disc(k + 1, disc, if taken { t.line } else { t.hover })?;
        c.icon(k + 2, disc, glyph(tile), 16., soft(t.ink))?;
        let name = rect(cell.x, cell.y + 43, 68, 17);
        c.text(k + 3, name, tile.short(), false, soft(t.muted), true)?;
        let add = Action::Change(tile, Edit::Add);
        c.target(k, cell, add, &format!("Add {}", tile.title()), Role::Button)?;
    }
    if none {
        let all = rect(X, y, 340, 22);
        c.text(1190, all, "Every control is in use", false, t.muted, true)?;
    }
    Ok(())
}
/// The shadow and plate of a tile off the panel, in a layer `SHADOW_REACH` larger all round.
/// The shadow is that of a plate `deep` tall. Both need a key: a layer without one can be handed
/// on to a node of the next tree.
fn lifted_plate(
    t: Theme,
    [w, h]: [u32; 2],
    deep: u32,
    [shadow, plate_key]: [usize; 2],
) -> Result<[(u32, u32, glass_ui::Node); 2]> {
    let edge = glass_ui::SHADOW_REACH;
    let plate = glass_ui::Paint::Rect {
        // Words of what it passes over must not read through its own.
        argb: t.background & 0xffffff | 0xf6000000,
        radius: 18.,
        border: Some(0x45ffffff),
    };
    Ok([
        (
            0,
            glass_ui::SHADOW_DROP,
            glass_ui::Node::shadow(w, deep, 18.)?.keyed(shadow),
        ),
        (
            edge,
            edge,
            glass_ui::Node::leaf(w, h, plate)?.keyed(plate_key),
        ),
    ])
}
/// The tile on the pointer: over everything, at [`HELD_AT`] until the bar carries it.
fn held_copy(c: &mut Canvas<'_>, s: &State) -> Result<()> {
    let (Some(held), Some([w, h])) = (&s.held, s.held_size()) else {
        return Ok(());
    };
    let (t, k) = (c.theme, HELD - TILE);
    let edge = glass_ui::SHADOW_REACH;
    let at = rect(HELD_AT[0], HELD_AT[1], w, h);
    let (from, boxes) = (c.nodes.len(), c.boxes.len());
    let plate = lifted_plate(t, [w, h], h, [k + 998, k])?.into_iter();
    c.editing = true;
    tile_content(c, s, held.tile, k, at, false)?;
    c.editing = false;
    // (Over the others' words on purpose.)
    c.boxes.truncate(boxes);
    let parts = c.nodes.split_off(from).into_iter();
    let parts = parts.map(|(x, y, n)| (x + edge - at.x, y + edge - at.y, n));
    let all = glass_ui::Node::leaf(w + 2 * edge, h + 2 * edge + 2, glass_ui::Paint::Empty)?
        .with_children(plate.chain(parts).collect())?
        .entering(glass_ui::Appear::NONE)
        // Let go over the grid, the tile itself goes on from here; over the tray it shrinks away.
        .leaving(if held.at.is_some() {
            glass_ui::Appear::NONE
        } else {
            glass_ui::Appear {
                ms: 120.,
                offset: [0., 0.],
                scale: 0.6,
                curve: glass_ui::Curve::Leave,
                ..glass_ui::Appear::EXIT
            }
        });
    c.node(HELD, at.x - edge, at.y - edge, all);
    Ok(())
}
/// Windows Studio Effects in V1's order (StudioEffects.Names); Voice focus is a link.
const STUDIO: [&str; 5] = [
    "Background blur",
    "Eye contact",
    "Auto framing",
    "Portrait light",
    "Voice focus",
];
/// A switch's own colour when on: the same in its tile, its round button and its page.
fn accent(tile: Tile) -> u32 {
    use Tile::*;
    match tile {
        Focus => PURPLE,
        Studio => TEAL,
        Camera => ORANGE,
        Captions => PINK,
        Saver => GREEN,
        Nearby => SKY,
        Night => YELLOW,
        Airplane => RED,
        Hotspot => SEA,
        Awake => BROWN,
        Presenter => SLATE,
        _ => BLUE,
    }
}
/// A G-Helper mode's colour and glyph (V1 IconColors.Mode, StatusMenus.ModeGlyph).
fn mode_look(name: &str) -> (u32, char) {
    match name {
        "Silent" => (TEAL, '\u{e708}'),
        "Work" => (BLUE, '\u{e821}'),
        "Gaming" => (PURPLE, '\u{e7fc}'),
        "Turbo" => (RED, '\u{e945}'),
        "Max Battery" => (YELLOW, '\u{e7e8}'),
        _ => (GREY, '\u{e713}'),
    }
}
/// What a mode does to the RTX (V1 Gpu; Work leaves the GPU as it is: ModePicker pairs only
/// Silent/Max Battery with Eco and Balanced/Turbo with Standard).
fn gpu_text(id: u8, name: &str) -> &'static str {
    match id {
        2 => "RTX off",
        0 | 1 => "RTX on",
        _ if name == "Max Battery" => "RTX off",
        _ => "GPU as is",
    }
}
/// Owner: one spacing system; no text closer than 12 DIP to the side of the plate it sits on
/// (a tile, card or list plate, else the panel's own glass).
#[test]
fn text_keeps_clear_of_plate_edges() -> Result<()> {
    use crate::{fixtures::sample, grid::Grid, ui::Theme};
    let ui = glass_ui::Ui::new()?;
    let mut s = sample();
    s.grid = Grid::parse(
        "conn:s,focus:s,power:s,studio:w,captions:s,camera:s,display:w,sound:w,glass:w,saver:s,nearby:s,buttons:w,media:w",
    );
    s.message = "Open G-Helper to switch modes";
    s.ac = true;
    s.charge_limit = Some(80);
    *s.energy.lock().expect("lock") = Energy::Loading;
    s.data.devices[0].level = Some(80);
    let panel = rect(10, 10, WIDTH + 2 * OUTER - 20, u32::MAX / 2);
    let pages = [
        Page::Center,
        Page::Logo,
        Page::Wifi,
        Page::Bluetooth,
        Page::Power,
        Page::Battery,
        Page::Studio,
        Page::Focus,
        Page::Sound,
        Page::Display,
        Page::Recent,
        Page::Confirm,
        Page::Buttons,
    ];
    let mut close = Vec::new();
    for page in pages {
        s.page = page;
        let f = render(&ui, &s, Theme::new(false, Default::default()), 4000)?;
        let plates: Vec<Rect> = f.boxes.iter().filter(|b| b.1).map(|b| b.0).collect();
        for &(b, _) in f.boxes.iter().filter(|b| !b.1) {
            let (x, y) = (b.x + b.w / 2, b.y + b.h / 2);
            let inside =
                |p: &&Rect| (p.x..p.right()).contains(&x) && (p.y..p.bottom()).contains(&y);
            let p = plates
                .iter()
                .filter(inside)
                .min_by_key(|p| p.w * p.h)
                .unwrap_or(&panel);
            if b.x < p.x + 12 || b.right() + 12 > p.right() {
                let at = (b.x, b.right(), b.y, p.x, p.right());
                close.push(format!(
                    "{} text x {}..{} y {} on plate x {}..{}",
                    page.name(),
                    at.0,
                    at.1,
                    at.2,
                    at.3,
                    at.4
                ));
            }
        }
    }
    assert!(close.is_empty(), "{}", close.join("\n"));
    Ok(())
}
#[test]
fn every_mode_has_gpu_text_and_a_colour() {
    for (id, name) in [
        (2, "Silent"),
        (0, "Gaming"),
        (1, "Turbo"),
        (3, "Work"),
        (4, "Max Battery"),
    ] {
        assert!(!gpu_text(id, name).is_empty());
        assert_ne!(mode_look(name).0, GREY);
    }
    let all = [
        BLUE, INDIGO, PURPLE, TEAL, ORANGE, PINK, GREEN, SKY, YELLOW, RED, SEA, BROWN, SLATE,
        MAGENTA, OLIVE, NAVY,
    ];
    for (i, a) in all.iter().enumerate() {
        assert!(!all[i + 1..].contains(a), "colours repeat");
    }
}
/// The Focus disc: off if a mode is on, else the last mode used back on (V1 Focus.Toggle).
fn focus_toggle(s: &State) -> Action {
    let key = if s.focus_mode.is_empty() {
        &s.last_focus
    } else {
        &s.focus_mode
    };
    Action::FocusMode(FOCUS_MODES.iter().position(|m| m.0 == key).unwrap_or(0))
}
fn glyph(tile: Tile) -> char {
    use Tile::*;
    match tile {
        Focus => '\u{e708}',
        Night => '\u{e706}',
        Power => '\u{e7e8}',
        Studio | Camera => '\u{e722}',
        Battery => '\u{e83f}',
        Saver => '\u{e945}',
        Nearby => '\u{e72d}',
        Captions => '\u{e7f0}',
        Airplane => '\u{e709}',
        Hotspot => '\u{e704}',
        Presenter => '\u{e7f4}',
        Connections => '\u{e701}',
        Display => '\u{e7f8}',
        Sound => '\u{e767}',
        Glass => '\u{e91b}',
        Buttons => '\u{f0e2}',
        Media => '\u{e8d6}',
        Mirror => '\u{e8b8}',
        Prompter => '\u{e7bc}',
        Awake => '\u{ec32}',
    }
}
/// The Quick actions page's switches: Windows switches whose own tile is not on the grid, so
/// nothing shows twice (it used to repeat Wi-Fi, Bluetooth, Sound and Studio).
fn quick_row(grid: &crate::grid::Grid) -> Vec<Tile> {
    use Tile::*;
    [Night, Saver, Nearby, Airplane, Hotspot, Captions, Camera]
        .into_iter()
        .filter(|t| !grid.contains(*t))
        .collect()
}
#[test]
fn quick_row_skips_tiles_on_the_grid() {
    use crate::grid::{DEFAULT, Grid};
    let owner = Grid::parse(&format!("{DEFAULT},saver:s,nearby:s"));
    let row = quick_row(&owner);
    assert!(
        row.iter()
            .all(|t| !owner.contains(*t) && t.toggle().is_some())
    );
    assert_eq!(row, [Tile::Night, Tile::Airplane, Tile::Hotspot]);
    assert_eq!(quick_row(&Grid::parse("conn:s")).len(), 7);
}
/// V1's quick actions (CcLayout Buttons): name, glyph, colour, and the chips that pick.
const QUICK: [(&str, char, u32, &[&str]); 5] = [
    ("Appearance", '\u{e790}', SLATE, &["Dark", "Light", "Auto"]),
    (
        "Keyboard light",
        '\u{e765}',
        MAGENTA,
        &["Off", "Low", "Med", "High"],
    ),
    (
        "Screenshot",
        '\u{e7a8}',
        OLIVE,
        &["Area", "Screen", "Record"],
    ),
    ("Cast", '\u{e7f4}', NAVY, &["Cast", "Project"]),
    (
        "Keep awake",
        '\u{e708}',
        BROWN,
        &["Off", "1 hour", "Plugged", "Always"],
    ),
];
/// Key base of the Quick actions page's choices, clear of the rows' own keys.
const QUICK_DROPS: usize = 41_000;
/// Chip `j` of quick action `i`, and whether it is the current pick.
fn quick_chip(s: &State, i: usize, j: usize) -> (Action, bool) {
    use glass_sys::quick::Shot;
    match i {
        0 => (Action::Appearance(j), s.appearance == j),
        1 => (Action::Keyboard(j as u8), s.keyboard == Some(j as u8)),
        2 => (
            Action::Launch(Launch::Shot(
                [Shot::Area, Shot::Screen, Shot::Record][j.min(2)],
            )),
            false,
        ),
        3 => (Action::Launch(Launch::Cast(j == 1)), false),
        _ => (Action::KeepAwake(j), s.system.awake_mode == j),
    }
}
/// A quick action's round button in the tile: one tap does the common thing (V1's chips are
/// on the Quick actions page): Appearance cycles through the three saved modes, the keyboard light steps up (then
/// off, like the Fn key), Screenshot snips an area, Cast opens Windows' Cast.
fn quick_disc(s: &State, i: usize) -> (char, &'static str, Option<u32>, Action) {
    let (_, glyph, color, chips) = QUICK[i];
    match (i, s.retry_theme, s.retry_light) {
        (0, Some(mode), _) => return (glyph, "Retry", None, Action::Appearance(mode)),
        (1, _, Some(level)) => return (glyph, "Retry", None, Action::Keyboard(level)),
        _ => {}
    }
    match i {
        0 => (
            ['\u{e708}', '\u{e706}', glyph][s.appearance.min(2)],
            chips[s.appearance.min(2)],
            Some(color),
            Action::Appearance((s.appearance.min(2) + 1) % 3),
        ),
        1 => (
            glyph,
            s.keyboard.map_or("Keyboard", |v| {
                ["Keys off", "Keys low", "Keys med", "Keys high"][usize::from(v.min(3))]
            }),
            s.keyboard.filter(|l| *l > 0).map(|_| color),
            Action::Keyboard(s.keyboard.map_or(1, |l| (l + 1) % 4)),
        ),
        2 => (glyph, "Capture", Some(color), quick_chip(s, 2, 0).0),
        _ => (glyph, "Cast", Some(color), quick_chip(s, 3, 0).0),
    }
}
#[test]
fn quick_discs_do_the_common_thing() {
    let mut s = crate::fixtures::sample();
    s.appearance = 2;
    s.keyboard = Some(3);
    let (glyph, caption, _, action) = quick_disc(&s, 0);
    assert!(glyph == '\u{e790}' && caption == "Auto" && matches!(action, Action::Appearance(0)));
    for mode in 0..3 {
        s.appearance = mode;
        assert!(matches!(quick_disc(&s, 0).3, Action::Appearance(n) if n == (mode + 1) % 3));
    }
    assert!(matches!(
        quick_disc(&s, 1),
        (_, _, Some(MAGENTA), Action::Keyboard(0))
    ));
    s.keyboard = None;
    assert!(matches!(
        quick_disc(&s, 1),
        (_, _, None, Action::Keyboard(1))
    ));
    assert!(matches!(
        quick_disc(&s, 2).3,
        Action::Launch(Launch::Shot(glass_sys::quick::Shot::Area))
    ));
    assert!(matches!(
        quick_chip(&s, 3, 1).0,
        Action::Launch(Launch::Cast(true))
    ));
    assert!(quick_chip(&s, 0, 2).1 && !quick_chip(&s, 0, 1).1);
}
fn center_page(
    c: &mut Canvas<'_>,
    s: &State,
    top: u32,
    reveal: &mut u32,
    room: u32,
) -> Result<u32> {
    let t = c.theme;
    let mut y = top;
    if s.editing {
        edit_strip(c, s)?;
        y += BADGE_ROOM;
    }
    let held = s.held.as_ref().map(|h| h.tile);
    let slots = s.shown_grid().pack(!s.song.is_empty() || s.editing);
    if slots.is_empty() {
        c.text(
            1150,
            rect(X, y, 340, 44),
            "No media playing",
            false,
            t.muted,
            true,
        )?;
        return Ok(y + 44);
    }
    let rows = slots
        .iter()
        .map(|r| (r.y + r.h + 8) / 72)
        .max()
        .unwrap_or(1);
    // Keep the whole packed row together, including the two-height connection
    // tile. Only rows below the selected tile move when its details unfold.
    let mut offset = 0;
    let mut split = u32::MAX;
    // The open page's controls, for the Tab key: after its tile's row, before the tiles below.
    let mut page = vec![];
    if s.inline()
        && let Some((anchor, below)) = fold(&slots, s.page)
    {
        split = below;
        // Keep the opener under the pointer if there is room for at least one detail row.
        // Only scroll by the amount needed to expose the first controls.
        *reveal = s
            .scroll
            .max((y + split + 104).saturating_sub(TOP + room))
            .min(anchor.y);
        let (from, top) = (c.nodes.len(), y + split);
        let before = c.hits.len();
        let bottom = details(c, s, top)?;
        page = c.hits.split_off(before);
        let parts = c.nodes.split_off(from);
        let parts = parts
            .into_iter()
            .map(|(x, y, n)| (x, y - top, part(n, s, c.out, false)))
            .collect();
        let drawer = glass_ui::Node::leaf(WIDTH + 2 * OUTER, bottom - top, glass_ui::Paint::Empty)?
            .with_children(parts)?
            .entering(glass_ui::Appear::NONE);
        offset = bottom + 8 - y - split;
        let edge = TOP + room + *reveal;
        let covered = (slots.iter()).any(|t| t.y >= split && y + t.y + offset < edge);
        let out = if covered {
            glass_ui::Appear {
                ms: FOLD_MS,
                curve: glass_ui::Curve::Leave,
                ..c.out
            }
        } else {
            c.out
        };
        c.node(plate_id(top) + 100, 0, top, drawer.leaving(out));
    }
    for slot in slots {
        if slot.y >= split {
            c.hits.append(&mut page);
        }
        let tile = slot.tile;
        let k = tile_id(tile);
        let r = rect(
            X + slot.x,
            y + slot.y + if slot.y >= split { offset } else { 0 },
            slot.w,
            slot.h,
        );
        // One layer per tile, so its slider and words slide with its plate. The same layers in
        // Edit and out of it: a tile glides between its two places and is never built again.
        let from = c.nodes.len();
        let gap = held == Some(tile);
        let plate = glass_ui::Paint::Rect {
            argb: if gap {
                0
            } else if s.editing && s.picked == Some(tile) {
                0x660080ff
            } else {
                t.tile
            },
            radius: 18.,
            border: Some(if gap { t.line } else { 0x45ffffff }),
        };
        c.boxes.push((r, true));
        c.slots.push(crate::grid::Slot {
            tile,
            x: r.x,
            y: r.y,
            w: r.w,
            h: r.h,
        });
        c.node(k, r.x, r.y, glass_ui::Node::leaf(r.w, r.h, plate)?);
        // On the pointer: only its outline stays, where it would land.
        if !gap {
            // (nothing on a tile takes a click in Edit)
            c.editing = s.editing;
            tile_content(c, s, tile, k, r, false)?;
            c.editing = false;
        }
        let landed = s.landed.is_some_and(|l| l.0 == tile);
        let parts = c.nodes.split_off(from);
        let parts = parts
            .into_iter()
            .map(|(x, y, n)| {
                let n = n.leaving(c.out);
                // It takes over from its copy in one frame.
                let n = if landed {
                    n.entering(glass_ui::Appear::NONE)
                } else {
                    n
                };
                (x - r.x, y - r.y, n)
            })
            .collect();
        let face = glass_ui::Node::leaf(r.w, r.h, glass_ui::Paint::Empty)?;
        c.node(k + TILE, r.x, r.y, face.with_children(parts)?);
        if s.editing {
            // Under the badge: the whole-tile target must not take the badge's click.
            c.target(k + 93, r, Action::Pick(tile), tile.title(), Role::Button)?;
            if gap {
                continue;
            }
            // Over the tile's corner, clear of its first icon or letter (10 DIP in).
            let badge = rect(r.x - 11, r.y - 11, 24, 24);
            c.shape(k + 90, badge.inset(3, 3), t.ink, 9.)?;
            c.icon(k + 91, badge, '\u{e738}', 10., t.background | 0xff000000)?;
            c.target(
                k + 92,
                badge,
                Action::Change(tile, Edit::Remove),
                &format!("Remove {}", tile.title()),
                Role::Button,
            )?;
        }
    }
    c.hits.append(&mut page);
    Ok(y + rows * 72 - 8 + offset)
}
/// Edit: the minus takes its own click, the rest of the tile picks it, and the badge covers none
/// of the tile's words or icons.
#[test]
fn the_minus_badge_removes_its_tile_and_covers_nothing() -> Result<()> {
    use glass_ui::{Node, Paint};
    fn marks(n: &Node, out: &mut Vec<usize>) {
        if matches!(n.paint(), Paint::Text { .. } | Paint::Image { .. }) {
            out.extend(n.key());
        }
        n.children().iter().for_each(|c| marks(c, out));
    }
    let ui = Ui::new_proof()?;
    let mut s = crate::fixtures::sample();
    s.editing = true;
    for tile in TILES {
        s.grid.edit(tile, Edit::Add);
    }
    let f = render(&ui, &s, Theme::new(true, Default::default()), 4000)?;
    let keys: Vec<_> = f.hits.iter().map(|h| h.id).collect();
    let mut all = vec![];
    marks(&f.tree, &mut all);
    let click = |x: u32, y: u32| {
        let id = f.tree.hit(x as i32, y as i32, &keys);
        id.and_then(|id| f.find(id)).map(|h| h.action)
    };
    for tile in TILES {
        let k = tile_id(tile);
        let [x, y, w, h] = f.tree.rect_of(k + 90).ok_or("badge")?;
        for (x, y) in [(x + w / 2, y + h / 2), (x + w - 1, y + h - 1)] {
            let got = click(x, y);
            assert!(
                matches!(got, Some(Action::Change(t, Edit::Remove)) if t == tile),
                "{tile:?}"
            );
        }
        let [tx, ty, tw, th] = f.tree.rect_of(k).ok_or("tile")?;
        let got = click(tx + tw / 2, ty + th / 2);
        assert!(
            matches!(got, Some(Action::Pick(t)) if t == tile),
            "{tile:?}"
        );
        for &key in all.iter().filter(|key| **key != k + 91) {
            let [a, b, c, d] = f.tree.rect_of(key).ok_or("mark")?;
            let over = a < x + w && x < a + c && b < y + h && y < b + d;
            assert!(!over, "{tile:?}: the badge covers {key}");
        }
    }
    Ok(())
}
fn battery_icon(c: &mut Canvas<'_>, s: &State, key: usize, r: Rect) -> Result<()> {
    let color = match s.charge {
        Some(0..=20) => 0xffff464f,
        Some(21..=40) => 0xffff922d,
        Some(_) if s.charging => c.theme.hue(if c.theme.ink == 0xff1c1d23 {
            0xff08783b
        } else {
            0xff23d762
        }),
        Some(_) => c.theme.ink,
        None => c.theme.muted,
    };
    let icon = battery(
        c.ui,
        key,
        s.charge.unwrap_or(0).div_ceil(20),
        s.ac || s.charging,
        color,
    )?;
    let (w, h) = icon.size();
    let (x, y) = (
        r.x + r.w.saturating_sub(w) / 2,
        r.y + r.h.saturating_sub(h) / 2,
    );
    // Shapes get no halo on clear glass: the tone opposite to the ink behind them, as the bar's.
    if !glass_sys::tint::solid() {
        let near = if glass_core::luminance(c.theme.ink) > 0.18 {
            0x94000000
        } else {
            0x94ffffff
        };
        // The case and its tip, right of the bolt; 1 DIP round.
        c.shape(key + 9, rect(x + w - 27, y + 1, 28, 14), near, 4.)?;
    }
    c.node(key + 15, x, y, icon);
    Ok(())
}
fn tile_content(
    c: &mut Canvas<'_>,
    s: &State,
    tile: Tile,
    k: usize,
    r: Rect,
    second_half: bool,
) -> Result<()> {
    let t = c.theme;
    let d = &s.data;
    let title = tile.title();
    let x = r.x;
    let y = r.y;
    use Tile::*;
    match tile {
        Connections => {
            for (i, (name, symbol, value, action, page)) in [
                ("Wi-Fi", '\u{e701}', d.wifi, Action::Wifi, Page::Wifi),
                (
                    "Bluetooth",
                    '\u{e702}',
                    d.bluetooth,
                    Action::Bluetooth,
                    Page::Bluetooth,
                ),
            ]
            .into_iter()
            .enumerate()
            {
                if r.h == 64 && i != usize::from(second_half) {
                    continue;
                }
                let y = y + if r.h == 64 { 0 } else { 4 + i as u32 * 64 };
                let k = k + 10 + i * 20;
                let on = value == Some(true);
                if value.is_some() {
                    let color = if i == 0 { BLUE } else { INDIGO };
                    let disc = rect(x + 10, y + 13, 38, 38);
                    let on = on.then_some(c.theme.hue(color));
                    c.disc_button(k, disc, symbol, name, on, action)?
                } else {
                    c.icon(k, rect(x + 10, y + 13, 38, 38), symbol, 16., t.muted)?
                }
                c.text(
                    k + 4,
                    rect(x + 56, y + 12, 86, 20),
                    name,
                    true,
                    t.ink,
                    false,
                )?;
                c.text(
                    k + 5,
                    rect(x + 56, y + 32, 84, 20),
                    &radio_text(s, i),
                    false,
                    t.muted,
                    false,
                )?;
                c.icon(
                    k + 6,
                    rect(x + 140, y + 22, 20, 20),
                    '\u{e76c}',
                    10.,
                    t.muted,
                )?;
                c.target(
                    k + 7,
                    rect(x + 50, y, 116, 64),
                    Action::Open(page),
                    name,
                    Role::Button,
                )?
            }
        }
        Power => {
            // The heading opens all plans. The three V1 shortcuts use stable slot IDs,
            // even when a custom plan changes the order of the reported list.
            let wide = r.w == WIDTH;
            let active = active_plan(s);
            c.text(
                k + 1,
                rect(x + 12, y + 2, r.w - 42, 26),
                active,
                true,
                t.ink,
                false,
            )?;
            c.icon(
                k + 2,
                rect(r.right() - 26, y + 2, 20, 26),
                '\u{e76c}',
                10.,
                t.muted,
            )?;
            c.target(
                k + 6,
                rect(x, y, r.w, 30),
                Action::Open(Page::Power),
                title,
                Role::Button,
            )?;
            let w = (r.w - 36) / 3;
            for (i, (slot, label)) in [(2, "Silent"), (0, "Gaming"), (1, "Turbo")]
                .into_iter()
                .enumerate()
            {
                let key = k + 10 + i * 10;
                let cell = rect(x + 12 + i as u32 * (w + 6), y + 31, w, 26);
                let (color, glyph) = mode_look(label);
                let plan = d.plans.iter().enumerate().find(|(_, p)| p.id == slot);
                let on = plan.filter(|(_, p)| p.active).map(|_| c.theme.hue(color));
                let action = plan.map_or(Action::None, |(index, _)| Action::Plan(index));
                if wide {
                    c.chip(key, cell, label, on, action)?;
                } else {
                    c.disc_button(key, cell, glyph, label, on, action)?;
                }
            }
        }
        Sound | Display | Glass => {
            let (level, icon, value, page) = match tile {
                Sound => (Level::Sound, speaker(d.muted), d.volume, Some(Page::Sound)),
                Display => (
                    Level::Display,
                    '\u{e706}',
                    d.brightness,
                    Some(Page::Display),
                ),
                _ => (Level::Glass, '\u{e91b}', s.level_now(Level::Glass), None),
            };
            c.icon(k + 2, rect(x + 10, y + 5, 22, 24), icon, 14., t.ink)?;
            // A small tile without a chevron gives that room to its name.
            let edge = if page.is_none() && r.w < 200 { 48 } else { 70 };
            c.text(
                k + 3,
                rect(x + 36, y + 5, r.w - 34 - edge, 24),
                title,
                true,
                t.ink,
                false,
            )?;
            if let Some(v) = value {
                c.text(
                    k + 4,
                    rect(r.right() - edge, y + 5, 44, 24),
                    &format!("{v}%"),
                    false,
                    t.muted,
                    true,
                )?
            }
            if let Some(page) = page {
                c.icon(
                    k + 5,
                    rect(r.right() - 26, y + 5, 20, 24),
                    '\u{e76c}',
                    10.,
                    t.muted,
                )?;
                c.target(
                    k + 6,
                    rect(x, y, r.w, 30),
                    Action::Open(page),
                    title,
                    Role::Button,
                )?
            }
            c.slider(
                k + 10,
                rect(x + 12, y + 30, r.w - 24, 28),
                level,
                title,
                value,
            )?;
        }
        Media => {
            let accent = s.accent.unwrap_or(t.fill);
            if let Some(cover) = s.cover.as_ref().filter(|n| n.size() == (COVER, COVER)) {
                c.node(k + 2, x + 10, y + 10, cover.clone());
            } else {
                let art = rect(x + 10, y + 10, COVER, COVER);
                c.shape(k + 2, art, t.hover, 9.)?;
                c.icon(k + 3, art, '\u{e8d6}', 20., t.ink)?;
            }
            let text = if s.song.is_empty() {
                "Now Playing"
            } else {
                &s.song
            };
            if s.song.is_empty() || s.artist.is_empty() {
                c.text(k + 1, rect(x + 62, y, 104, 64), text, true, t.ink, false)?;
            } else {
                c.text(
                    k + 1,
                    rect(x + 62, y + 12, 104, 20),
                    text,
                    true,
                    t.ink,
                    false,
                )?;
                let by = rect(x + 62, y + 32, 104, 20);
                c.text(k + 9, by, &s.artist, false, t.muted, false)?;
            }
            // The cover and the names bring the player forward.
            if !s.song.is_empty() {
                c.target(
                    k + 50,
                    rect(x, y, 170, r.h),
                    Action::Launch(Launch::Player),
                    "Open the player",
                    Role::Button,
                )?;
            }
            for (i, h) in [10, 15, 12, 8].into_iter().enumerate() {
                let h = if s.playing { h } else { 3 };
                c.shape(
                    k + i + 4,
                    rect(x + 174 + 5 * i as u32, y + 39 - h, 3, h),
                    accent,
                    1.5,
                )?;
            }
            for (i, (icon, name)) in [
                ('\u{e892}', "Previous"),
                (
                    if s.playing { '\u{e769}' } else { '\u{e768}' },
                    "Play or pause",
                ),
                ('\u{e893}', "Next"),
            ]
            .into_iter()
            .enumerate()
            {
                c.glyph_button(
                    k + 10 + i * 10,
                    rect(x + 202 + 42 * i as u32, y + 14, 36, 36),
                    icon,
                    name,
                    false,
                    Action::Media(i),
                )?
            }
        }
        Buttons => {
            // V1's five: Appearance, Keyboard light, Screenshot, Cast, then More (the Quick
            // actions page: every chip, and the switches not on the grid).
            let left = x + (r.w - 62 * 5) / 2;
            for (i, quick) in QUICK.iter().enumerate() {
                let (glyph, caption, on, action) = if i < 4 {
                    quick_disc(s, i)
                } else {
                    (
                        '\u{e70d}',
                        if s.inline() && s.page == Page::Buttons {
                            "Less"
                        } else {
                            "More"
                        },
                        None,
                        Action::Open(Page::Buttons),
                    )
                };
                let (k, cell) = (k + 10 + i * 10, left + 62 * i as u32);
                let name = if i == 4 {
                    if s.inline() && s.page == Page::Buttons {
                        "Less quick actions"
                    } else {
                        "More quick actions"
                    }
                } else {
                    quick.0
                };
                let caption = if s.quick_wait(i) {
                    "Saving…"
                } else {
                    caption
                };
                let disc = rect(cell + 14, y + 6, 34, 34);
                let on = on.map(|color| t.hue(color));
                c.disc(k + 1, disc, on.unwrap_or(t.hover))?;
                c.icon(k + 2, disc, glyph, 15., on.map_or(t.ink, on_ink))?;
                // The caption and the disc are one accessible target.
                c.target(k, rect(cell, y, 62, r.h), action, name, Role::Button)?;
                c.text(
                    k + 3,
                    rect(cell, y + 42, 62, 16),
                    caption,
                    false,
                    t.muted,
                    true,
                )?;
            }
        }
        _ => {
            // Focus is the moon, off or on; its disc carries the state and spins (motion.rs).
            let icon = glyph(tile);
            let page = match tile {
                Focus => Some(Page::Focus),
                Studio => Some(Page::Studio),
                Battery => Some(Page::Battery),
                _ => None,
            };
            let switch = tile.toggle();
            let value = switch.and_then(|t| s.system.get(t));
            let active = value == Some(true)
                || (tile == Focus && !s.focus_mode.is_empty())
                || (tile == Presenter && s.presenting)
                || (tile == Studio && d.studio.contains(&Some(true)));
            let a = rect(x + 10, y + 14, 36, 36);
            let on = c.theme.hue(accent(tile));
            c.disc(k + 1, a, if active { on } else { t.hover })?;
            if tile == Battery {
                battery_icon(c, s, k + 60, a)?
            } else {
                c.icon(k + 2, a, icon, 17., if active { on_ink(on) } else { t.ink })?;
            }
            c.text(
                k + 3,
                // Clear of the arrow, else 12 DIP from the tile's edge.
                rect(
                    x + 54,
                    y + 2,
                    // The lit hotspot keeps room for its QR button.
                    r.w - if tile == Hotspot && active {
                        94
                    } else if page.is_some() {
                        84
                    } else {
                        66
                    },
                    if page.is_some() || (tile == Hotspot && active) {
                        38
                    } else {
                        36
                    },
                ),
                title,
                true,
                t.ink,
                false,
            )?;
            let status = match tile {
                _ if switch.is_some_and(|v| s.toggling[v as usize].is_some()) => "◌  Switching",
                _ if switch.is_some_and(|v| s.last_switch == Some((2 + v as usize, false))) => {
                    "Tap to retry"
                }
                Studio if d.studio.iter().all(Option::is_none) => "View effects",
                // V1: the one effect's name, or how many are on.
                Studio => match d.studio.iter().filter(|v| **v == Some(true)).count() {
                    0 => "Off",
                    1 => STUDIO[d.studio.iter().position(|v| *v == Some(true)).unwrap_or(0)],
                    2 => "2 on",
                    3 => "3 on",
                    _ => "4 on",
                },
                Battery => "Power plan",
                Focus => FOCUS_MODES
                    .iter()
                    .find(|m| m.0 == s.focus_mode)
                    .map_or("Off", |m| m.1),
                _ if switch.is_some() && !s.system_ready => "",
                _ if switch.is_some() && value.is_none() => "Unavailable",
                Camera if active => "Apps can use it",
                Camera => "Blocked",
                Mirror => "See yourself",
                Prompter => "Read a script",
                Nearby if active => "My devices",
                Saver if active && s.ac => "On battery",
                // (A half tile has no room for what it hides.)
                Presenter if active && r.w > 200 => "Pop-ups, widgets and song hidden",
                _ if active => "On",
                _ => "Off",
            };
            c.text(
                k + 4,
                rect(x + 54, y + 32, r.w - 82, 22),
                status,
                false,
                t.muted,
                false,
            )?;
            if page.is_some() {
                c.icon(
                    k + 5,
                    rect(r.right() - 26, y + 21, 20, 22),
                    '\u{e76c}',
                    10.,
                    t.muted,
                )?
            }
            let action = match (page, switch) {
                (Some(page), _) => Action::Open(page),
                (None, Some(t)) if value.is_some() => Action::Toggle(t),
                _ if tile == Presenter => Action::Presenter,
                _ if tile == Mirror => Action::Launch(Launch::Mirror),
                _ if tile == Prompter => Action::Launch(Launch::Prompter),
                _ => Action::None,
            };
            // Split like macOS/V1: the disc switches it, the name and arrow open its page.
            // Studio opens its list from the disc too, as in V1.
            if tile == Focus {
                let quick = focus_toggle(s);
                let rest = rect(a.right() + 4, y, r.right() - a.right() - 4, r.h);
                c.target(k + 6, rest, action, title, Role::Button)?;
                c.hit(k + 7, a, quick, title, Role::Button, 18.)?
            } else {
                c.target(k + 6, r, action, title, Role::Button)?;
                if tile == Hotspot && active {
                    let b = rect(r.right() - 36, y + 18, 28, 28);
                    c.icon(k + 5, b, '\u{ed14}', 15., t.ink)?;
                    c.hit(
                        k + 7,
                        b,
                        Action::Launch(Launch::HotspotQr),
                        "Show the hotspot's QR code",
                        Role::Button,
                        14.,
                    )?
                }
            }
        }
    }
    Ok(())
}
/// The Wi-Fi page's network tools (V1 NetTools): glyph, name, hint.
const TOOLS: [(Tool, char, &str, &str); 6] = [
    (Tool::FlushDns, '\u{e72c}', "Flush DNS", ""),
    (
        Tool::RenewIp,
        '\u{e895}',
        "Renew IP",
        "drops Wi-Fi a moment",
    ),
    (
        Tool::ResetWinsock,
        '\u{e7f8}',
        "Reset Winsock…",
        "needs a restart",
    ),
    (Tool::CopyIp, '\u{e8c8}', "Copy IP Address", ""),
    (Tool::SpeedTest, '\u{ec4a}', "Speed Test", "fast.com"),
    (Tool::Settings, '\u{e713}', "Network Settings…", ""),
];
/// A new secured network's password (V1 JoinPage): what it asks for, the field (dots unless the
/// eye is on), what is happening or what went wrong, Cancel and Join.
fn join_page(c: &mut Canvas<'_>, s: &State) -> Result<u32> {
    let t = c.theme;
    let Some(j) = &s.join else {
        return Ok(TOP);
    };
    let y = TOP;
    // The buttons sit one standard gap under the field, or under the message when one shows.
    let message = j.waiting || !j.error.is_empty();
    let buttons = y + if message { 136 } else { 104 };
    let h = buttons + 30 + 14 - y;
    c.shape(tile_id(Tile::Connections), rect(X, y, 340, h), t.tile, 18.)?;
    let lock = t.hue(BLUE);
    c.shape(2601, rect(32, y + 14, 30, 30), lock, 15.)?;
    c.icon(
        2602,
        rect(32, y + 14, 30, 30),
        '\u{e72e}',
        14.,
        on_ink(lock),
    )?;
    c.text(
        2603,
        rect(72, y + 14, 272, 30),
        &format!("{} · enter the password", j.security),
        false,
        t.muted,
        false,
    )?;
    let red = 0xffe5484d;
    c.node(
        2610,
        32,
        y + 56,
        glass_ui::Node::leaf(
            312,
            36,
            glass_ui::Paint::Rect {
                argb: t.hover,
                radius: 10.,
                border: (!j.error.is_empty()).then_some(red),
            },
        )?,
    );
    let (text, ink) = if j.key.is_empty() {
        ("Password".to_string(), t.muted)
    } else if j.show {
        (j.key.reveal().to_string(), t.ink)
    } else {
        ("•".repeat(j.key.len()), t.ink)
    };
    c.text(2611, rect(44, y + 56, 250, 36), &text, false, ink, false)?;
    c.glyph_button(
        2620,
        rect(308, y + 59, 32, 30),
        if j.show { '\u{ed1a}' } else { '\u{e7b3}' },
        if j.show {
            "Hide password"
        } else {
            "Show password"
        },
        false,
        Action::Reveal,
    )?;
    if j.waiting {
        c.shape(2630, rect(36, y + 102, 304, 3), BLUE, 1.5)?;
        c.pulse.push(2630);
        c.text(
            2631,
            rect(32, y + 108, 312, 22),
            &format!("Connecting to {}…", j.ssid),
            false,
            t.muted,
            false,
        )?;
    } else if message {
        c.text(2632, rect(32, y + 100, 312, 30), j.error, false, red, false)?;
    }
    c.button(
        2640,
        rect(152, buttons, 92, 30),
        "Cancel",
        false,
        Action::Back,
    )?;
    c.button(
        2650,
        rect(252, buttons, 92, 30),
        "Join",
        !j.waiting && !j.key.is_empty(),
        Action::Join,
    )?;
    Ok(TOP + h)
}
fn active_plan(s: &State) -> &str {
    s.data
        .plans
        .iter()
        .find(|p| p.active)
        .map_or("Unavailable", |p| &p.name)
}

fn focus_page(c: &mut Canvas<'_>, s: &State, top: u32) -> Result<u32> {
    use crate::focus::{PAGE, clock, listed, now_ticks, until};
    let t = c.theme;
    let a = &s.focus_apps;
    let mut y = top;
    if let Some(mode) = a.editing {
        let n = (a.names.len() - a.offset).min(PAGE);
        let paged = a.names.len() > PAGE;
        c.shape(
            plate_id(top),
            rect(X, y, 340, if paged { 94 } else { 56 } + n as u32 * 38),
            t.tile,
            18.,
        )?;
        c.text(
            2100,
            rect(34, y + 10, 222, 28),
            &format!("{} · Allowed apps", FOCUS_MODES[mode].1),
            true,
            t.ink,
            false,
        )?;
        c.button(
            2110,
            rect(264, y + 10, 78, 28),
            "Done",
            false,
            Action::FocusApps(4),
        )?;
        y += 46;
        for (i, name) in a.names.iter().enumerate().skip(a.offset).take(n) {
            let on = listed(&a.lists[mode], name);
            let k = 30000 + 100 * (i - a.offset);
            c.text(k + 2, rect(36, y, 264, 38), name, false, t.ink, false)?;
            if on {
                c.shape(k + 1, rect(315, y + 8, 22, 22), PURPLE, 11.)?;
                c.icon(k + 3, rect(312, y, 28, 38), '\u{e73e}', 12., on_ink(PURPLE))?;
            }
            c.target(
                k + 6,
                rect(26, y, 324, 38),
                Action::FocusAllow(i),
                name,
                Role::CheckBox,
            )?;
            y += 38;
        }
        if !paged {
            return Ok(y + 10);
        }
        if a.offset > 0 {
            c.button(
                2120,
                rect(34, y + 8, 92, 28),
                "Previous",
                false,
                Action::FocusMore(false),
            )?;
        }
        if a.offset + n < a.names.len() {
            c.button(
                2130,
                rect(250, y + 8, 92, 28),
                "Next",
                false,
                Action::FocusMore(true),
            )?;
        }
        c.text(
            2140,
            rect(132, y + 8, 112, 28),
            &format!("{} / {}", a.offset / PAGE + 1, a.names.len().div_ceil(PAGE)),
            false,
            t.muted,
            true,
        )?;
        return Ok(y + 48);
    }
    c.shape(plate_id(top), rect(X, y, 340, 334), t.tile, 18.)?;
    for (i, (key, name)) in FOCUS_MODES.iter().copied().enumerate() {
        let k = 30000 + i * 100;
        let on = s.focus_mode == key;
        let glyph = ['\u{e708}', '\u{e821}', '\u{e7fc}', '\u{e7e8}'][i];
        let info = if !on {
            String::new()
        } else if s.focus_until > 0 {
            format!("Until {}", clock(s.focus_until))
        } else {
            "On".into()
        };
        list_row(c, k, y, 50, glyph, on.then_some(PURPLE), name, &info)?;
        c.target(
            k + 6,
            rect(26, y, 222, 50),
            Action::FocusMode(i),
            name,
            Role::CheckBox,
        )?;
        c.button(
            k + 10,
            rect(256, y + 11, 86, 28),
            "Apps…",
            false,
            Action::FocusApps(i),
        )?;
        y += 50;
    }
    let now = now_ticks();
    let end = clock(until(now, 1, 0));
    c.text(
        2100,
        rect(34, y + 4, 308, 24),
        if s.focus_mode.is_empty() {
            "Start Do Not Disturb"
        } else {
            "Duration"
        },
        true,
        t.ink,
        false,
    )?;
    for (i, (x, w, title)) in [
        (
            32,
            72,
            if s.focus_until > 0 {
                "+30 min"
            } else {
                "1 hour"
            },
        ),
        (110, 74, end.as_str()),
        (190, 72, "08:00"),
        (268, 76, "No end"),
    ]
    .into_iter()
    .enumerate()
    {
        if i == 2 && end == "08:00" {
            continue;
        }
        c.chip(
            2120 + i * 10,
            rect(x, y + 34, w, 28),
            title,
            None,
            Action::FocusTimer(i),
        )?;
    }
    y += 80;
    c.shape(2971, rect(32, y, 312, 1), t.line, 0.)?;
    c.text(
        2973,
        rect(32, y + 3, 312, 44),
        "Focus Settings…",
        false,
        t.ink,
        false,
    )?;
    c.target(
        2972,
        rect(24, y + 3, 328, 44),
        Action::Launch(Launch::Settings(Page::Focus)),
        "Focus Settings",
        Role::Button,
    )?;
    Ok(y + 54)
}

/// The looks an app can have, in the order of their rows.
pub(crate) const LOOKS: [(AppLook, char, &str, &str); 4] = [
    (
        AppLook::Same,
        '\u{e8fb}',
        "Same as always",
        "The glass you set",
    ),
    (AppLook::Clear, '\u{e7b3}', "Clearer", "See more through it"),
    (
        AppLook::Solid,
        '\u{e73b}',
        "More solid",
        "See less through it",
    ),
    (
        AppLook::Hidden,
        '\u{ed1a}',
        "Hidden",
        "Touch the edge to see them",
    ),
];
/// The bar's and the Dock's glass while one app is in front: one of four, on the drop.
fn app_glass_page(c: &mut Canvas<'_>, s: &State) -> Result<u32> {
    let t = c.theme;
    let mut y = TOP;
    c.shape(plate_id(y), rect(X, y, 340, 246), t.tile, 18.)?;
    y += 6;
    for (i, (look, glyph, name, detail)) in LOOKS.into_iter().enumerate() {
        let k = 30_000 + 100 * i;
        let r = rect(24, y, 328, 50);
        let on = look == s.app_glass.look;
        let mut said = name.to_owned();
        if on {
            glass_drop(c, PICKED, r.inset(4, 3), soft(t.hue(BLUE)), 14.)?;
            c.icon(k + 5, rect(306, y, 30, 50), '\u{e73e}', 13., t.ink)?;
            // (Its icon: the name lies on the glass, on a halo of its own.)
            c.picks.push((PICKED, k + 3));
            said += ", in use";
        }
        list_row(c, k, y, 50, glyph, on.then_some(BLUE), name, detail)?;
        c.target(k + 6, r, Action::AppGlass(look), &said, Role::Button)?;
        y += 50;
    }
    let where_ = "For the menu bar and the Dock, while it is in front";
    c.text(
        2950,
        rect(34, y + 4, 306, 30),
        where_,
        false,
        t.muted,
        false,
    )?;
    Ok(TOP + 246)
}
fn details(c: &mut Canvas<'_>, s: &State, top: u32) -> Result<u32> {
    if s.page == Page::Focus {
        return focus_page(c, s, top);
    }
    let t = c.theme;
    let d = &s.data;
    let k = if s.root == Page::Center {
        plate_id(top)
    } else {
        s.page.source().map_or(plate_id(top), tile_id)
    };
    let mut y = top;
    let mut count = 0;
    let mut height = 44;
    let mut empty = "";
    let mut header = 54;
    let mut tools = 0;
    // The Battery page only: V1's charge-limit line, then the apps using the most energy.
    let battery = s.page == Page::Battery;
    let limit = battery
        .then(|| match s.charging_paused && s.ac {
            true => Some(paused_text(s.charge_limit)),
            false => charge_limit_text(s.charge_limit, s.ac),
        })
        .flatten();
    let energy = if battery {
        s.energy.lock().map(|e| e.clone()).unwrap_or_default()
    } else {
        Energy::Idle
    };
    let energy_rows = match &energy {
        Energy::Idle => 0,
        Energy::Ready(r) if !r.is_empty() => r.len() as u32,
        _ => 1,
    };
    // V1/macOS sub-page: a section header over the list and a settings link at the bottom.
    let (section, footer) = match s.page {
        Page::Wifi => ("Networks", "Wi-Fi Settings…"),
        Page::Bluetooth => ("Devices", "Bluetooth Settings…"),
        Page::Power | Page::Battery => ("G-Helper modes", "Battery Settings…"),
        Page::Studio => ("Camera effects", "Camera Settings…"),
        Page::Sound if !d.outputs.is_empty() => ("Output", "Sound Settings…"),
        Page::Sound => ("", "Sound Settings…"),
        Page::Display => ("", "Display Settings…"),
        _ => ("", ""),
    };
    match s.page {
        Page::Wifi | Page::Bluetooth => {
            height = 50;
            count = if s.page == Page::Wifi {
                d.networks.len()
            } else {
                d.devices.len()
            };
            if s.page == Page::Wifi {
                tools = 1 + if s.tools { TOOLS.len() } else { 0 };
            }
            empty = if s.busy {
                "Searching…"
            } else if s.page == Page::Wifi && d.location_off {
                "Turn on Location to see Wi-Fi networks"
            } else {
                "No devices or networks available"
            };
        }
        Page::Sound => {
            count = d.outputs.len() + d.apps.len();
            // Under its own tile the master slider is already there: the mute buttons only.
            header = if s.inline() { 48 } else { 112 };
            height = 56;
            empty = "No individual outputs or apps"
        }
        Page::Display => {
            let rows: u32 = display_rows(s).iter().map(|r| r.1).sum();
            header = rows + if s.inline() { 4 } else { 72 }
        }
        Page::Power | Page::Battery => {
            header = if limit.is_some() { 84 } else { 64 };
            height = 50;
            count = d.plans.len();
            empty = "Open G-Helper to see its modes"
        }
        Page::Studio => {
            header = 0;
            height = 50;
            count = STUDIO.len()
        }
        Page::Apps => {
            header = 0;
            count = s.menu().len();
            empty = "No accessible menus in this app"
        }
        Page::Buttons => {
            header = QUICK.len() as u32 * CHIPS + PALETTE_H;
            height = 50;
            count = quick_row(&s.grid).len();
        }
        _ => {}
    }
    // V1's Input section: the microphones, then the default one's level.
    let mics = if s.page == Page::Sound {
        s.inputs.len().min(8) as u32
    } else {
        0
    };
    let mic_level = s.inputs.iter().find(|i| i.connected).and_then(|i| i.level);
    let input = if mics > 0 {
        SECTION + mics * 34 + if mic_level.is_some() { 38 } else { 0 }
    } else {
        0
    };
    // Bound a single retained list by the native surface extent.
    let count = count.min(((8192 - header - top) / height) as usize - tools);
    let rows = (count as u32).max((!empty.is_empty()) as u32);
    // V1's note under the Studio effects: they reach the camera only when an app next starts it.
    let note =
        (s.page == Page::Studio).then_some("Applies the next time an app turns the camera on");
    let extra: i32 = (0..count).map(|i| row_extra(s, i)).sum();
    // The Sound page's second heading.
    let apps = s.page == Page::Sound && count > d.outputs.len();
    let h = header
        + ((rows + tools as u32) * height).saturating_add_signed(extra)
        + if apps { SECTION } else { 0 }
        + if note.is_some() { 34 } else { 0 }
        + if section.is_empty() { 0 } else { SECTION }
        + input
        + if energy_rows > 0 {
            SECTION + energy_rows * 44
        } else {
            0
        }
        + if footer.is_empty() { 0 } else { 44 };
    c.shape(k, rect(X, top, 340, h), t.tile, 18.)?;
    if let Some(note) = note {
        c.text(
            2950,
            rect(34, top + h - 78, 306, 30),
            note,
            false,
            t.muted,
            false,
        )?;
    }
    match s.page {
        Page::Wifi | Page::Bluetooth => {
            let wifi = s.page == Page::Wifi;
            let enabled = if wifi { d.wifi } else { d.bluetooth };
            c.switch(
                2000,
                rect(32, y + 10, 42, 34),
                enabled,
                s.page.name(),
                if wifi {
                    Action::Wifi
                } else {
                    Action::Bluetooth
                },
            )?;
            let label = match enabled {
                Some(true) => "On",
                Some(false) => "Off",
                None => "Unavailable",
            };
            c.text(2010, rect(84, y, 110, 54), label, true, t.ink, false)?;
            c.button(
                2020,
                rect(240, y + 13, 104, 28),
                if s.busy { "Searching…" } else { "Refresh" },
                false,
                Action::Scan,
            )?;
            if s.busy {
                c.shape(2030, rect(36, y + 49, 304, 3), BLUE, 1.5)?;
                c.pulse.push(2030);
            }
        }
        Page::Sound => {
            let name = if d.muted == Some(true) {
                "Unmute"
            } else {
                "Mute"
            };
            let mic = if d.mic_muted == Some(true) {
                "Unmute mic"
            } else {
                "Mute mic"
            };
            if !s.inline() {
                c.text(
                    2100,
                    rect(32, y + 6, 240, 26),
                    "Master volume",
                    true,
                    t.ink,
                    false,
                )?;
                if let Some(v) = d.volume {
                    c.text(
                        2101,
                        rect(288, y + 6, 56, 26),
                        &format!("{v}%"),
                        false,
                        t.muted,
                        true,
                    )?
                }
                c.slider(
                    2110,
                    rect(32, y + 32, 312, 30),
                    Level::Sound,
                    "Master volume",
                    d.volume,
                )?;
            }
            let buttons = y + if s.inline() { 8 } else { 70 };
            if d.muted.is_some() {
                c.button(2120, rect(32, buttons, 144, 28), name, false, Action::Mute)?
            }
            if d.mic_muted.is_some() {
                c.button(2130, rect(186, buttons, 158, 28), mic, false, Action::Mic)?
            }
        }
        Page::Display => {
            if !s.inline() {
                c.text(
                    2200,
                    rect(32, y + 6, 240, 26),
                    "Brightness",
                    true,
                    t.ink,
                    false,
                )?;
                c.slider(
                    2210,
                    rect(32, y + 32, 312, 30),
                    Level::Display,
                    "Brightness",
                    d.brightness,
                )?;
            }
            display_page(c, s, y + if s.inline() { 4 } else { 72 })?;
        }
        Page::Buttons => {
            for (i, (name, glyph, color, chips)) in QUICK.into_iter().enumerate() {
                let (k, y) = (
                    30000 + 10000 + i * 100,
                    y + i as u32 * CHIPS + if i > 1 { PALETTE_H } else { 0 },
                );
                let lit = match i {
                    1 => s.keyboard.is_some_and(|l| l > 0),
                    4 => s.system.awake_mode != 0,
                    _ => true,
                };
                let color = t.hue(color);
                c.shape(
                    k + 2,
                    rect(34, y + 8, 30, 30),
                    if lit { color } else { t.hover },
                    15.,
                )?;
                c.icon(
                    k + 3,
                    rect(34, y + 8, 30, 30),
                    glyph,
                    14.,
                    if lit { on_ink(color) } else { t.ink },
                )?;
                // Keep preview state separate from actual Aura settings, owned by G-Helper.
                if i == 1 {
                    let (rgb, label) = KEY_COLORS[s.key_preview.min(KEY_COLORS.len() - 1)];
                    let feedback = s.color_feedback();
                    let preview = if feedback.is_empty() {
                        format!("{label} preview")
                    } else {
                        feedback.to_owned()
                    };
                    c.shape(k + 30, rect(34, y + 81, 26, 26), rgb, 8.)?;
                    c.icon(k + 31, rect(34, y + 81, 26, 26), glyph, 14., on_ink(rgb))?;
                    c.text(
                        k + 32,
                        rect(76, y + 81, 151, 26),
                        &preview,
                        false,
                        t.muted,
                        false,
                    )?;
                    c.button(
                        k + 33,
                        rect(230, y + 80, 114, 28),
                        "G-Helper ↗",
                        false,
                        Action::KeySettings,
                    )?;
                    c.button(
                        k + 90,
                        rect(32, y + 146, 150, 30),
                        if s.color_busy() {
                            "Sending…"
                        } else {
                            "Apply color"
                        },
                        !s.color_busy(),
                        Action::KeyColor(false),
                    )?;
                    c.button(
                        k + 94,
                        rect(188, y + 146, 156, 30),
                        "Restore G-Helper",
                        false,
                        Action::KeyColor(true),
                    )?;
                    for (j, &(rgb, label)) in KEY_COLORS.iter().enumerate() {
                        let key = k + 40 + j * 4;
                        let x = 32 + j as u32 * 26;
                        c.shape(key + 1, rect(x + 3, y + 116, 20, 20), rgb, 10.)?;
                        if j == s.key_preview {
                            c.icon(
                                key + 2,
                                rect(x, y + 113, 26, 26),
                                '\u{e73e}',
                                11.,
                                on_ink(rgb),
                            )?;
                        }
                        c.target(
                            key,
                            rect(x, y + 110, 26, 32),
                            Action::KeyPreview(j),
                            &format!("Preview {label}"),
                            Role::Button,
                        )?;
                    }
                }
                let name = if s.quick_wait(i) {
                    "Saving…"
                } else if i == 1 {
                    "Keyboard brightness"
                } else {
                    name
                };
                c.text(k + 4, rect(76, y + 8, 256, 30), name, true, t.ink, false)?;
                // One of them is the setting: a drop. Screenshot and Cast only run something.
                if matches!(i, 0 | 1 | 4) {
                    let all: Vec<_> = (chips.iter().enumerate())
                        .map(|(j, chip)| {
                            let (action, on) = quick_chip(s, i, j);
                            ((*chip).to_owned(), on, action)
                        })
                        .collect();
                    let key = QUICK_DROPS + 100 * i;
                    choices(c, key, rect(76, y + 44, 268, 28), color, None, &all)?;
                    continue;
                }
                let n = chips.len() as u32;
                let w = (268 - 6 * (n - 1)) / n;
                for (j, chip) in chips.iter().enumerate() {
                    let (action, on) = quick_chip(s, i, j);
                    c.chip(
                        k + 10 + 3 * j,
                        rect(76 + (w + 6) * j as u32, y + 44, w, 28),
                        chip,
                        on.then_some(color),
                        action,
                    )?;
                }
            }
        }
        Page::Power | Page::Battery => {
            let battery = s.charge.map_or_else(
                || "Battery unavailable".into(),
                |v| {
                    format!(
                        "{v}%   ·   {}",
                        if s.charging {
                            "Charging"
                        } else if s.ac {
                            "Plugged in"
                        } else {
                            "Battery"
                        }
                    )
                },
            );
            // Battery, then the running mode and what it does to the RTX (V1 Battery menu).
            battery_icon(c, s, 2340, rect(34, y + 18, 38, 28))?;
            c.text(
                2300,
                rect(
                    82,
                    y + 10,
                    if s.system.picker.is_some() { 158 } else { 252 },
                    22,
                ),
                &battery,
                true,
                t.ink,
                false,
            )?;
            if s.system.picker.is_some() {
                c.button(
                    2360,
                    rect(246, y + 6, 94, 26),
                    "More options",
                    false,
                    Action::Launch(Launch::Picker),
                )?;
            }
            let running = d.plans.iter().find(|p| p.active).map_or_else(
                || active_plan(s).to_string(),
                |p| format!("{}   ·   {}", p.name, gpu_text(p.id, &p.name)),
            );
            c.text(
                2310,
                rect(82, y + 32, 252, 18),
                &running,
                false,
                t.muted,
                false,
            )?;
            if let Some(line) = &limit {
                c.text(2320, rect(82, y + 54, 252, 18), line, false, t.muted, false)?;
            }
        }
        _ => {}
    }
    y += header;
    if !section.is_empty() {
        if header > 0 {
            c.shape(2961, rect(32, y, 312, 1), t.line, 0.)?
        }
        c.text(
            2960,
            rect(32, y + 10, 312, 18),
            section,
            true,
            t.muted,
            false,
        )?;
        y += SECTION;
    }
    if count == 0 && !empty.is_empty() {
        c.text(2900, rect(X, y, 340, height), empty, false, t.muted, true)?;
        y += height;
    }
    for i in 0..count + tools {
        if i >= count {
            // Network Tools (V1): one row folds them; each tool's hint or result on the right.
            let k = 30000 + (TOOL_ROWS + i - count) * 100;
            let r = rect(24, y, 328, height);
            c.shape(k + 1, rect(32, y, 312, 1), t.line, 0.)?;
            let (glyph, name, hint, action) = match (i - count).checked_sub(1) {
                None => (
                    '\u{e90f}',
                    "Network Tools",
                    if s.tools { "Hide" } else { "Show" },
                    Action::Tools,
                ),
                Some(j) => {
                    let (tool, glyph, name, hint) = TOOLS[j];
                    (glyph, name, hint, Action::Tool(tool))
                }
            };
            c.icon(k + 3, rect(32, y + 7, 30, 30), glyph, 14., t.ink)?;
            c.text(k + 4, rect(72, y, 168, height), name, false, t.ink, false)?;
            right_text(c, k + 5, 336, y, height, hint, t.muted)?;
            c.target(k + 6, r, action, name, Role::Button)?;
            y += height;
            continue;
        }
        if apps && i == d.outputs.len() {
            c.shape(2152, rect(32, y, 312, 1), t.line, 0.)?;
            let heading = rect(32, y + 10, 312, 18);
            c.text(2153, heading, "Apps", true, t.muted, false)?;
            let hint = s.only_hint();
            if !hint.is_empty() {
                let hint = c.ui.label(hint, 12., 400, 256, true, t.muted)?;
                let (w, h) = hint.size();
                c.node(2154, 344 - w, y + 10 + 18_u32.saturating_sub(h) / 2, hint);
            }
            y += SECTION;
        }
        // A network or device keeps its number (and its layers) while the list changes round it.
        let slot = match s.page {
            Page::Wifi => s.links.slot(true, &d.networks, i),
            Page::Bluetooth => s.links.slot(false, &d.devices, i),
            _ => i,
        };
        let k = 30000 + slot * 100;
        let height = height.saturating_add_signed(row_extra(s, i));
        let r = rect(24, y, 328, height);
        // Rows led by a coloured disc need no rules between them (macOS).
        if match s.page {
            Page::Sound => i > d.outputs.len(),
            Page::Apps => i > 0 || header > 0,
            _ => false,
        } {
            c.shape(k + 1, rect(32, y, 312, 1), t.line, 0.)?
        }
        match s.page {
            Page::Wifi | Page::Bluetooth => {
                let wifi = s.page == Page::Wifi;
                let item = if wifi { &d.networks[i] } else { &d.devices[i] };
                let open = matches!(item.security, "Open" | "Enhanced Open");
                let connected = connected_text(item.level);
                // The network in use: band, rate and live speed (V1's card line).
                let detail = match (wifi, item.connected) {
                    (true, true) => item.detail.as_str(),
                    (false, true) => connected.as_str(),
                    (true, false) if open => "Open network",
                    (true, false) => "Secured",
                    (false, false) if item.paired => "Paired",
                    _ => "",
                };
                let (detail, traffic) = traffic_line(detail);
                // What the last click on it is doing, or how it ended, in place of all that.
                let link = s.links.of(wifi, item);
                let detail = match link {
                    Some((doing, None)) => doing.text(),
                    Some((_, Some(Err(why)))) => why,
                    Some((Doing::Disconnect, _)) => "Disconnected",
                    Some((Doing::Connect, _)) if detail.is_empty() => "Connected",
                    _ => detail,
                };
                let failed = matches!(link, Some((_, Some(Err(_)))));
                let color = if wifi { BLUE } else { INDIGO };
                let glyph = row_glyph(wifi, item);
                let words = height.min(50);
                let on = item.connected.then_some(t.hue(color));
                let disc = rect(34, y + (words - 30) / 2, 30, 30);
                c.disc(k + 2, disc, on.unwrap_or(t.hover))?;
                c.icon(k + 3, disc, glyph, 14., on.map_or(t.ink, on_ink))?;
                // The reason why not has the whole row: its label moves up beside the name.
                let (room, ink) = if failed {
                    (268, danger(t))
                } else {
                    (180, t.muted)
                };
                list_words(c, k, y, words, &item.name, detail, room, ink)?;
                if let Some(traffic) = traffic {
                    let below = rect(76, y + 43, 180, 17);
                    c.text(k + 8, below, traffic, false, t.muted, false)?;
                }
                let action = if wifi {
                    Action::Network(slot)
                } else {
                    Action::Device(slot)
                };
                let label = match (wifi, item.connected, item.id.is_empty(), item.paired) {
                    (_, true, ..) => "Disconnect",
                    (true, false, false, _) | (false, false, _, true) => "Connect",
                    (true, false, true, _) => "Join",
                    _ => "Pair",
                };
                let end = rect(314, y + (height - 22) / 2, 22, 22);
                match link {
                    Some((_, None)) => c.waiting(k + SPINNER, end)?,
                    Some((Doing::Connect, Some(Ok(())))) => {
                        c.icon(k + TICK, end, '\u{e73e}', 14., t.ink)?
                    }
                    _ if failed => {
                        right_text(c, k + 5, 336, y + height / 2 - 19, 20, "Try again", t.ink)?
                    }
                    _ => right_text(c, k + 5, 336, y, height, label, t.muted)?,
                }
                c.target(k + 6, r, action, label, Role::Button)?
            }
            // Click one and sound moves there; its level is the master slider above.
            Page::Sound if i < d.outputs.len() => {
                let item = &d.outputs[i];
                let muted = item.connected && d.muted == Some(true);
                let glyph = match glass_sys::panel_data::device_icon(&item.name) {
                    icon if icon != '\0' && !muted => icon,
                    _ => speaker(Some(muted)),
                };
                let on = item.connected.then_some(t.hue(BLUE));
                let disc = rect(34, y + (height - 30) / 2, 30, 30);
                c.disc(k + 2, disc, on.unwrap_or(t.hover))?;
                c.icon(k + 3, disc, glyph, 14., on.map_or(t.ink, on_ink))?;
                let name = rect(76, y, 226, height);
                c.text(k + 4, name, &item.name, false, t.ink, false)?;
                if item.connected {
                    c.icon(k + 5, rect(306, y, 30, height), '\u{e73e}', 13., t.ink)?;
                }
                c.target(k + 6, r, Action::Output(i), &item.name, Role::Button)?;
            }
            Page::Sound => {
                let j = i - d.outputs.len();
                let a = &d.apps[j];
                let name = &a.name;
                let own = c.nodes.len();
                if let Some(img) = &a.icon {
                    c.node(k + 4, 32, y + 5, picture(img, 20)?);
                } else {
                    let glyph = if a.pid == 0 { '\u{e770}' } else { '\u{e71d}' };
                    c.icon(k + 4, rect(32, y + 5, 20, 20), glyph, 15., t.ink)?;
                }
                c.disc_button(
                    k + 5,
                    rect(310, y + 1, 30, 28),
                    speaker(Some(a.muted)),
                    &format!("{} {name}", if a.muted { "Unmute" } else { "Mute" }),
                    a.muted.then_some(BLUE),
                    Action::AppMute(j),
                )?;
                let only = s.only(j);
                let room = if only { 146 } else { 192 };
                c.text(k + 2, rect(60, y + 3, room, 24), name, false, t.ink, false)?;
                if only {
                    let label = format!(
                        "Only {name} makes sound. Apps that start later are not muted. End"
                    );
                    only_badge(c, k + ONLY, rect(210, y + 5, 44, 20), &label, j)?;
                }
                c.text(
                    k + 3,
                    rect(252, y + 3, 56, 24),
                    &format!("{}%", a.volume),
                    false,
                    t.muted,
                    true,
                )?;
                let track = rect(32, y + 26, 312, 26);
                c.slider(k + 10, track, Level::App(j), name, Some(a.volume))?;
                // One layer, so the whole row sinks and dims as one piece (`Effects::only`).
                let parts = c.nodes.split_off(own);
                let parts = parts.into_iter().map(|(x, at, n)| (x - r.x, at - y, n));
                let whole = glass_ui::Node::leaf(r.w, height, glass_ui::Paint::Empty)?
                    .with_children(parts.collect())?;
                c.node(k + WHOLE, r.x, y, whole);
            }
            Page::Buttons => {
                let tile = quick_row(&s.grid)[i];
                let switch = tile.toggle();
                let value = switch.and_then(|t| s.system.get(t));
                let detail = match value {
                    _ if !s.system_ready => "",
                    Some(true) => "On",
                    Some(false) => "Off",
                    None => "Unavailable",
                };
                let on = (value == Some(true)).then_some(accent(tile));
                list_row(c, k, y, height, glyph(tile), on, tile.title(), detail)?;
                if let (Some(t), Some(_)) = (switch, value) {
                    c.target(k + 6, r, Action::Toggle(t), tile.title(), Role::CheckBox)?
                }
            }
            Page::Studio => {
                let (glyph, name, detail, state, action, color) = {
                    // V1 StudioEffects.Glyphs.
                    let glyph = ['\u{e7b3}', '\u{e890}', '\u{e9a6}', '\u{e793}', '\u{e720}'][i];
                    if i == 4 {
                        // Voice focus is a microphone effect with no defaults store: V1 linked it
                        // to the Sound page in Windows Settings.
                        list_row(c, k, y, height, glyph, None, STUDIO[4], "Microphone")?;
                        right_text(c, k + 5, 336, y, height, "Settings ↗", t.muted)?;
                        c.target(
                            k + 6,
                            r,
                            Action::Launch(Launch::Settings(Page::Sound)),
                            STUDIO[4],
                            Role::Button,
                        )?;
                        y += height;
                        continue;
                    }
                    let detail = match d.studio[i] {
                        Some(true) => "On",
                        Some(false) => "",
                        None if s.studio_reading() => "",
                        None => "Unavailable",
                    };
                    (
                        glyph,
                        STUDIO[i],
                        detail,
                        d.studio[i],
                        Action::Studio(i),
                        TEAL,
                    )
                };
                let on = (state == Some(true)).then_some(color);
                let levels = choices_of(s, i);
                list_row(c, k, y, 50, glyph, on, name, detail)?;
                if state.is_some() {
                    c.target(k + 6, Rect { h: 50, ..r }, action, name, Role::CheckBox)?
                }
                if !levels.is_empty() {
                    let all: Vec<_> = (levels.iter().enumerate())
                        .map(|(j, l)| (l.label.to_owned(), l.now, Action::StudioLevel(i, j)))
                        .collect();
                    let at = rect(36, y + 50, 304, 26);
                    choices(c, k + 10, at, t.hue(color), None, &all)?;
                }
            }
            Page::Power | Page::Battery => {
                let plan = &d.plans[i];
                let (color, glyph) = mode_look(&plan.name);
                if plan.active {
                    glass_drop(c, PICKED, r.inset(4, 3), soft(t.hue(color)), 14.)?;
                    c.icon(k + 5, rect(306, y, 30, height), '\u{e73e}', 13., t.ink)?
                }
                let gpu = gpu_text(plan.id, &plan.name);
                list_row(
                    c,
                    k,
                    y,
                    height,
                    glyph,
                    plan.active.then_some(color),
                    &plan.name,
                    gpu,
                )?;
                c.target(
                    k + 6,
                    r,
                    Action::Plan(i),
                    &format!("{} {gpu}", plan.name),
                    Role::Button,
                )?
            }
            Page::Apps => {
                let m = &s.menu()[i];
                c.text(
                    k + 2,
                    rect(34, y, 278, height),
                    &m.label,
                    false,
                    if m.enabled { t.ink } else { t.muted },
                    false,
                )?;
                if !m.children.is_empty() {
                    c.icon(k + 3, rect(310, y, 32, height), '\u{e76c}', 12., t.muted)?
                }
                if m.enabled {
                    c.target(k + 4, r, Action::AppMenu(i), &m.label, Role::MenuItem)?
                }
            }
            _ => {}
        }
        y += height;
    }
    if mics > 0 {
        c.shape(2150, rect(32, y, 312, 1), t.line, 0.)?;
        c.text(
            2151,
            rect(32, y + 10, 312, 18),
            "Input",
            true,
            t.muted,
            false,
        )?;
        y += SECTION;
        for (i, mic) in s.inputs.iter().take(mics as usize).enumerate() {
            let k = 37000 + i * 10;
            c.icon(k, rect(32, y + 5, 20, 24), '\u{e720}', 14., t.ink)?;
            let name = rect(60, y + 5, 244, 24);
            c.text(k + 1, name, &mic.name, false, t.ink, false)?;
            if mic.connected {
                c.icon(k + 2, rect(310, y + 5, 30, 24), '\u{e73e}', 12., t.ink)?;
            }
            let pick = rect(28, y + 2, 316, 30);
            c.target(k + 3, pick, Action::Input(i), &mic.name, Role::Button)?;
            y += 34;
        }
        if mic_level.is_some() {
            let track = rect(32, y + 2, 312, 30);
            c.slider(2160, track, Level::Mic, "Microphone level", mic_level)?;
            y += 38;
        }
    }
    if energy_rows > 0 {
        c.shape(2962, rect(32, y, 312, 1), t.line, 0.)?;
        c.text(
            2963,
            rect(32, y + 10, 312, 18),
            "Energy Use \u{b7} Last Hour",
            true,
            t.muted,
            false,
        )?;
        y += SECTION;
        match &energy {
            Energy::Ready(rows) if !rows.is_empty() => {
                for (j, row) in rows.iter().enumerate() {
                    let k = 36000 + j * 100;
                    if let Some(icon) = &row.icon {
                        c.node(k + 8, 35, y + 8, picture(icon, 28)?);
                        list_words(c, k, y, 44, &row.name, "", 180, t.muted)?;
                    } else {
                        list_row(c, k, y, 44, '\u{ecaa}', None, &row.name, "")?;
                    }
                    right_text(c, k + 5, 336, y, 44, &row.share, t.muted)?;
                    y += 44;
                }
            }
            Energy::Loading => {
                // Where the first app's icon and name will be.
                c.waiting(2965, rect(38, y + 11, 22, 22))?;
                let words = rect(76, y, 264, 44);
                c.text(2967, words, "Loading\u{2026}", false, t.muted, false)?;
            }
            e => {
                let text = match e {
                    Energy::NeedsHelper => NEEDS_HELPER,
                    _ => "No energy data",
                };
                c.text(2964, rect(34, y, 306, 44), text, false, t.muted, false)?;
            }
        }
    }
    // Last, so the Tab key reaches it after the rows above it.
    if !footer.is_empty() {
        let f = top + h - 44;
        c.shape(2971, rect(32, f, 312, 1), t.line, 0.)?;
        c.target(
            2972,
            rect(24, f + 2, 328, 40),
            Action::Launch(Launch::Settings(s.page)),
            footer,
            Role::Button,
        )?;
        c.text(2973, rect(32, f, 312, 44), footer, false, t.ink, false)?;
    }
    Ok(top + h)
}
const NEEDS_HELPER: &str = "Turn on the admin helper in ModePicker to see this";
fn calendar(c: &mut Canvas<'_>, s: &State, room: u32) -> Result<(u32, u32)> {
    let t = c.theme;
    let cal = &s.calendar;
    let selected = cal.selected;
    let row = ((room - 106) / 6).clamp(24, 38);
    let mut y = TOP;
    c.text(
        4000,
        rect(26, y, 158, 32),
        &format!("{} {}", selected.name(), selected.year),
        true,
        t.ink,
        false,
    )?;
    c.glyph_button(
        4010,
        rect(188, y, 32, 32),
        '\u{e76b}',
        "Previous",
        false,
        Action::Advance(false),
    )?;
    c.glyph_button(
        4020,
        rect(222, y, 32, 32),
        '\u{e76c}',
        "Next",
        false,
        Action::Advance(true),
    )?;
    c.button(
        4030,
        rect(264, y, 88, 30),
        if s.schedule.day.is_some() {
            "Today"
        } else if cal.week {
            "Month"
        } else {
            "Week"
        },
        false,
        if s.schedule.day.is_some() {
            Action::Today
        } else {
            Action::Week
        },
    )?;
    y += 40;
    if let Some(rows) = &s.schedule.day {
        if rows.is_empty() {
            c.text(
                4101,
                rect(30, y, 316, 44),
                "No events available",
                false,
                t.muted,
                true,
            )?;
            y += 44;
        }
        let time = |m: u16| format!("{:02}:{:02}", m / 60, m % 60);
        for (i, r) in rows.iter().enumerate() {
            let key = 50_000 + i * 5;
            c.text(
                key,
                rect(30, y, 56, 34),
                &time(r.start),
                false,
                t.muted,
                false,
            )?;
            if let Some(e) = r.event {
                c.shape(key + 1, rect(90, y, 260, 56), t.tile, 16.)?;
                c.shape(key + 2, rect(98, y + 12, 3, 32), BLUE, 1.5)?;
                let join = joinable(s, e);
                let w = if join { 170 } else { 228 };
                if join {
                    let at = rect(286, y + 14, 56, 28);
                    let go = Action::Launch(Launch::Join(e));
                    c.button(52_000 + i * 10, at, "Join", false, go)?;
                }
                c.text(
                    key + 3,
                    rect(110, y + 5, w, 23),
                    s.schedule.title(e),
                    true,
                    t.ink,
                    false,
                )?;
                let duration = if r.start == 0 && r.end == 1440 {
                    "All day".to_owned()
                } else {
                    format!(
                        "{}–{} · {}",
                        time(r.start),
                        time(r.end),
                        length(r.end - r.start)
                    )
                };
                c.text(
                    key + 4,
                    rect(110, y + 28, w, 23),
                    &duration,
                    false,
                    t.muted,
                    false,
                )?;
                y += 64;
            } else {
                c.text(
                    key + 1,
                    rect(110, y, 228, 34),
                    &format!("Free until {}", time(r.end)),
                    false,
                    t.muted,
                    false,
                )?;
                y += 42;
            }
        }
        return Ok((y, 0));
    }
    for i in 0..7 {
        c.text(
            4100 + i,
            rect(20 + i as u32 * 48, y, 48, 24),
            ["Su", "Mo", "Tu", "We", "Th", "Fr", "Sa"][(i + cal.first as usize) % 7],
            false,
            t.muted,
            true,
        )?
    }
    y += 28;
    let mut bottom = y;
    let cells = cal.cells();
    let cell = |i: usize| rect(20 + (i as u32 % 7) * 48, y + (i as u32 / 7) * row, 48, row);
    if let Some(&(i, _)) = cells.iter().find(|(_, date)| *date == selected) {
        let r = cell(i);
        // Keep one selected key across every move (even to/from today)
        // so layout springs can follow it. Today remains an independent dot.
        let d = (row - 2).min(32);
        let face = rect(0, 0, d, d);
        let cap = shape(face, BLUE, d as f32 / 2.)?;
        let raised =
            glass_ui::Node::leaf(d, d + 2, glass_ui::Paint::Empty)?.with_children(vec![
                (0, 2, shape(face, 0x80033270, d as f32 / 2.)?),
                (0, 0, cap),
            ])?;
        c.node(4201, r.x + (48 - d) / 2, r.y + (row - d - 2) / 2, raised);
    }
    for (i, date) in cells {
        let r = cell(i);
        let k = 4300 + i * 10;
        let picked = date == selected;
        let busy = s.schedule.busy(date);
        let dots = day_dots(date == s.today, busy);
        if date == s.today {
            c.shape(
                4200,
                rect(r.x + dots.0, r.y + row.min(36) / 2 + 8, 4, 3),
                if picked { 0xffffffff } else { RED },
                1.5,
            )?;
        }
        let day = date.day.to_string();
        c.text(
            k + 1,
            r,
            &day,
            picked,
            if picked { 0xffffffff } else { t.ink },
            true,
        )?;
        c.target(k + 2, r, Action::Date(date), &day, Role::Button)?;
        if busy {
            c.shape(
                k + 3,
                rect(r.x + dots.1, r.y + row.min(36) / 2 + 8, 4, 3),
                if picked { 0xffffffff } else { BLUE },
                1.5,
            )?;
        }
        bottom = r.bottom();
    }
    c.button(
        4900,
        rect(144, bottom + 8, 88, 28),
        "Today",
        false,
        Action::Today,
    )?;
    let y = google(c, s, bottom + 36)?;
    Ok((agenda(c, s, y)?, 0))
}
/// "Add an event" for Google Calendar (V1's quick add): type it, see what was understood, Enter
/// or Add. Without V1's sign-in only the line that says so.
fn google(c: &mut Canvas<'_>, s: &State, mut y: u32) -> Result<u32> {
    let t = c.theme;
    let (signed_in, wrong) = s.google;
    if signed_in {
        let plate = glass_ui::Paint::Rect {
            argb: t.hover,
            radius: 10.,
            border: None,
        };
        c.node(4960, 26, y + 10, glass_ui::Node::leaf(256, 32, plate)?);
        let text = s.adding.text();
        let (text, ink) = if text.is_empty() {
            ("Quick add: lunch fri 1pm", t.muted)
        } else {
            (text, t.ink)
        };
        c.text(4961, rect(38, y + 10, 232, 32), text, false, ink, false)?;
        let at = rect(290, y + 11, 60, 30);
        c.button(
            4965,
            at,
            "Add",
            !s.adding.text().is_empty(),
            Action::AddEvent,
        )?;
        let (line, failed) = s.adding.line(s.picked_day());
        let ink = if failed { 0xffe5484d } else { t.muted };
        c.text(4970, rect(30, y + 44, 316, 22), &line, false, ink, false)?;
        y += 68;
    }
    if !wrong.is_empty() {
        c.text(4975, rect(30, y + 8, 316, 24), wrong, false, t.muted, true)?;
        y += 34;
    }
    Ok(y)
}
#[test]
fn an_event_is_typed_only_with_a_google_sign_in() -> Result<()> {
    let ui = glass_ui::Ui::new_proof()?;
    let mut s = crate::fixtures::sample();
    s.open(Page::Calendar);
    s.google = (false, "Sign in from V1 Glass first");
    assert!(s.key(b't'.into()).is_none() && s.adding.text().is_empty());
    let theme = Theme::new(false, glass_ui::Material::default());
    let plain = render(&ui, &s, theme, 900)?;
    assert!(
        !plain
            .hits
            .iter()
            .any(|h| matches!(h.action, Action::AddEvent))
    );
    s.google = (true, "");
    for c in "tea sat 3pm".encode_utf16() {
        assert!(matches!(s.key(c), Some(Action::None)));
    }
    assert_eq!(s.adding.text(), "tea sat 3pm");
    let typed = render(&ui, &s, theme, 900)?;
    assert!(
        typed
            .hits
            .iter()
            .any(|h| matches!(h.action, Action::AddEvent))
    );
    Ok(())
}
fn speaker(muted: Option<bool>) -> char {
    if muted == Some(true) {
        '\u{e74f}'
    } else {
        '\u{e767}'
    }
}
fn length(minutes: u16) -> String {
    match (minutes / 60, minutes % 60) {
        (0, m) => format!("{m} min"),
        (h, 0) => format!("{h} h"),
        (h, m) => format!("{h} h {m} min"),
    }
}
#[test]
fn long_events_read_in_hours() {
    assert_eq!(length(45), "45 min");
    assert_eq!(length(60), "1 h");
    assert_eq!(length(961), "16 h 1 min");
}
/// Where a day's dots start (4 wide, in a 48 wide cell): today's, then the event's.
fn day_dots(today: bool, busy: bool) -> (u32, u32) {
    if today && busy { (19, 25) } else { (22, 22) }
}
#[test]
fn day_dots_are_centred_alone_and_as_a_pair() {
    for (today, busy) in [(true, false), (false, true), (true, true)] {
        let (a, b) = day_dots(today, busy);
        let left = if today { a } else { b };
        let right = 4 + if busy { b } else { a };
        assert_eq!(left + right, 48, "{today} {busy}");
    }
}
/// A meeting not over yet, with a link: V1's Join.
fn joinable(s: &State, index: usize) -> bool {
    let now = glass_sys::notifications::now();
    s.schedule
        .event(index)
        .is_some_and(|e| e.join.is_some() && e.end > now)
}
/// Under the grid (V1): Today, Coming up, and the world clocks.
fn agenda(c: &mut Canvas<'_>, s: &State, mut y: u32) -> Result<u32> {
    use glass_sys::widget_data::local_time;
    let t = c.theme;
    let mut row = 0;
    if s.schedule.is_empty() {
        y += 8;
        let none = rect(30, y, 316, 24);
        c.text(4910, none, "No upcoming events", false, t.muted, true)?;
        c.button(
            4920,
            rect(58, y + 30, 260, 28),
            "Calendar setup in Glass Settings\u{2026}",
            false,
            Action::Launch(Launch::Glass),
        )?;
        y += 58;
    } else {
        let (today, soon) = s.schedule.listed(s.today);
        for (n, (heading, list)) in [("Today", today), ("Coming up", soon)]
            .into_iter()
            .enumerate()
        {
            if n == 1 && list.is_empty() {
                continue;
            }
            y += 8;
            let at = rect(30, y, 316, 20);
            c.text(4930 + n, at, heading, true, t.muted, false)?;
            y += 24;
            if list.is_empty() {
                let at = rect(30, y, 316, 24);
                c.text(4940, at, "Nothing today", false, t.muted, false)?;
                y += 28;
            }
            for i in list {
                let Some(e) = s.schedule.event(i) else {
                    continue;
                };
                let k = 51_000 + row * 10;
                row += 1;
                let join = joinable(s, i);
                let w = if join { 244 } else { 310 };
                c.text(
                    k,
                    rect(42, y, w, 22),
                    s.schedule.title(i),
                    false,
                    t.ink,
                    false,
                )?;
                c.shape(k + 1, rect(30, y + 5, 3, 30), BLUE, 1.5)?;
                let time = if e.end - e.start >= 864_000_000_000 {
                    "All day".to_owned()
                } else {
                    format!("{}\u{2013}{}", local_time(e.start), local_time(e.end))
                };
                let when = match glass_sys::widget_data::local_date(e.start) {
                    Some((y, m, d)) if n == 1 => {
                        let day = Date::new(y as u16, m as u16, d as u16);
                        let name = WEEKDAYS[day.weekday() as usize];
                        format!("{} {d} \u{b7} {time}", &name[..3])
                    }
                    _ => time,
                };
                c.text(k + 2, rect(42, y + 20, w, 18), &when, false, t.muted, false)?;
                if join {
                    let go = Action::Launch(Launch::Join(i));
                    c.button(k + 3, rect(296, y + 6, 56, 28), "Join", false, go)?;
                }
                y += 44;
            }
        }
    }
    let utc = glass_sys::notifications::now() / glass_sys::notifications::SECOND - 11_644_473_600;
    let clocks = crate::calendar::clocks_line(&s.cities, utc, |city| {
        glass_sys::agenda::city_offset(city, utc)
    });
    if !clocks.is_empty() {
        let at = rect(30, y + 6, 316, 24);
        c.text(4950, at, &clocks, false, t.muted, true)?;
        y += 30;
    }
    Ok(y)
}
const WEEKDAYS: [&str; 7] = [
    "Sunday",
    "Monday",
    "Tuesday",
    "Wednesday",
    "Thursday",
    "Friday",
    "Saturday",
];

// ---- the logo menu (V1 LogoMenu.cs), its Recent and confirm pages, and the tray's More icons ----

const GREY: u32 = 0xff6e6e76;
/// The menu pages' one spacing system: inner padding, gap between cards, a fifth of a card.
const PAD: u32 = 16;
const GAP: u32 = 12;
const CELL: u32 = (340 - 2 * PAD) / 5;
/// Section `row` of a menu page: one card that rises in with the detail rows (keys 30000 + 100 row,
/// motion.rs). `draw` paints into the card's own coordinates; targets go on `c` afterwards.
fn card(
    c: &mut Canvas<'_>,
    row: usize,
    r: Rect,
    draw: impl FnOnce(&mut Canvas<'_>, usize) -> Result<()>,
) -> Result<()> {
    card_surface(c, row, true, r, draw)
}
fn card_surface(
    c: &mut Canvas<'_>,
    row: usize,
    plate: bool,
    r: Rect,
    draw: impl FnOnce(&mut Canvas<'_>, usize) -> Result<()>,
) -> Result<()> {
    let mut face = Canvas::new(c.ui, c.theme, None, None);
    let k = 30000 + 100 * row;
    draw(&mut face, k + 10)?;
    if plate {
        c.boxes.push((r, true));
    }
    let at = |b: Rect| rect(b.x + r.x, b.y + r.y, b.w, b.h);
    c.boxes
        .extend(face.boxes.iter().map(|&(b, plate)| (at(b), plate)));
    c.node(
        k + 1,
        r.x,
        r.y,
        shape(
            rect(0, 0, r.w, r.h),
            if plate { c.theme.tile } else { 0 },
            18.,
        )?
        .with_children(face.nodes)?,
    );
    Ok(())
}
/// Text ending at `right` (percentages, shortcuts).
fn right_text(
    c: &mut Canvas<'_>,
    key: usize,
    right: u32,
    y: u32,
    h: u32,
    text: &str,
    ink: u32,
) -> Result<()> {
    let n = c.ui.label(text, 12., 400, 160, true, ink)?;
    let (w, nh) = n.size();
    c.boxes
        .push((rect(right.saturating_sub(w), y, w, h), false));
    c.node(
        key,
        right.saturating_sub(w),
        y + h.saturating_sub(nh) / 2,
        n,
    );
    Ok(())
}
fn picture(img: &glass_sys::pilot_data::Image, size: u32) -> Result<glass_ui::Node> {
    Ok(glass_ui::Node::leaf(
        size,
        size,
        glass_ui::Paint::Image {
            width: img.width,
            height: img.height,
            bgra: img.pixels.clone(),
        },
    )?)
}
// Keep imported media readable. Only shorten the standard timestamp suffix.
// Full names remain on the accessible target, Quick Look and See all page.
fn compact_recent(name: &str, h24: bool) -> Option<(&str, String)> {
    let (kind, stamp) = name.rsplit_once(" 20")?;
    if !matches!(kind, "WhatsApp Video" | "WhatsApp Image" | "WhatsApp Audio") {
        return None;
    }
    let (date, rest) = stamp.split_once(" at ")?;
    if date.len() != 8
        || !date.bytes().enumerate().all(|(i, b)| {
            if i == 2 || i == 5 {
                b == b'-'
            } else {
                b.is_ascii_digit()
            }
        })
    {
        return None;
    }
    let (clock, suffix) = rest.split_once(' ')?;
    let mut parts = clock.split('.');
    let hour = parts.next()?.parse::<u8>().ok()?;
    let minute = parts.next()?.parse::<u8>().ok()?;
    let second = parts.next()?.parse::<u8>().ok()?;
    let period = suffix.split('.').next()?;
    if !(1..=12).contains(&hour)
        || minute > 59
        || second > 59
        || parts.next().is_some()
        || !matches!(period, "AM" | "PM")
    {
        return None;
    }
    let hour = u16::from(hour % 12) + if period == "PM" { 12 } else { 0 };
    let time = glass_sys::widget_data::clock_text(hour, minute.into(), h24);
    Some((kind, time))
}
#[test]
fn media_time_disambiguates_recent_imports() {
    let name = "WhatsApp Video 2026-12-20 at 3.30.37 PM.mp4";
    let a = compact_recent(name, false);
    let b = compact_recent("WhatsApp Video 2026-12-20 at 3.09.14 PM.mp4", false);
    assert_ne!(a, b);
    assert_eq!(a, Some(("WhatsApp Video", "3:30 PM".into())));
    // The other rows of the list follow the same Windows setting.
    let day = compact_recent(name, true);
    assert_eq!(day, Some(("WhatsApp Video", "15:30".into())));
    assert!(compact_recent("WhatsApp Video draft.mp4", true).is_none());
}
pub(crate) fn gauge_id(i: usize) -> usize {
    9500 + 10 * i
}
fn logo_page(c: &mut Canvas<'_>, s: &State) -> Result<u32> {
    let t = c.theme;
    let st = &s.system;
    let mut y = TOP;
    let mut row = 0;
    let low = st.meters[0].fraction.is_some_and(|v| v > 0.9);
    let light = t.ink == 0xff1c1d23;
    let accent = if light { BLUE } else { 0xff92c8ff };
    let danger = if light { 0xffaa1930 } else { 0xffffabb4 };
    if !s.essentials {
        let labels = ["Storage", "Memory", "Battery"];
        for (i, (label, meter)) in labels.iter().zip(&st.meters).enumerate() {
            let k = gauge_id(i);
            let x = X + 5 + i as u32 * 110;
            let selected = s.gauge == i;
            let d = if selected { 60 } else { 56 };
            let disk = rect(x + (110 - d) / 2, y + (62 - d) / 2, d, d);
            let pct = meter
                .fraction
                .map_or_else(|| "—".into(), |v| format!("{:.0}%", 100. * v.clamp(0., 1.)));
            if selected {
                c.shape(9540, rect(disk.x, disk.y + 2, d, d), t.line, d as f32 / 2.)?;
            }
            c.shape(k + 1, disk, if selected { t.on } else { 0 }, d as f32 / 2.)?;
            // Host::ring draws both concentric arcs on these empty layers.
            for key in [k + 2, k + 3] {
                c.node(
                    key,
                    disk.x,
                    disk.y,
                    glass_ui::Node::leaf(d, d, glass_ui::Paint::Empty)?,
                );
            }
            c.text(k + 4, disk.inset(12, 0), &pct, selected, t.ink, true)?;
            let title = if i == 2 && meter.detail == "plugged in" {
                "Battery · AC"
            } else {
                label
            };
            c.text(
                k + 5,
                rect(x, y + 62, 110, 20),
                title,
                selected,
                if selected { t.ink } else { t.muted },
                true,
            )?;
            c.target(
                k,
                rect(x, y, 110, 82),
                Action::Gauge(i),
                &format!("{label}, {pct}, {}", meter.detail),
                Role::Button,
            )?;
        }
        y += 84;
        let detail = &st.meters[s.gauge].detail;
        let line = if detail.is_empty() {
            "Unavailable"
        } else {
            detail
        };
        c.text(
            9541,
            rect(X + 4, y, 332, 26),
            &format!("{} · {line}", labels[s.gauge]),
            false,
            t.ink,
            true,
        )?;
        y += 30;
    }
    if low {
        c.shape(970, rect(X, y, 340, 30), 0x22ec7c22, 10.)?;
        c.icon(971, rect(X + 8, y, 22, 30), '\u{e7ba}', 13., danger)?;
        c.text(
            972,
            rect(X + 34, y, 196, 30),
            if s.essentials || s.gauge != 0 {
                &st.meters[0].detail
            } else {
                "Storage nearly full"
            },
            false,
            t.ink,
            false,
        )?;
        right_text(c, 973, X + 326, y, 30, "Storage ›", accent)?;
        c.target(
            974,
            rect(X, y, 340, 30),
            Action::Launch(Launch::Storage),
            "Storage settings",
            Role::Button,
        )?;
        y += 36;
    }
    row += 1;
    // Five quick tiles.
    let tiles = [
        ('\u{e713}', GREY, "Settings", Launch::Settings(Page::Logo)),
        ('\u{e719}', BLUE, "Store", Launch::Store),
        ('\u{e895}', GREEN, "Updates", Launch::Updates),
        ('\u{e9d9}', ORANGE, "Tasks", Launch::Tasks),
        ('\u{e790}', PURPLE, "Glass", Launch::Glass),
    ];
    card_surface(c, row, false, rect(X, y, 340, 72), |f, k| {
        for (i, (glyph, color, name, _)) in tiles.iter().enumerate() {
            let x = PAD + i as u32 * CELL;
            let sq = rect(x + (CELL - 38) / 2, 5, 38, 38);
            let fill = t.hue(*color);
            f.shape(k + i * 4, sq, fill, 10.)?;
            f.icon(k + i * 4 + 1, sq, *glyph, 17., on_ink(fill))?;
            f.text(
                k + i * 4 + 2,
                rect(x, 46, CELL, 20),
                name,
                false,
                t.muted,
                true,
            )?;
        }
        Ok(())
    })?;
    for (i, (_, _, name, launch)) in tiles.iter().enumerate() {
        let r = rect(X + PAD + i as u32 * CELL, y, CELL, 72);
        c.target(
            30000 + 100 * row + 60 + 3 * i,
            r,
            Action::Launch(*launch),
            name,
            Role::Button,
        )?;
    }
    y += 72 + 6;
    row += 1;
    // Give each of the five most recent filenames the full row.
    if !st.recent.is_empty() {
        let height = 42 + 36 * st.recent.len().min(5) as u32;
        card(c, row, rect(X, y, 340, height), |f, k| {
            // Each target's face at k + 4 j (j: its target's index), so its press finds it.
            f.text(k + 3, rect(PAD, 8, 200, 22), "Recent", true, t.ink, false)?;
            right_text(f, k, 340 - PAD, 8, 22, "See all \u{203a}", accent)?;
            let h24 = glass_sys::preview::clock_24h();
            for (i, item) in st.recent.iter().take(5).enumerate() {
                let cell = rect(PAD, 40 + i as u32 * 36, 24, 24);
                match &item.icon {
                    Some(img) => f.node(k + 4 + 4 * i, cell.x, cell.y, picture(img, 24)?),
                    None => f.icon(k + 4 + 4 * i, cell, '\u{e8a5}', 18., t.ink)?,
                }
                let base = k + 30 + i * 4;
                if i > 0 {
                    f.shape(base, rect(PAD + 34, cell.y - 6, 282, 1), t.line, 0.)?;
                }
                let name = rect(PAD + 32, cell.y, 174, 24);
                let compact = compact_recent(&item.name, h24);
                let (title, when) = compact
                    .as_ref()
                    .map_or((item.name.as_str(), item.when.as_str()), |(title, time)| {
                        (*title, time.as_str())
                    });
                f.text(k + 5 + 4 * i, name, title, false, t.ink, false)?;
                right_text(f, base + 1, 292, cell.y, 24, when, t.muted)?;
                f.icon(
                    base + 2,
                    rect(306, cell.y, 24, 24),
                    '\u{e712}',
                    13.,
                    t.muted,
                )?;
            }
            Ok(())
        })?;
        let k = 30000 + 100 * row + 60;
        c.target(
            k,
            rect(X + 240, y + 6, 340 - PAD - 240 + 4, 26),
            Action::Open(Page::Recent),
            "See all recent items",
            Role::Button,
        )?;
        for (i, item) in st.recent.iter().take(5).enumerate() {
            let cell = rect(X + 6, y + 34 + 36 * i as u32, 300, 36);
            c.target(
                k + 3 + 3 * i,
                cell,
                Action::Launch(Launch::Recent(i)),
                &item.name,
                Role::Button,
            )?;
            c.target(
                2800 + i * 4,
                rect(X + 306, cell.y, 30, 36),
                Action::FileOptions(i),
                "File options",
                Role::Button,
            )?;
        }
        y += height + GAP;
    }
    row = 3;
    // Force Quit, Lock Screen, Log Out.
    let rows = [
        (
            '\u{e711}',
            ORANGE,
            "Force Quit\u{2026}",
            "Ctrl+Alt+Esc",
            Action::Launch(Launch::ForceQuit),
        ),
        (
            '\u{e72e}',
            TEAL,
            "Lock Screen",
            "Win+L",
            Action::Power(glass_sys::controls::Power::Lock),
        ),
        (
            '\u{e748}',
            PURPLE,
            "Log Out\u{2026}",
            "",
            Action::Confirm(glass_sys::controls::Power::LogOut),
        ),
    ];
    card_surface(c, row, false, rect(X, y, 340, 102), |f, k| {
        for (i, (glyph, _, name, keys, _)) in rows.iter().enumerate() {
            let ry = i as u32 * 34;
            f.icon(k + i * 4, rect(10, ry, 24, 34), *glyph, 14., t.ink)?;
            f.text(
                k + i * 4 + 1,
                rect(44, ry, 164, 34),
                name,
                false,
                t.ink,
                false,
            )?;
            right_text(f, k + i * 4 + 3, 326, ry, 34, keys, t.muted)?;
        }
        Ok(())
    })?;
    for (i, (_, _, name, _, action)) in rows.iter().enumerate() {
        c.target(
            30000 + 100 * row + 60 + 3 * i,
            rect(X + 4, y + i as u32 * 34, 332, 34),
            *action,
            name,
            Role::Button,
        )?;
    }
    y += 110;
    row += 1;
    c.shape(975, rect(X, y, 340, 1), t.line, 0.)?;
    y += 10;
    // Sleep, Restart, Shut Down (with an update staged: "Update and …").
    use glass_sys::controls::Power as P;
    let power = [
        ('\u{e708}', P::Sleep, false),
        (
            if st.staged { '\u{e895}' } else { '\u{e72c}' },
            P::Restart.with_update(st.staged),
            false,
        ),
        ('\u{e7e8}', P::ShutDown.with_update(st.staged), true),
    ];
    let tall = if st.staged { 16 } else { 0 };
    let power_h = 42 + tall;
    card_surface(c, row, false, rect(X, y, 340, power_h), |f, k| {
        for (i, (glyph, p, red)) in power.iter().enumerate() {
            let x = i as u32 * 116;
            let k = k + i * 4;
            let color = if *red {
                danger
            } else if i == 0 {
                t.hue(if light { INDIGO } else { 0xffc5adff })
            } else {
                t.hue(accent)
            };
            f.shape(
                k,
                rect(x, 0, 108, power_h),
                if *red { 0x20de2b44 } else { t.tile },
                13.,
            )?;
            f.icon(k + 1, rect(x + 6, 0, 20, power_h), *glyph, 14., color)?;
            let y = if *p == p.plain() { tall / 2 } else { 0 };
            f.text(
                k + 2,
                rect(x + 27, y, 69, if *p == p.plain() { 42 } else { 32 }),
                p.plain().verb(),
                false,
                if *red { danger } else { t.ink },
                true,
            )?;
            if p.plain() != *p {
                f.text(
                    k + 3,
                    rect(x + 24, 29, 72, 20),
                    "and update",
                    false,
                    t.muted,
                    true,
                )?;
            }
        }
        Ok(())
    })?;
    for (i, (_, p, _)) in power.iter().enumerate() {
        c.target(
            30000 + 100 * row + 60 + 3 * i,
            rect(X + i as u32 * 116, y, 108, power_h),
            if p.confirms() {
                Action::Confirm(*p)
            } else {
                Action::Power(*p)
            },
            p.verb(),
            Role::Button,
        )?;
    }
    y += power_h + 8;
    c.button(
        980,
        rect(X + 79, y, 182, 28),
        if s.essentials {
            "Show at a glance"
        } else {
            "Use Essentials"
        },
        false,
        Action::Essentials,
    )?;
    Ok(y + 28)
}
// Keep the extension in a separate measured slot even when the stem truncates.
fn recent_title(c: &mut Canvas<'_>, k: usize, r: Rect, name: &str) -> Result<()> {
    if let Some((stem, ext)) = name.rsplit_once('.')
        && !stem.is_empty()
        && !ext.is_empty()
        && ext.len() <= 10
    {
        let suffix = format!(".{ext}");
        let w =
            c.ui.label(&suffix, 12., 500, r.w, false, c.theme.ink)?
                .size()
                .0
                + 4;
        if c.ui
            .label(name, 12., 500, 2048, false, c.theme.ink)?
            .size()
            .0
            + 8
            > r.w
            && w < r.w / 2
        {
            c.text(
                k,
                rect(r.x, r.y, r.w - w, r.h),
                stem,
                true,
                c.theme.ink,
                false,
            )?;
            return c.text(
                k + 1,
                rect(r.x + r.w - w, r.y, w, r.h),
                &suffix,
                true,
                c.theme.ink,
                false,
            );
        }
    }
    c.text(k, r, name, true, c.theme.ink, false)
}
fn recent_page(c: &mut Canvas<'_>, s: &State) -> Result<u32> {
    let t = c.theme;
    let mut y = TOP;
    if let Some(item) = &s.selected_file {
        let img = s.preview_image.as_ref().or(item.icon.as_ref());
        if let Some(img) = img {
            let scale = (280.0 / img.width.max(1) as f32)
                .min(156.0 / img.height.max(1) as f32)
                .min(1.);
            let w = (scale * img.width as f32).round().max(1.) as u32;
            let h = (scale * img.height as f32).round().max(1.) as u32;
            c.node(
                2750,
                X + (340 - w) / 2,
                y,
                glass_ui::Node::leaf(
                    w,
                    h,
                    glass_ui::Paint::Image {
                        width: img.width,
                        height: img.height,
                        bgra: img.pixels.clone(),
                    },
                )?,
            );
            y += h + 8;
        }
        recent_title(c, 2752, rect(X + 8, y, 324, 26), &item.name)?;
        y += 34;
        for (i, (label, launch)) in [
            ("Open", Launch::SelectedFile),
            ("Show in Explorer", Launch::RevealFile),
            ("Copy path", Launch::CopyPath),
        ]
        .into_iter()
        .enumerate()
        {
            c.button(
                2760 + i * 6,
                rect(X + 8, y, 324, 34),
                label,
                false,
                Action::Launch(launch),
            )?;
            y += 40;
        }
        return Ok(y);
    }
    let items = &s.system.recent;
    let shown = items.len().min(20);
    c.shape(
        29000,
        rect(X, y, 340, 44 * shown.max(1) as u32),
        t.tile,
        18.,
    )?;
    if shown == 0 {
        c.text(
            2900,
            rect(X, y, 340, 44),
            "Nothing opened lately",
            false,
            t.muted,
            true,
        )?;
        return Ok(y + 44);
    }
    for (i, item) in items.iter().take(shown).enumerate() {
        let k = 30000 + i * 100;
        if i > 0 {
            c.shape(k + 1, rect(32, y, 312, 1), t.line, 0.)?
        }
        match &item.icon {
            Some(img) => c.node(k + 2, 32, y + 10, picture(img, 24)?),
            None => c.icon(k + 2, rect(32, y + 10, 24, 24), '\u{e8a5}', 14., t.ink)?,
        }
        let source = std::path::Path::new(&item.path)
            .parent()
            .and_then(|p| p.file_name())
            .and_then(|s| s.to_str())
            .unwrap_or("");
        recent_title(c, k + 10, rect(66, y + 2, 270, 21), &item.name)?;
        c.text(
            k + 12,
            rect(66, y + 22, 270, 19),
            source,
            false,
            t.muted,
            false,
        )?;
        c.target(
            k + 4,
            rect(24, y, 328, 44),
            Action::Launch(Launch::Recent(i)),
            &item.name,
            Role::Button,
        )?;
        y += 44;
    }
    Ok(y)
}
/// The "Also running" line's key on the confirm card, clear of the unsaved titles.
const RUNNING: usize = 40;
/// The little laptop and its line, above the Confirm page's buttons.
const LITTLE_ROOM: u32 = 86;
fn confirm_page(c: &mut Canvas<'_>, s: &State) -> Result<u32> {
    let t = c.theme;
    let p = s.confirm;
    let unsaved = &s.system.unsaved;
    let list = if unsaved.is_empty() {
        0
    } else {
        26 + 24 * unsaved.len() as u32
    };
    let two = p.plain() != p;
    let running = if s.running.is_empty() { 0 } else { 24 };
    let little = crate::lid::maker()
        .filter(|_| s.little_lid && p.plain() == glass_sys::controls::Power::ShutDown);
    let room = if little.is_some() { LITTLE_ROOM } else { 0 };
    let h = 40 + list + running + if two { 86 } else { 48 } + room;
    let y = TOP;
    card(c, 0, rect(X, y, 340, h), |f, k| {
        f.text(k, rect(16, 8, 308, 26), p.what(), false, t.ink, false)?;
        if !unsaved.is_empty() {
            f.text(
                k + 1,
                rect(16, 40, 308, 22),
                "These may have unsaved work:",
                true,
                t.ink,
                false,
            )?;
            for (i, title) in unsaved.iter().enumerate() {
                f.text(
                    k + 2 + i,
                    rect(24, 64 + 24 * i as u32, 300, 22),
                    title,
                    false,
                    t.muted,
                    false,
                )?;
            }
        }
        if running > 0 {
            f.text(
                k + 1 + RUNNING,
                rect(16, 40 + list, 308, 22),
                &format!("Also running: {}", s.running),
                false,
                t.muted,
                false,
            )?;
        }
        Ok(())
    })?;
    // Cancel, the plain variant when an update is staged, then the action itself.
    let by = y + h - 40;
    if let Some(make) = little {
        // The open laptop stands under the question while a button is not held.
        let top = by - if two { 38 } else { 0 } - LITTLE_ROOM;
        let picture = crate::lid::picture(make().as_ref(), 0, 2.)?;
        c.node(crate::lid::KEY, X + 122, top, picture);
        c.text(
            crate::lid::KEY + 1,
            rect(X + 8, top + crate::lid::SIZE[1], 324, 18),
            "Click, or hold until the lid closes",
            false,
            t.muted,
            true,
        )?;
    }
    if two {
        c.button(
            30080,
            rect(X + 8, by - 38, 324, 30),
            p.verb(),
            true,
            Action::Power(p),
        )?;
        let only = if p.plain() == glass_sys::controls::Power::Restart {
            "Restart only"
        } else {
            "Shut down only"
        };
        c.button(
            30060,
            rect(X + 8, by, 158, 30),
            "Cancel",
            false,
            Action::Back,
        )?;
        c.button(
            30070,
            rect(X + 174, by, 158, 30),
            only,
            false,
            Action::Power(p.plain()),
        )?;
    } else {
        c.button(
            30060,
            rect(X + 8, by, 158, 30),
            "Cancel",
            false,
            Action::Back,
        )?;
        c.button(
            30070,
            rect(X + 174, by, 158, 30),
            p.verb(),
            true,
            Action::Power(p),
        )?;
    }
    Ok(y + h)
}
fn tray_page(c: &mut Canvas<'_>, s: &State) -> Result<u32> {
    let t = c.theme;
    let light = t.ink == 0xff1c1d23;
    let mut y = OUTER;
    let cols = tray_cols(s);
    let width = page_width(s);
    // Keep the full overflow list. Each press owns its hit layer and its icon
    // in a separate key range from the status card and the detail-row animations.
    let icons = &s.tray;
    let target = |i: usize| (1 << 26) + 3 * i;
    let rows = (icons.len() as u32).div_ceil(cols).max(1);
    let h = rows * 40 + 16;
    let tray_cell = |i: usize| rect(8 + i as u32 % cols * 40, 8 + i as u32 / cols * 40, 40, 40);
    // No plate of its own: the panel is the box.
    card_surface(c, 0, false, rect(X, y, width, h), |f, k| {
        if icons.is_empty() {
            f.text(
                k,
                rect(4, 8, width - 8, 40),
                "No app icons in the tray",
                false,
                t.muted,
                true,
            )?;
        }
        for (i, icon) in icons.iter().enumerate() {
            let cell = tray_cell(i);
            let down = s.pressed == Some(target(i));
            if down || s.hover == Some(target(i)) {
                // The lip sits under the artwork. Press sinks it by two DIP
                // without moving the icon's hit region or changing grid size.
                let face = glass_ui::Node::leaf(
                    36,
                    34,
                    glass_ui::Paint::Rect {
                        argb: if light { 0x64ffffff } else { 0x20ffffff },
                        radius: 11.,
                        border: Some(if down { t.line } else { 0x54ffffff }),
                    },
                )?;
                let shade = shape(
                    rect(0, 0, 36, 34),
                    if light { 0x18051326 } else { 0x30000000 },
                    11.,
                )?;
                let bevel =
                    glass_ui::Node::leaf(36, 36, glass_ui::Paint::Empty)?.with_children(vec![
                        (0, if down { 0 } else { 2 }, shade),
                        (0, if down { 2 } else { 0 }, face),
                    ])?;
                f.node(target(i) + 2, cell.x + 2, cell.y + 2, bevel);
            }
            match icon.shown(light) {
                Some(img) => f.node(target(i) + 1, cell.x + 12, cell.y + 12, picture(img, 16)?),
                None => f.icon(target(i) + 1, cell, '\u{e7c3}', 16., t.ink)?,
            }
        }
        Ok(())
    })?;
    for (i, icon) in icons.iter().enumerate() {
        let local = tray_cell(i);
        let cell = rect(X + local.x, y + local.y, local.w, local.h);
        let name = if icon.tip.is_empty() {
            "Tray icon"
        } else {
            &icon.tip
        };
        c.target(
            target(i),
            cell,
            Action::TrayIcon(i, false),
            name,
            Role::Button,
        )?;
    }
    y += h;
    // Status icons with no room in the bar.
    if !s.hidden.is_empty() {
        y += 8;
        let status_rows = (s.hidden.len() as u32).div_ceil(5);
        let status_height = status_rows * 48 + 12;
        card(c, 1, rect(X, y, width, status_height), |_, _| Ok(()))?;
        for (i, page) in s.hidden.iter().enumerate() {
            let glyph = match page {
                Page::Wifi => '\u{e701}',
                Page::Bluetooth => '\u{e702}',
                Page::Sound => '\u{e767}',
                _ => '\u{e83f}',
            };
            c.glyph_button(
                30160 + 10 * i,
                rect(
                    X + 12 + i as u32 % 5 * 48,
                    y + 8 + i as u32 / 5 * 48,
                    44,
                    44,
                ),
                glyph,
                page.name(),
                false,
                Action::Open(*page),
            )?;
        }
        y += status_height;
    }
    Ok(y)
}

#[test]
fn tray_all_icons_remain_reachable_after_five_rows() -> Result<()> {
    let ui = Ui::new()?;
    let mut s = crate::fixtures::sample();
    s.open(Page::Tray);
    s.tray.resize(43, s.tray[0].clone());
    let frame = render(
        &ui,
        &s,
        Theme::new(false, glass_ui::Material::default()),
        300,
    )?;
    assert!(frame.max_scroll > 0);
    let mut count = 0;
    for hit in &frame.hits {
        if let Action::TrayIcon(i, false) = hit.action {
            assert_eq!(i, count);
            assert_eq!(hit.r.y, OUTER + 8 + (i as u32 / 6) * 40);
            assert!(
                matches!(frame.find(hit.id).map(|h| h.action), Some(Action::TrayIcon(n, false)) if n == i)
            );
            assert!(hit.r.bottom() <= frame.tree.size().1 + frame.max_scroll);
            count += 1;
        }
    }
    assert_eq!(count, 43);
    Ok(())
}

#[test]
fn battery_texts_like_v1() {
    use glass_sys::energy::Use;
    assert_eq!(connected_text(None), "Connected");
    assert_eq!(connected_text(Some(80)), "Connected \u{b7} 80 %");
    assert_eq!(
        charge_limit_text(Some(80), true).as_deref(),
        Some("Charge limit 80 %")
    );
    assert_eq!(charge_limit_text(Some(80), false), None);
    assert_eq!(charge_limit_text(None, true), None);
    assert_eq!(paused_text(Some(80)), "Paused while hot \u{b7} limit 80 %");
    assert_eq!(paused_text(None), "Paused while hot");
    let u = |exe: Option<&str>, family: Option<&str>, share| Use {
        display: None,
        exe: exe.map(Into::into),
        family: family.map(Into::into),
        share,
    };
    let list: Vec<Use> = [
        u(Some(r"C:\Apps\a.exe"), None, 0.2),
        u(None, Some("Claude_pzs8sxrjxfjjc"), 0.6),
        u(Some(r"C:\Apps\b.exe"), None, 0.1),
        u(Some(r"C:\Apps\c.exe"), None, 0.04),
        u(Some(r"C:\Apps\d.exe"), None, 0.03),
        u(Some(r"C:\Apps\e.exe"), None, 0.01),
    ]
    .into();
    let rows = crate::state::energy_rows(&list, |_| None);
    assert_eq!(rows.len(), 5);
    let row = |i: usize| (rows[i].name.as_str(), rows[i].share.as_str());
    assert_eq!((row(0), row(1)), (("Claude", "60 %"), ("a", "20 %")));
    let mut friendly = list;
    friendly[0].display = Some("Friendly app".into());
    assert_eq!(
        crate::state::energy_rows(&friendly, |_| None)[1].name,
        "Friendly app"
    );
}
/// A rest of a hot laptop's battery is said on its page, plugged in only, also without a limit.
#[test]
fn the_battery_page_says_when_charging_rests() -> Result<()> {
    let ui = glass_ui::Ui::new_proof()?;
    let mut s = crate::fixtures::sample();
    s.open(Page::Battery);
    for (paused, ac, limit, line) in [
        (true, true, Some(80), true),
        (true, true, None, true),
        (true, false, Some(80), false),
        (false, true, None, false),
    ] {
        (s.charging_paused, s.ac, s.charge_limit) = (paused, ac, limit);
        let f = render(&ui, &s, Theme::new(false, Default::default()), 4000)?;
        assert_eq!(f.tree.rect_of(2320).is_some(), line, "{paused} {ac}");
    }
    Ok(())
}
/// The glass page of an app: its name in the title, the four looks, and a tick that follows the
/// click. Nothing is sent to Windows: the bar saves it.
#[test]
fn an_app_s_glass_is_one_of_four() -> Result<()> {
    let ui = glass_ui::Ui::new_proof()?;
    let mut s = crate::fixtures::sample();
    s.live = true;
    s.open_app_glass("editor.exe", "Editor", AppLook::Solid);
    assert!(s.page == Page::AppGlass && !s.back());
    let ticks = |s: &State| -> Result<Vec<bool>> {
        let f = render(&ui, s, Theme::new(true, Default::default()), 640)?;
        assert_eq!(f.max_scroll, 0);
        Ok((0..4)
            .map(|i| f.tree.rect_of(30_005 + 100 * i).is_some())
            .collect())
    };
    assert_eq!(ticks(&s)?, [false, false, true, false]);
    for (i, look) in LOOKS.map(|l| l.0).into_iter().enumerate() {
        let f = render(&ui, &s, Theme::new(true, Default::default()), 640)?;
        let hit = f.find(30_006 + 100 * i).ok_or("row")?;
        assert!(matches!(hit.action, Action::AppGlass(l) if l == look));
        s.dispatch(hit.action, 0, |_| panic!("not a Windows switch"));
        assert!(s.app_glass.look == look && s.app_glass.key == "editor.exe");
        assert_eq!(ticks(&s)?, [0, 1, 2, 3].map(|j| j == i));
    }
    Ok(())
}
/// The page never waits for the slow read: Loading shows a row, Ready swaps it for the apps.
#[test]
fn battery_energy_loads_without_blocking() -> Result<()> {
    use crate::{fixtures::sample, ui::Theme};
    let ui = glass_ui::Ui::new()?;
    let mut s = sample();
    s.open(Page::Battery);
    s.ac = true;
    s.charge_limit = Some(80);
    let draw = |s: &State| render(&ui, s, Theme::new(false, Default::default()), 4000);
    let look = |s: &State| -> Result<(u32, usize)> {
        let f = draw(s)?;
        Ok((f.tree.size().1, f.boxes.len()))
    };
    let idle = look(&s)?;
    *s.energy.lock().expect("lock") = Energy::Loading;
    let loading = look(&s)?;
    assert!(loading.0 > idle.0 && loading.1 > idle.1, "Loading row");
    assert_eq!(draw(&s)?.spin, [2966], "the wait moves");
    let row = |name: &str, icon| crate::state::EnergyRow {
        name: name.into(),
        share: "30 %".into(),
        icon,
    };
    let own = s.data.apps[0].icon.clone();
    assert!(own.is_some());
    *s.energy.lock().expect("lock") = Energy::Ready(vec![row("a", own), row("b", None)]);
    let f = draw(&s)?;
    assert!(f.spin.is_empty());
    // Its own icon alone; the plain symbol on its disc for an app without one.
    let has = |key| f.tree.rect_of(key).is_some();
    assert_eq!(
        [8, 2, 3].map(|part| has(36000 + part)),
        [true, false, false]
    );
    assert_eq!([8, 2, 3].map(|part| has(36100 + part)), [false, true, true]);
    let ready = look(&s)?;
    assert!(ready.0 > loading.0 && ready.1 > loading.1, "two app rows");
    // Without the admin helper one row says so, whole; any other failure stays "No energy data".
    use glass_sys::energy::Missing;
    *s.energy.lock().expect("lock") = Energy::new(Err(Missing::NeedsHelper), |_| None);
    assert_eq!(*s.energy.lock().expect("lock"), Energy::NeedsHelper);
    assert_eq!(look(&s)?, loading);
    let whole = ui.label(NEEDS_HELPER, 12., 400, 4096, true, 0xff000000)?;
    assert!(whole.size().0 <= 306, "{:?}", whole.size());
    assert_eq!(
        Energy::new(Err(Missing::Failed), |_| None),
        Energy::Ready(vec![])
    );
    Ok(())
}

#[test]
fn mono_control_center_has_no_feature_colours() -> Result<()> {
    use crate::ui::{
        BROWN, INDIGO, MAGENTA, NAVY, OLIVE, ORANGE, PINK, PURPLE, SEA, SKY, SLATE, TEAL, Theme,
    };
    use glass_sys::tint;
    fn fills(n: &glass_ui::Node, out: &mut Vec<u32>) {
        if let glass_ui::Paint::Rect { argb, .. } = n.paint() {
            out.push(*argb);
        }
        n.children().iter().for_each(|c| fills(c, out));
    }
    let ui = glass_ui::Ui::new_proof()?;
    let hues = [
        BROWN, INDIGO, MAGENTA, NAVY, OLIVE, ORANGE, PINK, PURPLE, SEA, SKY, SLATE, TEAL,
    ];
    let mut state = crate::fixtures::sample();
    state.dispatch(Action::Open(Page::Buttons), 0, |_| false);
    let coloured = |state: &State| -> Result<usize> {
        let theme = Theme::new(false, Default::default());
        let mut all = vec![];
        fills(&render(&ui, state, theme, 900)?.tree, &mut all);
        Ok(all.iter().filter(|c| hues.contains(c)).count())
    };
    assert!(coloured(&state)? > 0);
    tint::force_switches(Some(tint::MONO));
    let left = coloured(&state)?;
    tint::force_switches(None);
    assert_eq!(left, 0);
    Ok(())
}

#[test]
fn the_power_question_says_what_it_cuts_off() -> Result<()> {
    use crate::fixtures::sample;
    let ui = glass_ui::Ui::new()?;
    // One row of buttons, then two (an update is staged), with and without unsaved windows.
    for (staged, unsaved) in [(false, false), (true, false), (true, true)] {
        let mut s = sample();
        s.system.staged = staged;
        if !unsaved {
            s.system.unsaved.clear();
        }
        s.dispatch(
            Action::Confirm(glass_sys::controls::Power::ShutDown),
            0,
            |_| false,
        );
        let theme = Theme::new(false, Default::default());
        let quiet = render(&ui, &s, theme, 4000)?;
        s.running = "2 downloads \u{b7} call".into();
        let told = render(&ui, &s, theme, 4000)?;
        assert_eq!(told.tree.size().1, quiet.tree.size().1 + 24);
        let texts = |f: &Frame| f.boxes.iter().filter(|b| !b.1).count();
        assert_eq!(texts(&told), texts(&quiet) + 1);
        // The line stays clear of the buttons and of every other line.
        let words: Vec<_> = told.boxes.iter().filter(|b| !b.1).map(|b| b.0).collect();
        let line = words
            .iter()
            .find(|r| r.h == 22 && r.y == TOP + 40 + if unsaved { 50 } else { 0 });
        let line = line.ok_or("no line")?;
        for r in told
            .hits
            .iter()
            .filter(|h| matches!(h.action, Action::Power(_) | Action::Back) && h.r.y > TOP)
        {
            assert!(r.r.y >= line.bottom(), "button over the line");
        }
    }
    Ok(())
}
#[test]
fn the_presenter_tile_switches_itself() -> Result<()> {
    let ui = glass_ui::Ui::new()?;
    let mut s = crate::fixtures::sample();
    let theme = Theme::new(false, Default::default());
    let press = |s: &State| -> Result<Action> {
        let f = render(&ui, s, theme, 4000)?;
        let id = tile_id(Tile::Presenter) + 6;
        Ok(f.hits.iter().find(|h| h.id == id).ok_or("no tile")?.action)
    };
    for on in [true, false] {
        let action = press(&s)?;
        s.dispatch(action, 0, |_| panic!("not a Windows switch"));
        assert_eq!(s.presenting, on);
    }
    Ok(())
}
/// A page so long that no card below it is in sight is covered by none as it folds: it goes as
/// every page does, or the cards' arrival would cut away what still showed of it.
#[test]
fn only_a_page_the_cards_cover_folds_slowly() -> Result<()> {
    let ui = glass_ui::Ui::new()?;
    let mut s = crate::fixtures::sample();
    s.open(Page::Center);
    s.dispatch(Action::Open(Page::Sound), 0, |_| false);
    for (max_h, ms) in [(4000, FOLD_MS), (420, leaving(false).ms)] {
        let f = render(&ui, &s, Theme::new(false, Default::default()), max_h)?;
        let took = DRAWERS.clone().find_map(|k| f.tree.exit_ms(k));
        assert_eq!(took, Some(ms), "{max_h}");
    }
    Ok(())
}
/// The Focus tile's icon turns the last used Focus on (or the one that is on off); the rest of
/// the tile opens its page.
#[test]
fn the_focus_icon_turns_the_last_one_on_and_the_rest_opens_the_page() -> Result<()> {
    let ui = glass_ui::Ui::new_proof()?;
    let mut s = crate::fixtures::sample();
    s.open(Page::Center);
    s.last_focus = "gaming".into();
    for (on, want) in [("", 2), ("sleep", 3)] {
        s.focus_mode = on.into();
        let f = render(&ui, &s, Theme::new(false, Default::default()), 4000)?;
        let at = |key| {
            let hit = f.hits.iter().find(|h| h.id == tile_id(Tile::Focus) + key);
            hit.map(|h| h.action)
        };
        assert!(matches!(at(7), Some(Action::FocusMode(i)) if i == want));
        assert!(matches!(at(6), Some(Action::Open(Page::Focus))));
    }
    Ok(())
}
#[test]
fn focus_off_is_the_moon_not_the_brightness_sun() {
    assert_eq!(glyph(Tile::Focus), '\u{e708}');
    assert_eq!(glyph(Tile::Night), '\u{e706}');
}
