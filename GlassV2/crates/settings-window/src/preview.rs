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
                let tone = ((t.tone >> shift) & 255) as f32;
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
    settings.wallpaper = t.tone;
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
    let h = Interaction {
        activities: deck,
        ..Default::default()
    };
    let (p, node) = draw::render(ui, SCREEN, st, &Data::fixture(true), Time::SAMPLE, &h, 0)?;
    let tall = (p.height + 17) & !1;
    let scene = Node::leaf(SCREEN, tall, Paint::Empty)?
        .with_children(vec![(0, 0, wallpaper(t, SCREEN, tall)?), (0, 0, node)])?;
    Ok((p, tall, scene))
}
/// The whole bar at half size above its right-hand half at full size (clock, battery, icons).
fn menu_bar(ui: &Ui, t: &Theme, s: &Store, percent: u32, look: Option<&str>) -> Result<Node> {
    let st = bar_settings(s, t, false, look);
    let (p, tall, scene) = bar_strip(ui, t, &st, Deck::default())?;
    let d = percent as f32 / 100.;
    let right = (p.right.end() + 12).clamp(W, SCREEN) - W;
    let near = rounded(
        crop(
            &render(ui, &scene, percent)?,
            (right as f32 * d) as u32,
            (W as f32 * d) as u32,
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
            (0, tall / 2 + 8, image(near, W, tall)?),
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
    let level = ["glass_level_dock", "glass_level"]
        .into_iter()
        .find_map(|k| s.get(k)?.parse::<u8>().ok())
        .unwrap_or(if t.material.frosted { 100 } else { 0 });
    let tint = glass_core::glass_fill_level(t.material.wash, t.tone, level);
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
            let dot = if glass_core::luminance(t.tone) > 0.32 {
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
        parts.push((0, 0, bar));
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
            "Appearance" => format!(
                "{}  ·  {}% frost",
                choice("appearance"),
                s.get("glass_level")
                    .and_then(|n| n.parse::<u8>().ok())
                    .unwrap_or(0)
                    .min(100)
            ),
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
    icons.insert(0, (0, 0, base));
    Ok(Preview {
        node: Node::leaf(W, sh / 2, Paint::Empty)?.with_children(icons)?,
        tiles,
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
    (percent, look, t.tone, t.material.wash, t.material.frosted).hash(&mut hasher);
    for item in s.values.iter().filter(|(k, _)| *k != "settings_page") {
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
    let node = match page {
        "Menu Bar" => flat(menu_bar(ui, t, s, percent, look)?),
        "Island and Live Activities" => flat(island(ui, t, s, percent, look)?),
        _ => dock(ui, t, s, percent, page, look)?,
    };
    CACHE.with_borrow_mut(|c| {
        c.retain(|(p, _, _)| p != page);
        if c.len() >= 3 {
            c.remove(0);
        }
        c.push((page.into(), key, node.clone()));
    });
    Ok(Some(node))
}
