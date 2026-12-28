//! Phase 7 Part D: desktop menu, logo menu, desktop stacks, hot corners, wallpaper
//! click, About This Laptop and What's New. Fixture mode never touches real files.
pub mod about;
pub mod appearance;
mod cli;
mod cover;
mod velvet;
mod weather;
pub use cli::{
    about_here, about_window, front_settled, run, shell_corners, shell_menu, shell_stacks,
};
pub use cover::{cover_window, wall_subject_window};
pub use velvet::{engine, still as wall_still};
pub use weather::try_weather;
pub mod corners;
pub mod files;
mod flash;
pub mod fx;
pub mod hook;
pub use g14_model::lid;
mod laptop;
pub mod menu;
pub mod pictures;
pub mod prompter;
pub mod sharpen;
pub mod sheets;
pub mod stacks;
pub mod tall;
use glass_ui::{Material, Node, Paint, Ui};
pub type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

/// Transparent room around every plate for its soft shadow.
pub const MARGIN: u32 = 12;
/// Whole content layer: springs scale and fade it on open and close.
pub const BODY: usize = 2;
pub const BLUE: u32 = 0xff0764c4;

/// Every command these screens can ask for. Fixture and preview runs only name them.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Act {
    NewFolder,
    NewFile,
    Paste,
    Wallpaper,
    CleanUp,
    Stacks,
    Widgets,
    Display,
    Settings,
    About,
    WhatsNew,
    Store,
    Updates,
    Tasks,
    DeviceManager,
    Glass,
    ForceQuit,
    Lock,
    LogOut,
    Sleep,
    Restart,
    ShutDown,
    Open,
    Reveal,
    Recycle,
    FileTools,
    /// A row of the File tools menu.
    Tool(usize),
    UpdateRestart,
    UpdateShutDown,
    Storage,
    Battery,
    Close,
    Pile(usize),
    File(usize),
    More,
    OpenDesktop,
    Shortcuts,
    Icons,
    /// The laptop in About: turned by dragging, straightened by a click. Never leaves the sheet.
    Turn,
    /// Take the laptop in About apart, or put it back together. Stays in the sheet too.
    Inside,
    /// Turn the laptop in About to its lid and play the lid light, or turn it back.
    LidLight,
}

/// A rendered screen and its hit targets (key, logical rect, action).
pub struct Frame {
    pub tree: Node,
    pub hits: Vec<(usize, [u32; 4], Act)>,
}
impl Frame {
    pub fn act(&self, key: usize) -> Option<Act> {
        self.hits.iter().find(|h| h.0 == key).map(|h| h.2)
    }
    pub fn keys(&self) -> Vec<usize> {
        self.hits.iter().map(|h| h.0).collect()
    }
}

/// The shared glass finish (Review 17 F2: one tint table) and the bright/dark wallpaper rule.
#[derive(Clone, Copy)]
pub struct Look {
    pub wash: u32,
    pub frosted: bool,
    pub tone: u32,
}
impl Look {
    pub fn new<'a>(get: impl Fn(&str) -> Option<&'a str>, tone: u32) -> Self {
        let wash = match get("glass_colour").unwrap_or("") {
            "wallpaper" => tone,
            "permenu" => glass_core::glass_color("graphite"),
            key => glass_core::glass_color(key),
        };
        Self {
            wash,
            frosted: get("glass_material") == Some("frosted"),
            tone,
        }
    }
    /// The same finish over what really lies behind the plate.
    pub fn on(self, tone: glass_ui::Tone) -> Self {
        Self {
            tone: tone.ground(),
            ..self
        }
    }
    pub fn light(self) -> bool {
        glass_core::luminance(self.tone) > 0.32
    }
    fn pick(self, light: u32, dark: u32) -> u32 {
        if self.light() { light } else { dark }
    }
    pub fn ink(self) -> u32 {
        self.pick(0xff151d2a, 0xfffafbff)
    }
    pub fn muted(self) -> u32 {
        self.pick(0xff2b303b, 0xffdfe3ea)
    }
    /// A lighter glass layer inside a plate (cards, tiles).
    pub fn tile(self) -> u32 {
        let g = (glass_ui::optical_mix() * 100.).round() as u8;
        glass_ui::inner(self.pick(0x8cffffff, 0x1fffffff), g)
    }
    pub fn line(self) -> u32 {
        self.pick(0x260e1a32, 0x30ffffff)
    }
    pub fn track(self) -> u32 {
        self.pick(0x2a0e1a32, 0x33ffffff)
    }
    pub fn plate(self, w: u32, h: u32, radius: f32, key: usize) -> Result<Node> {
        Ok(Node::leaf(
            w,
            h,
            Paint::Rect {
                argb: glass_core::glass_fill(self.wash, self.tone, self.frosted),
                radius,
                border: Some(self.pick(0x8cffffff, 0x47ffffff)),
            },
        )?
        .keyed(key)
        .continuous(true)
        .material(Material {
            wash: self.wash,
            frosted: self.frosted,
            squircle: true,
            active: true,
        }))
    }
    /// Shadow, glass plate and content inside one BODY layer, with MARGIN around it.
    pub fn sheet(self, w: u32, h: u32, radius: f32, content: Parts) -> Result<Node> {
        let (fw, fh) = (w + 2 * MARGIN, h + 2 * MARGIN);
        let mut parts = Vec::with_capacity(content.len() + 2);
        parts.push((
            MARGIN - glass_ui::SHADOW_REACH,
            MARGIN - glass_ui::SHADOW_REACH + glass_ui::SHADOW_DROP,
            Node::shadow(w, h, radius)?.continuous(true).keyed(4),
        ));
        parts.push((MARGIN, MARGIN, self.plate(w, h, radius, 3)?));
        parts.extend(
            content
                .into_iter()
                .map(|(x, y, n)| (x + MARGIN, y + MARGIN, n)),
        );
        let body = Node::leaf(fw, fh, Paint::Empty)?
            .keyed(BODY)
            .with_children(parts)?;
        Ok(Node::leaf(fw, fh, Paint::Empty)?
            .keyed(1)
            .transparent()
            .with_children(vec![(0, 0, body)])?)
    }
}
pub type Parts = Vec<(u32, u32, Node)>;

