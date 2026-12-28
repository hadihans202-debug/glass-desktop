//! V1's look (Ui: colours, fonts, spacing) on glass-ui nodes: a canvas that places text, shapes and
//! hit targets in card coordinates, and the glass card around them.
use super::Act;
use glass_ui::{Appear, Material, Node, Paint, Role, Tone, Ui};

pub type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

/// The card itself; stable across views so a page change resizes it in place.
pub const SHELL: usize = 1;
/// Its shadow.
const SHADE: usize = 2;
/// Shadow room around the card.
pub const OUTER: u32 = 12;
/// The whole window's tree (open and close animate it).
pub const ROOT: usize = SHELL + 100_000;
/// Everything drawn on the card, at the window's origin so a page change never moves it; its
/// clip follows the card's animated shape (`clip_to_plate`).
pub const BODY: usize = ROOT + 1;

/// V1 fonts, converted from points to DIP.
#[derive(Clone, Copy, Debug)]
pub struct Font(pub f32, pub i32);
pub const OVERLINE: Font = Font(10., 600);
pub const TITLE: Font = Font(18.67, 600);
pub const ROW_TITLE: Font = Font(14., 600);
pub const ROW_DESC: Font = Font(11.33, 400);
pub const TAG: Font = Font(9.33, 600);
pub const FOOTER: Font = Font(11.33, 400);
pub const KEY: Font = Font(10.67, 600);
pub const MENU: Font = Font(12.67, 400);
pub const MENU_BOLD: Font = Font(12.67, 600);
pub const METRIC: Font = Font(25.33, 600);
pub const TILE_SUB: Font = Font(10.67, 400);
pub const ICON: f32 = 17.33;
pub const SMALL_ICON: f32 = 13.33;
pub const TILE_ICON: f32 = 14.67;

pub const AMBER: u32 = 0xffffb020;
pub const GREEN: u32 = 0xff22d47b;

/// V1 was dark only; light follows control-center's light glass.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Theme {
    pub material: Option<Material>,
    pub light: bool,
    pub bg: u32,
    pub rim: u32,
    pub text: u32,
    pub muted: u32,
    pub card: u32,
    pub card_hover: u32,
    pub card_on: u32,
    pub line: u32,
    /// The "on" disc and its glyph (V1 On / Ink).
    pub on: u32,
    pub on_ink: u32,
    pub pill: u32,
    /// A switch that is on (system blue, as macOS), and the grey track of one that is off.
    pub accent: u32,
    pub switch_off: u32,
    /// The selected segment of a segmented control.
    pub segment: u32,
}

thread_local! {
    static MENU_MATERIAL: std::cell::Cell<Option<Material>> = const { std::cell::Cell::new(None) };
}
// WIC decoding a large wallpaper on every tray click would stall opening.
// Only refresh the sampled tint if Windows changed the wallpaper.
fn wallpaper_wash() -> Option<u32> {
    thread_local! {
        static LAST: std::cell::Cell<Option<(std::time::SystemTime,u32)>> = const {std::cell::Cell::new(None)};
    }
    let stamp = std::path::PathBuf::from(std::env::var_os("APPDATA")?)
        .join(r"Microsoft\Windows\Themes\TranscodedWallpaper")
        .symlink_metadata()
        .ok()?
        .modified()
        .ok()?;
    if let Some((prev, tone)) = LAST.get()
        && prev == stamp
    {
        return Some(tone);
    }
    let tone = glass_sys::preview::wallpaper_tone()?;
    LAST.set(Some((stamp, tone)));
    Some(tone)
}

pub(super) fn load_glass() {
    let text = glass_sys::settings_text();
    glass_sys::tint::load_levels(&text);
    // The panel is a big one: it keeps the still picture taken as it opens.
    glass_ui::glass_surface(Some(glass_ui::GlassSurface::PANEL));
    let value = |key: &str| {
        text.lines()
            .filter_map(|l| l.split_once('='))
            .find(|(k, _)| k.trim() == key)
            .map(|(_, v)| v.trim())
            .unwrap_or("")
    };
    let wash = match value("glass_colour") {
        "wallpaper" => wallpaper_wash().unwrap_or(0),
        "permenu" => glass_core::glass_color("graphite"),
        name => glass_core::glass_color(name),
    };
    MENU_MATERIAL.set(Some(Material {
        wash,
        active: true,
        squircle: matches!(value("iphone_style"), "true" | "1" | "on"),
        frosted: value("glass_material") == "frosted",
    }));
}

/// While held, what this thread mounts is live glass: the corner pop-ups share the panel's
/// thread, the tray menu, note and palette have their own.
// shortcut: a DPI change while a pop-up shows mounts it again as the panel's kind, when glass-ui
// remembers a host's surface.
pub(super) struct LiveGlass(Option<glass_ui::GlassSurface>);
impl LiveGlass {
    pub(super) fn on() -> Self {
        Self(glass_ui::glass_surface(Some(glass_ui::GlassSurface::Menus)))
    }
}
impl Drop for LiveGlass {
    fn drop(&mut self) {
        glass_ui::glass_surface(self.0);
    }
}

impl Theme {
    pub(super) fn configured(light: bool, enabled: bool) -> Self {
        // The switch itself, not the copy read at opening: it can change while the panel is open.
        let glass = enabled && !glass_sys::tint::solid();
        Self::dressed(light, MENU_MATERIAL.get().filter(|_| glass))
    }
    /// The same look in the tone of what lies behind its window (glass-ui decides it).
    pub(super) fn toned(self, tone: Tone) -> Self {
        Self::dressed(tone == Tone::Light, self.material)
    }
    fn dressed(light: bool, material: Option<Material>) -> Self {
        let mut t = Self::new(light);
        t.material = material;
        if let Some(mat) = t.material {
            if mat.wash & 0xffffff != 0 {
                t.bg = mix(t.bg, mat.wash, 0.12);
            }
            t.bg = thin(t.bg);
            t.card = thin(t.card);
            // A hover keeps enough to show on a clear card.
            t.card_hover = alpha(
                t.card_hover,
                (thin(t.card_hover) >> 24).max((t.card_hover >> 24).min(0x40)) as u8,
            );
            t.muted = if light { 0xff2b303b } else { 0xffe4e5ee };
        } else {
            t.bg |= 0xff00_0000;
        }
        t
    }

    pub fn new(light: bool) -> Self {
        if light {
            Self {
                light,
                material: Some(Material::default()),
                bg: 0xf2f3f4f9,
                rim: 0x250e1a32,
                text: 0xff1c1d23,
                muted: 0xff535864,
                card: 0xb4ffffff,
                card_hover: 0xf2ffffff,
                card_on: 0x1c0e1a32,
                line: 0x220e1a32,
                on: 0xff1c1d23,
                on_ink: 0xffffffff,
                pill: 0x8cffffff,
                accent: 0xff0a72e8,
                switch_off: 0x330e1a32,
                segment: 0xffffffff,
            }
        } else {
            Self {
                light,
                material: Some(Material::default()),
                bg: 0xf41e2029,
                rim: 0x24ffffff,
                text: 0xfff4f4f8,
                muted: 0xffd0d0da,
                card: 0x16ffffff,
                card_hover: 0x26ffffff,
                card_on: 0x3affffff,
                line: 0x1effffff,
                on: 0xffeeeef3,
                on_ink: 0xff1a1a20,
                pill: 0x2cffffff,
                accent: 0xff0a84ff,
                switch_off: 0x47ffffff,
                segment: 0x5cffffff,
            }
        }
    }
    /// A decorative accent, or the ink with "Colourful icons" off. Amber and red warnings
    /// (status marks, the card kinds) keep theirs.
    pub fn hue(&self, accent: u32) -> u32 {
        if matches!(accent, AMBER | 0xffff_ae9f | 0xffff_d391) {
            accent
        } else {
            glass_sys::tint::hue(accent, self.text)
        }
    }

    /// An accent used as text or a thin mark: V1's pastel accents are too pale on light glass.
    pub fn ink(&self, accent: u32) -> u32 {
        let accent = self.hue(accent);
        if self.light && accent != self.text {
            // Darker on glass, where a dark window can show through.
            let deep = if self.material.is_some() { 0.62 } else { 0.42 };
            self.legible(mix(accent, 0xff000000, deep))
        } else {
            self.legible(accent)
        }
    }
    /// A colour moved toward the ink until it reads as words do on the plate and its cards,
    /// over any window.
    fn legible(&self, argb: u32) -> u32 {
        if self.material.is_none() {
            return argb;
        }
        (0..10)
            .map(|part| mix(argb, self.text, part as f32 / 10.))
            .find(|&c| self.contrast(c, &[0, self.card]) >= 4.5)
            .unwrap_or(self.text)
    }
    /// The least contrast of `ink` on these fills of the plate, over a black and a white
    /// window, beside the halo glass-ui bakes round words on glass.
    fn contrast(&self, ink: u32, fills: &[u32]) -> f64 {
        use glass_ui::over;
        let light = |c| glass_core::luminance(c) + 0.05;
        let plate = self.bg & 0xff_ffff | u32::from(glass_ui::plate_alpha(glass(), false)) << 24;
        let halo = u32::from(glass_ui::halo_shade()) << 24 | if self.light { 0xff_ffff } else { 0 };
        let mut least = f64::MAX;
        for window in [0xff00_0000, 0xffff_ffff] {
            for fill in fills {
                let back = light(over(halo, over(*fill, over(plate, window))));
                least = least.min(light(ink).max(back) / light(ink).min(back));
            }
        }
        least
    }
}

