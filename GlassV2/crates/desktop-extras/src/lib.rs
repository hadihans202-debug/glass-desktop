//! Phase 7 Part D: desktop menu, logo menu, desktop stacks, hot corners, wallpaper
//! click, About This Laptop and What's New. Fixture mode never touches real files.
pub mod about;
pub mod appearance;
mod cli;
mod velvet;
pub use cli::{about_window, run, shell_corners, shell_menu, shell_stacks};
pub use velvet::engine;
pub mod corners;
pub mod files;
pub mod fx;
pub mod hook;
pub mod menu;
pub mod pictures;
pub mod sheets;
pub mod stacks;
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
    UpdateRestart,
    UpdateShutDown,
    Storage,
    Battery,
    Close,
    Pile(usize),
    File(usize),
    More,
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
        self.pick(0xff474f5e, 0xffd3d8e2)
    }
    /// A lighter glass layer inside a plate (cards, tiles).
    pub fn tile(self) -> u32 {
        self.pick(0x8cffffff, 0x1fffffff)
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
        .readable_tint()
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
        let mut parts = Vec::with_capacity(content.len() + 5);
        for (i, spread) in [8u32, 6, 4, 2].into_iter().enumerate() {
            let alpha = if self.light() { 0x06 } else { 0x0a } + i as u32 * 0x04;
            parts.push((
                MARGIN - spread,
                MARGIN + 2 - spread,
                rect(
                    w + 2 * spread,
                    h + 2 * spread,
                    alpha << 24,
                    radius + spread as f32,
                )?
                .keyed(4 + i),
            ));
        }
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
    Ok(rect(size, size, color, size as f32 * 0.3)?
        .keyed(key)
        .with_children(vec![center(0, 0, size, size, g)])?)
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