pub fn rect(w: u32, h: u32, argb: u32, radius: f32) -> Result<Node> {
    Ok(Node::leaf(
        w,
        h,
        Paint::Rect {
            argb,
            radius,
            border: None,
        },
    )?
    .continuous(true))
}
pub fn text(ui: &Ui, s: &str, size: f32, weight: i32, max: u32, argb: u32) -> Result<Node> {
    Ok(ui.label(s, size, weight, max, false, argb)?)
}
/// Centre a child inside a w x h box placed at (x, y).
pub fn center(x: u32, y: u32, w: u32, h: u32, n: Node) -> (u32, u32, Node) {
    let (a, b) = n.size();
    (x + w.saturating_sub(a) / 2, y + h.saturating_sub(b) / 2, n)
}
/// A coloured squircle with a white glyph (Settings-style icon).
pub fn badge(ui: &Ui, glyph: char, color: u32, size: u32, key: usize) -> Result<Node> {
    let g = ui
        .symbol(glyph, size as f32 * 0.5, 0xffffffff)?
        .keyed(key + 1);
    let color = glass_sys::tint::hue(color, 0xff8e8e93);
    Ok(rect(size, size, color, size as f32 * 0.3)?
        .keyed(key)
        .with_children(vec![center(0, 0, size, size, g)])?)
}