/// The tone for a window about to open with this frame at `origin` (physical, still hidden),
/// from one look at the screen there; its rim picture is then cut from the same look.
pub(super) fn tone_behind(t: Theme, f: &Frame, s: f32, origin: [i32; 2]) -> Tone {
    // Tests never look at the screen; a solid plate goes with Windows.
    if cfg!(test) || t.material.is_none() {
        return Tone::windows();
    }
    let [x, y, w, h] = f.card.map(|v| (v as f32 * s).round() as i32);
    glass_ui::tone_at([origin[0] + x, origin[1] + y, w, h], s)
}
/// The tone after Windows' look or the glass changed: from the window's own rim picture, from
/// Windows on a solid plate, else as it was.
pub(super) fn still_tone(seen: Option<Tone>, solid: bool, was: Tone) -> Tone {
    seen.or(solid.then(Tone::windows)).unwrap_or(was)
}
/// The glass value, 0 to 100.
fn glass() -> u8 {
    (glass_ui::optical_mix() * 100.).round() as u8
}

/// A fill on the panel's glass: as designed when frosted, thinner toward 100.
pub(super) fn thin(argb: u32) -> u32 {
    glass_ui::inner(argb, glass())
}

/// One DIP of relief inside the icon box. Keep the face in the original ink
/// and leave tiny disclosure marks sharp. DirectWrite caches both faces.
pub(super) fn relief(ui: &Ui, g: char, size: f32, ink: u32) -> Result<Node> {
    let face = ui.symbol(g, size, ink)?;
    let (w, h) = face.size();
    if size < 11. || ink >> 24 < 128 || h >= 32 {
        return Ok(face);
    }
    let bevel = if glass_core::luminance(ink) < 0.24 {
        0x76ffffff
    } else {
        0x5c070a16
    };
    let under = ui.symbol(g, size, bevel)?;
    Ok(Node::leaf(w, h + 1, Paint::Empty)?.with_children(vec![(0, 1, under), (0, 0, face)])?)
}

/// Tests: this thread's saved look is plain glass.
#[cfg(test)]
pub(super) fn plain_glass() {
    MENU_MATERIAL.set(Some(Material::default()));
}
/// `f` with the saved look a plain glass and the slider at `g`.
#[cfg(test)]
fn at_glass<T>(g: u8, f: impl FnOnce() -> T) -> T {
    let old = MENU_MATERIAL.replace(Some(Material::default()));
    glass_sys::tint::force_liquid(Some(g));
    let out = f();
    glass_sys::tint::force_liquid(None);
    MENU_MATERIAL.set(old);
    out
}
#[test]
fn disabled_glass_stays_solid() {
    use glass_sys::tint;
    for light in [true, false] {
        let raw = Theme::new(light);
        let (off, reduced) = at_glass(100, || {
            let off = Theme::configured(light, false);
            // "Reduce transparency" switched on while the panel is open.
            tint::force_switches(Some(tint::SOLID));
            let reduced = Theme::configured(light, true);
            tint::force_switches(None);
            (off, reduced)
        });
        for solid in [off, reduced] {
            assert!(solid.material.is_none());
            assert_eq!(solid.bg, raw.bg | 0xff00_0000);
            assert_eq!((solid.card, solid.card_hover), (raw.card, raw.card_hover));
        }
    }
}
#[test]
fn cards_thin_with_the_one_glass_value() {
    for light in [true, false] {
        let raw = Theme::new(light);
        let at = |g| at_glass(g, || Theme::configured(light, true));
        for g in [0, 50, 100] {
            let t = at(g);
            assert!(t.material.is_some());
            // The plate keeps its colour (the engine sets its strength); what is drawn on it
            // in that colour thins like the cards.
            assert_eq!(t.bg, glass_ui::inner(raw.bg, g), "{light} {g}");
            assert_eq!(t.card, glass_ui::inner(raw.card, g), "{light} {g}");
            assert!(t.card_hover >> 24 > t.card >> 24, "a hover still shows");
            // The shade behind the plan's words thins too.
            let shade = at_glass(g, || super::art::falloff(98, 40, t)).expect("shade");
            let Paint::Image { bgra, .. } = shade.paint() else {
                panic!("shade")
            };
            let peak = bgra.iter().skip(3).step_by(4).max().copied();
            let want = glass_ui::inner(if light { 106 } else { 173 } << 24, g) >> 24;
            assert!(
                peak.is_some_and(|p| u32::from(p).abs_diff(want) <= 4),
                "{light} {g} {peak:?}"
            );
        }
        let (frosted, clear) = (at(0), at(100));
        assert_eq!(frosted.card, raw.card, "as designed when frosted");
        let most = |raw| glass_ui::inner(raw, 100) >> 24;
        assert!(most(raw.card) <= raw.card >> 24 && most(raw.bg) < raw.bg >> 24);
        assert!(
            clear.card_hover >> 24 <= most(raw.card_hover).max(64),
            "no white sheet under a hover"
        );
        assert_eq!(
            clear.segment, raw.segment,
            "a selected segment keeps its fill"
        );
    }
}
/// The halo the next test counts on is really drawn: the rows' words sit beside the plate.
#[test]
fn the_rows_words_carry_their_halo() -> Result<()> {
    let ui = Ui::new_proof()?;
    let f = at_glass(100, || {
        let mut c = Canvas::new(&ui, Theme::new(false), None, 0);
        c.text(16, 18, 160, "Balanced", ROW_TITLE, 0xffffffff)?;
        c.finish(200, 100, 15., 154)
    })?;
    let body = f.tree.children().last().ok_or("rows")?;
    let word = body.children()[0].key().ok_or("a keyed label")?;
    let host = ui.host(glass_ui::Kind::Popup, &f.tree, 200, false)?;
    let layer = host.layer(word)?;
    assert!(layer.Children()?.First()?.Current()?.Size()?.X > layer.Size()?.X);
    Ok(())
}
/// Words on the plate and its cards, over a black and a white window, at every glass value.
#[test]
fn words_read_on_clear_glass() {
    let mut bad = vec![];
    for light in [true, false] {
        for g in [0, 25, 50, 75, 100] {
            at_glass(g, || {
                let t = Theme::configured(light, true);
                let mut check = |what: &str, ink: u32, fills: &[u32]| {
                    let got = t.contrast(ink, fills);
                    if got < 4.5 {
                        bad.push(format!("{light} {g} {what} {ink:x} {got:.2}"));
                    }
                };
                // The plan card's tint, for every plan's colour.
                let modes = ["Silent", "Balanced", "Turbo", "Work", "Max Battery"]
                    .map(|n| super::mode_look(n).0);
                let mut fills = vec![0, t.card, t.card_hover, t.card_on];
                fills.extend(modes.map(|c| alpha(c, if light { 0x2a } else { 0x3c })));
                check("ink", t.text, &fills);
                check("muted", t.muted, &fills);
                // Status words and marks, and the small tiles' icons.
                for c in [AMBER, GREEN, 0xffff_ae9f, 0xffff_d391, 0xff65_dfba] {
                    check("status", t.ink(c), &[0, t.card]);
                }
                for c in [
                    0xffff_ad67,
                    0xff64_e5be,
                    0xff82_baff,
                    0xffff_ce64,
                    0xffc7_a7ff,
                ] {
                    check("icon", t.ink(c), &[0, t.card]);
                }
                modes.iter().for_each(|c| check("mode", t.ink(*c), &[0]));
            });
        }
    }
    assert!(bad.is_empty(), "{}", bad.join("\n"));
}
/// What is behind a window picks dark or light, before its first frame; nothing here reads
/// Windows' look or the wallpaper to choose.
#[test]
fn every_window_wears_the_shared_tone() {
    let dark = at_glass(100, || Theme::configured(false, true));
    let light = dark.toned(Tone::Light);
    assert!(light.light && light.material == dark.material);
    assert_eq!(light, at_glass(100, || Theme::configured(true, true)));
    assert_eq!(light.toned(Tone::Dark), dark);
    // While it is open it keeps the tone it has.
    assert_eq!(still_tone(None, false, Tone::Light), Tone::Light);
    assert_eq!(still_tone(Some(Tone::Dark), false, Tone::Light), Tone::Dark);
    assert_eq!(still_tone(None, true, Tone::Light), Tone::windows());
    for (name, source, shown) in [
        ("open_panel", include_str!("app.rs"), "show_menu()"),
        ("show_card", include_str!("app.rs"), "show_inactive()"),
        ("run", include_str!("note.rs"), "show_menu()"),
        ("run", include_str!("palette.rs"), "show_menu()"),
        ("run", include_str!("tray_menu.rs"), "show_menu()"),
    ] {
        let body = &source[source.find(&format!("fn {name}(")).expect(name)..];
        let asked = body.find("tone_behind(").expect(name);
        let shows = body[asked..].find(shown).expect(name);
        assert!(!body[asked..asked + shows].contains("wait"), "{name}");
        assert!(!source.contains(concat!("AppsUse", "LightTheme")));
    }
}
/// The panel is a big panel (one still picture); what pops up beside it, and every small
/// window of its own thread, is live glass, named before the window is made.
#[test]
fn every_window_names_its_glass() {
    let app = include_str!("app.rs");
    let look = include_str!("look.rs");
    assert!(look.contains(concat!("GlassSurface::", "PANEL")));
    for f in ["fn raise_card(", "fn redraw_popup("] {
        let body = &app[app.find(f).expect(f)..];
        let named = body.find("look::LiveGlass::on()").expect(f);
        let drawn = body.find("card::render(").expect(f);
        assert!(named < drawn, "{f}");
    }
    for (name, source) in [
        ("note", include_str!("note.rs")),
        ("palette", include_str!("palette.rs")),
        ("tray menu", include_str!("tray_menu.rs")),
    ] {
        let run = &source[source.find("fn run(").expect(name)..];
        let named = run.find("LiveGlass::on()").expect(name);
        assert!(named < run.find("ui.host(").expect(name), "{name}");
        // The app hands them its look: the colour, the solid switch and the glass value.
        assert!(!run[..run.find("ui.host(").expect(name)].contains("Theme::new("));
    }
    let live = &app[..app.find("pub(super) mod tests").expect("tests")];
    assert!(
        !live.contains("Theme::new("),
        "the app's own look everywhere"
    );
}
#[test]
fn one_soft_shadow_under_the_card() -> Result<()> {
    let ui = Ui::new_proof()?;
    let f = Canvas::new(&ui, Theme::new(false), None, 0).finish(200, 100, 15., 154)?;
    let parts = f.tree.children();
    assert_eq!(parts.len(), 3, "shadow, plate, rows: no stacked rings");
    assert!(matches!(parts[0].paint(), Paint::Shadow { .. }));
    let reach = glass_ui::SHADOW_REACH;
    assert_eq!(parts[0].size(), (200 + 2 * reach, 100 + 2 * reach));
    let at = (OUTER - reach, OUTER + 30 - reach + glass_ui::SHADOW_DROP);
    assert_eq!(parts[0].origin(), at);
    Ok(())
}

