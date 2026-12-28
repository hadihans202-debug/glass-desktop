//! Pinned desktop previews across Settings. The bar and island are drawn by
//! the bar crate's own `draw::render` with synthetic data; the Dock's drawing code is private to its
//! crate, so the mini Dock repeats its geometry (pitch, tile, rim, separators) here.
use crate::store::Store;
use crate::view::{Result, Theme};
use bar::{Data, Interaction, Time, activities::Deck, config, draw};
use glass_ui::{Node, Paint, Ui};
use std::cell::RefCell;
/// Inner width of a preview, and the virtual screen width: twice as wide, so a whole-screen
/// strip is shown at exactly half size and crops at exactly full size.
const W: u32 = crate::view::CW;
const SCREEN: u32 = 2 * W;
pub const TILE: usize = 298_100;
/// The look and value named on the Appearance glass, a layer of its own (one for each tone, so the
/// other backdrop's crosses over with it) that a drag repaints alone.
pub fn level_key(light: bool) -> usize {
    298_003 + usize::from(light)
}
/// The wallpaper (0) and the sentence (1) of that preview, one of each per tone.
pub fn toned_key(n: usize, light: bool) -> usize {
    LAYER + 20 + 2 * n + usize::from(light)
}
/// The first of its four labels.
pub const TAG: usize = LAYER + 25;
/// The glass plates of that preview: a drag tints them in place too.
pub const PLATES: [usize; 2] = [LAYER + 10, LAYER + 11];
const LINE: u32 = 342;
/// The picked look and the glass value, at the preview's half size.
pub fn level(ui: &Ui, t: &Theme, s: &Store) -> Result<Node> {
    let rows = crate::catalog::pages().iter().flat_map(|p| p.sections);
    let look = rows
        .flat_map(|g| g.rows)
        .find_map(|r| match r.ctl {
            crate::catalog::Ctl::Choice(options, default) if r.key == "appearance" => {
                let now = s.get(r.key).unwrap_or(default);
                options.iter().find(|o| o.1 == now).map(|o| o.0)
            }
            _ => None,
        })
        .unwrap_or("Custom");
    let line = format!("{look}  \u{b7}  {}% liquid", t.liquid);
    let label = ui.label(&line, 10.5, 400, LINE / 2, false, t.muted)?;
    Ok(label
        .fixed_width(LINE / 2, glass_ui::Align::Start)?
        .keyed(level_key(t.light))
        .entering(COME)
        .leaving(WORDS_GO))
}
/// One picture gives way to the next: the new one fades in over the old, which goes only
/// then, so the glass never shows through between two desktops.
const COME: glass_ui::Appear = glass_ui::Appear {
    ms: 140.,
    delay: 0.,
    offset: [0., 0.],
    scale: 1.,
    curve: glass_ui::Curve::Linear,
};
pub const GO: glass_ui::Appear = glass_ui::Appear {
    ms: 80.,
    delay: 120.,
    ..COME
};
/// Words cross over: nothing solid stands under them to cover the old ones.
const WORDS_GO: glass_ui::Appear = glass_ui::Appear { ms: 140., ..COME };
/// The picture of one kind of page (a desktop, the glass, the bar, the island), and the desktop
/// of one page. What stands on a new one, like its Dock's icons, comes with it. A picture that is
/// one bitmap has a layer for each tone, so the other backdrop fades in over the old one: under
/// one key its pixels changed at once.
const KIND: usize = 298_300;
const DESK: usize = 298_310;
#[derive(Clone)]
pub struct Preview {
    pub node: Node,
    pub tiles: Vec<[u32; 4]>,
}
thread_local! {
    /// The three most recently built pages, keyed by their settings fingerprint.
    static CACHE: RefCell<Vec<(String, u64, Preview)>> = const { RefCell::new(Vec::new()) };
}
struct Bitmap {
    w: u32,
    h: u32,
    px: Vec<u8>,
}
fn render(ui: &Ui, node: &Node, percent: u32) -> Result<Bitmap> {
    let px = ui.offscreen(node, percent)?;
    // Rounded the way glass-ui sizes its surfaces.
    let w = (node.size().0 as f32 * percent as f32 / 100.).round() as u32;
    if w == 0 || px.len() % (4 * w as usize) != 0 {
        return Err("preview size".into());
    }
    let h = (px.len() / 4 / w as usize) as u32;
    Ok(Bitmap { w, h, px })
}
fn crop(b: &Bitmap, x: u32, w: u32) -> Bitmap {
    let (x, w) = (x.min(b.w), w.min(b.w - x.min(b.w)));
    let mut px = Vec::with_capacity((w * b.h * 4) as usize);
    for row in 0..b.h {
        let start = ((row * b.w + x) * 4) as usize;
        px.extend_from_slice(&b.px[start..start + w as usize * 4]);
    }
    Bitmap { w, h: b.h, px }
}
/// Rounded corners by coverage; the pixels are premultiplied, so every channel scales.
fn rounded(mut b: Bitmap, r: f32) -> Bitmap {
    for y in 0..b.h {
        for x in 0..b.w {
            let dx = (r - x as f32 - 0.5)
                .max(x as f32 + 0.5 - (b.w as f32 - r))
                .max(0.);
            let dy = (r - y as f32 - 0.5)
                .max(y as f32 + 0.5 - (b.h as f32 - r))
                .max(0.);
            if dx > 0. && dy > 0. {
                let cover = (r + 0.5 - (dx * dx + dy * dy).sqrt()).clamp(0., 1.);
                let i = ((y * b.w + x) * 4) as usize;
                for c in &mut b.px[i..i + 4] {
                    *c = (*c as f32 * cover).round() as u8;
                }
            }
        }
    }
    b
}
/// A wallpaper scene's picture for its tile: round corners for a tile drawn at `scale`. A scene
/// that could not be drawn (None) is an empty picture.
pub fn still(bgra: Option<Vec<u8>>, [w, h]: [u32; 2], scale: f32) -> crate::view::Still {
    let Some(px) = bgra else {
        return crate::view::Still {
            bgra: [].into(),
            size: [0, 0],
        };
    };
    let b = Bitmap { w, h, px };
    crate::view::Still {
        bgra: rounded(b, crate::view::TILE_RADIUS * scale).px.into(),
        size: [w, h],
    }
}
fn image(b: Bitmap, w: u32, h: u32) -> Result<Node> {
    Ok(Node::leaf(
        w.max(1),
        h.max(1),
        Paint::Image {
            width: b.w,
            height: b.h,
            bgra: b.px.into(),
        },
    )?)
}
fn rect(w: u32, h: u32, argb: u32, radius: f32, border: Option<u32>) -> Result<Node> {
    Ok(Node::leaf(
        w,
        h,
        Paint::Rect {
            argb,
            radius,
            border,
        },
    )?)
}
/// A synthetic wallpaper in the window's own tone.
fn wallpaper(t: &Theme, w: u32, h: u32) -> Result<Node> {
    // A small, density-independent gradient. Scale the texture behind the sharp UI.
    let mut px = Vec::with_capacity(160 * 64 * 4);
    for y in 0..64 {
        for x in 0..160 {
            let u = x as f32 / 160.;
            let v = y as f32 / 64.;
            let ridge = (v - 0.82 + u * u * 0.67).abs();
            let light = (0.26 + 0.4 * u + 0.2 * v + 0.25 * (1. - ridge * 3.).max(0.))
                * if t.light { 1. } else { 0.72 };
            for (shift, channel) in [(0, 247.), (8, 192.), (16, 124.)] {
                let tone = ((t.wall >> shift) & 255) as f32;
                px.push((tone * 0.3 + channel * light * 0.7) as u8);
            }
            px.push(255);
        }
    }
    image(Bitmap { w: 160, h: 64, px }, w, h)
}
fn bar_settings(s: &Store, t: &Theme, song: bool, look: Option<&str>) -> bar::Settings {
    let mut values = s.values.clone();
    if song {
        values.insert("bar_song".into(), "1".into());
    }
    if let Some(look) = look {
        values.insert("bar_island_look".into(), look.into());
    }
    let mut settings = config::settings(values);
    settings.wallpaper = t.wall;
    settings
}
/// The bar over a strip of wallpaper on a 2x-wide screen, rendered at the window's density.
/// Returns the layout, the strip's height in virtual pixels and the bitmap.
fn bar_strip(
    ui: &Ui,
    t: &Theme,
    st: &bar::Settings,
    deck: Deck,
) -> Result<(bar::Placement, u32, Node)> {
    let mut h = Interaction::default();
    h.activities = deck;
    let (p, node) = draw::render(ui, SCREEN, st, &Data::fixture(true), Time::SAMPLE, &h, 0)?;
    let node = at_rest(node)?;
    let tall = (p.height + 17) & !1;
    let scene = Node::leaf(SCREEN, tall, Paint::Empty)?
        .with_children(vec![(0, 0, wallpaper(t, SCREEN, tall)?), (0, 0, node)])?;
    Ok((p, tall, scene))
}
/// The bar's own key for the neck between the island and its first bubble.
const NECK: usize = 1797;
/// The bar at rest, without its neck: that is a film for the moment a drop comes off (20 pictures
/// side by side, and none left once it is off). A still would show them all in a row.
fn at_rest(bar: Node) -> Result<Node> {
    let parts = (bar.children().iter())
        .filter(|n| n.key() != Some(NECK))
        .map(|n| (n.origin().0, n.origin().1, n.clone()))
        .collect();
    Ok(bar.clone().with_children(parts)?)
}
#[test]
fn nothing_of_the_necks_film_shows_beside_the_island() -> Result<()> {
    let (ui, root, mut s) = glass_apart_fixture("soft-neck")?;
    for (look, wall) in [("light", 0xe5edff), ("default", 0x182233)] {
        s.show("bar_island_look", look.into());
        let t = Theme::new(&s, wall);
        let st = bar_settings(&s, &t, true, None);
        let (p, _, scene) = bar_strip(&ui, &t, &st, Deck::preview("timer", 0))?;
        let side = *p.bubbles.first().ok_or("a bubble")?;
        assert!(side.x > p.music.end());
        let px = ui.offscreen(&scene, 200)?;
        // Past the bubbles the wallpaper changes slowly; the film had a neck every 15 px.
        let end = p.bubbles.iter().map(|b| b.end()).max().unwrap_or(0);
        let y = 2 * side.y + side.h;
        let at = |x: u32| &px[((y * 2 * SCREEN + x) * 4) as usize..][..3];
        for x in 2 * end + 8..2 * end + 200 {
            let next = at(x + 1).iter().zip(at(x));
            assert!(
                next.fold(0, |m, (a, b)| m.max(a.abs_diff(*b))) < 4,
                "{look}: {x}"
            );
        }
    }
    drop(s);
    let _ = std::fs::remove_dir_all(root);
    Ok(())
}
/// The full-size strip's slice of the screen [x, width]: the bar's right end.
fn near_span(island: bar::Rect, right_end: u32) -> (u32, u32) {
    let end = right_end.clamp(W, SCREEN);
    let start = end - W;
    // The island is in the half-size strip above: a narrower slice beats half a pill.
    let x = if island.x < start && island.end() + 8 > start {
        (island.end() + 8).min(end)
    } else {
        start
    };
    (x, end - x)
}
#[test]
fn the_full_size_strip_never_cuts_the_island_in_half() {
    let island = |x, w| bar::Rect { x, y: 0, w, h: 30 };
    // The island sits across the crop's left edge: start past it.
    assert_eq!(near_span(island(460, 90), SCREEN), (558, SCREEN - 558));
    // Clear of the edge on either side: the usual right half.
    assert_eq!(near_span(island(300, 90), SCREEN), (W, W));
    assert_eq!(near_span(island(520, 90), SCREEN), (W, W));
}
/// The whole bar at half size above its right-hand half at full size (clock, battery, icons).
fn menu_bar(ui: &Ui, t: &Theme, s: &Store, percent: u32, look: Option<&str>) -> Result<Node> {
    let st = bar_settings(s, t, false, look);
    let (p, tall, scene) = bar_strip(ui, t, &st, Deck::default())?;
    let d = percent as f32 / 100.;
    let (x, w) = near_span(p.music, p.right.end() + 12);
    let near = rounded(
        crop(
            &render(ui, &scene, percent)?,
            (x as f32 * d) as u32,
            (w as f32 * d) as u32,
        ),
        8. * d,
    );
    // The half-size bar is drawn at half density: no hidden pixels kept.
    let half = (percent / 2).max(50);
    let whole = image(
        rounded(render(ui, &scene, half)?, 8. * half as f32 / 50.),
        W,
        tall / 2,
    )?;
    Ok(
        Node::leaf(W, tall / 2 + 8 + tall, Paint::Empty)?.with_children(vec![
            (0, 0, whole),
            (W - w, tall / 2 + 8, image(near, w, tall)?),
        ])?,
    )
}
/// The song island alone, and with a timer beside it, each at full size.
fn island(ui: &Ui, t: &Theme, s: &Store, percent: u32, look: Option<&str>) -> Result<Node> {
    let st = bar_settings(s, t, true, look);
    let d = percent as f32 / 100.;
    let mut rows = vec![];
    let mut y = 0;
    for deck in [Deck::default(), Deck::preview("timer", 0)] {
        let (p, tall, scene) = bar_strip(ui, t, &st, deck)?;
        let full = render(ui, &scene, percent)?;
        // Just the island and its bubbles, with room for the glow, centred in the card.
        let end = p
            .bubbles
            .iter()
            .map(|b| b.end())
            .max()
            .unwrap_or(0)
            .max(p.music.end());
        let span = ((end - p.music.x + 96) & !1).min(W);
        let x = ((p.music.x + end) / 2)
            .saturating_sub(span / 2)
            .min(SCREEN - span);
        let strip = rounded(
            crop(&full, (x as f32 * d) as u32, (span as f32 * d) as u32),
            8. * d,
        );
        rows.push(((W - span) / 2, y, image(strip, span, tall)?));
        y += tall + 8;
    }
    Ok(Node::leaf(W, y - 8, Paint::Empty)?.with_children(rows)?)
}
/// Match each Dock switch to the icon in the miniature desktop.
pub fn fixed_icon(key: &str) -> Option<(char, u32)> {
    Some(match key {
        "dock_fixed_apps" => ('\u{e71d}', 0xff5964cb),
        "dock_fixed_mission" => ('\u{e7c4}', 0xff2376cd),
        "dock_fixed_games" => ('\u{e7fc}', 0xffa43e97),
        "dock_fixed_downloads" => ('\u{e896}', 0xff198bc6),
        "dock_fixed_control" => ('\u{e713}', 0xff58647a),
        "dock_fixed_trash" => ('\u{e74d}', 0xff768091),
        _ => return None,
    })
}
fn dock(
    ui: &Ui,
    t: &Theme,
    s: &Store,
    percent: u32,
    page: &str,
    look: Option<&str>,
) -> Result<Preview> {
    const APPS: [(char, u32, bool); 4] = [
        ('\u{e8b7}', 0xff278ccb, true),
        ('\u{e774}', 0xff2f80ed, true),
        ('\u{e715}', 0xff3d9be9, false),
        ('\u{e8d6}', 0xfffa3c4c, false),
    ];
    let fixed = |key: &str| {
        fixed_icon(key)
            .filter(|_| s.on(key, true))
            .map(|(g, c)| (g, c, false))
    };
    // Explorer-like pin, Apps, Mission, Games, other pins | Downloads, Control, Trash.
    let mut items: Vec<Option<(char, u32, bool)>> = vec![Some(APPS[0])];
    items.extend([
        fixed("dock_fixed_apps"),
        fixed("dock_fixed_mission"),
        fixed("dock_fixed_games"),
    ]);
    items.extend(APPS[1..].iter().copied().map(Some));
    let split = items.iter().flatten().count();
    items.extend([
        fixed("dock_fixed_downloads"),
        fixed("dock_fixed_control"),
        fixed("dock_fixed_trash"),
    ]);
    let items: Vec<_> = items.into_iter().flatten().collect();
    let edge = match s.get("dock_position") {
        Some("left") => "left",
        Some("right") => "right",
        _ => "bottom",
    };
    let vertical = edge == "left" || edge == "right";
    let (sw, sh) = (SCREEN, 336);
    let limit = if vertical { sh - 48 } else { sw };
    let size = s
        .get("dock_size")
        .and_then(|v| v.parse::<u32>().ok())
        .unwrap_or(48)
        .clamp(36, 72);
    let pitch = (size + 10).min(limit.saturating_sub(60) / items.len() as u32);
    let n = size.min(pitch - 4);
    // Leave room for compositor springs without moving the hit targets.
    let length = items.len() as u32 * pitch + 12;
    let depth = n + 22;
    let mut tiles = Vec::new();
    let mut icons = Vec::new();
    let tint = glass_ui::inner(
        glass_core::glass_fill_level(t.material.wash, t.wall, 100 - t.liquid),
        t.liquid,
    );
    // Along and across the screen edge; `across` 0 is the Dock's outer edge.
    let start = limit.saturating_sub(length) / 2 + if vertical { 48 } else { 0 };
    let place = |along: u32, across: u32, w: u32, h: u32| match edge {
        "left" => (8 + across, along, h, w),
        "right" => (sw - 8 - across - h, along, h, w),
        _ => (along, sh - 8 - across - h, w, h),
    };
    let (x, y, w, h) = place(start, 0, length, depth);
    let mut parts = vec![(x, y, rect(w, h, tint, 22., Some(0x75ffffff))?)];
    let mut along = start + 6;
    for (i, &(glyph, colour, running)) in items.iter().enumerate() {
        let inner = (n - 4) / 2;
        let mut icon = ui.symbol(glyph, inner as f32 * 0.57, 0xffffffff)?;
        if icon.size().0.max(icon.size().1) > inner {
            // A vertical miniature Dock can have only 7 DIP per icon. Fit the original
            // vector glyph into the slot even with a font that reserves extra leading.
            let sharp = ui.symbol(glyph, 32., 0xffffffff)?;
            icon = image(render(ui, &sharp, 100)?, inner - 2, inner - 2)?;
        }
        let (iw, ih) = icon.size();
        let tile = rect(inner, inner, colour, inner as f32 * 0.26, Some(0x55ffffff))?
            .continuous(true)
            .with_children(vec![(
                inner.saturating_sub(iw) / 2,
                inner.saturating_sub(ih) / 2,
                icon,
            )])?;
        let (x, y, ..) = place(along + pitch / 2 - inner, 13, inner * 2, inner * 2);
        icons.push((x / 2, y / 2, tile.keyed(TILE + i)));
        let (x, y, w, h) = place(along, 0, pitch, depth);
        tiles.push([x / 2, y / 2, (x + w) / 2 - x / 2, (y + h) / 2 - y / 2]);
        if running {
            let (x, y, ..) = place(along + pitch / 2 - 2, 3, 4, 4);
            let dot = if glass_core::luminance(t.wall) > 0.32 {
                0xfa182030
            } else {
                0xfaffffff
            };
            parts.push((x, y, rect(4, 4, dot, 2., None)?));
        }
        if i == split && i > 0 {
            let (x, y, w, h) = place(along, 15, 1, n - 12);
            parts.push((x, y, rect(w, h, 0x50ffffff, 0., None)?));
        }
        along += pitch;
    }
    // Shared desktop across pages. Never reveal the owner's windows in Settings.
    parts.insert(0, (0, 0, wallpaper(t, sw, sh)?));
    {
        let st = bar_settings(s, t, false, look);
        let (_, bar) = draw::render(
            ui,
            SCREEN,
            &st,
            &Data::fixture(true),
            Time::SAMPLE,
            &Interaction::default(),
            0,
        )?;
        parts.push((0, 0, at_rest(bar)?));
    }
    if let Some(p) = crate::catalog::pages().iter().find(|p| p.name == page) {
        // Only catalogue labels and bounded settings appear in the card. No file,
        // calendar or credential field can be copied into the miniature desktop.
        let choice = |key: &str| {
            p.sections
                .iter()
                .flat_map(|g| g.rows)
                .find_map(|r| {
                    if r.key == key
                        && let crate::catalog::Ctl::Choice(options, default) = r.ctl
                    {
                        let current = s.get(key).unwrap_or(default);
                        return options
                            .iter()
                            .find(|(_, value)| *value == current)
                            .map(|(name, _)| *name);
                    }
                    None
                })
                .unwrap_or("Custom")
        };
        let switches = || {
            p.sections
                .iter()
                .flat_map(|g| g.rows)
                .filter(|r| matches!(r.ctl,crate::catalog::Ctl::Switch(d) if s.on(r.key,d)))
                .count()
        };
        let detail = match page {
            "General" => if s.on("autostart", true) {
                "Opens at sign-in"
            } else {
                "Manual start"
            }
            .into(),
            "Animations" if s.on("reduce_motion", false) => "Reduced motion".into(),
            "Animations" if !s.on("anim", true) => "Motion off".into(),
            "Animations" => format!("{} enabled  ·  {}", switches(), choice("anim_live_fps")),
            "Dock" => format!(
                "{size} px  ·  {edge}  ·  {} fixed items",
                items.len() - APPS.len()
            ),
            "Control Center" => format!(
                "{}  ·  {}",
                if s.on("live_controls", true) {
                    "Interactive"
                } else {
                    "Read only"
                },
                if s.on("cal_week", false) {
                    "Week view"
                } else {
                    "Month view"
                }
            ),
            "Notifications" if s.on("dnd", false) => "Quiet delivery".into(),
            "Notifications" if s.get("notify_preview") == Some("never") => "Preview hidden".into(),
            "Notifications" => format!("Banners  ·  {}", choice("banner_secs")),
            "Focus" => format!("Current mode  ·  {}", choice("focus")),
            "Calendar" => if s.on("cal_week", false) {
                "Week view"
            } else {
                "Month view"
            }
            .into(),
            "Desktop and Widgets" => if s.on("dim_widgets", false) {
                "Dimmed behind windows"
            } else {
                "Full brightness"
            }
            .into(),
            "Spotlight" => if s.on("spotlight_web", true) {
                "Apps  ·  Files  ·  Web"
            } else {
                "Apps  ·  Files"
            }
            .into(),
            "Games" => format!("Sort by  ·  {}", choice("games_sort")),
            "Hot Corners" => format!(
                "{} of 4 corners active",
                ["corner_tl", "corner_tr", "corner_bl", "corner_br"]
                    .iter()
                    .filter(|k| choice(k) != "Off")
                    .count()
            ),
            "Screenshots" => format!(
                "{}  ·  Timer  {}",
                choice("shot_mode"),
                choice("shot_timer")
            ),
            "Battery and Power" => if s.on("anim_battery_simple", true) {
                "Simpler motion on battery"
            } else {
                "Full motion on battery"
            }
            .into(),
            "About" => "Recovery and admin tools".into(),
            _ => format!("{} enabled", switches()),
        };
        let mark = ui.symbol(p.glyph, 32., 0xffffffff)?;
        let (mw, mh) = mark.size();
        let tile = rect(60, 60, p.color, 16., None)?.with_children(vec![(
            60_u32.saturating_sub(mw) / 2,
            60_u32.saturating_sub(mh) / 2,
            mark,
        )])?;
        let plate = rect(
            456,
            100,
            if t.light { 0xeaf6faff } else { 0xe8212636 },
            28.,
            Some(0x66ffffff),
        )?
        .with_children(vec![
            (20, 20, tile),
            (98, 16, ui.label(page, 25., 600, 342, false, t.ink)?),
            (98, 54, ui.label(&detail, 21., 400, 342, false, t.muted)?),
        ])?;
        parts.push(((sw - 456) / 2, 82, plate));
    }
    let scene = Node::leaf(sw, sh, Paint::Empty)?.with_children(parts)?;
    let half = (percent / 2).max(50);
    let base = image(
        rounded(render(ui, &scene, half)?, 8. * half as f32 / 50.),
        W,
        sh / 2,
    )?;
    let at = (crate::catalog::pages().iter()).position(|p| p.name == page);
    let base = (base.keyed(DESK + 2 * at.unwrap_or(0) + usize::from(t.light)))
        .entering(COME)
        .leaving(GO);
    icons.insert(0, (0, 0, base));
    Ok(Preview {
        node: Node::leaf(W, sh / 2, Paint::Empty)?.with_children(icons)?,
        tiles,
    })
}
/// The Appearance preview taken apart: wallpaper, glass, then words and icons.
pub const LAYER: usize = 298_200;
/// How far each layer sits right of and below the one behind it, and one card's size (DIP).
pub const APART: [u32; 2] = [40, 22];
const CARD: [u32; 2] = [
    W - 2 * (APART[0] + glass_ui::SHADOW_REACH),
    168 - 2 * (APART[1] + glass_ui::SHADOW_REACH),
];
/// The glass card's panel ends here; its small Dock starts 6 lower.
const PANEL_H: u32 = 76;
/// The middle card's fill: the real plates' colour at the glass value, opaque when solid.
fn glass_card_fill(t: &Theme, solid: bool) -> u32 {
    if solid {
        return t.tint | 0xff00_0000;
    }
    let fill = glass_core::glass_fill_level(t.material.wash, t.wall, 100 - t.liquid);
    glass_ui::inner(fill, t.liquid)
}
/// `PLATES`' fill now, for a drag: what a rebuild would draw.
pub fn plate_now(t: &Theme, s: &Store) -> u32 {
    glass_card_fill(&scene_side(t), s.on("solid_glass", false))
}
/// The painted scene's wallpaper colour is on the window's side, or its words could not be read.
fn scene_side(t: &Theme) -> Theme {
    let mut t = *t;
    if (glass_core::luminance(t.wall) > 0.32) != t.light {
        t.wall = if t.light { 0xe5edff } else { 0x172034 };
    }
    t
}
/// How layer `i` comes in: from the stack to its own place, or with simple motion (battery)
/// and Reduce motion a fade where it is.
pub fn lift(i: usize, m: glass_ui::Motion) -> glass_ui::Appear {
    let away = if m.live { 1. - i as f32 } else { 0. };
    glass_ui::Appear {
        ms: if m.live { 420. } else { 150. },
        delay: if m.live { 60. * i as f32 } else { 0. },
        offset: APART.map(|v| v as f32 * away),
        scale: 1.,
        curve: glass_ui::Curve::Enter,
    }
}
#[test]
fn the_cards_travel_only_with_full_motion() {
    use glass_ui::{Motion, Preset};
    let at = |key: &'static str, battery| {
        let read =
            move |k: &str| (k == key).then_some(if k == "reduce_motion" { "1" } else { "0" });
        let m = Motion::resolve(Preset::Default, "glass_layers", read, true, battery, false);
        (m.instant, [0, 1, 2].map(|i| lift(i, m).offset))
    };
    assert_eq!(at("", false), (false, [[40., 22.], [0., 0.], [-40., -22.]]));
    let still = [[0., 0.]; 3];
    assert_eq!(at("reduce_motion", false), (false, still));
    assert_eq!(at("", true), (false, still), "battery");
    assert_eq!(at("anim_glass_layers", false), (true, still), "row off");
}
/// Three flat cards, apart. Only the middle one follows the glass settings. Blur and the bent
/// edge are not painted: a still picture cannot show them, and the caption says so.
fn layers(ui: &Ui, t: &Theme, s: &Store, percent: u32) -> Result<Node> {
    let t = &scene_side(t);
    let [w, h] = CARD;
    let (reach, top) = (
        glass_ui::SHADOW_REACH,
        glass_ui::SHADOW_REACH - glass_ui::SHADOW_DROP,
    );
    let round = t.material.squircle;
    // What the other backdrop paints in other colours is another layer, which fades in over the
    // old one: the picture jumped.
    let toned = |n: usize| toned_key(n, t.light);
    // Shadow keys follow the three layers' own.
    let shadow = |n: usize, w, h, r, smooth| -> Result<Node> {
        Ok(Node::shadow(w, h, r)?
            .continuous(smooth)
            .keyed(LAYER + 3 + n))
    };
    // Each layer's name, on a small tag of its own so it reads on any of them. The same on both
    // backdrops: on the way from dark on white to white on dark there is always an empty pill.
    let (paper, ink) = (0xf22a2d36, 0xfff5f6fa);
    let tag = |n: usize, name: &str| -> Result<Node> {
        let name = ui.label(name, 10.5, 600, 160, false, ink)?;
        let (w, h) = name.size();
        Ok(rect(w + 14, 16, paper, 8., None)?
            .with_children(vec![(7, 16_u32.saturating_sub(h) / 2, name)])?
            .keyed(TAG + n))
    };
    let picture = rounded(
        render(ui, &wallpaper(t, w, h)?, percent)?,
        16. * percent as f32 / 100.,
    );
    let back = vec![
        (0, 0, shadow(0, w, h, 16., false)?),
        (
            reach,
            top,
            image(picture, w, h)?
                .keyed(toned(0))
                .entering(COME)
                .leaving(GO),
        ),
        (reach + 14, top + 3, tag(0, "Wallpaper")?),
    ];
    let icons = [
        "dock_fixed_apps",
        "dock_fixed_mission",
        "dock_fixed_games",
        "dock_fixed_downloads",
        "dock_fixed_control",
        "dock_fixed_trash",
    ];
    let fill = glass_card_fill(t, s.on("solid_glass", false));
    let plate =
        |w, h, r| -> Result<Node> { Ok(rect(w, h, fill, r, Some(0x75ffffff))?.continuous(round)) };
    let dock_y = PANEL_H + 6;
    let (dock_w, dock_h) = (icons.len() as u32 * 24 + 8, h - dock_y);
    let dock_x = (w - dock_w) / 2;
    let (name, dock) = (tag(1, "Glass")?, tag(2, "Dock glass")?);
    let level_x = reach + 14 + name.size().0 + 8;
    let dock_name = [dock_w, dock_h].map(|v| v / 2);
    let (tag_w, tag_h) = dock.size();
    let glass = vec![
        (0, 0, shadow(1, w, PANEL_H, 16., round)?),
        (dock_x, dock_y, shadow(2, dock_w, dock_h, 9., round)?),
        (reach, top, plate(w, PANEL_H, 16.)?.keyed(PLATES[0])),
        (
            reach + dock_x,
            top + dock_y,
            plate(dock_w, dock_h, 9.)?.keyed(PLATES[1]),
        ),
        (
            reach + dock_x + dock_name[0] - tag_w / 2,
            top + dock_y + dock_name[1] - tag_h / 2,
            dock,
        ),
        // Clear of the front card once apart.
        (reach + 14, top + 3, name),
        (level_x, top + 4, level(ui, t, s)?),
    ];
    let mut front = vec![
        (0, 0, shadow(3, w, h, 16., false)?),
        (reach, top, rect(w, h, 0x10ffffff, 16., Some(0x55ffffff))?),
        // Both lines stay over the glass and the wallpaper, together and apart.
        (reach + 14, top + 20, tag(3, "Words and icons")?),
        (
            reach + 16,
            top + 40,
            ui.label(
                "The real glass also blurs and bends what is behind it.",
                10.5,
                400,
                w - 2 * APART[0] - 16,
                false,
                t.muted,
            )?
            .keyed(toned(1))
            .entering(COME)
            .leaving(WORDS_GO),
        ),
    ];
    for (i, (glyph, colour)) in icons.iter().filter_map(|k| fixed_icon(k)).enumerate() {
        let colour = if s.on("icon_color", true) {
            colour
        } else {
            glass_sys::tint::grey(colour)
        };
        let glyph = ui.symbol(glyph, 10., 0xffffffff)?;
        let (gw, gh) = glyph.size();
        let tile = rect(18, 18, colour, 5., Some(0x55ffffff))?
            .continuous(true)
            .with_children(vec![(
                18_u32.saturating_sub(gw) / 2,
                18_u32.saturating_sub(gh) / 2,
                glyph,
            )])?;
        front.push((reach + dock_x + 7 + 24 * i as u32, top + dock_y + 4, tile));
    }
    let cards = [back, glass, front]
        .into_iter()
        .zip(0..)
        .map(|(parts, i)| {
            let card = Node::leaf(w + 2 * reach, h + 2 * reach, Paint::Empty)?
                .with_children(parts)?
                .keyed(LAYER + i as usize)
                .entering(glass_ui::Appear::NONE);
            Ok((i * APART[0], i * APART[1], card))
        })
        .collect::<Result<Vec<_>>>()?;
    Ok(Node::leaf(W, 168, Paint::Empty)?.with_children(cards)?)
}
#[cfg(test)]
fn glass_apart_fixture(name: &str) -> Result<(Ui, std::path::PathBuf, Store)> {
    let root = crate::fixture_root(name)?;
    let store = Store::open(&root, None)?;
    Ok((Ui::new_proof()?, root, store))
}
#[test]
fn glass_settings_change_only_the_middle_card() -> Result<()> {
    let (ui, root, mut s) = glass_apart_fixture("glass-apart-cards")?;
    let mut cards = |changes: &[(&'static str, &str)]| -> Result<[Vec<u8>; 3]> {
        for (k, v) in [
            ("glass_liquid", "100"),
            ("glass_colour", "default"),
            ("solid_glass", "0"),
            ("icon_color", "1"),
        ]
        .iter()
        .chain(changes)
        {
            s.show(k, (*v).into());
        }
        let t = Theme::new(&s, 0x182233);
        let node = for_page(&ui, &t, &s, "Appearance", 100, None)?
            .ok_or("preview")?
            .node;
        assert_eq!(node.size(), (W, 168));
        let of = |i: usize| ui.offscreen(&node.children()[i], 100);
        for i in 0..3 {
            assert_eq!(node.children()[i].key(), Some(LAYER + i));
        }
        Ok([of(0)?, of(1)?, of(2)?])
    };
    let base = cards(&[])?;
    for change in [
        ("glass_liquid", "0"),
        ("glass_colour", "ruby"),
        ("solid_glass", "1"),
    ] {
        let now = cards(&[change])?;
        assert!(now[0] == base[0] && now[2] == base[2], "{change:?}");
        assert!(now[1] != base[1], "{change:?}");
    }
    let plain = cards(&[("icon_color", "0")])?;
    assert!(plain[0] == base[0] && plain[1] == base[1] && plain[2] != base[2]);
    drop(s);
    let _ = std::fs::remove_dir_all(root);
    Ok(())
}
#[test]
fn the_glass_card_is_true_and_its_words_read() -> Result<()> {
    let (_ui, root, mut s) = glass_apart_fixture("glass-apart-fill")?;
    for (tone, wall) in [
        (0x182233, 0x182233),
        (0xe5edff, 0xe5edff),
        // A window over something bright on a dark wallpaper, and the reverse.
        (0xffffff, 0x000000),
        (0x000000, 0xffffff),
    ] {
        for wash in ["default", "ocean", "sunset", "ruby", "frost", "wallpaper"] {
            s.show("glass_colour", wash.into());
            let fill = |g: u8, solid: bool| {
                let t = scene_side(&Theme::at(&s, tone, wall, g));
                (t, glass_card_fill(&t, solid))
            };
            assert!(fill(0, false).1 >> 24 > fill(100, false).1 >> 24);
            for g in [0, 50, 100] {
                assert_eq!(fill(g, true).1 >> 24, 255);
                let (t, plate) = fill(g, false);
                let scene = wallpaper(&t, 160, 64)?;
                let Paint::Image { bgra, .. } = scene.paint() else {
                    return Err("wallpaper".into());
                };
                for px in bgra.as_chunks::<4>().0 {
                    let on_glass = glass_ui::over(plate, u32::from_le_bytes(*px));
                    for under in [on_glass, glass_ui::over(0x10ffffff, on_glass)] {
                        let l = glass_core::luminance(under) + 0.05;
                        let k = glass_core::luminance(t.muted) + 0.05;
                        assert!(k.max(l) / k.min(l) >= 4.5, "{tone:x} {wash} {g} {under:x}");
                    }
                }
            }
        }
    }
    drop(s);
    let _ = std::fs::remove_dir_all(root);
    Ok(())
}
/// How tall a page's preview will be, without drawing it: its rows stand in their place first.
pub fn height(ui: &Ui, t: &Theme, s: &Store, page: &str, look: Option<&str>) -> Result<u32> {
    let strip = |song, deck| {
        Ok::<_, Box<dyn std::error::Error>>(
            bar_strip(ui, t, &bar_settings(s, t, song, look), deck)?.1,
        )
    };
    Ok(match page {
        "Menu Bar" => {
            let tall = strip(false, Deck::default())?;
            tall / 2 + 8 + tall
        }
        "Island and Live Activities" => {
            strip(true, Deck::default())? + 8 + strip(true, Deck::preview("timer", 0))?
        }
        _ => 168,
    })
}
/// The preview for a page, if it has one; cached until a setting, the tone or the density changes.
pub fn for_page(
    ui: &Ui,
    t: &Theme,
    s: &Store,
    page: &str,
    percent: u32,
    look: Option<&str>,
) -> Result<Option<Preview>> {
    use std::hash::{Hash, Hasher};
    // Cache only the fingerprint. Never retain settings text in preview keys.
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    (percent, look, t.light, t.wall, t.material.wash, t.liquid).hash(&mut hasher);
    let page_ask = |k: &str| {
        matches!(
            k,
            "settings_page" | "settings_page_ask" | "settings_row_ask"
        )
    };
    for item in s.values.iter().filter(|(k, _)| !page_ask(k)) {
        item.hash(&mut hasher);
    }
    let key = hasher.finish();
    if let Some(node) = CACHE.with_borrow(|c| {
        c.iter()
            .find(|(p, k, _)| p == page && *k == key)
            .map(|c| c.2.clone())
    }) {
        return Ok(Some(node));
    }
    let flat = |node| Preview {
        node,
        tiles: Vec::new(),
    };
    let (kind, mut node) = match page {
        "Appearance" => (1, flat(layers(ui, t, s, percent)?)),
        "Menu Bar" => (2, flat(menu_bar(ui, t, s, percent, look)?)),
        "Island and Live Activities" => (3, flat(island(ui, t, s, percent, look)?)),
        _ => (0, dock(ui, t, s, percent, page, look)?),
    };
    // The first two keep their parts, which cross over by themselves.
    let tone = usize::from(kind > 1 && t.light);
    node.node = (node.node.keyed(KIND + 2 * kind + tone))
        .entering(COME)
        .leaving(GO);
    CACHE.with_borrow_mut(|c| {
        c.retain(|(p, _, _)| p != page);
        if c.len() >= 3 {
            c.remove(0);
        }
        c.push((page.into(), key, node.clone()));
    });
    Ok(Some(node))
}