#[test]
fn one_soft_shadow_under_a_sheet() -> Result<()> {
    let look = Look::new(|_| None, 0x161a3a);
    let sheet = look.sheet(200, 120, 20., vec![])?;
    let parts = sheet.children()[0].children();
    assert_eq!(parts.len(), 2, "no stacked rings");
    assert!(matches!(parts[0].paint(), Paint::Shadow { .. }));
    assert_eq!(parts[0].size(), (216, 136));
    assert_eq!(parts[0].origin(), (MARGIN - 8, MARGIN - 6));
    assert_eq!(parts[1].origin(), (MARGIN, MARGIN));
    Ok(())
}
#[test]
fn inner_tiles_thin_with_the_glass() {
    use glass_sys::tint;
    for (tone, designed) in [(0xf2ead8, 0x8cffffff), (0x161a3a, 0x1fffffff)] {
        let look = Look::new(|_| None, tone);
        for g in [0, 50, 100] {
            tint::force_liquid(Some(g));
            assert_eq!(look.tile(), glass_ui::inner(designed, g), "{g}");
        }
        tint::force_liquid(Some(0));
        assert_eq!(look.tile(), designed, "as designed when frosted");
        tint::force_liquid(None);
    }
}
/// Menus and sheets take their look from what is behind them before they show; the stacks,
/// which lie on the desktop, from the wallpaper and never from a picture of the screen.
#[test]
fn what_is_behind_picks_the_look() {
    let look = Look::new(|k| (k == "glass_colour").then_some("ocean"), 0xf2ead8);
    let dark = look.on(glass_ui::Tone::Dark);
    assert!(look.light() && !dark.light() && dark.wash == look.wash);
    assert!(look.on(glass_ui::Tone::Light).light());
    let source = include_str!("cli.rs");
    let body = |start: &str| {
        let body = &source[source.find(start).expect(start) + 1..];
        &body[..body.find("\n}").expect("end")]
    };
    let sheet = body("\nfn sheet(");
    let at = |s: &str| sheet.find(s).expect("in sheet");
    assert!(at("tone_at(") < at("show_menu()") && at("tone_at(") < at("show_inactive()"));
    let stacks = body("\nfn stacks_preview(");
    assert!(stacks.contains("wall_tone(") && stacks.contains("backing(true)"));
    assert!(!stacks.contains("tone_at("));
}
/// Menus, sheets and stacks follow the background live, and follow the slider while open.
#[test]
fn every_window_thread_names_its_glass() {
    let source = include_str!("cli.rs");
    for start in [
        "\npub fn run(",
        "\nfn show_news(",
        "\npub fn shell_menu(",
        "\npub fn shell_stacks(",
        "\npub fn about_window(",
    ] {
        let body = &source[source.find(start).expect(start) + 1..];
        let body = &body[..body.find("\n}").expect("end")];
        let ui = body.find("Ui::new()").expect(start);
        assert!(
            body.find("live_glass()").is_some_and(|at| at < ui),
            "{start}"
        );
    }
    for start in ["\nfn sheet(", "\nfn stacks_preview("] {
        let body = &source[source.find(start).expect(start) + 1..];
        let body = &body[..body.find("\n}").expect("end")];
        assert!(body.contains("glass != glass_sys::tint::generation()"));
    }
}
#[test]
fn wallpaper_rule() {
    let bright = Look::new(|_| None, 0xf2ead8);
    let dark = Look::new(|_| None, 0x161a3a);
    assert!(bright.light() && !dark.light());
    assert_ne!(bright.ink(), dark.ink());
    let ocean = Look::new(|k| (k == "glass_colour").then_some("ocean"), 0x161a3a);
    assert_eq!(ocean.wash, glass_core::glass_color("ocean"));
    // Same setting, same fill as the bar and Dock (shared table).
    assert_eq!(
        glass_core::glass_fill(ocean.wash, ocean.tone, false),
        glass_core::glass_fill(0x146ee6, 0x161a3a, false)
    );
}
/// The halo the next test counts on is really drawn: a sheet's words sit beside its plate.
#[test]
fn a_sheet_s_words_carry_their_halo() -> Result<()> {
    let ui = Ui::new_proof()?;
    let look = Look::new(|_| None, 0x161a3a);
    let word = text(&ui, "Refresh", 13., 400, 100, look.ink())?.keyed(77);
    let sheet = look.sheet(200, 120, 20., vec![(20, 20, word)])?;
    let host = ui.host(glass_ui::Kind::Popup, &sheet, 200, false)?;
    let layer = host.layer(77)?;
    assert!(layer.Children()?.First()?.Current()?.Size()?.X > layer.Size()?.X);
    Ok(())
}
/// Words on the plate and its cards, over a black and a white window, at every glass value.
#[test]
fn words_read_on_clear_glass() {
    use glass_sys::tint;
    use glass_ui::over;
    let light = |c| glass_core::luminance(c) + 0.05;
    for tone in [0xfffafafa, 0xff101010] {
        for g in [0, 40, 50, 100] {
            let strength = u32::from(glass_ui::plate_alpha(g, false));
            tint::force_liquid(Some(g));
            let t = Look::new(|_| None, tone);
            let fill = glass_core::glass_fill(t.wash, t.tone, t.frosted) & 0xffffff;
            // The halo glass-ui bakes round words on glass, opposite to the ink.
            let halo =
                if t.light() { 0xffffff } else { 0 } | u32::from(glass_ui::halo_shade()) << 24;
            for window in [0xff000000, 0xffffffff] {
                let plate = over(fill | strength << 24, window);
                for surface in [plate, over(t.tile(), plate)] {
                    let back = light(over(halo, surface));
                    for ink in [t.ink(), t.muted()] {
                        let ink = light(ink);
                        assert!(
                            ink.max(back) / ink.min(back) >= 4.5,
                            "{tone:x} {g} {window:x}"
                        );
                    }
                }
            }
        }
    }
    tint::force_liquid(None);
}