pub fn alpha(c: u32, a: u8) -> u32 {
    c & 0xffffff | u32::from(a) << 24
}
/// Straight blend of two colours (alpha too).
pub fn mix(a: u32, b: u32, t: f32) -> u32 {
    let ch = |s: u32| {
        let (x, y) = (((a >> s) & 255) as f32, ((b >> s) & 255) as f32);
        ((x + (y - x) * t).round() as u32) << s
    };
    ch(24) | ch(16) | ch(8) | ch(0)
}

#[derive(Clone, Debug)]
pub struct Hit {
    pub id: usize,
    /// In tree coordinates.
    pub r: [u32; 4],
    pub act: Act,
}

/// Page change (owner Settings pick): the old page leaves in 100 ms sliding 8 px left, the new
/// one comes in from 16 px right in 220 ms, rows 30 ms apart. Both go as one wave from the top
/// down (`app::wave_top`): an old row waits (`lag`) until the new one in its place is due.
pub const PAGE_OUT: Appear = Appear {
    ms: 100.,
    offset: [-8., 0.],
    ..Appear::EXIT
};
pub const PAGE_IN: Appear = Appear {
    ms: 220.,
    offset: [16., 0.],
    scale: 1.,
    ..Appear::ENTER
};
/// How long the wave takes down to `y` (DIP under its top, `app::wave_top`): 30 ms per 48 DIP at
/// the top, closer together further down, 240 ms in all. No steps, so no row overtakes one above
/// it, and no flat end, where the whole lower half would go blank at once.
pub fn lag(y: i32) -> f32 {
    let left = 1. - y.clamp(0, 800) as f32 / 800.;
    240. * (1. - left * left)
}
/// Under a card that grows the old page goes this much faster than the wave: the new one stands
/// round it, and old rows were still read under new ones.
pub const GROW: f32 = 0.25;
/// How long an old row at `y` on its card waits; the next card's top lies `down` under its own. A
/// card that grows adds room above it: nothing goes there first, so its top row goes at once.
fn leaves_after(y: u32, down: i32) -> f32 {
    lag(y as i32 - down.max(0)) * if down < 0 { GROW } else { 1. }
}
/// When the plate's top edge, springing up by `room`, has passed the place `y` under the new top.
fn edge_due(y: i32, room: i32, motion: glass_ui::Motion) -> f32 {
    let left = y.max(0) as f32 / room.max(1) as f32;
    let mut x = 0f32;
    // What a spring without overshoot has left of its way.
    while (1. + x) * (-x).exp() > left && x < 6. {
        x += 0.05;
    }
    x * motion.preset.params().0 * 1000. / std::f32::consts::TAU
}
/// How long a new row waits on a card whose top goes up by `room`; the old page was `old` tall.
/// The row's top lies `y` under the new top, its foot `foot` under the old one. The edge is past
/// it first (it cut the plan card), and the old rows are gone before the new are read.
pub fn grown_due(y: i32, foot: i32, room: i32, old: i32, motion: glass_ui::Motion) -> f32 {
    let clear = CROSS + GROW * lag(foot.max(old.min(room)));
    edge_due(y, room, motion).max(clear).min(CROSS + 240.)
}
/// A new part of a strip that widens by `room` waits until the strip's end is past it; it ends
/// `short` of that.
pub fn strip_due(short: u32, room: u32, motion: glass_ui::Motion) -> f32 {
    edge_due(short as i32, room as i32, motion)
}
#[test]
fn a_growing_card_is_ahead_of_its_rows() {
    let motion = glass_ui::Motion::resolve(
        glass_ui::Preset::Default,
        "menus",
        |_| None,
        true,
        false,
        false,
    );
    let due = |y, foot| grown_due(y, foot, 400, 240, motion);
    // Its plan card (56 under the top) waited 60 ms: the edge was still 250 DIP below it.
    let t = due(56, -200) / 1000. * std::f32::consts::TAU / 0.35;
    assert!(400. * (1. + t) * (-t).exp() <= 57., "the edge has passed");
    assert!(due(14, -350) > due(56, -200) && due(56, -200) > due(300, 0));
    // The lowest old row has all but gone, wherever the new one stands.
    let gone = leaves_after(240, -400) + 0.75 * PAGE_OUT.ms;
    assert!(due(390, 20) >= gone && due(300, 0) >= gone);
    assert!(due(0, -400) + PAGE_IN.ms <= PAGE_DONE);
}
#[test]
fn the_old_page_leaves_at_once_when_the_card_grows() {
    assert_eq!(leaves_after(0, -400), 0.);
    assert_eq!(leaves_after(100, -400), GROW * lag(100));
    assert_eq!(
        leaves_after(300, 200),
        lag(100),
        "a shorter card: from its own top"
    );
}
/// A new row starts this long after the old one in its place began to leave: that one is all but
/// gone, so the two are never read on top of each other.
pub const CROSS: f32 = 80.;
/// From a page turn's start until its last old row is gone, and its last new row stands.
pub const PAGE_GONE: f32 = 240. + PAGE_OUT.ms;
pub const PAGE_DONE: f32 = 240. + CROSS + PAGE_IN.ms;
/// Rows that move apart are clear of what comes between them after this long: the card's spring
/// (350 ms) has under an eighth of its way left.
pub const ROOM: f32 = 200.;
/// A row on its way out in its page's band, and how long it waits (ms).
pub type Leaving = (windows::UI::Composition::ContainerVisual, f32);
/// Run after the tree changed. The engine lands the press and slide of a layer that is gone from
/// the tree, and that ends its fade too: a row clicked or moved before stood at full strength
/// until its whole band went. Such a row's fade starts again here, in the same frame.
pub fn keep_leaving(rows: &[Leaving], motion: glass_ui::Motion) -> Result<()> {
    use windows_core::h;
    let ms = |ms: f32| windows::Foundation::TimeSpan {
        Duration: (10_000. * ms / motion.speed.clamp(0.5, 2.)) as i64,
    };
    for (layer, delay) in rows {
        if layer.TryGetAnimationController(h!("Opacity")).is_ok() {
            continue;
        }
        let c = layer.Compositor()?;
        let [x1, y1, x2, y2] = PAGE_OUT.curve.bezier().unwrap_or([0., 0., 1., 1.]);
        // (Any Vector2 will do: this crate does not name the type.)
        let [mut from, mut to] = [layer.Size()?; 2];
        (from.X, from.Y, to.X, to.Y) = (x1, y1, x2, y2);
        let ease = c.CreateCubicBezierEasingFunction(from, to)?;
        let fade = c.CreateScalarKeyFrameAnimation()?;
        fade.InsertKeyFrame(0., 1.)?;
        fade.InsertKeyFrame(delay / (delay + PAGE_OUT.ms), 1.)?;
        fade.InsertKeyFrameWithEasingFunction(1., 0., &ease)?;
        fade.SetDuration(ms(delay + PAGE_OUT.ms))?;
        layer.StartAnimation(h!("Opacity"), &fade)?;
    }
    Ok(())
}
/// Run after the tree changed: rows that went before their page did (`app::turn_out`) stay out of
/// sight. The engine's own exit showed a row clicked before at full strength again.
pub fn keep_gone(rows: &[windows::UI::Composition::ContainerVisual]) -> Result<()> {
    for layer in rows {
        layer.StopAnimation(windows_core::h!("Opacity"))?;
        layer.SetOpacity(0.)?;
    }
    Ok(())
}
/// The band of a scrolling page stays until the last of its rows has left on its own
/// (`app::band_out`).
const BAND_OUT: Appear = Appear {
    ms: 20.,
    delay: PAGE_GONE - 20.,
    offset: [0., 0.],
    ..PAGE_OUT
};
/// A row at `y` (as for `lag`) that came with a render `since` ms after the page turned; `first`
/// is the top one that came with it. None: it comes in at once, the engine's way.
pub fn row_due(y: i32, first: i32, since: f32) -> Option<Appear> {
    let step = lag(y) - lag(first);
    if since < PAGE_DONE {
        let delay = (CROSS + lag(y) - since).max(step);
        Some(Appear { delay, ..PAGE_IN })
    } else {
        // Data that comes later: from its own top row down.
        (step > 0.).then_some(Appear {
            delay: step,
            ..Appear::ENTER
        })
    }
}
#[test]
fn a_late_row_never_overtakes_the_ones_above_it() {
    let at = |y, first, since| row_due(y, first, since).map_or(0., |a| a.delay);
    // The Fans page: its first row came with the page, the rest 90 ms later.
    let first_row = at(150, 0, 0.);
    for y in [214, 278, 342] {
        assert!(90. + at(y, 214, 90.) > first_row, "{y}");
    }
    assert!(row_due(214, 214, 2000.).is_none(), "nothing to wait for");
    assert!(at(278, 214, 2000.) > 0.);
    // Old and new cross at every height: never both gone, never both readable.
    for y in [0, 100, 300, 900] {
        let old = lag(y);
        let new = at(y, 0, 0.);
        assert!((old..old + PAGE_OUT.ms).contains(&new), "{y}: {old} {new}");
        for ms in 0..400 {
            let ms = ms as f32;
            let leaving = 1. - PAGE_OUT.curve.at((ms - old) / PAGE_OUT.ms);
            let coming = PAGE_IN.curve.at((ms - new) / PAGE_IN.ms);
            let both = leaving.min(coming);
            assert!(both < 0.15, "{y} at {ms} ms: {leaving} over {coming}");
        }
    }
}

