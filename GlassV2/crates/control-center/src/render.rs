use crate::{
    grid::{Edit, TILES, Tile},
    state::{Energy, State, charge_limit_text, connected_text},
    ui::*,
};
use glass_sys::controls::Tool;
use glass_ui::{Role, Ui};
const X: u32 = OUTER;
const TRAY_COLS: u32 = 6;
const TRAY_WIDTH: u32 = TRAY_COLS * 40 + 20;
fn page_width(page: Page) -> u32 {
    if page == Page::Tray {
        TRAY_WIDTH
    } else {
        WIDTH
    }
}
pub const TOP: u32 = 56;
pub const VIEWPORT: usize = 822;
pub const ROWS: usize = 823;
/// Wi-Fi rows show their signal bars; Bluetooth rows the device's kind.
fn row_glyph(wifi: bool, item: &glass_sys::panel_data::Item) -> char {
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
/// Both Control Center and the Glass menu put text directly on this plate.
/// Keep the slider inside the readable range allowed by Node::menu_tint.
fn glass_alpha(glass: u8) -> u32 {
    let t = u32::from(glass.min(100));
    165 + (t * t * 40 + 5000) / 10000
}
// The glass plate already protects the type. A second 73% white layer
// on every tile hid the backdrop even at the liquid end of the slider.
fn tile_fill(tile: u32, frost: u8) -> u32 {
    let alpha = tile >> 24;
    let low = alpha.min(36);
    let t = u32::from(frost.min(100));
    let a = low + (alpha - low) * t * t / 10000;
    (tile & 0x00ff_ffff) | (a << 24)
}
#[test]
fn liquid_tiles_leave_the_backdrop_visible() {
    let light = Theme::new(true, glass_ui::Material::default()).tile;
    assert_eq!(tile_fill(light, 100), light);
    assert_eq!(tile_fill(light, 0) >> 24, 36);
    assert!(tile_fill(light, 50) >> 24 < 80);
    assert!(tile_fill(light, 50) > tile_fill(light, 0));
}
#[test]
fn glass_slider_changes_the_tint() {
    assert_eq!(
        (glass_alpha(0), glass_alpha(100), glass_alpha(200)),
        (165, 205, 205)
    );
    assert!(glass_alpha(13) < glass_alpha(98));
}
// The old plate ranged from 165 to 205 but the optical cap was 156.
// Map the slider into the available range before the compositor clamps it.
fn menu_plate(t: &mut Theme, level: u8, mix: f32) {
    let liquid = 149 + (u32::from(level.min(100)) * 16 + 50) / 100;
    let alpha = (glass_alpha(level) as f32 * (1. - mix) + liquid as f32 * mix).round() as u32;
    let light = t.ink == 0xff1c1d23;
    let fade = |v: u32, target: u32| (v as f32 * (1. - mix) + target as f32 * mix).round() as u32;
    let color = [0, 8, 16].into_iter().fold(0, |out, n| {
        out | (fade((t.background >> n) & 255, if light { 255 } else { 0 }) << n)
    });
    t.background = color | (alpha << 24);
    // Neutral graphite over dark glass keeps the refracted colour in the tile.
    // Blend the complete ARGB so disabling the lens restores the selected theme.
    let tile = if light { 0x30ffffff_u32 } else { 0x3044536d };
    t.tile = [0, 8, 16, 24].into_iter().fold(0, |out, n| {
        out | (fade((t.tile >> n) & 255, (tile >> n) & 255) << n)
    });
    t.hover = (t.hover & 0xffffff) | (fade(t.hover >> 24, 6) << 24);
}
#[test]
fn liquid_tiles_keep_the_selected_theme_when_frosted() {
    for light in [false, true] {
        let mut t = Theme::new(light, glass_ui::Material::default());
        let base = t.tile;
        menu_plate(&mut t, 50, 0.);
        assert_eq!(t.tile, base);
        menu_plate(&mut t, 50, 1.);
        assert_eq!(t.tile >> 24, 48);
        assert_eq!(glass_core::luminance(t.tile) > 0.5, light);
    }
}
#[test]
fn liquid_slider_keeps_distinct_endpoints_under_the_menu_cap() {
    let mut t = Theme::new(false, glass_ui::Material::default());
    for (level, alpha) in [(0, 149), (50, 157), (100, 165)] {
        menu_plate(&mut t, level, 1.);
        assert_eq!(t.background >> 24, alpha);
    }
}
#[test]
fn menu_text_remains_readable_over_white_and_black() {
    fn over(bg: u32, fg: u32) -> u32 {
        let a = fg >> 24;
        [0_u32, 8, 16].into_iter().fold(0_u32, |rgb, n| {
            let v = ((fg >> n & 255) * a + (bg >> n & 255) * (255 - a) + 127) / 255;
            rgb | (v << n)
        })
    }
    for light in [false, true] {
        for (level, mix) in [0, 13, 50, 98, 100]
            .into_iter()
            .flat_map(|v| [0., 0.25, 0.5, 0.75, 1.].map(|m| (v, m)))
        {
            for frost in [0, 50, 100] {
                let mut t = Theme::new(light, glass_ui::Material::default());
                t.tile = tile_fill(t.tile, frost);
                menu_plate(&mut t, level, mix);
                for bg in [0, 0xffffff] {
                    let plate = over(bg, t.background);
                    let tile = over(plate, t.tile);
                    for surface in [plate, tile, over(tile, t.hover), over(plate, t.hover)] {
                        for ink in [t.ink, t.muted] {
                            let a = glass_core::luminance(surface) + 0.05;
                            let b = glass_core::luminance(ink) + 0.05;
                            assert!(
                                a.max(b) / a.min(b) >= 4.5,
                                "{light} {level} {surface:x} {ink:x}"
                            );
                        }
                    }
                }
            }
        }
    }
}
pub fn render(ui: &Ui, s: &State, mut t: Theme, max_h: u32) -> Result<Frame> {
    let frost = glass_sys::tint::thread_level().unwrap_or(if t.material.frosted { 100 } else { 0 });
    t.tile = tile_fill(t.tile, frost);
    menu_plate(&mut t, s.glass, glass_ui::optical_mix());
    let mut c = Canvas::new(ui, t, s.hover, s.pressed);
    let width = page_width(s.page);
    let back = s.back();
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
    let day_title;
    let title = if s.page == Page::Calendar && s.schedule.day.is_some() {
        let d = s.calendar.selected;
        let weekday = [
            "Sunday",
            "Monday",
            "Tuesday",
            "Wednesday",
            "Thursday",
            "Friday",
            "Saturday",
        ][d.weekday() as usize];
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
        c.shape(913, rect(X + 7, 20, 32, 20), 0xff6861d9, 2.)?;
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
    } else {
        c.text(
            910,
            rect(x, 18, header_width.min(X + width - 40 - x), 30),
            title,
            true,
            t.ink,
            false,
        )?;
    }
    if logo {
        c.button(
            930,
            rect(256, 20, 64, 26),
            "About",
            false,
            Action::Launch(Launch::About),
        )?
    } else if center {
        if !s.editing && !s.grid.contains(Tile::Battery) {
            c.button(
                920,
                rect(174, 20, 76, 26),
                "Battery",
                false,
                Action::Open(Page::Battery),
            )?;
        }
        c.button(
            930,
            rect(256, 20, 64, 26),
            if s.editing { "Done" } else { "Edit" },
            s.editing,
            Action::Edit,
        )?
    }
    c.glyph_button(
        940,
        rect(X + width - 32, 18, 32, 30),
        '\u{e711}',
        "Close",
        false,
        Action::Close,
    )?;
    let room = max_h.saturating_sub(TOP + 18).max(210);
    let mut reveal = if s.page == Page::Center { s.scroll } else { 0 };
    let bottom = match s.page {
        _ if s.inline() => center_page(&mut c, s, &mut reveal, room)?,
        Page::Center => center_page(&mut c, s, &mut reveal, room)?,
        Page::Calendar => calendar(&mut c, s, room)?.0,
        Page::Logo => logo_page(&mut c, s)?,
        Page::Recent => recent_page(&mut c, s)?,
        Page::Confirm => confirm_page(&mut c, s)?,
        Page::Tray => tray_page(&mut c, s)?,
        Page::Join => join_page(&mut c, s)?,
        _ => details(&mut c, s, TOP)?,
    };
    let bottom = note(&mut c, s, bottom)?;
    if let Some(id) = s.focus
        && let Some(hit) = c.hits.iter().find(|h| h.id == id)
    {
        let r = hit.r;
        c.node(
            998,
            r.x,
            r.y,
            glass_ui::Node::leaf(
                r.w,
                r.h,
                glass_ui::Paint::Rect {
                    argb: 0,
                    radius: (r.h as f32 * 0.5).min(13.),
                    border: Some(if t.ink == 0xff1c1d23 {
                        0xff004da8
                    } else {
                        0xff9ed5ff
                    }),
                },
            )?,
        );
    }
    // Page change (motion standard): the old page leaves in 100 ms, fading and drifting 8 px
    // the way it goes (left into a sub-page, right on Back), so none of it lingers.
    let out = glass_ui::Appear {
        ms: 100.,
        offset: [if back { 8. } else { -8. }, 0.],
        scale: 1.,
        ..glass_ui::Appear::EXIT
    };
    c.nodes = c
        .nodes
        .drain(..)
        .map(|(x, y, n)| (x, y, n.leaving(out)))
        .collect();
    let visible = bottom.min(TOP + room);
    let scroll = bottom - visible;
    if scroll > 0 || s.root == Page::Center {
        // Keep the same parent across folding and unfolding, even before overflow.
        // Keep full tiles under one moving layer. The header never moves.
        let (body, fixed): (Vec<_>, Vec<_>) = c.nodes.drain(..).partition(|(_, y, _)| *y >= TOP);
        c.nodes = fixed;
        let rows = glass_ui::Node::leaf(width + 2 * OUTER, bottom - TOP, glass_ui::Paint::Empty)?
            .with_children(body.into_iter().map(|(x, y, n)| (x, y - TOP, n)).collect())?
            .keyed(ROWS);
        c.node(VIEWPORT, 0, TOP, rows.viewport(visible - TOP)?);
    }
    let mut frame = c.finish(width, visible - OUTER, scroll)?;
    frame.reveal = reveal.min(scroll);
    Ok(frame)
}
/// A result or hint under the page (the header has no second line): centred, muted, 12 DIP
/// clear of the plate's edges. The logo page shows Windows' line there when nothing else.
fn note(c: &mut Canvas<'_>, s: &State, bottom: u32) -> Result<u32> {
    let text = match s.message {
        "" | "Applied" => return Ok(bottom),
        m => m,
    };
    if text.is_empty() {
        return Ok(bottom);
    }
    c.text(
        950,
        rect(X + 12, bottom + 8, page_width(s.page) - 24, 20),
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
    c.disc(k + 2, a, on.unwrap_or(t.hover))?;
    c.icon(k + 3, a, glyph, 14., on.map_or(t.ink, on_ink))?;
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
            rect(76, y + h / 2 + 1, 180, 17),
            detail,
            false,
            t.muted,
            false,
        )
    }
}
/// A colour as a soft row highlight (the selected row, in its tile's colour).
fn soft(color: u32) -> u32 {
    (color & 0x00ff_ffff) | 0x3000_0000
}
pub(crate) fn tile_id(tile: Tile) -> usize {
    10000 + tile as usize * 1000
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
        Focus | Night => '\u{e706}',
        Power => '\u{e7e8}',
        Studio | Camera => '\u{e722}',
        Battery => '\u{e83f}',
        Saver => '\u{e945}',
        Nearby => '\u{e72d}',
        Captions => '\u{e7f0}',
        Airplane => '\u{e709}',
        Hotspot => '\u{e704}',
        _ => '\u{ec32}',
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
fn center_page(c: &mut Canvas<'_>, s: &State, reveal: &mut u32, room: u32) -> Result<u32> {
    let t = c.theme;
    let mut y = TOP;
    if s.editing {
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
            y += 34;
        } else {
            let missing: Vec<_> = TILES.into_iter().filter(|t| !s.grid.contains(*t)).collect();
            c.button(
                1100,
                rect(X, y, 64, 26),
                "Reset",
                false,
                Action::Change(Tile::Focus, Edit::Reset),
            )?;
            if !missing.is_empty() {
                let tile = missing[s.local_index % missing.len()];
                c.button(
                    1110,
                    rect(X + 72, y, 222, 26),
                    &format!("+  {}", tile.title()),
                    false,
                    Action::Change(tile, Edit::Add),
                )?;
                c.glyph_button(
                    1120,
                    rect(X + 302, y, 38, 26),
                    '\u{e76c}',
                    "Next tile",
                    false,
                    Action::NextTile,
                )?;
            }
            y += 34;
        }
    }
    let slots = s.grid.pack(!s.song.is_empty() || s.editing);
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
    if s.inline()
        && let Some(anchor) = slots.iter().find(|slot| Some(slot.tile) == s.page.source())
    {
        split = anchor.y + anchor.h + 8;
        for slot in &slots {
            if slot.y < split {
                split = split.max(slot.y + slot.h + 8);
            }
        }
        // Keep the opener under the pointer if there is room for at least one detail row.
        // Only scroll by the amount needed to expose the first controls.
        *reveal = s
            .scroll
            .max((y + split + 104).saturating_sub(TOP + room))
            .min(anchor.y);
        offset = details(c, s, y + split)? + 8 - y - split;
    }
    for slot in slots {
        let tile = slot.tile;
        let k = tile_id(tile);
        let r = rect(
            X + slot.x,
            y + slot.y + if slot.y >= split { offset } else { 0 },
            slot.w,
            slot.h,
        );
        if s.editing {
            let mut face = Canvas::new(c.ui, t, None, None);
            face.editing = true;
            tile_content(&mut face, s, tile, k, rect(0, 0, r.w, r.h), false)?;
            let color = if s.picked == Some(tile) {
                0x660080ff
            } else {
                t.tile
            };
            c.node(
                k,
                r.x,
                r.y,
                shape(r, color, 18.)?.with_children(face.nodes)?,
            );
            let badge = rect(r.x - 5, r.y - 5, 24, 24);
            c.shape(k + 90, badge.inset(3, 3), t.ink, 9.)?;
            c.icon(k + 91, badge, '\u{e738}', 10., t.background | 0xff000000)?;
            c.target(
                k + 92,
                badge,
                Action::Change(tile, Edit::Remove),
                &format!("Remove {}", tile.title()),
                Role::Button,
            )?;
            c.target(k + 93, r, Action::Pick(tile), tile.title(), Role::Button)?;
        } else {
            c.shape(k, r, t.tile, 18.)?;
            tile_content(c, s, tile, k, r, false)?
        }
    }
    Ok(y + rows * 72 - 8 + offset)
}
fn battery_icon(c: &mut Canvas<'_>, s: &State, key: usize, r: Rect) -> Result<()> {
    let color = match s.charge {
        Some(0..=20) => 0xffff464f,
        Some(21..=40) => 0xffff922d,
        Some(_) if s.charging => {
            if c.theme.ink == 0xff1c1d23 {
                0xff08783b
            } else {
                0xff23d762
            }
        }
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
    c.node(
        key + 15,
        r.x + r.w.saturating_sub(w) / 2,
        r.y + r.h.saturating_sub(h) / 2,
        icon,
    );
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
                    c.disc_button(k, disc, symbol, name, on.then_some(color), action)?
                } else {
                    c.icon(k, rect(x + 10, y + 13, 38, 38), symbol, 16., t.muted)?
                }
                let status = if s.switching[i].is_some() {
                    "◌  Switching"
                } else if s.last_switch == Some((i, false)) {
                    "Tap to retry"
                } else if value.is_none() {
                    "Unavailable"
                } else if !on {
                    "Off"
                } else if (if i == 0 { &d.networks } else { &d.devices })
                    .iter()
                    .any(|i| i.connected)
                {
                    "Connected"
                } else {
                    "On"
                };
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
                    if s.last_switch == Some((i, true)) && s.switching[i].is_none() {
                        if on { "✓ On" } else { "✓ Off" }
                    } else if i == 0 && s.page == Page::Wifi && status == "Connected" {
                        d.networks
                            .iter()
                            .find(|n| n.connected)
                            .map_or(status, |n| n.name.as_str())
                    } else {
                        status
                    },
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
            let label = if active == "Gaming" {
                "Balanced"
            } else {
                active
            };
            c.text(
                k + 1,
                rect(x + 12, y + 2, r.w - 42, 26),
                label,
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
            for (i, (slot, label)) in [(2, "Silent"), (0, "Balanced"), (1, "Turbo")]
                .into_iter()
                .enumerate()
            {
                let key = k + 10 + i * 10;
                let cell = rect(x + 12 + i as u32 * (w + 6), y + 31, w, 26);
                let (color, glyph) = mode_look(if slot == 0 { "Gaming" } else { label });
                let plan = d.plans.iter().enumerate().find(|(_, p)| p.id == slot);
                let on = plan.filter(|(_, p)| p.active).map(|_| color);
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
                Sound => (Level::Sound, '\u{e767}', d.volume, Some(Page::Sound)),
                Display => (
                    Level::Display,
                    '\u{e706}',
                    d.brightness,
                    Some(Page::Display),
                ),
                _ => (Level::Glass, '\u{e91b}', Some(s.glass), None),
            };
            c.icon(k + 2, rect(x + 10, y + 5, 22, 24), icon, 14., t.ink)?;
            c.text(
                k + 3,
                rect(x + 36, y + 5, r.w - 104, 24),
                title,
                true,
                t.ink,
                false,
            )?;
            if let Some(v) = value {
                c.text(
                    k + 4,
                    rect(r.right() - 70, y + 5, 44, 24),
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
            if let Some(cover) = s.cover.as_ref().filter(|n| n.size() == (32, 32)) {
                c.node(k + 2, x + 14, y + 16, cover.clone());
            } else {
                c.shape(k + 2, rect(x + 14, y + 16, 32, 32), t.hover, 7.)?;
                c.icon(k + 3, rect(x + 14, y + 16, 32, 32), '\u{e8d6}', 16., t.ink)?;
            }
            let text = if s.song.is_empty() {
                "Now Playing"
            } else {
                &s.song
            };
            c.text(k + 1, rect(x + 56, y, 110, 64), text, true, t.ink, false)?;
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
            // Sun while off, moon while on; the swap spins (motion.rs).
            let icon = if tile == Focus && !s.focus_mode.is_empty() {
                '\u{e708}'
            } else {
                glyph(tile)
            };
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
                || (tile == Studio && d.studio.contains(&Some(true)));
            let a = rect(x + 10, y + 14, 36, 36);
            let on = accent(tile);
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
                    r.w - if page.is_some() { 84 } else { 66 },
                    if page.is_some() { 38 } else { 36 },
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
                _ if switch.is_some_and(|v| s.last_switch == Some((2 + v as usize, true))) => {
                    if active {
                        "✓ On"
                    } else {
                        "✓ Off"
                    }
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
                Nearby if active => "My devices",
                Saver if active && s.ac => "On battery",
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
                c.target(k + 6, r, action, title, Role::Button)?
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
    c.shape(2601, rect(32, y + 14, 30, 30), BLUE, 15.)?;
    c.icon(2602, rect(32, y + 14, 30, 30), '\u{e72e}', 14., 0xffffffff)?;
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
            29000,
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
    c.shape(29000, rect(X, y, 340, 334), t.tile, 18.)?;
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

fn details(c: &mut Canvas<'_>, s: &State, top: u32) -> Result<u32> {
    if s.page == Page::Focus {
        return focus_page(c, s, top);
    }
    let t = c.theme;
    let d = &s.data;
    // (29000: clear of every tile's key range)
    let k = if s.root == Page::Center {
        29000
    } else {
        s.page.source().map_or(29000, tile_id)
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
        .then(|| charge_limit_text(s.charge_limit, s.ac))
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
            header = 112;
            height = 56;
            empty = "No individual outputs or apps"
        }
        Page::Display => header = 72,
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
    // Bound a single retained list by the native surface extent.
    let count = count.min(((8192 - header - top) / height) as usize - tools);
    let rows = (count as u32).max((!empty.is_empty()) as u32);
    // V1's note under the Studio effects: they reach the camera only when an app next starts it.
    let note =
        (s.page == Page::Studio).then_some("Applies the next time an app turns the camera on");
    let h = header
        + (rows + tools as u32) * height
        + if note.is_some() { 34 } else { 0 }
        + if section.is_empty() { 0 } else { SECTION }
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
                for i in 0..2 {
                    let size = 16;
                    c.node(
                        2040 + i,
                        214 - size / 2,
                        y + 27 - size / 2,
                        glass_ui::Node::leaf(
                            size,
                            size,
                            glass_ui::Paint::Rect {
                                argb: 0,
                                border: Some(0xaa1687ff),
                                radius: 8.,
                            },
                        )?,
                    );
                    c.pulse.push(2040 + i)
                }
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
            if d.muted.is_some() {
                c.button(2120, rect(32, y + 70, 144, 28), name, false, Action::Mute)?
            }
            if d.mic_muted.is_some() {
                c.button(2130, rect(186, y + 70, 158, 28), mic, false, Action::Mic)?
            }
        }
        Page::Display => {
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
    if count == 0 && !empty.is_empty() {
        c.text(2900, rect(X, y, 340, height), empty, false, t.muted, true)?;
        y += height;
    }
    for i in 0..count + tools {
        if i >= count {
            // Network Tools (V1): one row folds them; each tool's hint or result on the right.
            let k = 30000 + i * 100;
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
        let k = 30000 + i * 100;
        let r = rect(24, y, 328, height);
        // Rows led by a coloured disc need no rules between them (macOS).
        if (i > 0 || header > 0) && matches!(s.page, Page::Sound | Page::Apps) {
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
                let color = if wifi { BLUE } else { INDIGO };
                let glyph = row_glyph(wifi, item);
                list_row(
                    c,
                    k,
                    y,
                    height,
                    glyph,
                    item.connected.then_some(color),
                    &item.name,
                    detail,
                )?;
                let action = if wifi {
                    Action::Network(i)
                } else {
                    Action::Device(i)
                };
                let label = match (wifi, item.connected, item.id.is_empty(), item.paired) {
                    _ if wifi && s.pending.as_ref() == Some(&item.name) => "Joining…",
                    (_, true, ..) => "Disconnect",
                    (true, false, false, _) | (false, false, _, true) => "Connect",
                    (true, false, true, _) => "Join",
                    _ => "Pair",
                };
                right_text(c, k + 5, 336, y, height, label, t.muted)?;
                c.target(k + 6, r, action, label, Role::Button)?
            }
            Page::Sound => {
                let (name, level, value, image, fallback) = if i < d.outputs.len() {
                    let item = &d.outputs[i];
                    (&item.name, Level::Output(i), item.level, None, '\u{e767}')
                } else {
                    let j = i - d.outputs.len();
                    let a = &d.apps[j];
                    (
                        &a.name,
                        Level::App(j),
                        Some(a.volume),
                        a.icon.as_ref(),
                        if a.pid == 0 { '\u{e770}' } else { '\u{e71d}' },
                    )
                };
                if let Some(img) = image {
                    c.node(k + 4, 32, y + 5, picture(img, 20)?);
                } else {
                    c.icon(k + 4, rect(32, y + 5, 20, 20), fallback, 15., t.ink)?;
                }
                if let Level::App(j) = level {
                    let muted = d.apps[j].muted;
                    c.disc_button(
                        k + 5,
                        rect(310, y + 1, 30, 28),
                        if muted { '\u{e74f}' } else { '\u{e767}' },
                        &format!("{} {name}", if muted { "Unmute" } else { "Mute" }),
                        muted.then_some(BLUE),
                        Action::AppMute(j),
                    )?;
                }
                c.text(k + 2, rect(60, y + 3, 192, 24), name, false, t.ink, false)?;
                if let Some(v) = value {
                    c.text(
                        k + 3,
                        rect(252, y + 3, 56, 24),
                        &format!("{v}%"),
                        false,
                        t.muted,
                        true,
                    )?
                }
                c.slider(k + 10, rect(32, y + 26, 312, 26), level, name, value)?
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
                list_row(c, k, y, height, glyph, on, name, detail)?;
                if state.is_some() {
                    c.target(k + 6, r, action, name, Role::CheckBox)?
                }
            }
            Page::Power | Page::Battery => {
                let plan = &d.plans[i];
                let (color, glyph) = mode_look(&plan.name);
                if plan.active {
                    c.shape(2999, r.inset(4, 3), soft(color), 14.)?;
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
                for (j, (name, share)) in rows.iter().enumerate() {
                    let k = 36000 + j * 100;
                    list_row(c, k, y, 44, '\u{ecaa}', None, name, "")?;
                    right_text(c, k + 5, 336, y, 44, share, t.muted)?;
                    y += 44;
                }
            }
            e => {
                let text = if *e == Energy::Loading {
                    "Loading\u{2026}"
                } else {
                    "No energy data"
                };
                c.text(2964, rect(34, y, 306, 44), text, false, t.muted, false)?;
            }
        }
    }
    Ok(top + h)
}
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
                c.text(
                    key + 3,
                    rect(110, y + 5, 228, 23),
                    s.schedule.title(e),
                    true,
                    t.ink,
                    false,
                )?;
                let duration = if r.start == 0 && r.end == 1440 {
                    "All day".to_owned()
                } else {
                    format!(
                        "{}–{} · {} min",
                        time(r.start),
                        time(r.end),
                        r.end - r.start
                    )
                };
                c.text(
                    key + 4,
                    rect(110, y + 28, 228, 23),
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
        let lip = shape(rect(0, 0, d / 3, 1), 0x55ffffff, 0.5)?;
        let raised =
            glass_ui::Node::leaf(d, d + 2, glass_ui::Paint::Empty)?.with_children(vec![
                (0, 2, shape(face, 0x80033270, d as f32 / 2.)?),
                (0, 0, cap),
                ((d - d / 3) / 2, 2, lip),
            ])?;
        c.node(4201, r.x + (48 - d) / 2, r.y + (row - d - 2) / 2, raised);
    }
    for (i, date) in cells {
        let r = cell(i);
        let k = 4300 + i * 10;
        let picked = date == selected;
        if date == s.today {
            c.shape(
                4200,
                rect(r.x + 22, r.y + row.min(36) / 2 + 8, 4, 3),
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
        bottom = r.bottom();
    }
    c.button(
        4900,
        rect(144, bottom + 8, 88, 28),
        "Today",
        false,
        Action::Today,
    )?;
    Ok((bottom + 36, 0))
}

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
fn compact_recent(name: &str) -> Option<(&str, String)> {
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
    Some((kind, format!("{hour}:{minute:02} {period}")))
}
#[test]
fn media_time_disambiguates_recent_imports() {
    let a = compact_recent("WhatsApp Video 2026-12-20 at 3.30.37 PM.mp4");
    let b = compact_recent("WhatsApp Video 2026-12-20 at 3.09.14 PM.mp4");
    assert_ne!(a, b);
    assert_eq!(a, Some(("WhatsApp Video", "3:30 PM".into())));
    assert!(compact_recent("WhatsApp Video draft.mp4").is_none());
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
            c.shape(
                k + 1,
                disk,
                if selected { t.tile } else { 0 },
                d as f32 / 2.,
            )?;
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
            f.shape(k + i * 4, sq, *color, 10.)?;
            f.icon(k + i * 4 + 1, sq, *glyph, 17., 0xffffffff)?;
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
                let compact = compact_recent(&item.name);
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
                if light { INDIGO } else { 0xffc5adff }
            } else {
                accent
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
            Action::Confirm(*p),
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
    let h = 40 + list + if two { 86 } else { 48 };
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
        Ok(())
    })?;
    // Cancel, the plain variant when an update is staged, then the action itself.
    let by = y + h - 40;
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
    let mut y = TOP;
    // Keep the full overflow list. Each press owns its hit layer and its icon
    // in a separate key range from the status card and the detail-row animations.
    let icons = &s.tray;
    let target = |i: usize| (1 << 26) + 3 * i;
    let rows = (icons.len() as u32).div_ceil(TRAY_COLS).max(1);
    let h = rows * 40 + 16;
    let tray_cell = |i: usize| {
        rect(
            10 + i as u32 % TRAY_COLS * 40,
            8 + i as u32 / TRAY_COLS * 40,
            40,
            40,
        )
    };
    card(c, 0, rect(X, y, TRAY_WIDTH, h), |f, k| {
        if icons.is_empty() {
            f.text(
                k,
                rect(0, 8, TRAY_WIDTH, 40),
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
    y += h + 8;
    // Status icons with no room in the bar.
    if !s.hidden.is_empty() {
        let status_rows = (s.hidden.len() as u32).div_ceil(5);
        let status_height = status_rows * 48 + 12;
        card(c, 1, rect(X, y, TRAY_WIDTH, status_height), |_, _| Ok(()))?;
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
            assert_eq!(hit.r.y, TOP + 8 + (i as u32 / 6) * 40);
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
    let rows = crate::state::energy_rows(&list);
    assert_eq!(rows.len(), 5);
    assert_eq!(rows[0], ("Claude".into(), "60 %".into()));
    assert_eq!(rows[1], ("a".into(), "20 %".into()));
    let mut friendly = list;
    friendly[0].display = Some("Friendly app".into());
    assert_eq!(crate::state::energy_rows(&friendly)[1].0, "Friendly app");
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
    let look = |s: &State| -> Result<(u32, usize)> {
        let f = render(&ui, s, Theme::new(false, Default::default()), 4000)?;
        Ok((f.tree.size().1, f.boxes.len()))
    };
    let idle = look(&s)?;
    *s.energy.lock().expect("lock") = Energy::Loading;
    let loading = look(&s)?;
    assert!(loading.0 > idle.0 && loading.1 > idle.1, "Loading row");
    *s.energy.lock().expect("lock") = Energy::Ready(vec![
        ("a".into(), "50 %".into()),
        ("b".into(), "30 %".into()),
    ]);
    let ready = look(&s)?;
    assert!(ready.0 > loading.0 && ready.1 > loading.1, "two app rows");
    Ok(())
}