/// First open: rows rise 10 px and fade in on the `out` curve, 30 ms apart by 48 DIP band (at
/// most 8 steps), under the panel's own 280 ms rise.
pub fn row_in(y: u32) -> Appear {
    Appear {
        ms: 240.,
        delay: (y / 48).min(8) as f32 * 30.,
        offset: [0., 10.],
        scale: 1.,
        curve: glass_ui::Curve::Out,
    }
}

/// A hover fill: target id, the fill's key, its colours off and under the pointer.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Hover {
    pub id: usize,
    pub key: usize,
    pub off: u32,
    pub on: u32,
}
/// A volume slider's parts, so a drag moves them without a re-render.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Slider {
    pub hit: usize,
    /// A full-width `filled` leaf.
    pub fill: usize,
    /// The knob at the fill's end, and the "42%" label.
    pub knob: Option<usize>,
    pub label: Option<usize>,
    /// The speaker glyph (crossed out while muted).
    pub glyph: Option<usize>,
    /// The track's left edge and width (content coordinates).
    pub x: u32,
    pub w: u32,
    /// The fill never gets shorter than this (the glyph sits on it).
    pub min: u32,
    pub level: u8,
}
impl Slider {
    /// The fill's share of the track at `level`.
    pub fn share(&self, level: u8) -> f32 {
        let fw = (self.w * u32::from(level.min(100)) / 100).max(self.min);
        fw as f32 / self.w.max(1) as f32
    }
    /// The knob's left edge (track coordinates) at `level`.
    pub fn knob_x(&self, level: u8) -> u32 {
        (self.w * u32::from(level.min(100)) / 100).saturating_sub(7)
    }
}
/// The battery log's graph under the pointer (`battery_graph::touched` draws its parts).
#[derive(Clone, Debug)]
pub struct Touch {
    pub hit: usize,
    /// The plot's left edge (content coordinates) and its size, DIP.
    pub left: u32,
    pub size: [u32; 2],
    /// The plot as it was drawn: what the bead looks at.
    pub plot: (u32, std::sync::Arc<[u8]>),
}
/// The live graph of a page: its picture slides in by the time since the sample before.
#[derive(Clone, Debug)]
pub struct Slide {
    pub key: usize,
    pub newest: std::time::Instant,
    /// DIP the graph moves on in a second, and how wide it is.
    pub per_second: f32,
    pub width: u32,
}
/// Parts the app animates without a full re-render (keys in this frame).
#[derive(Clone, Debug, Default)]
pub struct Marks {
    pub art: Option<(crate::core::Plan, u32, bool)>,
    /// The fans' discs and the battery cell (`pictures::apply` moves them).
    pub fans: Vec<super::pictures::Fan>,
    pub cell: Option<super::pictures::Cell>,
    /// The four stat numbers: a count-up repaints only these.
    pub counts: Vec<usize>,
    pub sliders: Vec<Slider>,
    /// The plan blob's cell, and the cell of the plan in force.
    pub blob: Option<usize>,
    pub plan: Option<usize>,
    /// The plan's name and description: they slide when the plan changes.
    pub names: Vec<usize>,
    /// Plan-coloured fills: a plan change tints them over 450 ms.
    pub tints: Vec<(usize, u32)>,
    /// Toggle rows: row id -> knob key (the knob stretches while pressed).
    pub knobs: Vec<(usize, usize)>,
    /// The glass drops: the pill's key, which control it is, the chosen word's key.
    pub drops: Vec<(usize, &'static str, usize)>,
    /// The plan card's lines and time, at rest and per hovered plan (`app::plan_hover`'s texts).
    pub preview: super::panel::Preview,
    /// The ring of a plan with an end, on its empty layer (`app::timed_ring`).
    pub ring: Option<(usize, glass_ui::Ring)>,
    /// The timed row: how far its strip widens, its picks (each with how far its end is from the
    /// strip's), and the icon that goes to its head, with how far.
    pub room: u32,
    pub picks: Vec<(usize, u32)>,
    pub leads: Option<(usize, u32)>,
    /// The battery log's pictures of a run: another run's cross-fade with them at once.
    pub fades: Vec<usize>,
    /// The battery log's bar of apps: a read's light, and the parts that grow in.
    pub reading: Option<usize>,
    pub grows: Vec<usize>,
    /// Bars that glide to a new value (their fill's key, how full).
    pub glides: Vec<(usize, f32)>,
    pub touch: Option<Touch>,
    pub slide: Option<Slide>,
    /// The plan track's icon targets (hovering one says what it would set).
    pub plan_icons: Vec<usize>,
    /// Where it went: "Looking… N of about M", swapped about once a second, and its bar.
    pub space: Option<[usize; 2]>,
    /// The map's line under its blocks, and what it says for each block.
    pub block_line: Option<usize>,
    pub blocks: Vec<(usize, String)>,
    /// Every top-level content node with its top (DIP): rows rise in 30 ms apart on first open.
    pub rows: Vec<(usize, u32)>,
}

impl Marks {
    /// The words for the map's block under the pointer.
    pub fn block(&self, id: Option<usize>) -> Option<&str> {
        let said = self.blocks.iter().find(|b| Some(b.0) == id)?;
        Some(&said.1)
    }
}

#[derive(Clone)]
pub struct Frame {
    pub tree: Node,
    pub hits: Vec<Hit>,
    /// The card in tree coordinates.
    pub card: [u32; 4],
    /// The charging bar's fill, which pulses.
    pub pulse: Option<usize>,
    /// Hover fills; `probed` = targets whose hover changes more than a fill (they re-render).
    pub hovers: Vec<Hover>,
    pub probed: Vec<usize>,
    pub marks: Marks,
    /// A page taller than the screen: the scrolling band's top (tree coordinates) and its
    /// viewport and content keys (`Input::viewport`).
    pub scroll: Option<(u32, usize, usize)>,
    /// The fixed header's height on the card (0: none).
    pub head: u32,
    /// Text that did not fit its room (an ellipsis) and nodes past the page's edges.
    #[cfg(test)]
    pub cut: Vec<String>,
    #[cfg(test)]
    pub outside: Vec<[u32; 4]>,
}
impl Frame {
    pub fn act(&self, id: usize) -> Option<Act> {
        self.hits.iter().find(|h| h.id == id).map(|h| h.act.clone())
    }
    pub fn keys(&self) -> Vec<usize> {
        self.hits.iter().map(|h| h.id).collect()
    }
    pub fn find(&self, act: &Act) -> Option<&Hit> {
        self.hits.iter().find(|h| &h.act == act)
    }
    /// Hit areas for the window: the targets, and the card (so a click on it isn't a click-through).
    pub fn install(&self, host: &glass_ui::Host) -> Result<()> {
        // Targets in a scrolling band are found by Input::viewport (they move).
        let top = self.scroll.map_or(u32::MAX, |s| s.0);
        let mut r: Vec<_> = self
            .hits
            .iter()
            .filter(|h| h.r[1] < top)
            .map(|h| (h.id, h.r))
            .collect();
        r.push((SHELL, self.card));
        host.regions(&r)?;
        Ok(())
    }
    /// The card with the room its shadow takes: all of the window that may take clicks.
    pub fn area(&self) -> [u32; 4] {
        let [x, y, w, h] = self.card;
        [x - OUTER, y - OUTER, w + 2 * OUTER, h + 2 * OUTER]
    }
    /// Only fills change between hovering `a` and `b`: tint them instead of re-rendering.
    pub fn fill_only(&self, a: Option<usize>, b: Option<usize>) -> bool {
        [a, b]
            .into_iter()
            .flatten()
            .all(|id| !self.probed.contains(&id))
    }
}

/// At rest every row is inside the card. Drop the temporary mask so a retained
/// body cannot keep the previous page's clip when the shell is remounted.
pub fn unclip_body(host: &glass_ui::Host) -> Result<()> {
    host.layer(BODY)?
        .SetClip(None::<&windows::UI::Composition::CompositionClip>)?;
    Ok(())
}

/// How far a cut row (`cut_by_header`) may still draw past its sides (px): only its top is cut.
const LOOSE: f32 = 256.;

/// A header that stays slides with the card's top edge over rows that leave or arrive where they
/// are: those show only below it, as if they scrolled under it. On the compositor, no per-frame
/// work. `frame`'s rows that `other` has not are cut; bind the leaving ones before the tree
/// changes, the arriving ones after, and `uncut_rows` once it all landed.
pub fn cut_by_header(
    host: &glass_ui::Host,
    frame: &Frame,
    other: &Frame,
    leaving: bool,
) -> Result<()> {
    use windows_core::h;
    let header = |f: &Frame| -> Vec<usize> {
        let rows = f.marks.rows.iter().filter(|r| r.1 < f.head);
        rows.map(|r| r.0).collect()
    };
    let stays = header(other);
    if frame.card[1] == other.card[1] || !header(frame).iter().any(|k| stays.contains(k)) {
        return Ok(());
    }
    let had = |k| other.marks.rows.iter().any(|r| r.0 == k);
    let below = frame.marks.rows.iter().filter(|r| r.1 >= frame.head);
    let mut rows: Vec<_> = below.map(|r| (r.0, 0)).filter(|r| !had(r.0)).collect();
    if let Some((top, vp, content)) = frame.scroll {
        // The band's rows ride in one layer, placed in the viewport under the header.
        rows.clear();
        if other.scroll.map(|s| s.1) != Some(vp) {
            rows.push((content, top));
        }
    }
    let shell = host.layer(SHELL)?;
    let c = shell.Compositor()?;
    for (k, base) in rows {
        let layer = host.layer(k)?;
        // A row that leaves changes size no more, so the engine's clip on it (a card that was
        // resized once keeps one) gives way to this one.
        // shortcut: an arriving row keeps the engine's; combine the two if one is ever seen over
        // the tabs.
        if !leaving && layer.Clip().is_ok() && !is_cut(layer) {
            continue;
        }
        let mut size = layer.Size()?;
        (size.X, size.Y) = (size.X + 2. * LOOSE, size.Y + 2. * LOOSE);
        let open = c.CreateRectangleGeometry()?;
        open.SetSize(size)?;
        let top = c.CreateExpressionAnimationWithExpression(h!(
            "Vector2(-loose, Max(-loose, s.Offset.Y + head - v.Offset.Y))"
        ))?;
        top.SetScalarParameter(h!("loose"), LOOSE)?;
        top.SetScalarParameter(
            h!("head"),
            (frame.head.min(other.head) as f32 - base as f32) * host.scale(),
        )?;
        top.SetReferenceParameter(h!("s"), shell)?;
        top.SetReferenceParameter(h!("v"), layer)?;
        open.StartAnimation(h!("Offset"), &top)?;
        layer.SetClip(&c.CreateGeometricClipWithGeometry(&open)?)?;
    }
    Ok(())
}
/// A leaving row that rides further down than the row under it: it shows only above that row's
/// top edge. On the compositor, as `cut_by_header`; `uncut_rows` takes it off a row that returns.
pub fn cut_at_row(
    layer: &windows::UI::Composition::ContainerVisual,
    under: &windows::UI::Composition::ContainerVisual,
) -> Result<()> {
    use windows_core::h;
    let c = layer.Compositor()?;
    let size = layer.Size()?;
    let open = c.CreateRectangleGeometry()?;
    let corner = c.CreateExpressionAnimationWithExpression(h!("Vector2(-loose, -loose)"))?;
    corner.SetScalarParameter(h!("loose"), LOOSE)?;
    open.StartAnimation(h!("Offset"), &corner)?;
    let room = c.CreateExpressionAnimationWithExpression(h!(
        "Vector2(wide, Max(0, u.Offset.Y - v.Offset.Y + loose))"
    ))?;
    room.SetScalarParameter(h!("wide"), size.X + 2. * LOOSE)?;
    room.SetScalarParameter(h!("loose"), LOOSE)?;
    room.SetReferenceParameter(h!("u"), under)?;
    room.SetReferenceParameter(h!("v"), layer)?;
    open.StartAnimation(h!("Size"), &room)?;
    layer.SetClip(&c.CreateGeometricClipWithGeometry(&open)?)?;
    Ok(())
}
/// The engine's own clips are rounded shapes and insets; a plain rectangle is one of the two
/// above.
pub(super) fn is_cut(layer: &windows::UI::Composition::ContainerVisual) -> bool {
    use windows::UI::Composition::{CompositionGeometricClip, CompositionRectangleGeometry};
    use windows_core::Interface;
    let clip = (layer.Clip()).and_then(|c| c.cast::<CompositionGeometricClip>());
    let shape = clip.and_then(|c| c.Geometry());
    shape.is_ok_and(|g| g.cast::<CompositionRectangleGeometry>().is_ok())
}
/// The header rests: its page's rows are whole again.
pub fn uncut_rows(host: &glass_ui::Host, frame: &Frame) -> Result<()> {
    let rows = frame.marks.rows.iter().map(|r| r.0);
    for k in rows.chain(frame.scroll.map(|s| s.2)) {
        // (A row drawn inside another target has no layer of its own to cut.)
        if let Ok(layer) = host.layer(k)
            && is_cut(layer)
        {
            layer.SetClip(None::<&windows::UI::Composition::CompositionClip>)?;
        }
    }
    if let Some((_, vp, _)) = frame.scroll {
        open_band(host, vp, 0)?;
    }
    Ok(())
}
/// One segment of the small lid light strip, DIP.
const STRIP_W: u32 = 10;
/// A pick of the timed row.
const PICK_IN: Appear = Appear {
    ms: 240.,
    delay: 0.,
    offset: [-10., 0.],
    scale: 0.92,
    curve: glass_ui::Curve::Enter,
};
/// When each pick of a widening strip comes in: the icons that lay there are gone, the strip's
/// end is past it, and the one before it came first.
pub fn picks_due(frame: &Frame, motion: glass_ui::Motion) -> Vec<(usize, f32)> {
    // The first lies on the leading icon's way: 18 DIP short of its place it is past.
    let way = frame.marks.leads.map_or(0, |l| l.1);
    let (room, mut due) = (frame.marks.room, strip_due(18, way, motion).max(90.) - 30.);
    let picks = frame.marks.picks.iter();
    let timed = picks.map(|&(k, short)| {
        due = strip_due(short, room, motion).max(due + 30.);
        (k, due)
    });
    timed.collect()
}
/// The timed row opened: its picks come in first to last. (The engine let the ones under the
/// leaving icons wait and the X, with nothing under it, come first, outside the strip.) It
/// closed: its icon is out of sight while it goes back across the words that leave.
pub fn picks_in(
    host: &glass_ui::Host,
    old: &Frame,
    next: &Frame,
    motion: glass_ui::Motion,
) -> Result<()> {
    use windows_core::h;
    if motion.instant {
        return Ok(());
    }
    if old.marks.picks.is_empty() {
        for (k, due) in picks_due(next, motion) {
            let delay = due - host.held(k);
            host.seed(k, if motion.fade { 1. } else { PICK_IN.scale }, 0.)?;
            host.transition(k, Appear { delay, ..PICK_IN }, false, motion)?;
        }
    } else if let Some((k, _)) = old.marks.leads
        && next.marks.picks.is_empty()
        && !motion.fade
        && let Ok(layer) = host.layer(k)
    {
        let dip = layer.Compositor()?.CreateScalarKeyFrameAnimation()?;
        for (at, v) in [(0., 1.), (0.2, 0.), (0.5, 0.), (1., 1.)] {
            dip.InsertKeyFrame(at, v)?;
        }
        dip.SetDuration(windows::Foundation::TimeSpan {
            Duration: (10_000. * 280. / motion.speed.clamp(0.5, 2.)) as i64,
        })?;
        layer.StartAnimation(h!("Opacity"), &dip)?;
    }
    Ok(())
}
/// The drops of `next` whose pick is another one than in `old`: (pill, chosen word). Nothing
/// on a page that just opened or only repainted.
fn hopped(old: &Marks, next: &Marks) -> Vec<(usize, usize)> {
    let moved = |&(pill, of, word): &(usize, &str, usize)| {
        let was = old
            .drops
            .iter()
            .any(|d| (d.0, d.1) == (pill, of) && d.2 != word);
        was.then_some((pill, word))
    };
    next.drops.iter().filter_map(moved).collect()
}
/// A new pick: its drop lifts while it slides (snappy) and the word on it grows a little
/// (press). Reduce motion fades; with animations off nothing moves.
pub fn drop_hops(
    host: &glass_ui::Host,
    old: &Frame,
    next: &Frame,
    motion: glass_ui::Motion,
) -> Result<()> {
    let with = |preset| glass_ui::Motion { preset, ..motion };
    for (pill, word) in hopped(&old.marks, &next.marks) {
        host.swell(pill, [1.12, 1.18], with(glass_ui::Preset::Snappy))?;
        host.swell(word, [1.06, 1.06], with(glass_ui::Preset::Press))?;
    }
    Ok(())
}
#[test]
fn a_drop_hops_only_when_its_pick_changes() {
    let at = |word| Marks {
        drops: vec![(7, "tabs", word)],
        ..Marks::default()
    };
    assert_eq!(hopped(&at(9), &at(11)), [(7, 11)]);
    assert!(hopped(&at(9), &at(9)).is_empty(), "a repaint");
    assert!(hopped(&Marks::default(), &at(9)).is_empty(), "just opened");
    let other = Marks {
        drops: vec![(7, "kb_1", 11)],
        ..Marks::default()
    };
    assert!(hopped(&at(9), &other).is_empty(), "another control");
}
/// The band of a card that gets shorter by `by` (DIP) takes its new height at once, while its
/// rows still slide there: until they stand it shows that much more at its foot.
pub fn open_band(host: &glass_ui::Host, vp: usize, by: u32) -> Result<()> {
    use windows::UI::Composition::InsetClip;
    use windows_core::Interface;
    let band = host.layer(vp)?;
    // The soft edges' inset (`Fade`) stays: their strips draw those rows.
    let soft = (band.Clip())
        .and_then(|c| c.cast::<InsetClip>())
        .and_then(|c| c.TopInset())
        .unwrap_or(0.);
    let clip = band.Compositor()?.CreateInsetClip()?;
    clip.SetTopInset(soft)?;
    clip.SetBottomInset(soft - by as f32 * host.scale())?;
    Ok(band.SetClip(&clip)?)
}

/// Binds the card's content to the card's animated shape (the engine clips SHELL to a geometry
/// that springs on a resize, but sizes its frosted backdrop to the end state at once, and our
/// rows are not inside it). On the compositor, no per-frame work:
/// - the plate's and the shadow's height is what is left between their moving top edge and the
///   bottom that never moves. A plate the engine mounts afresh in mid-change (continuous
///   corners, on every new size) has no height to spring from: it took the new one at once,
///   and the panel's bottom jumped up and slid back down;
/// - SHELL's size follows that geometry, so the backdrop shrinks with the plate (it used to
///   jump to the new size and ride the moving top edge, leaving the tint alone below it);
/// - BODY is clipped to the same rounded shape at SHELL's moving offset, so old rows leaving
///   and new rows arriving never draw outside the plate.
///
/// Bind during a resize and remove the body mask when all batches complete.
/// shortcut: raw composition on engine layers until glass-ui offers it (motion-b-handoffs H-D2-1, H-D2-2).
pub fn clip_to_plate(host: &glass_ui::Host, tree: &Node) -> Result<()> {
    use windows::UI::Composition::{CompositionGeometricClip, CompositionRoundedRectangleGeometry};
    use windows_core::{Interface, h};
    for n in tree.children() {
        let Some(id @ (SHELL | SHADE)) = n.key() else {
            continue;
        };
        let layer = host.layer(id)?;
        let Ok(clip) = layer
            .Clip()
            .and_then(|c| c.cast::<CompositionGeometricClip>())
        else {
            continue;
        };
        let bottom = ((n.origin().1 + n.size().1) as f32 * host.scale()).round();
        let height = layer
            .Compositor()?
            .CreateExpressionAnimationWithExpression(h!("Max(1, bottom - v.Offset.Y)"))?;
        height.SetScalarParameter(h!("bottom"), bottom)?;
        height.SetReferenceParameter(h!("v"), layer)?;
        clip.Geometry()?.StartAnimation(h!("Size.Y"), &height)?;
    }
    let shell = host.layer(SHELL)?;
    // A plate with a continuous outline has no geometric clip: leave it as it is. Rows that ride
    // out with the ones above them (`app::rows_out`) still end at its bottom, which never moves.
    let Ok(clip) = shell
        .Clip()
        .and_then(|c| c.cast::<CompositionGeometricClip>())
    else {
        let floor = (tree.rect_of(SHELL)).map_or(0, |r| tree.size().1 - r[1] - r[3]);
        let mask = shell.Compositor()?.CreateInsetClip()?;
        mask.SetBottomInset(floor as f32 * host.scale())?;
        return Ok(host.layer(BODY)?.SetClip(&mask)?);
    };
    let plate: CompositionRoundedRectangleGeometry = clip.Geometry()?.cast()?;
    let c = shell.Compositor()?;
    let size = c.CreateExpressionAnimationWithExpression(h!("g.Size"))?;
    size.SetReferenceParameter(h!("g"), &plate)?;
    shell.StartAnimation(h!("Size"), &size)?;
    let body = host.layer(BODY)?;
    let mask = match body
        .Clip()
        .and_then(|c| c.cast::<CompositionGeometricClip>())
    {
        Ok(m) => m,
        Err(_) => {
            let m = c.CreateGeometricClipWithGeometry(&c.CreateRoundedRectangleGeometry()?)?;
            body.SetClip(&m)?;
            m
        }
    };
    let shape: CompositionRoundedRectangleGeometry = mask.Geometry()?.cast()?;
    shape.SetCornerRadius(plate.CornerRadius()?)?;
    let at = c.CreateExpressionAnimationWithExpression(h!("s.Offset.XY"))?;
    at.SetReferenceParameter(h!("s"), shell)?;
    shape.StartAnimation(h!("Offset"), &at)?;
    shape.StartAnimation(h!("Size"), &size)?;
    Ok(())
}

pub struct Canvas<'a> {
    pub ui: &'a Ui,
    pub t: Theme,
    pub hover: Option<usize>,
    nodes: Vec<(u32, u32, usize, Node)>,
    hits: Vec<Hit>,
    next: usize,
    pub pulse: Option<usize>,
    /// This page is about to turn out: how far under its top the next one's top lies (DIP).
    pub page_out: Option<i32>,
    probed: std::cell::RefCell<Vec<usize>>,
    hovers: Vec<Hover>,
    pub marks: Marks,
    /// The fixed header's height: below it a page taller than `limit` scrolls (0 = never).
    pub head: u32,
    /// What is under the header is a scrolling band even while it all fits: a page whose rows come
    /// and go keeps them in one parent (one that began or stopped to scroll flew them in askew).
    pub band: bool,
    /// The tallest the card may be (the work area less its margins).
    pub limit: u32,
    base: usize,
    #[cfg(test)]
    cut: std::cell::RefCell<Vec<String>>,
}
impl<'a> Canvas<'a> {
    /// `base` keeps each view's keys apart, so a page change fades content instead of morphing it.
    pub fn new(ui: &'a Ui, t: Theme, hover: Option<usize>, base: usize) -> Self {
        Self {
            ui,
            t,
            hover,
            nodes: Vec::new(),
            hits: Vec::new(),
            // Keys 1-4 are the plate and its shadows (`finish`): a canvas keyed from 0 would
            // reuse them and the host refuses the tree (duplicate keys).
            next: base.max(100),
            pulse: None,
            page_out: None,
            probed: Default::default(),
            hovers: Vec::new(),
            marks: Marks::default(),
            head: 0,
            band: false,
            limit: u32::MAX,
            base,
            #[cfg(test)]
            cut: Default::default(),
        }
    }
    /// The next key. Call order must not depend on hover, so keys stay put between renders.
    pub fn key(&mut self) -> usize {
        self.next += 1;
        self.next
    }
    /// The next keys count from `n`: what is drawn before may come and go without handing its
    /// keys to what follows (a key that changes parents flies in from the panel's corner).
    pub fn section(&mut self, n: usize) {
        debug_assert!(self.next <= self.base + n, "section {n} is already in use");
        self.next = self.base + n;
    }
    /// The next keys count from `n`, outside this page's own; returns where they stood.
    pub fn keys_from(&mut self, n: usize) -> usize {
        std::mem::replace(&mut self.next, n)
    }
    /// The key `key()` gave last (the node a `text` or `rect` call just drew).
    pub fn last_key(&self) -> usize {
        self.next
    }
    /// Under the pointer. Anything that asks re-renders on hover; a plain hover fill uses `hover_rect`.
    pub fn hot(&self, id: usize) -> bool {
        self.probed.borrow_mut().push(id);
        self.hover == Some(id)
    }
    /// A fill that is `on` while `id` is hovered, else `off` (a hover tints it, no re-render).
    pub fn hover_rect(
        &mut self,
        id: usize,
        [x, y, w, h]: [u32; 4],
        off: u32,
        on: u32,
        radius: f32,
    ) -> Result<usize> {
        let key = self.key();
        let fill = self.hover_fill(id, key, off, on);
        self.rect_keyed(key, [x, y, w, h], fill, radius, None)?;
        Ok(key)
    }
    /// The colour of the fill `key` (drawn by the caller) for hover on `id`, recorded like `hover_rect`.
    pub fn hover_fill(&mut self, id: usize, key: usize, off: u32, on: u32) -> u32 {
        // A clear fill keeps the other's colour: a tween from clear black to white goes grey.
        let clear = |c: u32, other: u32| if c >> 24 == 0 { alpha(other, 0) } else { c };
        let (off, on) = (clear(off, on), clear(on, off));
        self.hovers.push(Hover { id, key, off, on });
        if self.hover == Some(id) { on } else { off }
    }
    pub fn put(&mut self, key: usize, x: u32, y: u32, node: Node) {
        let mut node = node.keyed(key);
        if let Some(down) = self.page_out {
            node = node.leaving(Appear {
                delay: leaves_after(y, down),
                ..PAGE_OUT
            });
        }
        self.nodes.push((x, y, key, node));
    }
    pub fn rect(
        &mut self,
        x: u32,
        y: u32,
        w: u32,
        h: u32,
        argb: u32,
        radius: f32,
    ) -> Result<usize> {
        let k = self.key();
        self.rect_keyed(k, [x, y, w, h], argb, radius, None)?;
        Ok(k)
    }
    pub fn rect_keyed(
        &mut self,
        key: usize,
        [x, y, w, h]: [u32; 4],
        argb: u32,
        radius: f32,
        border: Option<u32>,
    ) -> Result<()> {
        let n = Node::leaf(
            w.max(1),
            h.max(1),
            Paint::Rect {
                argb,
                radius,
                border,
            },
        )?;
        self.put(key, x, y, n);
        Ok(())
    }
    /// The solid pill under the chosen option, with a glass drop's rims; returns its key.
    pub fn drop_pill(&mut self, [x, y, w, h]: [u32; 4], radius: f32) -> Result<usize> {
        let n = Node::leaf(
            w.max(1),
            h.max(1),
            Paint::Rect {
                argb: self.t.segment,
                radius,
                border: None,
            },
        )?;
        let k = self.key();
        self.put(k, x, y, glass_ui::drop_rim(n));
        Ok(k)
    }
    /// A track with a fill from the left (`fill_track` can move it later).
    pub fn bar(
        &mut self,
        [x, y, w, h]: [u32; 4],
        track: u32,
        fill: u32,
        value: f32,
    ) -> Result<usize> {
        self.rect(x, y, w, h, track, h as f32 / 2.)?;
        let k = self.key();
        let n = Node::leaf(
            w,
            h,
            Paint::Rect {
                argb: fill,
                radius: h as f32 / 2.,
                border: None,
            },
        )?
        .filled(value.clamp(0., 1.))?;
        self.put(k, x, y, n);
        Ok(k)
    }
    /// The lid light's 7 segments, 4 of `level`'s steps each; a new level glides in.
    pub fn strip(&mut self, x: u32, y: u32, level: u8) -> Result<()> {
        for i in 0..7u32 {
            let part = level.saturating_sub(4 * i as u8).min(4);
            let value = f32::from(part) / 4.;
            let at = [x + i * (STRIP_W + 2), y, STRIP_W, 4];
            let fill = self.bar(at, self.t.card_on, self.t.text, value)?;
            self.marks.glides.push((fill, value));
        }
        Ok(())
    }
    pub fn label(&self, s: &str, f: Font, max: u32, argb: u32) -> Result<Node> {
        #[cfg(test)]
        if max < 4096 && !s.is_empty() && self.measure(s, f)?.0 > max {
            self.cut.borrow_mut().push(s.to_owned());
        }
        Ok(self.ui.label(s, f.0, f.1, max.max(1), true, argb)?)
    }
    pub fn measure(&self, s: &str, f: Font) -> Result<(u32, u32)> {
        if s.is_empty() {
            return Ok((0, 0));
        }
        Ok(self.label(s, f, 4096, 0xff000000)?.size())
    }
    /// One line, top-left at (x, y), ellipsis past `max`. Returns its size.
    pub fn text(
        &mut self,
        x: u32,
        y: u32,
        max: u32,
        s: &str,
        f: Font,
        argb: u32,
    ) -> Result<(u32, u32)> {
        let k = self.key();
        if s.is_empty() || max == 0 {
            return Ok((0, 0));
        }
        let n = self.label(s, f, max, argb)?;
        let size = n.size();
        self.put(k, x, y, n);
        Ok(size)
    }
    /// One line centred vertically in a band of height `h`.
    pub fn text_mid(
        &mut self,
        x: u32,
        y: u32,
        max: u32,
        h: u32,
        s: &str,
        f: Font,
        argb: u32,
    ) -> Result<u32> {
        let k = self.key();
        if s.is_empty() || max == 0 {
            return Ok(0);
        }
        let n = self.label(s, f, max, argb)?;
        let (w, nh) = n.size();
        self.put(k, x, y + h.saturating_sub(nh) / 2, n);
        Ok(w)
    }
    /// One line whose right edge is `right`, centred in a band of height `h`. Returns its width.
    pub fn text_right(
        &mut self,
        right: u32,
        y: u32,
        max: u32,
        h: u32,
        s: &str,
        f: Font,
        argb: u32,
    ) -> Result<u32> {
        let k = self.key();
        if s.is_empty() || max == 0 {
            return Ok(0);
        }
        let n = self.label(s, f, max, argb)?;
        let (w, nh) = n.size();
        self.put(k, right.saturating_sub(w), y + h.saturating_sub(nh) / 2, n);
        Ok(w)
    }
    /// Centred in the box.
    pub fn text_center(
        &mut self,
        [x, y, w, h]: [u32; 4],
        s: &str,
        f: Font,
        argb: u32,
    ) -> Result<()> {
        let k = self.key();
        if s.is_empty() {
            return Ok(());
        }
        let n = self.label(s, f, w, argb)?;
        let (nw, nh) = n.size();
        self.put(
            k,
            x + w.saturating_sub(nw) / 2,
            y + h.saturating_sub(nh) / 2,
            n,
        );
        Ok(())
    }
    /// Word-wrapped lines (V1 TextRenderer WordBreak); a word wider than `max` gets an ellipsis.
    pub fn wrap(&self, s: &str, f: Font, max: u32) -> Result<Vec<String>> {
        let mut lines = Vec::new();
        let mut line = String::new();
        for word in s.split_whitespace() {
            let next = if line.is_empty() {
                word.to_owned()
            } else {
                format!("{line} {word}")
            };
            if !line.is_empty() && self.measure(&next, f)?.0 > max {
                lines.push(std::mem::replace(&mut line, word.to_owned()));
            } else {
                line = next;
            }
        }
        if !line.is_empty() {
            lines.push(line);
        }
        Ok(lines)
    }
    /// Wrapped text from (x, y); returns the height used.
    pub fn paragraph(
        &mut self,
        x: u32,
        y: u32,
        max: u32,
        s: &str,
        f: Font,
        argb: u32,
    ) -> Result<u32> {
        let line_h = (f.0 * 1.36).round() as u32;
        let lines = self.wrap(s, f, max)?;
        for (i, l) in lines.iter().enumerate() {
            self.text(x, y + i as u32 * line_h, max, l, f, argb)?;
        }
        Ok(lines.len() as u32 * line_h)
    }
    /// A Segoe Fluent glyph; on glass the soft shadow glass-ui gives it is its relief (the
    /// bevel's copy would get one of the opposite side, a pale smear round a pale icon).
    pub fn icon(&self, g: char, size: f32, ink: u32) -> Result<Node> {
        if self.t.material.is_some() {
            return Ok(self.ui.symbol(g, size, ink)?);
        }
        relief(self.ui, g, size, ink)
    }
    /// A Segoe Fluent glyph centred in the box.
    pub fn glyph(&mut self, [x, y, w, h]: [u32; 4], g: char, size: f32, argb: u32) -> Result<()> {
        let k = self.key();
        let n = self.icon(g, size, argb)?;
        let (nw, nh) = n.size();
        self.put(
            k,
            x + w.saturating_sub(nw) / 2,
            y + h.saturating_sub(nh) / 2,
            n,
        );
        Ok(())
    }
    /// Round and squircle buttons share one lit lip and a recessed lower edge.
    pub fn bevel(&mut self, [x, y, d, _]: [u32; 4], fill: u32, radius: f32) -> Result<()> {
        let key = self.key();
        let plate = |h, argb, border| {
            Node::leaf(
                d,
                h,
                Paint::Rect {
                    argb,
                    radius: radius.min(h as f32 * 0.5),
                    border,
                },
            )
        };
        let base = plate(
            d - 2,
            if self.t.light { 0x240e1628 } else { 0x40000000 },
            None,
        )?;
        let cap = plate(
            d - 2,
            fill,
            Some(if self.t.light { 0x55ffffff } else { 0x28ffffff }),
        )?;
        let node =
            Node::leaf(d, d, Paint::Empty)?.with_children(vec![(0, 2, base), (0, 0, cap)])?;
        self.put(key, x, y, node);
        Ok(())
    }
    /// A round disc with a glyph (V1 circles in rows, tiles and the hero).
    pub fn disc(
        &mut self,
        x: u32,
        y: u32,
        d: u32,
        fill: u32,
        g: Option<char>,
        size: f32,
        ink: u32,
    ) -> Result<()> {
        if d >= 24 && g.is_some() && fill >> 24 > 0 {
            self.bevel([x, y, d, d], fill, d as f32 / 2.)?;
        } else {
            self.rect(x, y, d, d, fill, d as f32 / 2.)?;
        }
        match g {
            Some(g) => self.glyph([x, y, d, d], g, size, ink),
            None => {
                self.key();
                Ok(())
            }
        }
    }
    /// The green leaf of a calmed app: it drifts down onto the icon, and blows off it.
    pub fn leaf(&mut self, [x, y]: [u32; 2], key: usize) -> Result<()> {
        const D: u32 = 18;
        let back = Node::leaf(
            D,
            D,
            Paint::Rect {
                argb: self.t.hue(GREEN),
                radius: D as f32 / 2.,
                border: Some(0x55ffffff),
            },
        )?;
        let g = self.ui.symbol('\u{ec0a}', 11., 0xff06_2816)?;
        let (gw, gh) = g.size();
        let at = |s: u32| D.saturating_sub(s) / 2;
        let n = Node::leaf(D, D, Paint::Empty)?
            .with_children(vec![(0, 0, back), (at(gw), at(gh), g)])?
            .entering(Appear {
                ms: 520.,
                delay: 0.,
                offset: [20., -22.],
                scale: 0.5,
                curve: glass_ui::Curve::Enter,
            })
            .leaving(Appear {
                ms: 260.,
                delay: 0.,
                offset: [16., 10.],
                scale: 0.7,
                curve: glass_ui::Curve::Leave,
            });
        self.put(key, x, y, n);
        Ok(())
    }
    /// A click target over what is drawn under it; `id` from `key()` taken before drawing.
    pub fn hit(
        &mut self,
        id: usize,
        [x, y, w, h]: [u32; 4],
        act: Act,
        name: &str,
        role: Role,
    ) -> Result<()> {
        // What was drawn for this target since its key rides inside it: a press scales it as one.
        let n = self.gather(id, [x, y, w, h])?.accessible(name, role);
        self.put(id, x, y, n);
        self.hits.push(Hit {
            id,
            r: [x, y, w, h],
            act,
        });
        Ok(())
    }
    /// The target just added is the next of a strip's picks, its end `short` of the strip's
    /// (`picks_in` times them).
    pub fn one_by_one(&mut self, short: u32) {
        if self.page_out.is_some() {
            return; // it leaves with its page
        }
        self.marks
            .picks
            .push((self.nodes.last().map_or(0, |n| n.2), short));
        if let Some((x, y, k, node)) = self.nodes.pop() {
            let node = node.entering(PICK_IN).leaving(Appear {
                ms: 120.,
                delay: 0.,
                offset: [-6., 0.],
                scale: 0.96,
                curve: glass_ui::Curve::Leave,
            });
            self.nodes.push((x, y, k, node));
        }
    }
    /// What was drawn inside the area since `id` came from `key()`, as one node.
    fn gather(&mut self, id: usize, area: [u32; 4]) -> Result<Node> {
        self.gather_on(id, area, Paint::Empty)
    }
    fn gather_on(&mut self, id: usize, [x, y, w, h]: [u32; 4], under: Paint) -> Result<Node> {
        let n = Node::leaf(w.max(1), h.max(1), under)?;
        let (w, h) = n.size();
        let mut cut = self.nodes.len();
        while let Some((nx, ny, k, node)) = cut.checked_sub(1).map(|i| &self.nodes[i]) {
            let (nw, nh) = node.size();
            if *k <= id || *nx < x || *ny < y || nx + nw > x + w || ny + nh > y + h {
                break;
            }
            cut -= 1;
        }
        let kids: Vec<_> = self
            .nodes
            .drain(cut..)
            .map(|(nx, ny, _, node)| (nx - x, ny - y, node))
            .collect();
        Ok(if kids.is_empty() {
            n
        } else {
            n.with_children(kids)?
        })
    }
    /// What was drawn since `id` came from `key()` moves as one: other words in it swap in place,
    /// wherever it is on its way.
    pub fn group(&mut self, id: usize, [x, y, w, h]: [u32; 4]) -> Result<()> {
        let n = self.gather(id, [x, y, w, h])?;
        self.put(id, x, y, n);
        Ok(())
    }
    /// `group` on a card of its own, which cuts it while the card changes size.
    pub fn card(
        &mut self,
        id: usize,
        [x, y, w, h]: [u32; 4],
        argb: u32,
        radius: f32,
        border: Option<u32>,
    ) -> Result<()> {
        let fill = Paint::Rect {
            argb,
            radius,
            border,
        };
        let n = self.gather_on(id, [x, y, w, h], fill)?;
        self.put(id, x, y, n);
        Ok(())
    }
    /// The node just drawn, on `key` instead and with its own way in and out.
    pub fn swaps(&mut self, key: usize, enter: Appear, leave: Appear) {
        let out = self.page_out.is_some();
        if let Some((.., k, node)) = self.nodes.last_mut() {
            *k = key;
            *node = node.clone().keyed(key);
            if !out {
                *node = node.clone().entering(enter).leaving(leave);
            }
        }
    }
    /// The words just drawn are other words under another `key`: the old ones are gone before the
    /// new ones show (under one key the engine fades them over each other).
    pub fn word(&mut self, key: usize) {
        let still = |a| Appear { scale: 1., ..a };
        let enter = Appear {
            delay: 30.,
            ..still(Appear::ENTER)
        };
        self.swaps(key, enter, still(Appear::EXIT));
    }
    pub fn image(&mut self, [x, y, w, h]: [u32; 4], pw: u32, ph: u32, bgra: Vec<u8>) -> Result<()> {
        let k = self.key();
        let n = Node::leaf(
            w,
            h,
            Paint::Image {
                width: pw,
                height: ph,
                bgra: bgra.into(),
            },
        )?;
        self.put(k, x, y, n);
        Ok(())
    }

    /// The glass card of `w` x `h` with a soft shadow, at the bottom of a window `room` high
    /// (0: just the card's own room).
    pub fn finish(mut self, w: u32, full: u32, radius: f32, room: u32) -> Result<Frame> {
        #[cfg(test)]
        let outside = self
            .nodes
            .iter()
            .filter_map(|(x, y, _, n)| {
                let (nw, nh) = n.size();
                (x + nw > w || y + nh > full).then_some([*x, *y, nw, nh])
            })
            .collect();
        // Taller than the screen allows: the card stops at `limit` and what is under the
        // header scrolls (never off the screen's top, never rows left out).
        let h = if self.head > 0 && full > self.limit {
            self.limit.max(self.head + 2 * FADE + 96)
        } else {
            full
        };
        let top = room.saturating_sub(h + 2 * OUTER);
        let (tw, th) = (w + 2 * OUTER, h + 2 * OUTER + top);
        let (cx, cy) = (OUTER, OUTER + top);
        let mut nodes = Vec::new();
        // Keyed among the card's own keys: rows count up past glass-ui's.
        nodes.push((
            cx - glass_ui::SHADOW_REACH,
            cy - glass_ui::SHADOW_REACH + glass_ui::SHADOW_DROP,
            Node::shadow(w, h, radius)?
                .continuous(self.t.material.is_some_and(|m| m.squircle))
                .keyed(SHADE),
        ));
        let plate = Node::leaf(
            w,
            h,
            Paint::Rect {
                argb: self.t.bg,
                radius,
                border: Some(self.t.rim),
            },
        )?;
        let plate = if let Some(style) = self.t.material {
            plate.material(style)
        } else {
            plate
        };
        nodes.push((cx, cy, plate.keyed(SHELL)));
        let mut body = Vec::new();
        let mut band = Vec::new();
        let mut scroll = None;
        let banded = h < full || self.band;
        for (x, y, k, n) in self.nodes {
            self.marks.rows.push((k, y));
            if banded && y >= self.head {
                band.push((x, y - self.head, n));
            } else {
                body.push((x + cx, y + cy, n));
            }
        }
        if banded {
            let (vp, rows) = (SCROLL + 4 * self.base, SCROLL + 4 * self.base + 1);
            let content = Node::leaf(w, full - self.head, Paint::Empty)?
                .with_children(band)?
                .keyed(rows);
            let leaving = |n: Node| match self.page_out {
                Some(_) => n.leaving(BAND_OUT),
                None => n,
            };
            body.push((
                cx,
                cy + self.head,
                leaving(content.viewport(h - self.head)?.keyed(vp)),
            ));
            scroll = Some((cy + self.head, vp, rows));
        }
        nodes.push((
            0,
            0,
            Node::leaf(tw, th, Paint::Empty)?
                .keyed(BODY)
                .with_children(body)?,
        ));
        let hits = self
            .hits
            .into_iter()
            .map(|mut h| {
                h.r[0] += cx;
                h.r[1] += cy;
                h
            })
            .collect();
        let tree = Node::leaf(tw, th, Paint::Empty)?
            .keyed(ROOT)
            .transparent()
            .with_children(nodes)?;
        Ok(Frame {
            tree,
            hits,
            card: [cx, cy, w, h],
            head: self.head,
            pulse: self.pulse,
            hovers: self.hovers,
            probed: self.probed.into_inner(),
            marks: self.marks,
            scroll,
            #[cfg(test)]
            cut: self.cut.into_inner(),
            #[cfg(test)]
            outside,
        })
    }
}

/// The scrolling band's keys: viewport and content per view (`SCROLL + 4 * base`).
const SCROLL: usize = 2_000_000;
/// The room rows keep from the edges of a scrolling band at rest.
pub const FADE: u32 = 12;
/// How high its rows melt at an edge with more beyond it (`Input::soft_edges`, DIP).
pub const SOFT: f32 = 16.;

/// An anti-aliased polyline (and optional fill under it and dots) as premultiplied BGRA, drawn
/// at `ss` pixels per DIP so it stays sharp at 150 %. `pts` are DIP inside `w` x `h`, x ascending.
pub fn line_image(
    w: u32,
    h: u32,
    pts: &[(f32, f32)],
    argb: u32,
    fill: u32,
    dots: &[(f32, f32)],
    ss: u32,
) -> (u32, u32, Vec<u8>) {
    let (pw, ph) = (w * ss, h * ss);
    let s = ss as f32;
    let half = 1.0 * s;
    let mut px = vec![0u8; (pw * ph * 4) as usize];
    let blend = |px: &mut [u8], i: usize, c: u32, cov: f32| {
        if cov <= 0. {
            return;
        }
        let a = ((c >> 24) as f32 / 255.) * cov.min(1.);
        for (ch, shift) in [(0usize, 0u32), (1, 8), (2, 16)] {
            let v = ((c >> shift) & 255) as f32 * a;
            px[i + ch] = (v + px[i + ch] as f32 * (1. - a)).round() as u8;
        }
        px[i + 3] = (a * 255. + px[i + 3] as f32 * (1. - a)).round() as u8;
    };
    let p: Vec<(f32, f32)> = pts.iter().map(|&(x, y)| (x * s, y * s)).collect();
    // The y of the line at x (for the fill), by segment.
    let y_at = |x: f32| -> Option<f32> {
        let i = p.windows(2).position(|w| w[0].0 <= x && x <= w[1].0)?;
        let (a, b) = (p[i], p[i + 1]);
        let t = if b.0 > a.0 {
            (x - a.0) / (b.0 - a.0)
        } else {
            0.
        };
        Some(a.1 + (b.1 - a.1) * t)
    };
    for x in 0..pw {
        let fx = x as f32 + 0.5;
        let top = y_at(fx);
        // Segments near this column only.
        let near: Vec<((f32, f32), (f32, f32))> = p
            .windows(2)
            .filter(|w| w[0].0 - half <= fx && fx <= w[1].0 + half)
            .map(|w| (w[0], w[1]))
            .collect();
        for y in 0..ph {
            let fy = y as f32 + 0.5;
            let i = ((y * pw + x) * 4) as usize;
            if fill >> 24 != 0 && top.is_some_and(|t| fy > t) {
                let depth = 1. - (fy / ph as f32) * 0.7;
                blend(&mut px, i, fill, depth);
            }
            let mut d = f32::MAX;
            for &(a, b) in &near {
                let (vx, vy) = (b.0 - a.0, b.1 - a.1);
                let len = vx * vx + vy * vy;
                let t = if len > 0. {
                    (((fx - a.0) * vx + (fy - a.1) * vy) / len).clamp(0., 1.)
                } else {
                    0.
                };
                let (dx, dy) = (fx - (a.0 + vx * t), fy - (a.1 + vy * t));
                d = d.min((dx * dx + dy * dy).sqrt());
            }
            blend(&mut px, i, argb, half + 0.5 - d);
            for &(cx, cy) in dots {
                let dd = ((fx - cx * s).powi(2) + (fy - cy * s).powi(2)).sqrt();
                blend(&mut px, i, argb, 3. * s + 0.5 - dd);
            }
        }
    }
    (pw, ph, px)
}
