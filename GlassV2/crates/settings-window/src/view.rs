//! One retained tree per state: sidebar, header and the scrolling page.
use crate::catalog::{self, COLOURS, Ctl, Found, Row, pages};
use crate::store::Store;
use glass_ui::{Align, Appear, Material, Node, Paint, Role, Ui};
pub type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;
/// Shadow room around the panel, panel size, and the 8-pt layout grid below.
pub const M: u32 = 12;
pub const W: u32 = 780;
pub const H: u32 = 600;
const SIDE_X: u32 = 8;
const SIDE_W: u32 = 220;
const ROW_X: u32 = 14;
pub const ROW_W: u32 = 208;
pub const CX: u32 = 252;
pub const CW: u32 = 504;
pub const TOP: u32 = 64;
// Fixed keys.
pub const ROOT: usize = 1;
pub const PANEL: usize = 2;
pub const SIDE: usize = 3;
pub const SEL: usize = 4;
pub const FIELD: usize = 5;
pub const CLEAR: usize = 8;
const TITLE: usize = 9;
pub const CLOSE: usize = 10;
const RING_SIDE: usize = 15;
const WARN: usize = 16;
const RING_CONTENT: usize = 17;
/// The names in white on the pill's blue, seen only where the gliding pill is (`App::ride_clip`).
pub const RIDE: usize = 21;
/// The preview picture.
pub const PREVIEW: usize = 298_002;
/// The link under it, the button of both: a key for each height of the picture: at another height it fades out where it
/// was and in where it goes, never across the picture.
const LINK: usize = 294_000;
/// The scrolled list and its rows, a pair for each `View::turn`.
const LISTS: usize = 293_000;
/// The page's title, one for each `View::turn`: the old one is gone before the new one comes.
const TITLES: usize = 293_020;
/// The card that holds the picture's place until it comes.
pub(crate) const BLANK: usize = 298_008;
/// Region ids: the scrolling page and the rest of the panel (window drag).
pub const CONTENT: usize = 30;
pub const DRAG: usize = 31;
pub fn side_id(page: usize) -> usize {
    100 + page * 10
}
fn row_base(page: usize, n: usize) -> usize {
    10_000 + page * 4000 + n * 40
}
/// Key of a row's further text line: a row has only 40 ids, and an extra page's text may
/// wrap to any number of lines. A key used twice fails the whole page.
fn line_key(id: usize, line: usize) -> usize {
    id + line * 1_000_000
}
pub(crate) const RESULT: usize = 300_000;
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Action {
    Page(usize),
    Field,
    Clear,
    Close,
    Set(&'static str, &'static str),
    /// Key, default, and whether it is a checkbox (else a switch).
    Toggle(&'static str, bool, bool),
    Slider(&'static str, u32, u32),
    Button(&'static str),
    Open(Found),
    /// A text, list or secret field: start (or keep) editing it.
    Edit(&'static Row),
}
#[derive(Clone, Copy, Debug)]
pub struct Hit {
    pub id: usize,
    /// x, y, w, h. Page coordinates when `scroll`, else panel coordinates.
    pub r: [u32; 4],
    pub scroll: bool,
    pub action: Action,
}
impl Hit {
    pub fn inside(&self, x: f32, y: f32) -> bool {
        let [rx, ry, w, h] = self.r.map(|v| v as f32);
        x >= rx && y >= ry && x < rx + w && y < ry + h
    }
    /// Slider value for a pointer x in the same coordinates as the hit.
    pub fn level(&self, x: f32) -> Option<u32> {
        let Action::Slider(_, min, max) = self.action else {
            return None;
        };
        let f = ((x - self.r[0] as f32 - 10.) / (self.r[2] as f32 - 20.)).clamp(0., 1.);
        Some(min + (f * (max - min) as f32).round() as u32)
    }
}
pub struct Frame {
    /// Hover tints of the buttons and segments: hit id, fill layer, rest fill, hover fill.
    pub tints: Vec<(usize, usize, u32, u32)>,
    pub tiles: Vec<[u32; 4]>,
    /// The page's cards, filled with `Theme::card`.
    pub cards: Vec<usize>,
    pub tree: Node,
    pub hits: Vec<Hit>,
    pub height: u32,
    pub view: u32,
    pub top: u32,
    pub panel_h: u32,
    /// Every layer of the list and where it stands (page DIP).
    pub list: Vec<(usize, u32)>,
    /// The link under the picture.
    pub link: Option<usize>,
    /// The words of that link.
    pub hint: Option<usize>,
    /// The page's title, picture and link: a new one waits for the old page to leave.
    pub parts: Vec<usize>,
    /// Page rows: hover fill id, top and height (page DIP).
    pub rows: Vec<(usize, u32, u32)>,
}
/// The theme of the preview card: the other tone while "Try dark backdrop" is on.
pub fn scene(t: Theme, s: &Store, v: &View) -> Theme {
    if v.compare {
        let ground = if t.light { 0x172034 } else { 0xe5edff };
        Theme::at(s, ground, ground, t.liquid)
    } else {
        t
    }
}
/// The row whose band holds page-DIP `y`.
pub fn row_at(rows: &[(usize, u32, u32)], y: f32) -> Option<usize> {
    rows.iter()
        .find(|&&(_, top, h)| y >= top as f32 && y < (top + h) as f32)
        .map(|r| r.0)
}
/// Page-DIP point under a window-DIP pointer (shadow margin removed, scroll added), if it is on the page.
pub fn page_point(pos: [f32; 2], scroll: f32, view: u32, top: u32) -> Option<[f32; 2]> {
    let (px, py) = (pos[0] - M as f32, pos[1] - M as f32);
    (px >= CX as f32 && px < (CX + CW) as f32 && py >= top as f32 && py < (top + view) as f32)
        .then_some([px - CX as f32, py - top as f32 + scroll])
}
/// Page row fill while hovered (it is clear otherwise).
pub fn row_fill(t: &Theme) -> u32 {
    if t.light { 0x0f000000 } else { 0x14ffffff }
}
impl Frame {
    pub fn find(&self, id: usize) -> Option<Hit> {
        self.hits.iter().copied().find(|h| h.id == id)
    }
    pub fn at(&self, x: f32, y: f32, scroll: bool) -> Option<Hit> {
        self.hits
            .iter()
            .rev()
            .copied()
            .find(|h| h.scroll == scroll && h.inside(x, y))
    }
    /// Window-relative hit regions; the page is one region resolved with the scroll offset.
    pub fn regions(&self) -> (Vec<(usize, [u32; 4])>, Vec<usize>) {
        let mut regions: Vec<_> = self
            .hits
            .iter()
            .filter(|h| !h.scroll)
            .map(|h| (h.id, [h.r[0] + M, h.r[1] + M, h.r[2], h.r[3]]))
            .collect();
        regions.push((CONTENT, [CX + M, self.top + M, CW, self.view]));
        regions.push((DRAG, [M, M, W, self.panel_h]));
        let mut order: Vec<usize> = self.hits.iter().map(|h| h.id).collect();
        // Tab order: search, sidebar, the page, then close.
        order.sort_by_key(|&id| match id {
            FIELD => 0,
            CLEAR => 1,
            CLOSE => 3,
            _ if id < 1000 => 1,
            _ => 2,
        });
        order.extend([CONTENT, DRAG]);
        (regions, order)
    }
}
#[derive(Clone, Copy)]
pub struct Theme {
    pub light: bool,
    /// The Liquid Glass value it was drawn for (100 most liquid, 0 frosted).
    pub liquid: u8,
    pub tint: u32,
    pub material: Material,
    /// The wallpaper's colour, for the preview.
    pub wall: u32,
    pub ink: u32,
    pub muted: u32,
    pub(super) card: u32,
    line: u32,
    pub(super) side: u32,
    side_rim: u32,
    field: u32,
    seg: u32,
    seg_on: u32,
    track: u32,
    pub accent: u32,
}
// The plate's colour, dark or light enough for the text on its own (an opaque plate, the
// native edit boxes); glass-ui sets how strongly it shows, so its alpha is not used.
fn readable_plate(fill: u32, light: bool) -> u32 {
    [0, 8, 16].into_iter().fold(0xff00_0000, |color, n| {
        let v = (fill >> n) & 255;
        color | (if light { v.max(208) } else { v.min(40) } << n)
    })
}

impl Theme {
    /// The drawn field's colour over its card and the panel, opaque for the native box.
    pub fn box_fill(&self) -> u32 {
        let card = glass_ui::over(self.card, self.tint | 0xff00_0000);
        glass_ui::over(self.field, card)
    }
    /// Rings need a brighter blue to read on dark glass.
    fn focus(&self) -> u32 {
        if self.light { 0xe60764c4 } else { 0xff5aa2ff }
    }
    /// The saved Liquid Glass value; an older file's level or material turned round.
    pub fn saved_liquid(s: &Store) -> u8 {
        let old: String = [crate::LIQUID, "glass_level", "glass_material"]
            .iter()
            .filter_map(|k| Some(format!("{k}={}\n", s.get(k)?)))
            .collect();
        glass_sys::tint::liquid_of(&old)
    }
    pub fn new(s: &Store, tone: u32) -> Self {
        Self::at(s, tone, tone, Self::saved_liquid(s))
    }
    /// The look at glass value `liquid` (the live window's can be ahead of the file) over
    /// `ground`, the colour that stands for what is behind it; `wall` is the wallpaper's.
    pub fn at(s: &Store, ground: u32, wall: u32, liquid: u8) -> Self {
        let (tone, wall) = (ground & 0xffffff, wall & 0xffffff);
        let wash = match s.get("glass_colour").unwrap_or("default") {
            "wallpaper" => wall,
            name => glass_core::glass_color(name),
        };
        let solid = s.on("solid_glass", false);
        // The shared Review 12 rule: a bright background gives light glass and dark text.
        let light = glass_core::luminance(tone) > 0.32;
        let tint = if solid {
            if light { 0xf4f2f3f7 } else { 0xf41e2029 }
        } else {
            readable_plate(
                glass_core::glass_fill_level(wash, tone, 100 - liquid),
                light,
            )
        };
        let base = Self {
            light,
            liquid,
            tint,
            material: Material {
                wash,
                frosted: liquid == 0,
                squircle: s.on("iphone_style", false),
                active: true,
            },
            wall,
            accent: 0xff0764c4,
            ink: 0,
            muted: 0,
            card: 0,
            line: 0,
            side: 0,
            side_rim: 0,
            field: 0,
            seg: 0,
            seg_on: 0,
            track: 0,
        };
        // Cards and the sidebar thin with the glass; selected states keep their fill.
        let inner =
            |argb| glass_ui::inner(argb, inner_level(liquid, solid, glass_ui::effects_on()));
        if light {
            Self {
                ink: 0xff1d1d1f,
                muted: 0xff252832,
                card: inner(0xc4ffffff),
                line: 0x1c000000,
                side: inner(0x68ffffff),
                side_rim: 0x18000000,
                field: 0x14000000,
                seg: 0x14000000,
                seg_on: 0xffffffff,
                track: 0xff7f8692,
                ..base
            }
        } else {
            Self {
                ink: 0xfff5f6fa,
                muted: 0xffeff3ff,
                card: inner(0x11ffffff),
                line: 0x1fffffff,
                side: inner(0x12ffffff),
                side_rim: 0x1cffffff,
                field: 0x1fffffff,
                seg: 0x1fffffff,
                seg_on: 0xff62666f,
                track: 0xff5a5f6b,
                ..base
            }
        }
    }
}
/// The moving wallpaper's picture tiles: how many, their size, and what a row of them takes.
pub const SCENES: usize = 7;
pub const TILE: [u32; 2] = [112, 70];
const TILES_ACROSS: u32 = 4;
const TILE_ROW: u32 = TILE[1] + 26;
pub const TILE_RADIUS: f32 = 10.;
/// Why the picked scene's tile has no picture; None while it is drawn, or when it has one.
pub fn no_picture(v: &View, scene: &str) -> Option<&'static str> {
    let Ctl::Choice(scenes, _) = catalog::row(catalog::find_row(catalog::SCENE)?).ctl else {
        return None;
    };
    let i = scenes.iter().position(|s| s.1 == scene)?;
    let empty = v.stills.get(i)?.as_ref()?.size[0] == 0;
    match scene {
        "velvet" if empty => Some("Velvet\u{2019}s picture is missing in this build"),
        "depth" if empty => Some("Needs a Windows picture that fills the screen"),
        _ => None,
    }
}
/// A tile's picture: packed premultiplied BGRA with round corners, and its size in pixels
/// (0 when its scene could not be drawn).
#[derive(Clone)]
pub struct Still {
    pub bgra: std::sync::Arc<[u8]>,
    pub size: [u32; 2],
}
#[derive(Default)]
pub struct View {
    /// The native box covers the edited field: draw neither its text nor the drawn caret.
    pub typing: bool,
    pub page: usize,
    /// The page could not be built: a plain message stands in its place.
    pub broken: bool,
    pub collapsed: bool,
    pub compare: bool,
    pub magnified: Option<usize>,
    pub query: String,
    pub awake_open: bool,
    pub velvet_result: Option<(&'static str, &'static str)>,
    pub release_result: Option<&'static str>,
    /// A button row's feedback: its key and a caption in place of the row's own.
    pub note: Option<(&'static str, &'static str)>,
    /// The shell could not register these shortcuts (as in `TOLD`).
    pub keys_taken: [bool; 5],
    /// A button or secret asked "sure?" once; the next click (or Enter) on it does it.
    pub armed: Option<&'static str>,
    pub island_preview: Option<&'static str>,
    pub island_undo: Option<String>,
    pub focus: Option<usize>,
    pub flash: Option<usize>,
    pub field: bool,
    /// A slider being dragged: id, live value and key (its row may be gone at the release).
    pub slider: Option<(usize, u32, &'static str)>,
    /// Display scale in percent, for previews drawn at the window's density (0 = 100).
    pub percent: u32,
    /// Pictures only: grow the window to show the whole page.
    pub tall: bool,
    /// Work area height in DIP the window must fit (0 = no limit).
    pub work_h: u32,
    /// A field being edited: its id, row and draft (a secret's draft is never shown).
    pub edit_failed: bool,
    pub edit: Option<(usize, &'static Row, String)>,
    /// The panel control under the pointer (sidebar row, close, clear).
    pub hover: Option<usize>,
    /// The blue pill is still on its way: the first and last sidebar row it can pass.
    pub riding: Option<(usize, usize)>,
    /// The window opens with its words; only the preview picture follows, in the place kept for
    /// it (`App::furnish`).
    pub bare: bool,
    /// Its very first frame: the glass alone, no words and nothing to press.
    pub plate: bool,
    /// Page change direction for the next build: +1 forward, -1 back, 0 none.
    pub slide: f32,
    /// The first-run setup is at this step (`catalog::SETUP`), on that step's page.
    pub setup: Option<usize>,
    /// The moving wallpaper's tiles, in the row's order; a plain tile until its picture is made.
    pub stills: [Option<Still>; SCENES],
    /// Counts the lists shown: another page, or a search begun on a scrolled one, is a new layer
    /// with a scroll of its own, so the old one leaves from where it stands.
    pub turn: usize,
}
impl View {
    /// The layers of the viewport and of the rows that scroll in it.
    pub fn list(&self) -> [usize; 2] {
        // Eight turns: a list is long gone before its key comes round.
        let view = LISTS + self.turn % 8 * 2;
        [view, view + 1]
    }
}
/// Fill of a hoverable panel control (`None`: it has no hover), so a direct tint and
/// the next rebuild agree. The selected sidebar row never shows hover.
pub fn hover_fill(t: &Theme, v: &View, id: usize) -> Option<u32> {
    let on = v.hover == Some(id);
    let selected = id == side_id(v.page) && v.query.trim().is_empty();
    Some(match id {
        CLOSE if t.light => [0x14000000, 0x24000000][on as usize],
        CLOSE => [0x1fffffff, 0x33ffffff][on as usize],
        CLEAR => t.muted & 0xffffff | [0x80000000, 0xb0000000][on as usize],
        100..1000 if id.is_multiple_of(10) && !selected && on => {
            if t.light {
                0x0f000000
            } else {
                0x14ffffff
            }
        }
        100..1000 if id.is_multiple_of(10) => 0,
        _ => return None,
    })
}
/// A control's fill under the pointer: a clear one gets the sidebar's wash, a translucent one
/// gets denser, a solid one lets a little of the glass through.
fn lift(fill: u32, light: bool) -> u32 {
    match fill >> 24 {
        0 if light => 0x0f000000,
        0 => 0x14ffffff,
        255 => fill & 0xffffff | 0xd9000000,
        a => fill & 0xffffff | (a + 0x14).min(255) << 24,
    }
}
/// A slider's value label (tabular digits, so a drag can repaint it in place).
pub fn slider_value(ui: &Ui, value: u32, unit: &str, ink: u32) -> Result<Node> {
    // Always 44 wide: a digit more or less repaints the sprite, no relayout.
    Ok(ui
        .label(&format!("{value} {unit}"), 12., 400, 44, true, ink)?
        .fixed_width(44, Align::Start)?)
}
/// How a list and its rows leave: 100 ms + 8 px.
const ROWS_GO: Appear = Appear {
    ms: 100.,
    offset: [-8., 0.],
    ..Appear::EXIT
};
/// A row at page-DIP `y` on a page change: 220 ms + 16 px slide, 30 ms per 48 px band (8 steps
/// at most), after `wait` ms.
pub fn row_in(y: u32, slide: f32, wait: f32) -> Appear {
    Appear {
        ms: 220.,
        delay: wait + (y / 48).min(8) as f32 * 30.,
        offset: [16. * slide, 0.],
        scale: 1.,
        ..Appear::ENTER
    }
}
/// The title, and the link under the picture, on their way in.
pub const LINK_IN: Appear = Appear {
    ms: 120.,
    scale: 1.,
    ..Appear::ENTER
};
const LINK_OUT: Appear = Appear {
    ms: 80.,
    scale: 1.,
    curve: glass_ui::Curve::Out,
    ..Appear::EXIT
};
fn rect(w: u32, h: u32, argb: u32, radius: f32) -> Result<Node> {
    Ok(Node::leaf(
        w.max(1),
        h.max(1),
        Paint::Rect {
            argb,
            radius,
            border: None,
        },
    )?)
}
fn ring(w: u32, h: u32, argb: u32, radius: f32) -> Result<Node> {
    Ok(Node::leaf(
        w,
        h,
        Paint::Rect {
            argb: 0,
            radius,
            border: Some(argb),
        },
    )?)
}
type Parts = Vec<(u32, u32, Node)>;
/// Labels cut short with an ellipsis since start; the picture run requires none.
pub static CUT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
type Build<'a> = Box<dyn Fn(&mut B) -> Result<u32> + 'a>;
struct B<'a> {
    ui: &'a Ui,
    t: Theme,
    nodes: Parts,
    hits: Vec<Hit>,
    /// Page rows: hover fill id, top and height (page DIP).
    rows: Vec<(usize, u32, u32)>,
    /// See `Frame::cards`.
    cards: Vec<usize>,
    scroll: bool,
    /// See `Frame::tints`.
    tints: Vec<(usize, usize, u32, u32)>,
}
impl B<'_> {
    fn put(&mut self, key: usize, x: u32, y: u32, node: Node) {
        self.nodes.push((x, y, node.keyed(key)))
    }
    /// A label at its natural width; one that must be cut to `max` is counted in `CUT`.
    fn label(&self, s: &str, size: f32, weight: i32, max: u32, ink: u32) -> Result<Node> {
        let natural = self.ui.label(s, size, weight, 8192, false, ink)?;
        if natural.size().0 <= max {
            return Ok(natural);
        }
        CUT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        Ok(self.ui.label(s, size, weight, max.max(1), false, ink)?)
    }
    /// Greedy word wrap to `max`; returns one label per line.
    fn wrap(&self, s: &str, size: f32, weight: i32, max: u32, ink: u32) -> Result<Vec<Node>> {
        if s.is_empty() {
            return Ok(vec![]);
        }
        let whole = self.label(s, size, weight, 8192, ink)?;
        if whole.size().0 <= max {
            return Ok(vec![whole]);
        }
        let mut lines = vec![];
        let mut line = String::new();
        for word in s.split(' ') {
            let next = if line.is_empty() {
                word.to_owned()
            } else {
                format!("{line} {word}")
            };
            if !line.is_empty()
                && self
                    .ui
                    .label(&next, size, weight, 8192, false, ink)?
                    .size()
                    .0
                    > max
            {
                lines.push(std::mem::replace(&mut line, word.to_owned()));
            } else {
                line = next;
            }
        }
        lines.push(line);
        lines
            .iter()
            .map(|l| self.label(l, size, weight, max, ink))
            .collect()
    }
    /// Text vertically centred in a band; returns its width.
    #[allow(clippy::too_many_arguments)]
    fn text(
        &mut self,
        key: usize,
        x: u32,
        y: u32,
        band: u32,
        s: &str,
        size: f32,
        weight: i32,
        max: u32,
        ink: u32,
    ) -> Result<u32> {
        if s.is_empty() {
            return Ok(0);
        }
        let n = self.label(s, size, weight, max, ink)?;
        let (w, h) = n.size();
        self.put(key, x, y + band.saturating_sub(h) / 2, n);
        Ok(w)
    }
    #[allow(clippy::too_many_arguments)]
    fn glyph(
        &mut self,
        key: usize,
        x: u32,
        y: u32,
        box_: u32,
        g: char,
        size: f32,
        ink: u32,
    ) -> Result<()> {
        let n = self.ui.symbol(g, size, ink)?;
        let (w, h) = n.size();
        self.put(
            key,
            x + box_.saturating_sub(w) / 2,
            y + box_.saturating_sub(h) / 2,
            n,
        );
        Ok(())
    }
    /// The button or segment `hit` lights its layer `layer` (now filled `rest`) under the pointer.
    fn tint(&mut self, hit: usize, layer: usize, rest: u32) {
        let hover = lift(rest, self.t.light);
        self.tints.push((hit, layer, rest, hover));
    }
    fn hit(&mut self, id: usize, r: [u32; 4], action: Action) {
        self.hits.push(Hit {
            id,
            r,
            scroll: self.scroll,
            action,
        })
    }
    fn tile(&mut self, key: usize, x: u32, y: u32, p: &catalog::Page) -> Result<()> {
        let fill = glass_sys::tint::hue(p.color, self.t.seg);
        let ink = glass_sys::tint::hue(0xffffffff, self.t.ink);
        self.put(key, x, y, rect(22, 22, fill, 6.)?.continuous(true));
        self.glyph(key + 1, x, y, 22, p.glyph, 13., ink)
    }
}
fn choice_widths(b: &B, options: &[(&str, &str)]) -> Result<u32> {
    let mut w = 0;
    for (label, _) in options {
        w = w.max(b.label(label, 12., 400, 400, b.t.ink)?.size().0);
    }
    Ok((w + 24).max(48))
}
/// The tail of `s` that fits `max`, after an ellipsis: an edit field shows where you type.
fn tail(b: &B, s: &str, max: u32) -> Result<String> {
    let fits = |t: &str| -> Result<bool> {
        Ok(b.ui.label(t, 13., 400, 8192, false, b.t.ink)?.size().0 <= max)
    };
    if fits(s)? {
        return Ok(s.into());
    }
    let chars: Vec<char> = s.chars().collect();
    let from = |k: usize| format!("\u{2026}{}", chars[k..].iter().collect::<String>());
    // The smallest cut that fits, by halving.
    let (mut lo, mut hi) = (1, chars.len());
    while lo < hi {
        let mid = (lo + hi) / 2;
        if fits(&from(mid))? {
            hi = mid
        } else {
            lo = mid + 1
        }
    }
    Ok(from(lo))
}
/// A field's text lines (at most eight) and whether it is being edited.
fn field_lines(
    b: &B,
    r: &Row,
    s: &Store,
    v: &View,
    id: usize,
    max: u32,
) -> Result<(Vec<Node>, bool)> {
    let t = b.t;
    let draft = v.edit.as_ref().filter(|e| e.0 == id).map(|e| e.2.as_str());
    let list = matches!(r.ctl, Ctl::List(_));
    let (text, ink) = match (draft, &r.ctl) {
        (Some(d), Ctl::Secret) => ("\u{2022}".repeat(d.chars().count()), t.ink),
        (Some(d), _) => (d.to_owned(), t.ink),
        // Adds to the list: the links themselves are never shown (the row above names their sites).
        (None, Ctl::Secret) if r.key == crate::facts::CALENDAR => {
            ("Paste a link\u{2026}".into(), t.muted)
        }
        (None, Ctl::Secret) if crate::extra::secret_saved(r.key) => ("Saved".into(), t.ink),
        (None, Ctl::Secret) => ("Not set".into(), t.muted),
        (None, _) => match crate::extra::draft(s, r) {
            d if d.is_empty() => ((if list { "None" } else { "Not set" }).into(), t.muted),
            d => (d, t.ink),
        },
    };
    if text.is_empty() {
        return Ok((vec![], draft.is_some()));
    }
    if list {
        let lines = b.wrap(&text, 13., 400, max, ink)?;
        let skip = if draft.is_some() {
            lines.len().saturating_sub(8)
        } else {
            0
        };
        return Ok((
            lines.into_iter().skip(skip).take(8).collect(),
            draft.is_some(),
        ));
    }
    let text = if draft.is_some() {
        tail(b, &text, max)?
    } else {
        text
    };
    // A long value is cut with an ellipsis by design; it is not counted in CUT.
    Ok((
        vec![b.ui.label(&text, 13., 400, max, false, ink)?],
        draft.is_some(),
    ))
}
/// Rows with nothing behind them right now: an empty calendar slot, an unreadable keyboard,
/// the key of a Grab that is not installed, what another moving wallpaper has.
pub(crate) fn hidden(r: &Row, s: &Store) -> bool {
    let scene = s.get(catalog::SCENE).unwrap_or("velvet");
    let of_scene = match r.key {
        "depth_motion" | "depth_clock" | "depth_subject" => Some("depth"),
        "velvet_preview" | "velvet_apply" | "velvet_accent" | "velvet_theme" => Some("velvet"),
        _ => None,
    };
    let slot = r
        .key
        .strip_prefix("calendar_")
        .is_some_and(|n| n.parse::<u8>().is_ok());
    slot && s.get(r.key).is_none_or(str::is_empty)
        || r.key == "calendar_clear"
            && (1..=8).all(|n| s.get(&format!("calendar_{n}")).is_none_or(str::is_empty))
        || r.key == "install_update" && s.get("about_update") != Some(crate::facts::WAITING)
        || r.key == "keyboard_light" && s.get(r.key).is_none()
        || r.key == "key_grab" && s.get(crate::store::GRAB).is_none()
        || r.key == "spotlight_clips_clear" && !s.on("spotlight_clips", false)
        || of_scene.is_some_and(|of| of != scene)
}
/// A settings row's default, for the rows "Reset this page" may change. Never Focus (live), the
/// sign-in task, the desktop wallpaper or hardware; never text, lists, keys or list orders.
fn default_of(r: &Row) -> Option<String> {
    if matches!(
        r.key,
        "focus" | "dnd" | "autostart" | "velvet_wallpaper" | catalog::SCENE | "keyboard_light"
    ) {
        return None;
    }
    let flag = |on: bool| if on { "1" } else { "0" };
    let def = match r.ctl {
        Ctl::Switch(def) | Ctl::Check(def) => flag(def).into(),
        Ctl::Ordered { switch, .. } => flag(switch?).into(),
        Ctl::Anim(_) => flag(true).into(),
        Ctl::Choice(_, def) => def.into(),
        Ctl::Slider { def, .. } => def.to_string(),
        Ctl::Colours => "default".into(),
        _ => return None,
    };
    Some(crate::store::profile_default(r.key).unwrap_or(def))
}
/// What "Reset this page" writes: only this page's keys whose value differs from the default.
pub fn page_defaults(s: &Store, page: usize) -> Vec<(&'static str, String)> {
    let mut out = vec![];
    for r in pages()[page].sections.iter().flat_map(|s| s.rows) {
        let Some(def) = default_of(r) else { continue };
        let differs = match r.ctl {
            Ctl::Switch(_) | Ctl::Check(_) | Ctl::Ordered { .. } | Ctl::Anim(_) => {
                s.on(r.key, def == "1") != (def == "1")
            }
            // An older file has a value without this key.
            _ if r.key == crate::LIQUID => Theme::saved_liquid(s).to_string() != def,
            _ => s.get(r.key).is_some_and(|v| v != def),
        };
        if differs {
            out.push((r.key, def));
        }
        if let Ctl::Anim(speed) = r.ctl
            && s.get(speed).is_some_and(|v| v != "1")
        {
            out.push((speed, "1".into()));
        }
    }
    out
}
const fn reset_row(title: &'static str) -> Row {
    Row {
        key: "reset_page",
        title,
        caption: "Only the settings on this page",
        ctl: Ctl::Button("Reset"),
    }
}
static RESET: [Row; 2] = [
    reset_row("Reset this page to defaults"),
    reset_row("Reset this page? Click again"),
];
/// "Remove all calendars" after its first click.
static CLEAR_ASKS: Row = Row {
    key: "calendar_clear",
    title: "Remove all calendars? Click again",
    caption: "",
    ctl: Ctl::Button("Remove"),
};
/// The hook lines while they show (`extra::ask_lines` is the caption); the next click copies.
static ASK_LINES: Row = Row {
    key: "ai_ask_lines",
    title: "Goes in Claude Code\u{2019}s settings.json, inside \"hooks\"",
    caption: "",
    ctl: Ctl::Button("Copy"),
};
/// A switch's track, knob and hit; the knob is the layer that stretches on press.
fn switch(
    b: &mut B,
    id: usize,
    x: u32,
    y: u32,
    r: &'static Row,
    on: bool,
    def: bool,
) -> Result<()> {
    let t = b.t;
    b.put(
        id,
        x,
        y,
        rect(40, 24, if on { t.accent } else { t.track }, 12.)?.accessible(r.title, Role::CheckBox),
    );
    b.put(
        id + 1,
        x + if on { 18 } else { 2 },
        y + 2,
        Node::leaf(
            20,
            20,
            Paint::Rect {
                argb: 0xffffffff,
                radius: 10.,
                border: Some(0x1f000000),
            },
        )?,
    );
    b.hit(id, [x, y, 40, 24], Action::Toggle(r.key, def, false));
    Ok(())
}
/// The shortcuts the shell tells of when it could not register them (glass keys.rs `told`): the
/// row, the end of the event's name, what the row says then.
pub const TOLD: [(&str, &str, &str); 5] = [
    (
        "key_control",
        "control",
        "Ctrl+Alt+C is held by another app. Tried again every 2 s",
    ),
    (
        "key_center",
        "center",
        "Ctrl+Alt+M is held by another app. Tried again every 2 s",
    ),
    (
        "key_pin",
        "pin",
        "Ctrl+Alt+K is held by another app. Tried again every 2 s",
    ),
    (
        "key_prompter",
        "prompter",
        "Ctrl+Alt+J is held by another app. Tried again every 2 s",
    ),
    (
        "key_pill",
        "pill",
        "Ctrl+Alt+X is held by another app. Tried again every 2 s",
    ),
];
/// The note of a row whose shortcut was refused (`taken`: as in `TOLD`).
fn taken_note(key: &str, on: bool, taken: [bool; 5]) -> Option<&'static str> {
    let i = TOLD.iter().position(|t| t.0 == key)?;
    (on && taken[i]).then_some(TOLD[i].2)
}
/// A row's parts at local coordinates, its height and its hits.
fn row(b: &mut B, id: usize, r: &'static Row, s: &Store, v: &View, w: u32) -> Result<u32> {
    let t = b.t;
    let r = match r.key {
        key if v.armed != Some(key) => r,
        "calendar_clear" => &CLEAR_ASKS,
        "ai_ask_lines" => &ASK_LINES,
        _ => r,
    };
    let mut info = Vec::new();
    let (mut ctl_w, ctl_h) = match r.ctl {
        Ctl::Switch(_) => (40, 24),
        Ctl::Check(_) => (0, 20),
        Ctl::Choice(..) if r.key == "keep_awake" => (146, 28),
        Ctl::Choice(o, _) => (o.len() as u32 * choice_widths(b, o)? + 4, 28),
        Ctl::Slider { .. } => (256, 24),
        Ctl::Colours => (10 * 24 + 9 * 8, 30),
        Ctl::Button(label) => (b.label(label, 13., 400, 200, t.ink)?.size().0 + 28, 28),
        Ctl::Info(text) => {
            let text = if text.is_empty() {
                s.get(r.key).filter(|v| !v.is_empty()).unwrap_or("Not set")
            } else {
                text
            };
            info = b.wrap(text, 13., 400, 240, t.muted)?;
            let width = info.iter().map(|line| line.size().0).max().unwrap_or(0);
            (width, 20 * info.len() as u32)
        }
        Ctl::Text(_) | Ctl::Secret => (240, 28),
        // Below the title, across the row.
        Ctl::List(_) => (0, 28),
        // Speed segments, a gap, the switch.
        Ctl::Anim(_) => (3 * choice_widths(b, &catalog::SPEEDS)? + 56, 28),
        // The up arrow, and the row's switch when it has one.
        Ctl::Ordered { switch, .. } => (28 + switch.map_or(0, |_| 48), 28),
    };
    let fixed = match r.key {
        "keep_awake" => Some(('\u{e708}', 0xff7155ab)),
        "anim_battery_simple" => Some(('\u{e9d9}', 0xff11786c)),
        "appearance_battery" => Some(('\u{e706}', 0xff995015)),
        "gfx_free_game" => Some(('\u{e950}', 0xff3262a4)),
        "memory" => Some(('\u{e9f5}', 0xff3262a4)),
        "release_panels" => Some(('\u{e898}', 0xff3262a4)),
        _ => crate::preview::fixed_icon(r.key),
    };
    let title_x = if fixed.is_some() {
        50
    } else if matches!(r.ctl, Ctl::Check(_)) {
        46
    } else {
        16
    };
    let title_w = b.label(r.title, 13., 400, 8192, t.ink)?.size().0;
    let colours = matches!(r.ctl, Ctl::Colours);
    let island = r.key == "bar_island_look";
    let scenes = r.key == catalog::SCENE;
    let wrap_choices =
        !scenes && (island || matches!(r.ctl, Ctl::Choice(o, _) if o.len() >= 5 && ctl_w > w - 32));
    let wide = island
        || scenes
        || matches!(r.ctl, Ctl::List(_))
        || matches!(r.ctl, Ctl::Choice(..)) && title_x + title_w + 24 + ctl_w + 16 > w;
    if wide {
        ctl_w = w - 32;
    }
    let mut field = if matches!(r.ctl, Ctl::Text(_) | Ctl::List(_) | Ctl::Secret) {
        Some(field_lines(b, r, s, v, id, ctl_w - 20)?)
    } else {
        None
    };
    let wide_h = match (&r.ctl, &field) {
        _ if island => 110,
        _ if scenes => (SCENES as u32).div_ceil(TILES_ACROSS) * TILE_ROW,
        _ if wrap_choices => 60,
        (Ctl::List(_), Some((lines, _))) => (10 + 18 * lines.len() as u32).max(28),
        _ => 28,
    };
    // Title and caption wrap beside the control (or across the row when it sits below).
    let max = if wide {
        w - 32
    } else {
        w - title_x - ctl_w - 32
    };
    let title = b.wrap(r.title, 13., 400, max, t.ink)?;
    let caption = if v.edit_failed && v.edit.as_ref().is_some_and(|e| e.0 == id) {
        b.wrap(
            "Not saved. Enter retries. Esc cancels.",
            11.,
            600,
            max,
            t.ink,
        )?
    } else {
        let until = (r.key == "focus")
            .then(|| crate::facts::focus_until(s, crate::facts::now_ticks()))
            .flatten();
        let city = s.get("weather_city").filter(|c| !c.is_empty());
        let follows = (r.key == "window_weather")
            .then(|| Some(format!("Follows the weather in {}", city?)))
            .flatten();
        let lines = std::ptr::eq(r, &ASK_LINES).then(crate::extra::ask_lines);
        let caption = if let Some(lines) = lines.as_deref() {
            lines
        } else if let Some((key, note)) = v.note
            && r.key == key
        {
            note
        } else if let Some(follows) = &follows {
            follows
        } else if r.key == "depth_subject" && s.on("depth_no_subject", false) {
            "No clear subject found. Draw a box around it"
        } else if let Some(msg) = taken_note(
            r.key,
            s.on(r.key, matches!(r.ctl, Ctl::Switch(true))),
            v.keys_taken,
        ) {
            msg
        } else if let Some(until) = &until {
            until
        } else if matches!(r.ctl, Ctl::Button(_)) && r.key.starts_with("calendar_") {
            // A slot's caption is its link's site.
            s.get(r.key).filter(|v| !v.is_empty()).unwrap_or(r.caption)
        } else if r.key == "release_panels" {
            v.release_result.unwrap_or(r.caption)
        } else if let Some((key, msg)) = v.velvet_result
            && r.key == key
        {
            msg
        } else if let Ctl::Choice(_, def) = r.ctl
            && scenes
            && let Some(why) = no_picture(v, s.get(r.key).unwrap_or(def))
        {
            why
        } else {
            r.caption
        };
        b.wrap(caption, 11., 400, max, t.muted)?
    };
    // The note keeps the caption's line count: the click that left the box must not land elsewhere.
    let lines = caption.len();
    let caption = if !v.edit_failed && draft_unsaved(s, v, id, r) {
        b.wrap("Not saved. Press Enter.", 11., 600, max, t.ink)?
    } else {
        caption
    };
    let lines = lines.max(caption.len()) as u32;
    let text_h = 18 * title.len() as u32 + if lines == 0 { 0 } else { 1 + 16 * lines };
    let base = if colours {
        68
    } else if !info.is_empty() {
        (text_h + 21).max(ctl_h + 16).max(44)
    } else {
        (text_h + 21).max(44)
    };
    let h = base + if wide { wide_h + 8 } else { 0 };
    if v.flash == Some(id) {
        b.put(
            id + 34,
            0,
            0,
            rect(w, h, t.accent & 0xffffff | 0x2e000000, 12.)?,
        );
    }
    if let Some((glyph, mut color)) = fixed {
        // The Dock switches mirror its tiles (app icons); the other rows' marks are decorative.
        let mut ink = 0xffffffff;
        if !r.key.starts_with("dock_fixed_") {
            color = glass_sys::tint::hue(color, t.seg);
            ink = glass_sys::tint::hue(ink, t.ink);
        }
        b.put(
            id + 36,
            16,
            (base - 24) / 2,
            rect(24, 24, color, 7.)?.continuous(true),
        );
        b.glyph(id + 37, 16, (base - 24) / 2, 24, glyph, 13., ink)?;
    }
    let mut ty = if colours { 20 } else { (base - text_h) / 2 };
    for (i, line) in title.into_iter().enumerate() {
        let lh = line.size().1;
        b.put(
            if i == 0 { id + 30 } else { line_key(id, i) },
            title_x,
            ty + 18_u32.saturating_sub(lh) / 2,
            line,
        );
        ty += 18;
    }
    ty += 1;
    for (i, line) in caption.into_iter().enumerate() {
        let lh = line.size().1;
        b.put(
            if i == 0 {
                id + 31
            } else {
                line_key(id, 100 + i)
            },
            title_x,
            ty + 16_u32.saturating_sub(lh) / 2,
            line,
        );
        ty += 16;
    }
    let (x, y) = if wide {
        (16, base - 4)
    } else if colours {
        (w - 16 - ctl_w, 14)
    } else {
        (w - 16 - ctl_w, (base - ctl_h) / 2)
    };
    match r.ctl {
        Ctl::Switch(def) => switch(b, id, x, y, r, s.on(r.key, def), def)?,
        // Segments laid out as a Choice's: the pill at +4 glides, each hit sits 12 past its label.
        Ctl::Anim(speed) => {
            switch(b, id, x + ctl_w - 40, y + 2, r, s.on(r.key, true), true)?;
            let seg = choice_widths(b, &catalog::SPEEDS)?;
            let current = s.get(speed).unwrap_or("1");
            let pick = catalog::SPEEDS
                .iter()
                .position(|o| o.1 == current)
                .unwrap_or(1) as u32;
            b.put(
                id + 3,
                x,
                y,
                rect(3 * seg + 4, 28, t.seg, 8.)?.continuous(true),
            );
            let mut words = vec![];
            for (i, (label, value)) in catalog::SPEEDS.iter().enumerate() {
                let sx = x + 2 + i as u32 * seg;
                let weight = if i as u32 == pick { 500 } else { 400 };
                let l = b.label(label, 12., weight, seg - 8, t.ink)?;
                let (lw, lh) = l.size();
                // A clear plate for the hover, under the pill.
                b.put(
                    id + 17 + i,
                    sx,
                    y + 2,
                    rect(seg, 24, 0, 6.)?
                        .accessible(&format!("{} speed: {label}", r.title), Role::Button),
                );
                words.push((sx + (seg - lw) / 2, y + 2 + (24 - lh) / 2, l));
                b.tint(id + 17 + i, id + 17 + i, 0);
                b.hit(id + 17 + i, [sx, y, seg, 28], Action::Set(speed, value));
            }
            b.put(
                id + 4,
                x + 2 + pick * seg,
                y + 2,
                glass_ui::drop_rim(rect(seg, 24, t.seg_on, 6.)?).continuous(true),
            );
            for (i, (x, y, l)) in words.into_iter().enumerate() {
                b.put(id + 5 + i, x, y, l);
            }
        }
        Ctl::Ordered { list, switch: own } => {
            if let Some(def) = own {
                switch(b, id, x + ctl_w - 40, y + 2, r, s.on(r.key, def), def)?;
            }
            let first = catalog::ordered(list, s.get(list)).first().map(|f| f.key);
            if first != Some(r.key) {
                let l = b.label("\u{2191}", 13., 400, 24, t.ink)?;
                let (lw, lh) = l.size();
                let fill = if t.light { 0x17000000 } else { 0x29ffffff };
                b.tint(id + 3, id + 3, fill);
                b.put(
                    id + 3,
                    x,
                    y,
                    rect(28, 28, fill, 8.)?
                        .continuous(true)
                        .accessible(&format!("Move {} up", r.title), Role::Button)
                        .with_children(vec![((28 - lw) / 2, (28 - lh) / 2, l.keyed(id + 4))])?,
                );
                b.hit(id + 3, [x, y, 28, 28], Action::Button(r.key));
            }
        }
        Ctl::Check(def) => {
            let on = s.on(r.key, def);
            let (bx, by) = (16, (h - 20) / 2);
            let fill = if on {
                t.accent
            } else if t.light {
                0x0a000000
            } else {
                0x14ffffff
            };
            let border = (!on).then_some(if t.light { 0x4d000000 } else { 0x66ffffff });
            b.put(
                id,
                bx,
                by,
                Node::leaf(
                    20,
                    20,
                    Paint::Rect {
                        argb: fill,
                        radius: 6.,
                        border,
                    },
                )?
                .accessible(r.title, Role::CheckBox),
            );
            if on {
                b.glyph(id + 1, bx, by, 20, '\u{e73e}', 12., 0xffffffff)?;
            }
            b.hit(id, [0, 0, w, h], Action::Toggle(r.key, def, true));
        }
        // Picture tiles: the wallpaper as each scene draws it now.
        Ctl::Choice(options, def) if scenes => {
            let current = s.get(r.key).unwrap_or(def);
            let pick = options.iter().position(|o| o.1 == current).unwrap_or(0);
            let [tw, th] = TILE;
            let gap = (ctl_w - TILES_ACROSS * tw) / (TILES_ACROSS - 1);
            let place = |i: usize| {
                let i = i as u32;
                (
                    x + i % TILES_ACROSS * (tw + gap),
                    y + 4 + i / TILES_ACROSS * TILE_ROW,
                )
            };
            for (i, (name, value)) in options.iter().enumerate() {
                let (tx, ty) = place(i);
                let mut parts = vec![];
                if let Some(still) = &v.stills[i] {
                    let picture = if still.size[0] == 0 {
                        b.ui.symbol('\u{eb9f}', 20., t.muted)?
                    } else {
                        Node::leaf(
                            tw,
                            th,
                            Paint::Image {
                                width: still.size[0],
                                height: still.size[1],
                                bgra: still.bgra.clone(),
                            },
                        )?
                    };
                    let (pw, ph) = picture.size();
                    parts.push((
                        tw.saturating_sub(pw) / 2,
                        th.saturating_sub(ph) / 2,
                        picture.keyed(id + 9 + i).entering(Appear {
                            ms: 150.,
                            scale: 1.,
                            ..Appear::ENTER
                        }),
                    ));
                }
                b.put(
                    id + 2 + i,
                    tx,
                    ty,
                    rect(tw, th, t.seg, TILE_RADIUS)?
                        .accessible(name, Role::Button)
                        .with_children(parts)?,
                );
                let weight = if i == pick { 600 } else { 400 };
                let label = b.label(name, 11., weight, tw, t.ink)?;
                let (lw, lh) = label.size();
                b.put(
                    id + 16 + i,
                    tx + (tw - lw) / 2,
                    ty + th + 4 + 16_u32.saturating_sub(lh) / 2,
                    label,
                );
                b.hit(id + 2 + i, [tx, ty, tw, th + 20], Action::Set(r.key, value));
            }
            let (tx, ty) = place(pick);
            let mark = Node::leaf(
                tw + 6,
                th + 6,
                Paint::Rect {
                    argb: 0,
                    radius: TILE_RADIUS + 3.,
                    border: Some(t.focus()),
                },
            )?;
            b.put(id + 1, tx - 3, ty - 3, mark);
        }
        Ctl::Choice(options, def) if r.key == "keep_awake" => {
            let selected = options
                .iter()
                .find(|o| Some(o.1) == s.get(r.key))
                .or_else(|| options.iter().find(|o| o.1 == def))
                .unwrap_or(&options[0]);
            let bg = if t.light { 0x17000000 } else { 0x29ffffff };
            let label = b.label(selected.0, 13., 400, ctl_w - 40, t.ink)?;
            b.tint(id, id, bg);
            b.put(
                id,
                x,
                y,
                rect(ctl_w, 28, bg, 9.)?
                    .accessible("Keep awake", Role::Button)
                    .with_children(vec![(12, (28 - label.size().1) / 2, label.keyed(id + 1))])?,
            );
            b.glyph(
                id + 28,
                x + ctl_w - 28,
                y + 2,
                24,
                if v.awake_open { '\u{e70e}' } else { '\u{e70d}' },
                12.,
                t.ink,
            )?;
            b.hit(id, [x, y, ctl_w, 28], Action::Button("awake_menu"));
            if v.awake_open {
                for (i, &(name, value)) in options.iter().enumerate() {
                    let sy = h + 8 + i as u32 * 36;
                    let label = b.label(name, 13., 400, ctl_w - 24, t.ink)?;
                    let fill = if value == selected.1 {
                        0x44000000 | (t.accent & 0xffffff)
                    } else {
                        bg
                    };
                    b.put(
                        id + 2 + i,
                        x,
                        sy,
                        rect(ctl_w, 28, fill, 8.)?
                            .accessible(name, Role::Button)
                            .with_children(vec![(
                                12,
                                (28 - label.size().1) / 2,
                                label.keyed(id + 14 + i),
                            )])?,
                    );
                    b.tint(id + 14 + i, id + 2 + i, fill);
                    b.hit(id + 14 + i, [x, sy, ctl_w, 28], Action::Set(r.key, value));
                }
                return Ok(h + 8 + options.len() as u32 * 36);
            }
        }
        Ctl::Choice(options, def) => {
            let n = options.len() as u32;
            let room = ctl_w - 4;
            let cols = if wrap_choices { n.div_ceil(2) } else { n };
            let equal = room / cols;
            // Keep equal segments where they fit. In wide rows reserve each
            // label's selected width, so picking a longer name never moves hits.
            let mut widths = vec![equal; options.len()];
            if wide && !wrap_choices {
                let mut total = 0;
                for ((label, _), width) in options.iter().zip(&mut widths) {
                    *width = b.label(label, 12., 500, 8192, t.ink)?.size().0;
                    total += *width;
                }
                if widths.iter().all(|w| *w + 8 <= equal) || total + n * 8 > room {
                    widths.fill(equal);
                } else {
                    let padding = room - total;
                    for (i, width) in widths.iter_mut().enumerate() {
                        *width += padding / n + u32::from((i as u32) < padding % n);
                    }
                }
            }
            let current = if island { v.island_preview } else { None }
                .or_else(|| s.get(r.key))
                .unwrap_or(def);
            let pick = options
                .iter()
                .position(|o| o.1 == current)
                .or_else(|| options.iter().position(|o| o.1 == def))
                .unwrap_or(0);
            let selected_y = y + 32 * (pick as u32 / cols);
            if wrap_choices {
                b.put(
                    id + 28,
                    x,
                    y + 32,
                    rect(ctl_w, 28, t.seg, 8.)?.continuous(true),
                );
                let tail = n - cols;
                widths[cols as usize..].fill(room / tail);
            }
            let offset: u32 = widths[pick / cols as usize * cols as usize..pick]
                .iter()
                .sum();
            b.put(id, x, y, rect(ctl_w, 28, t.seg, 8.)?.continuous(true));
            // The hover plates, then the pill, then the words.
            let mut words = vec![];
            let mut sx = x + 2;
            for (i, (label, value)) in options.iter().enumerate() {
                if i as u32 == cols {
                    sx = x + 2;
                }
                let y = y + 32 * (i as u32 / cols);
                let seg = widths[i];
                let l = b.label(
                    label,
                    12.,
                    if i == pick { 500 } else { 400 },
                    seg - 8,
                    t.ink,
                )?;
                let (lw, lh) = l.size();
                b.put(
                    id + 14 + i,
                    sx,
                    y + 2,
                    rect(seg, 24, 0, 6.)?.accessible(label, Role::Button),
                );
                words.push((sx + (seg - lw) / 2, y + 2 + (24 - lh) / 2, l));
                b.tint(id + 14 + i, id + 14 + i, 0);
                b.hit(id + 14 + i, [sx, y, seg, 28], Action::Set(r.key, value));
                sx += seg;
            }
            b.put(
                id + 1,
                x + 2 + offset,
                selected_y + 2,
                glass_ui::drop_rim(rect(widths[pick], 24, t.seg_on, 6.)?).continuous(true),
            );
            for (i, (x, y, l)) in words.into_iter().enumerate() {
                b.put(id + 2 + i, x, y, l);
            }
            if island {
                let top = y + 68;
                let pw = ctl_w - 158;
                let mut parts = vec![];
                for (left, width) in [(6, 46), (pw / 2 - 31, 62), (pw - 62, 56)] {
                    let ink = if current == "light" {
                        0xff1e293b
                    } else {
                        0xfff5f7ff
                    };
                    let (fill, rim) = match current {
                        "light" => (0xeaffffff, None),
                        "outlined" => (0x500c1424, Some(0xafffffff)),
                        "album" => (0xdd88404e, None),
                        "bare" => (0, None),
                        "bubbles" => (0x70293346, None),
                        _ => (0xdc10121c, None),
                    };
                    let mut content = vec![];
                    if current == "bubbles" && left == pw - 62 {
                        for k in 0..3 {
                            content.push((4 + 17 * k, 5, rect(13, 13, ink, 6.5)?));
                        }
                    } else {
                        content.push((8, 10, rect(width - 16, 3, ink, 1.5)?));
                    }
                    parts.push((
                        left,
                        8,
                        Node::leaf(
                            width,
                            22,
                            Paint::Rect {
                                argb: fill,
                                radius: 11.,
                                border: rim,
                            },
                        )?
                        .with_children(content)?,
                    ));
                }
                b.put(
                    id + 20,
                    x,
                    top,
                    rect(pw, 38, 0xff526781, 10.)?.with_children(parts)?,
                );
                for (i, name, action, enabled) in [
                    (
                        21,
                        "Undo",
                        "island_undo",
                        v.island_preview.is_some() || v.island_undo.is_some(),
                    ),
                    (22, "Apply", "island_apply", v.island_preview.is_some()),
                ] {
                    let left = x + pw + 8 + (i as u32 - 21) * 76;
                    let on = enabled && i == 22;
                    let label = b.label(
                        name,
                        12.,
                        500,
                        62,
                        if on {
                            0xffffffff
                        } else if enabled {
                            t.ink
                        } else {
                            t.muted
                        },
                    )?;
                    let (lw, lh) = label.size();
                    let fill = if on { t.accent } else { t.seg };
                    if enabled {
                        b.tint(id + i, id + i, fill);
                    }
                    b.put(
                        id + i,
                        left,
                        top + 5,
                        rect(70, 28, fill, 9.)?
                            .accessible(name, Role::Button)
                            .with_children(vec![(
                                (70 - lw) / 2,
                                28u32.saturating_sub(lh) / 2,
                                label,
                            )])?,
                    );
                    if enabled {
                        b.hit(id + i, [left, top + 5, 70, 28], Action::Button(action));
                    }
                }
            }
        }
        Ctl::Slider {
            min,
            max,
            def,
            unit,
        } => {
            let value = match v.slider {
                Some((d, val, _)) if d == id => val,
                _ if r.key == crate::LIQUID => t.liquid.into(),
                _ => s.get(r.key).and_then(|v| v.parse().ok()).unwrap_or(def),
            }
            .clamp(min, max);
            let f = (value - min) as f32 / (max - min) as f32;
            let sx = x + 56;
            let label = slider_value(b.ui, value, unit, t.muted)?;
            let lh = label.size().1;
            b.put(id + 4, x, y + 24_u32.saturating_sub(lh) / 2, label);
            b.put(
                id + 1,
                sx,
                y + 10,
                rect(200, 4, t.track & 0xffffff | 0x66000000, 2.)?,
            );
            b.put(
                id + 2,
                sx,
                y + 10,
                rect(200, 4, t.accent, 2.)?.filled((10. + f * 180.) / 200.)?,
            );
            b.put(
                id,
                sx,
                y,
                Node::leaf(200, 24, Paint::Empty)?.accessible(r.title, Role::Slider),
            );
            b.put(
                id + 3,
                sx + (f * 180.).round() as u32,
                y + 2,
                Node::leaf(
                    20,
                    20,
                    Paint::Rect {
                        argb: 0xffffffff,
                        radius: 10.,
                        border: Some(0x2e000000),
                    },
                )?,
            );
            b.hit(id, [sx, y, 200, 24], Action::Slider(r.key, min, max));
        }
        Ctl::Colours => {
            let current = s.get(r.key).unwrap_or("default");
            b.put(id, x, y, Node::leaf(ctl_w, 30, Paint::Empty)?);
            for (i, (name, value)) in COLOURS.iter().enumerate() {
                let sx = x + i as u32 * 32;
                let fill = match *value {
                    "default" => {
                        if t.light {
                            0xffeceef2
                        } else {
                            0xff3a3d45
                        }
                    }
                    v => 0xff000000 | glass_core::glass_color(v),
                };
                b.put(
                    id + 2 + i,
                    sx,
                    y + 3,
                    Node::leaf(
                        24,
                        24,
                        Paint::Rect {
                            argb: fill,
                            radius: 12.,
                            border: Some(if t.light { 0x33000000 } else { 0x40ffffff }),
                        },
                    )?
                    .accessible(name, Role::Button),
                );
                if *value == current {
                    b.put(id + 1, sx - 3, y, ring(30, 30, t.focus(), 15.)?);
                }
                b.hit(id + 2 + i, [sx - 3, y, 30, 30], Action::Set(r.key, value));
            }
            // The selected colour's name, centred under its swatch; it glides with the ring.
            let pick = COLOURS.iter().position(|c| c.1 == current).unwrap_or(0);
            let name = b.label(COLOURS[pick].0, 11., 500, ctl_w, t.muted)?;
            let lw = name.size().0;
            let cx = x + pick as u32 * 32 + 12;
            let nx = cx
                .saturating_sub(lw / 2)
                .clamp(x, x + ctl_w - lw.min(ctl_w));
            b.put(id + 31, nx, y + 33, name);
        }
        Ctl::Button(label) => {
            let l = b.label(label, 13., 400, 200, t.ink)?;
            let (lw, lh) = l.size();
            let fill = if t.light { 0x17000000 } else { 0x29ffffff };
            b.tint(id, id, fill);
            b.put(
                id,
                x,
                y,
                rect(lw + 28, 28, fill, 8.)?
                    .continuous(true)
                    .accessible(r.title, Role::Button)
                    .with_children(vec![(14, (28 - lh) / 2, l.keyed(id + 1))])?,
            );
            b.hit(id, [x, y, lw + 28, 28], Action::Button(r.key));
        }
        Ctl::Info(_) => {
            for (i, line) in info.into_iter().enumerate() {
                let (lw, lh) = line.size();
                b.put(
                    if i == 0 { id } else { line_key(id, 200 + i) },
                    x + ctl_w - lw,
                    y + i as u32 * 20 + 20_u32.saturating_sub(lh) / 2,
                    line,
                );
            }
        }
        Ctl::Text(_) | Ctl::List(_) | Ctl::Secret => {
            let (lines, editing) = field.take().unwrap_or_default();
            let fh = if wide { wide_h } else { 28 };
            b.put(
                id,
                x,
                y,
                rect(ctl_w, fh, t.field, 8.)?
                    .continuous(true)
                    .accessible(r.title, Role::Button),
            );
            if editing {
                b.put(id + 1, x, y, ring(ctl_w, fh, t.focus(), 8.)?);
            }
            let mut caret = (x + 10, y + 6);
            // Under the native box the lines only keep the row's height.
            let under_box = editing && v.typing;
            let shown = if under_box { 0 } else { lines.len() };
            for (i, line) in lines.into_iter().take(shown).enumerate() {
                let (lw, lh) = line.size();
                let ly = y + 5 + 18 * i as u32;
                caret = (x + 11 + lw, ly + 1);
                b.put(id + 2 + i, x + 10, ly + 18_u32.saturating_sub(lh) / 2, line);
            }
            if editing && !under_box {
                b.put(id + 12, caret.0, caret.1, rect(2, 16, t.accent, 1.)?);
            }
            b.hit(id, [x, y, ctl_w, fh], Action::Edit(r));
        }
    }
    Ok(h)
}
/// The open field holds something the settings don't: only Enter or a click elsewhere saves it.
pub(crate) fn draft_unsaved(s: &Store, v: &View, id: usize, r: &Row) -> bool {
    !v.typing
        && v.edit
            .as_ref()
            .is_some_and(|e| e.0 == id && e.2 != crate::extra::draft(s, r))
}
/// A grouped card: header, rounded background, rows with inset separators.
fn card(
    b: &mut B,
    key: usize,
    y: &mut u32,
    header: &str,
    rows: Vec<(usize, Build<'_>)>,
) -> Result<()> {
    let t = b.t;
    if !header.is_empty() {
        b.text(key + 1, 8, *y, 18, header, 13., 600, CW - 16, t.muted)?;
        *y += 26;
    }
    let start = b.nodes.len();
    b.put(key, 0, *y, rect(CW, 1, t.card, 12.)?);
    let mut top = 0;
    let n = rows.len();
    for (i, (id, build)) in rows.into_iter().enumerate() {
        let mut inner = B {
            ui: b.ui,
            t,
            nodes: vec![],
            hits: vec![],
            rows: vec![],
            cards: vec![],
            scroll: b.scroll,
            tints: vec![],
        };
        let h = build(&mut inner)?;
        // Hover fill behind the row (inset, so the card's corners stay clean).
        b.put(id + 39, 6, *y + top + 1, rect(CW - 12, h - 2, 0, 8.)?);
        b.rows.push((id + 39, *y + top, h));
        for (x, ly, node) in inner.nodes {
            b.nodes.push((x, *y + top + ly, node));
        }
        b.tints.extend(inner.tints);
        for mut hit in inner.hits {
            hit.r[1] += *y + top;
            b.hits.push(hit);
        }
        top += h;
        if i + 1 < n {
            b.put(id + 33, 16, *y + top, rect(CW - 32, 1, t.line, 0.)?);
        }
    }
    b.nodes[start].2 = rect(CW, top, t.card, 17.)?.continuous(true).keyed(key);
    b.cards.push(key);
    *y += top + 16;
    Ok(())
}
const fn step_row(title: &'static str, label: &'static str) -> Row {
    Row {
        key: "setup_next",
        title,
        caption: "Or pick a page on the left to stop",
        ctl: Ctl::Button(label),
    }
}
static STEPS: [Row; 4] = [
    step_row("Step 1 of 4", "Next"),
    step_row("Step 2 of 4", "Next"),
    step_row("Step 3 of 4", "Next"),
    step_row("Step 4 of 4", "Done"),
];
static PLANS: Row = Row {
    key: "open_modepicker",
    title: "Power plans",
    caption: "Speed, fans and heat for each",
    ctl: Ctl::Button("Open ModePicker"),
};
/// The first-run setup's step under its page's picture: a question, the page's own row (under its
/// own id, so nothing else has to know it), and Next.
fn setup_body(b: &mut B, s: &Store, v: &View, step: usize) -> Result<u32> {
    let ask = &catalog::SETUP[step];
    let mut y = 0;
    // The last ids of the page: no page has this many rows.
    let base = row_base(v.page, 97);
    b.text(base + 1, 8, y, 26, ask.title, 17., 600, CW - 16, b.t.ink)?;
    y += 28;
    b.text(base + 2, 8, y, 18, ask.text, 13., 400, CW - 16, b.t.muted)?;
    y += 30;
    let mut rows = pages()[v.page].sections.iter().flat_map(|s| s.rows);
    let (n, r) = (rows.by_ref().enumerate())
        .find(|(_, r)| r.key == ask.key)
        .unwrap_or((98, &PLANS));
    let id = row_base(v.page, n);
    let next = &STEPS[step];
    for (i, (id, r)) in [(id, r), (row_base(v.page, 99), next)]
        .into_iter()
        .enumerate()
    {
        let build: Build = Box::new(move |b: &mut B| row(b, id, r, s, v, CW));
        card(b, base + 10 + i * 2, &mut y, "", vec![(id, build)])?;
    }
    Ok(y)
}
/// A test page's `words`: it fails to build.
#[cfg(test)]
pub(crate) const UNBUILDABLE: &str = "unbuildable";
fn page_body(b: &mut B, s: &Store, v: &View) -> Result<u32> {
    let mut y = 0;
    let query = v.query.trim();
    if v.broken && query.is_empty() {
        b.text(
            299_003,
            8,
            40,
            24,
            "This page can\u{2019}t be shown.",
            15.,
            600,
            CW - 16,
            b.t.muted,
        )?;
        return Ok(200);
    }
    if !query.is_empty() {
        let mut found = catalog::search(query);
        found.retain(|&f| f.section == catalog::PAGE || !hidden(catalog::row(f), s));
        if found.is_empty() {
            let t = b.t;
            b.text(
                299_002,
                0,
                120,
                24,
                &format!("No Results for \u{201c}{query}\u{201d}"),
                15.,
                600,
                CW,
                t.muted,
            )?;
            let (w, _) = b.nodes.last().map(|n| n.2.size()).unwrap_or_default();
            if let Some(last) = b.nodes.last_mut() {
                last.0 = (CW - w) / 2;
            }
            return Ok(200);
        }
        let rows = found
            .iter()
            .enumerate()
            .map(|(i, &f)| {
                // (A list that left from below its top has keys of its own, so it fades whole.)
                let id = RESULT + v.turn % 8 * 100_000 + i * 40;
                let build: Build = Box::new(move |b: &mut B| {
                    let t = b.t;
                    let page = &pages()[f.page];
                    let page_only = f.section == catalog::PAGE;
                    if v.flash == Some(id) {
                        b.put(
                            id + 34,
                            0,
                            0,
                            rect(CW, 52, t.accent & 0xffffff | 0x2e000000, 12.)?,
                        );
                    }
                    // The row's parts go in one layer under `id`, so a press scales the row.
                    let start = b.nodes.len();
                    b.tile(id + 1, 16, 15, page)?;
                    let title = catalog::title(f);
                    b.text(id + 30, 50, 8, 18, title, 13., 400, CW - 100, t.ink)?;
                    let section = if page_only {
                        ""
                    } else {
                        page.sections[f.section].header
                    };
                    let path = if page_only {
                        "Settings page".to_owned()
                    } else if section.is_empty() {
                        page.name.to_owned()
                    } else {
                        format!("{} \u{203a} {section}", page.name)
                    };
                    b.text(id + 31, 50, 27, 16, &path, 11., 400, CW - 100, t.muted)?;
                    b.glyph(id + 3, CW - 36, 16, 20, '\u{e76c}', 10., t.muted)?;
                    let parts: Parts = b.nodes.drain(start..).collect();
                    b.put(
                        id,
                        0,
                        0,
                        Node::leaf(CW, 52, Paint::Empty)?
                            .with_children(parts)?
                            .accessible(title, Role::Button),
                    );
                    b.hit(id, [0, 0, CW, 52], Action::Open(f));
                    Ok(52)
                });
                (id, build)
            })
            .collect();
        let header = if found.len() == 1 {
            "1 Result".to_owned()
        } else {
            format!("{} Results", found.len())
        };
        card(b, 299_100 + v.turn % 8 * 2, &mut y, &header, rows)?;
        return Ok(y);
    }
    if let Some(step) = v.setup {
        return setup_body(b, s, v, step);
    }
    let page = &pages()[v.page];
    #[cfg(test)]
    if page.words == UNBUILDABLE {
        // A key used twice: the engine refuses the whole tree.
        b.put(1, 0, 0, rect(1, 1, 0, 0.)?);
        b.put(1, 0, 0, rect(1, 1, 0, 0.)?);
    }
    let mut n = 0;
    for (si, section) in page.sections.iter().enumerate() {
        // Ids come from the catalogue place, so a moved row keeps its own and glides there.
        let mut shown: Vec<(usize, &'static Row)> = section
            .rows
            .iter()
            .map(|r| {
                n += 1;
                (row_base(v.page, n - 1), r)
            })
            .filter(|(_, r)| !hidden(r, s))
            .collect();
        if let Some(list) = shown.iter().find_map(|(_, r)| match r.ctl {
            Ctl::Ordered { list, .. } => Some(list),
            _ => None,
        }) {
            let order = catalog::ordered(list, s.get(list));
            // Rows outside the list (your own folder) stay first.
            shown.sort_by_key(|(_, r)| {
                order
                    .iter()
                    .position(|o| o.key == r.key)
                    .map_or(0, |i| i + 1)
            });
        }
        if shown.is_empty() {
            continue;
        }
        let rows = shown
            .into_iter()
            .map(|(id, r)| {
                let build: Build = Box::new(move |b: &mut B| row(b, id, r, s, v, CW));
                (id, build)
            })
            .collect();
        card(
            b,
            200_000 + v.page * 100 + si * 2,
            &mut y,
            section.header,
            rows,
        )?;
    }
    if page
        .sections
        .iter()
        .flat_map(|s| s.rows)
        .any(|r| default_of(r).is_some())
    {
        let id = row_base(v.page, n);
        let r = &RESET[usize::from(v.armed == Some("reset_page"))];
        let build: Build = Box::new(move |b: &mut B| row(b, id, r, s, v, CW));
        let key = 200_000 + v.page * 100 + page.sections.len() * 2;
        card(b, key, &mut y, "", vec![(id, build)])?;
    }
    Ok(y)
}
/// Position of a catalogue row's control id, for search jumps.
pub fn row_id(f: Found) -> usize {
    let page = &pages()[f.page];
    let n: usize = page.sections[..f.section]
        .iter()
        .map(|s| s.rows.len())
        .sum::<usize>()
        + f.row;
    row_base(f.page, n)
}
pub fn frame(ui: &Ui, t: Theme, s: &Store, v: &View, warn: bool) -> Result<Frame> {
    // The page first: its height sets the panel height in picture mode.
    let mut body = B {
        ui,
        t,
        nodes: vec![],
        hits: vec![],
        rows: vec![],
        cards: vec![],
        scroll: true,
        tints: vec![],
    };
    let height = if v.plate {
        0
    } else {
        page_body(&mut body, s, v)?
    };
    // Extra pages make the sidebar longer than the usual window: grow to fit it.
    // On a short screen the window stops at the work area and the sidebar rows tighten (26..32).
    let groups = pages().iter().skip(1).filter(|p| p.group).count() as u32;
    let fixed = 60 + 12 * groups + 8;
    let cap = match v.work_h {
        0 => u32::MAX,
        h => h.saturating_sub(2 * M).max(TOP + 120),
    };
    let step = (cap.saturating_sub(fixed) / pages().len().max(1) as u32).clamp(26, 32);
    let side_h = fixed + step * pages().len() as u32;
    // The sidebar at 26 px rows is the floor: below it the window can't shrink further.
    let browsing = v.query.trim().is_empty();
    let pictured = browsing && !v.collapsed && !v.broken;
    let scene = scene(t, s, v);
    let preview = if pictured && !v.bare {
        crate::preview::for_page(
            ui,
            &scene,
            s,
            pages()[v.page].name,
            v.percent.max(100),
            v.island_preview,
        )
        .unwrap_or_default()
    } else {
        None
    };
    let tall = match &preview {
        Some(n) => Some(n.node.size().1),
        None if pictured && v.bare => {
            crate::preview::height(ui, &scene, s, pages()[v.page].name, v.island_preview).ok()
        }
        None => None,
    };
    let top = TOP + tall.map_or(0, |h| h + 16);
    let panel_h = if v.tall { (top + height + 8).max(H) } else { H }
        .min(cap)
        .max(side_h);
    let view = panel_h - top - 8;
    let mut b = B {
        ui,
        t,
        nodes: vec![],
        hits: body.hits,
        rows: vec![],
        cards: vec![],
        scroll: false,
        tints: body.tints,
    };
    let mut tiles = Vec::new();
    let (mut link_id, mut hint_id) = (None, None);
    let title_id = if browsing { TITLES + v.turn % 8 } else { TITLE };
    let mut parts = vec![title_id];
    if let Some(h) = tall.filter(|_| v.bare) {
        let blank = rect(CW, h, t.card, 17.)?.continuous(true).leaving(Appear {
            ms: 220.,
            ..Appear::EXIT
        });
        b.put(BLANK, CX, TOP, blank);
    }
    if let Some(preview) = preview {
        let (w, h) = preview.node.size();
        let (n, hint) = if v.compare {
            (1, "Restore backdrop")
        } else if t.light {
            (2, "Try dark backdrop")
        } else {
            (3, "Try light backdrop")
        };
        let x = CX + (CW - w) / 2;
        tiles = preview.tiles;
        parts.extend(preview.node.key());
        // A desktop-sized image is a region, not a pressable control. Give
        // its caption the button layer so pressing anywhere scales the hint
        // without disturbing the Dock hover springs inside the picture.
        let frame = Node::leaf(w, h, Paint::Empty)?.with_children(vec![(0, 0, preview.node)])?;
        b.put(PREVIEW, x, TOP, frame);
        let link_key = LINK + h as usize;
        b.hit(
            link_key,
            [x, TOP, w, h + 16],
            Action::Button("compare_preview"),
        );
        // Put the hint below the preview, clear of the side Dock and the full-width bar.
        // Each wording is a layer of its own: the old one is gone before the new one comes.
        let label = (b.label(hint, 11., 500, 142, t.muted)?)
            .keyed(link_key + 1000 * n)
            .entering(LINK_IN)
            .leaving(LINK_OUT);
        let (lw, lh) = label.size();
        let link = Node::leaf(142, lh, Paint::Empty)?
            .accessible(hint, Role::Button)
            .entering(LINK_IN)
            .leaving(LINK_OUT)
            .with_children(vec![(142 - lw, 0, label)])?;
        let y = TOP + h + 16_u32.saturating_sub(lh) / 2;
        b.put(link_key, CX + CW - 142, y, link);
        (link_id, hint_id) = (Some(link_key), Some(link_key + 1000 * n));
        parts.push(link_key);
    }
    if browsing && !warn {
        let title = if v.collapsed {
            "Show preview"
        } else {
            "Hide preview"
        };
        let label = b.label(title, 12., 500, 108, t.ink)?;
        let (w, h) = label.size();
        b.put(
            25,
            W - 174,
            17,
            rect(116, 30, t.field, 15.)?
                .accessible(title, Role::Button)
                .with_children(vec![((116 - w) / 2, (30 - h) / 2, label)])?,
        );
        b.tint(25, 25, t.field);
        b.hit(25, [W - 174, 17, 116, 30], Action::Button("toggle_preview"));
    }
    // Sidebar: an inset glass pane, concentric with the window (22 - 8 = 14).
    b.put(
        SIDE,
        SIDE_X,
        8,
        Node::leaf(
            SIDE_W,
            panel_h - 16,
            Paint::Rect {
                argb: t.side,
                radius: 14.,
                border: Some(t.side_rim),
            },
        )?
        .continuous(true),
    );
    b.put(
        FIELD,
        ROW_X,
        16,
        rect(ROW_W, 32, t.field, 8.)?
            .continuous(true)
            .accessible("Search", Role::Button),
    );
    b.glyph(6, ROW_X + 8, 16, 32, '\u{e721}', 12., t.muted)?;
    let shown = if v.query.is_empty() {
        "Search"
    } else {
        v.query.as_str()
    };
    let tw = b.text(
        7,
        ROW_X + 32,
        16,
        32,
        shown,
        13.,
        400,
        ROW_W - 64,
        if v.query.is_empty() { t.muted } else { t.ink },
    )?;
    if v.field {
        let x = if v.query.is_empty() {
            ROW_X + 32
        } else {
            ROW_X + 33 + tw
        };
        b.put(11, x, 24, rect(2, 16, t.accent, 1.)?);
    }
    b.hit(FIELD, [ROW_X, 16, ROW_W, 32], Action::Field);
    if !v.query.is_empty() {
        b.put(
            CLEAR,
            ROW_X + ROW_W - 26,
            24,
            rect(16, 16, hover_fill(&t, v, CLEAR).unwrap_or(0), 8.)?
                .accessible("Clear search", Role::Button),
        );
        b.glyph(
            14,
            ROW_X + ROW_W - 26,
            24,
            16,
            '\u{e711}',
            7.,
            if t.light { 0xffffffff } else { 0xff1d1d1f },
        )?;
        b.hit(CLEAR, [ROW_X + ROW_W - 30, 16, 30, 32], Action::Clear);
    }
    // The pill goes in first: gliding to another row it passes under the names.
    let row_y = |page: usize| {
        let groups = pages()[1..=page].iter().filter(|p| p.group).count() as u32;
        60 + step * page as u32 + 12 * groups
    };
    let shown = if v.query.trim().is_empty() {
        t.accent
    } else {
        t.field
    };
    b.put(
        SEL,
        ROW_X,
        row_y(v.page),
        rect(ROW_W, step, shown, 8.)?.continuous(true),
    );
    for (i, p) in pages().iter().enumerate() {
        let y = row_y(i);
        let id = side_id(i);
        let selected = i == v.page && v.query.trim().is_empty();
        // White only reads on the pill: a name keeps its ink until the pill is there.
        let ink = if selected && v.riding.is_none() {
            0xffffffff
        } else {
            t.ink
        };
        // Tile and name ride inside the row so hover tints and press scales it whole.
        let start = b.nodes.len();
        b.tile(id + 1, 8, (step - 22) / 2, p)?;
        b.text(
            id + 3,
            40,
            0,
            step,
            p.name,
            13.,
            if selected { 600 } else { 400 },
            ROW_W - 48,
            ink,
        )?;
        let inner = b.nodes.split_off(start);
        b.put(
            id,
            ROW_X,
            y,
            rect(ROW_W, step, hover_fill(&t, v, id).unwrap_or(0), 8.)?
                .continuous(true)
                .accessible(p.name, Role::Button)
                .with_children(inner)?,
        );
        b.hit(id, [ROW_X, y, ROW_W, step], Action::Page(i));
    }
    if let Some((first, last)) = v.riding.filter(|_| browsing) {
        // Always the whole column, so nothing in it moves when the next click comes early.
        let (top, w) = (row_y(0), ROW_W - 48);
        // It also covers the light ring around the dark names below.
        const HALO: u32 = 4;
        let mut names = vec![];
        for (i, p) in pages().iter().enumerate().take(last + 1).skip(first) {
            let weight = if i == v.page { 600 } else { 400 };
            let name = b.label(p.name, 13., weight, w, 0xffffffff)?;
            let y = row_y(i) - top + step.saturating_sub(name.size().1) / 2;
            let name = name.keyed(side_id(i) + 5).entering(Appear::NONE);
            names.push((HALO, y, name.leaving(Appear::NONE)));
        }
        let column = rect(
            w + HALO,
            row_y(pages().len() - 1) + step - top,
            t.accent,
            0.,
        )?
        .entering(Appear::NONE)
        .leaving(Appear::NONE)
        .with_children(names)?;
        b.put(RIDE, ROW_X + 40 - HALO, top, column);
    }
    // Header: the page title on the content's left edge, close on the right.
    let title = match v.setup {
        _ if !v.query.trim().is_empty() => "Search",
        Some(_) => "First-run setup",
        None => pages()[v.page].name,
    };
    let title = (b.label(title, 20., 600, CW - 165, t.ink)?)
        .entering(LINK_IN)
        .leaving(LINK_OUT);
    let y = 16 + 32_u32.saturating_sub(title.size().1) / 2;
    b.put(title_id, CX, y, title);
    if warn {
        b.hit(WARN, [CX + 350, 16, 116, 32], Action::Button("retry_write"));
        b.text(
            WARN,
            CX + 350,
            16,
            32,
            "Not saved · Retry",
            11.,
            500,
            220,
            if t.light { 0xffb3261e } else { 0xffff8a80 },
        )?;
    }
    b.put(
        CLOSE,
        W - 44,
        18,
        rect(28, 28, hover_fill(&t, v, CLOSE).unwrap_or(0), 14.)?.accessible("Close", Role::Button),
    );
    b.glyph(18, W - 44, 18, 28, '\u{e711}', 10., t.ink)?;
    b.hit(CLOSE, [W - 48, 14, 36, 36], Action::Close);
    // Keyboard focus ring, in the layer that owns the focused control.
    let mut page_nodes = body.nodes;
    if let Some(focus) = v.focus
        && let Some(h) = b.hits.iter().find(|h| h.id == focus)
    {
        let [x, y, w, hh] = h.r;
        let (x, y) = (x.saturating_sub(2), y.saturating_sub(2));
        let w = (w + 4).min(if h.scroll { CW } else { W } - x);
        let node = ring(
            w,
            hh + 4,
            t.focus(),
            if hh >= 32 { 10. } else { (hh as f32 + 4.) / 2. },
        )?;
        if h.scroll {
            page_nodes.push((x, y, node.keyed(RING_CONTENT)));
        } else {
            b.put(RING_SIDE, x, y, node);
        }
    }
    let list = (page_nodes.iter())
        .filter_map(|(_, y, n)| Some((n.key()?, *y)))
        .collect();
    let page_nodes = page_nodes
        .into_iter()
        .map(|(x, y, n)| (x, y, n.leaving(ROWS_GO)))
        .collect();
    let [view_id, rows_id] = v.list();
    let rows = Node::leaf(CW, height.max(view), Paint::Empty)?
        .keyed(rows_id)
        .with_children(page_nodes)?
        .viewport(view)?
        .keyed(view_id)
        .entering(if v.slide == 0. {
            Appear {
                scale: 1.,
                ..Appear::ENTER
            }
        } else {
            // Its rows come one after the other (`App::draw`).
            Appear::NONE
        })
        .leaving(ROWS_GO);
    b.nodes.push((CX, top, rows));
    if v.plate {
        let glass = [SIDE, FIELD, view_id].map(Some);
        b.nodes.retain(|(_, _, n)| glass.contains(&n.key()));
        b.hits.clear();
    }
    let glass = Node::leaf(
        W,
        panel_h,
        Paint::Rect {
            argb: t.tint,
            radius: 22.,
            border: Some(if t.light { 0x99ffffff } else { 0x40ffffff }),
        },
    )?
    .keyed(PANEL)
    .continuous(true)
    .material(t.material)
    .with_children(b.nodes)?;
    let shell = vec![
        (
            M - glass_ui::SHADOW_REACH,
            M - glass_ui::SHADOW_REACH + glass_ui::SHADOW_DROP,
            Node::shadow(W, panel_h, 22.)?.continuous(true).keyed(20),
        ),
        (M, M, glass),
    ];
    let tree = Node::leaf(W + 2 * M, panel_h + 2 * M, Paint::Empty)?
        .keyed(ROOT)
        .transparent()
        .with_children(shell)?;
    Ok(Frame {
        tints: b.tints,
        tiles,
        cards: body.cards,
        tree,
        hits: b.hits,
        height,
        top,
        view,
        panel_h,
        list,
        link: link_id,
        hint: hint_id,
        parts,
        rows: body.rows,
    })
}

#[test]
fn all_choice_labels_fit_selected_and_unselected() -> Result<()> {
    use std::sync::atomic::Ordering;
    let ui = Ui::new_proof()?;
    let root = crate::fixture_root("choice-labels")?;
    let mut store = Store::open(&root, None)?;
    crate::facts::fill(&mut store, false);
    let t = Theme::new(&store, 0x182233);
    let mut cuts = Vec::new();
    for (page, p) in pages().iter().enumerate() {
        let v = View {
            page,
            percent: 200,
            work_h: 870,
            ..Default::default()
        };
        let before = CUT.load(Ordering::Relaxed);
        let tree = frame(&ui, t, &store, &v, false)?.tree;
        if CUT.load(Ordering::Relaxed) != before {
            cuts.push(p.name);
        }
        for r in p.sections.iter().flat_map(|s| s.rows) {
            if let Ctl::Slider { min, max, unit, .. } = r.ctl {
                for value in [min, max] {
                    if ui
                        .label(&format!("{value} {unit}"), 12., 400, 8192, true, t.muted)?
                        .size()
                        .0
                        > 44
                    {
                        cuts.push(r.key);
                    }
                }
            }
            let Ctl::Choice(options, _) = r.ctl else {
                continue;
            };
            for (_, value) in options {
                store.show(r.key, (*value).into());
                let mut b = B {
                    ui: &ui,
                    t,
                    nodes: vec![],
                    hits: vec![],
                    rows: vec![],
                    cards: vec![],
                    scroll: true,
                    tints: vec![],
                };
                let before = CUT.load(Ordering::Relaxed);
                let dropdown = r.key == "keep_awake";
                if dropdown {
                    row(&mut b, 1000, r, &store, &v, CW)?;
                    assert_eq!(b.hits.len(), 1);
                    b.hits.clear();
                    b.nodes.clear();
                    let open = View {
                        awake_open: true,
                        page,
                        percent: 200,
                        work_h: 870,
                        ..Default::default()
                    };
                    row(&mut b, 1000, r, &store, &open, CW)?;
                } else {
                    row(&mut b, 1000, r, &store, &v, CW)?;
                }
                if CUT.load(Ordering::Relaxed) != before {
                    cuts.push(r.key);
                    break;
                }
                assert_eq!(b.hits.len(), options.len() + usize::from(dropdown));
                // A wrapped choice returns to the left edge on its second line.
                // Check every pair in reading order, including across the wrap.
                for (i, hit) in b.hits.iter().enumerate() {
                    let [x, y, w, h] = hit.r;
                    assert!(w > 0 && h > 0 && x + w <= CW, "{} hit {i}", r.key);
                    for other in &b.hits[i + 1..] {
                        let [next_x, next_y, ..] = other.r;
                        assert!(
                            (y == next_y && x + w <= next_x) || y + h <= next_y,
                            "{} hit {i} overlaps or is out of order",
                            r.key
                        );
                    }
                }
            }
        }
        if p.name == "Battery and Power"
            && let Some(dir) = std::env::var_os("BATTERY_PROOF")
        {
            for open in [false, true] {
                let state = View {
                    page,
                    awake_open: open,
                    percent: 200,
                    work_h: 870,
                    ..Default::default()
                };
                let tree = frame(&ui, t, &store, &state, false)?.tree;
                let (w, h) = tree.size();
                glass_ui::diagnostics::png(
                    &std::path::Path::new(&dir).join(format!("battery-{open}.png")),
                    w * 2,
                    h * 2,
                    ui.offscreen(&tree, 200)?,
                )?;
            }
        }
        if p.name == "Menu Bar"
            && let Some(path) = std::env::var_os("SETTINGS_LABEL_PICTURE")
        {
            let (w, h) = tree.size();
            glass_ui::diagnostics::png(
                std::path::Path::new(&path),
                2 * w,
                2 * h,
                ui.offscreen(&tree, 200)?,
            )?;
        }
    }
    drop(store);
    let _ = std::fs::remove_dir_all(root);
    assert!(cuts.is_empty(), "truncated controls {cuts:?}");
    Ok(())
}

/// Cards stay whole where the plate mounts solid: "Reduce transparency", energy saver, or
/// Windows' transparency effects off.
fn inner_level(liquid: u8, solid: bool, effects: bool) -> u8 {
    if solid || !effects { 0 } else { liquid }
}
#[test]
fn cards_stay_whole_on_a_solid_plate() {
    assert_eq!(inner_level(100, false, true), 100);
    assert_eq!(inner_level(100, true, true), 0);
    assert_eq!(inner_level(100, false, false), 0);
}
#[test]
fn settings_glass_follows_the_one_slider_and_reduced_transparency() -> Result<()> {
    let _turn = crate::one_glass();
    let root = crate::fixture_root("settings-glass")?;
    let mut store = Store::open(&root, None)?;
    // Stands for a machine that shows glass, whatever this one does.
    glass_sys::tint::force_liquid(Some(100));
    // An older file: the level turned round, and the per-surface one ignored.
    store.show("glass_level", "100".into());
    store.show("glass_level_menus", "0".into());
    let thick = Theme::new(&store, 0xffffff);
    assert_eq!((thick.liquid, thick.card >> 24), (0, 196));
    store.show("glass_liquid", "100".into());
    let clear = Theme::new(&store, 0xffffff);
    assert_eq!(
        (clear.liquid, clear.card >> 24, clear.side >> 24),
        (
            100,
            glass_ui::inner(thick.card, 100) >> 24,
            glass_ui::inner(thick.side, 100) >> 24
        )
    );
    store.show("glass_liquid", "50".into());
    let half = Theme::new(&store, 0xffffff);
    assert!(half.card > clear.card && half.card < thick.card);
    assert_eq!(
        half.seg_on, thick.seg_on,
        "a selected segment keeps its fill"
    );
    // Glass-ui sets the plate's strength; only its colour is ours, readable on its own.
    for dark in [false, true] {
        for wash in ["default", "mint", "rose", "ocean"] {
            store.show("glass_colour", wash.into());
            let t = Theme::new(&store, if dark { 0 } else { 0xffffff });
            let l = glass_core::luminance(t.tint) + 0.05;
            for ink in [t.ink, t.muted] {
                let k = glass_core::luminance(ink) + 0.05;
                assert!(k.max(l) / k.min(l) >= 4.5, "{dark} {wash}");
            }
        }
    }
    store.show("glass_colour", "default".into());
    store.show("solid_glass", "1".into());
    let solid = Theme::new(&store, 0xffffff);
    assert_eq!((solid.card, solid.side), (thick.card, thick.side));
    // The toggle reaches this process's plates in the same frame.
    use glass_sys::tint;
    tint::force_liquid(None);
    store.show("icon_color", "0".into());
    crate::sync_material(&store);
    assert!(tint::solid() && !tint::colourful() && !tint::lens_sample());
    store.show("solid_glass", "0".into());
    crate::sync_material(&store);
    assert_eq!((tint::liquid(), tint::lens_strength()), (50, 100));
    assert!(tint::lens_sample());
    tint::load_levels("");
    Ok(())
}
#[test]
fn one_soft_shadow_under_the_panel() -> Result<()> {
    let ui = Ui::new_proof()?;
    let root = crate::fixture_root("settings-shadow")?;
    let store = Store::open(&root, None)?;
    let t = Theme::new(&store, 0x182233);
    let tree = frame(&ui, t, &store, &View::default(), false)?.tree;
    let parts = tree.children();
    assert_eq!(parts.len(), 2, "no stacked rings");
    assert!(matches!(parts[0].paint(), Paint::Shadow { .. }));
    let (w, h) = parts[1].size();
    assert_eq!(parts[0].size(), (w + 16, h + 16));
    assert_eq!(parts[0].origin(), (M - 8, M - 6));
    Ok(())
}
#[test]
fn the_preview_card_shows_the_new_value() -> Result<()> {
    let ui = Ui::new_proof()?;
    let root = crate::fixture_root("settings-card")?;
    let mut store = Store::open(&root, None)?;
    let mut picture = |g: &str| -> Result<Vec<u8>> {
        store.show("glass_liquid", g.into());
        let t = Theme::new(&store, 0x182233);
        let node = crate::preview::for_page(&ui, &t, &store, "Appearance", 100, None)?;
        Ok(ui.offscreen(&node.ok_or("preview")?.node, 100)?)
    };
    assert!(picture("100")? != picture("40")?);
    Ok(())
}

#[test]
fn mono_sidebar_tiles_are_plain() -> Result<()> {
    use glass_sys::tint;
    fn fills(n: &Node, out: &mut Vec<u32>) {
        if let Paint::Rect { argb, .. } = n.paint() {
            out.push(*argb);
        }
        n.children().iter().for_each(|c| fills(c, out));
    }
    let root = crate::fixture_root("settings-mono")?;
    let store = Store::open(&root, None)?;
    let ui = Ui::new_proof()?;
    let tile = pages()[0].color;
    let coloured = || -> Result<bool> {
        let t = Theme::new(&store, 0x182233);
        let mut all = vec![];
        fills(
            &frame(&ui, t, &store, &View::default(), false)?.tree,
            &mut all,
        );
        Ok(all.contains(&tile))
    };
    // This thread's own switches: other tests write the process's in parallel.
    tint::force_switches(Some(0));
    assert!(coloured()?);
    tint::force_switches(Some(tint::MONO));
    let left = coloured();
    tint::force_switches(None);
    assert!(!left?);
    Ok(())
}

#[test]
fn settings_text_contrast_at_worst_backdrop() -> Result<()> {
    let root = crate::fixture_root("settings-contrast")?;
    let mut store = Store::open(&root, None)?;
    let over = |bg: u32, fg: u32| glass_ui::over(fg, bg | 0xff00_0000);
    for light in [false, true] {
        for wash in ["default", "mint", "rose", "ocean"] {
            store.show("glass_colour", wash.into());
            for g in [0u8, 50, 100] {
                store.show("glass_liquid", g.to_string());
                let t = Theme::new(&store, if light { 0xffffff } else { 0 });
                // The plate's strength and the soft shadow glass-ui bakes round text on glass.
                let strength = u32::from(glass_ui::plate_alpha(g, false));
                let halo =
                    u32::from(glass_ui::halo_shade()) << 24 | if light { 0xffffff } else { 0 };
                for bg in [0, 0xffffff] {
                    let plate = over(bg, t.tint & 0xffffff | strength << 24);
                    let card = over(plate, t.card);
                    for surface in [
                        plate,
                        card,
                        over(plate, t.side),
                        over(card, row_fill(&t)),
                        over(card, t.field),
                        over(card, t.seg),
                    ] {
                        let l = glass_core::luminance(over(surface, halo)) + 0.05;
                        for ink in [t.ink, t.muted] {
                            let k = glass_core::luminance(ink) + 0.05;
                            assert!(k.max(l) / k.min(l) >= 4.5, "{light} {g} {surface:x}");
                        }
                    }
                }
            }
        }
    }
    Ok(())
}

#[test]
fn preview_interactions_are_bounded_and_read_only() -> Result<()> {
    let ui = Ui::new_proof()?;
    let root = crate::fixture_root("interactive-preview")?;
    let mut store = Store::open(&root, None)?;
    let t = Theme::new(&store, 0x182233);
    let page = pages()
        .iter()
        .position(|p| p.name == "Dock")
        .ok_or("Dock page")?;
    for edge in ["left", "right", "bottom"] {
        store.show("dock_position", edge.into());
        for size in ["36", "72"] {
            store.show("dock_size", size.into());
            let before = store.values.clone();
            let mut v = View {
                page,
                percent: 200,
                work_h: 870,
                ..Default::default()
            };
            let f = frame(&ui, t, &store, &v, false)?;
            let hit = f.link.and_then(|id| f.find(id)).ok_or("missing preview")?;
            assert!(matches!(hit.action, Action::Button("compare_preview")));
            assert!(f.tiles.len() >= 4);
            for &[x, y, w, h] in &f.tiles {
                assert!(x + w <= CW && y + h <= 168);
                let cx = (CX + x + w / 2) as f32;
                let cy = (TOP + y + h / 2) as f32;
                assert_eq!(f.at(cx, cy, false).map(|h| h.id), Some(hit.id));
            }
            v.compare = true;
            let compared = frame(&ui, t, &store, &v, false)?;
            assert_eq!(f.tiles, compared.tiles);
            assert!(store.values == before);
        }
    }
    Ok(())
}
#[test]
fn grabs_key_has_a_row_only_when_installed() -> Result<()> {
    let ui = Ui::new_proof()?;
    let root = crate::fixture_root("grab-row")?;
    let mut s = Store::open(&root, None)?;
    let page = pages().iter().position(|p| p.name == "Keyboard Shortcuts");
    let page = page.ok_or("page")?;
    // On its page, and found by a search.
    let shown = |s: &Store, query: &str| -> Result<(bool, u32)> {
        let v = View {
            page,
            tall: true,
            query: query.into(),
            ..Default::default()
        };
        let f = frame(&ui, Theme::new(s, 0xc9d6e8), s, &v, false)?;
        let row = |h: &Hit| match h.action {
            Action::Toggle(key, ..) => key == "key_grab",
            Action::Open(f) => f.section != catalog::PAGE && catalog::row(f).key == "key_grab",
            _ => false,
        };
        Ok((f.hits.iter().any(row), f.height))
    };
    let (page_row, short) = shown(&s, "")?;
    assert!(!page_row && !shown(&s, "grab")?.0);
    s.show(crate::store::GRAB, "1".into());
    let (page_row, taller) = shown(&s, "")?;
    assert!(page_row && taller > short && shown(&s, "grab")?.0);
    drop(s);
    let _ = std::fs::remove_dir_all(root);
    Ok(())
}
#[test]
fn match_windows_theme_shows_for_velvet_only() -> Result<()> {
    let root = crate::fixture_root("velvet-theme-row")?;
    let mut s = Store::open(&root, None)?;
    let pages = pages();
    let row = pages
        .iter()
        .flat_map(|p| p.sections)
        .flat_map(|x| x.rows)
        .find(|r| r.key == "velvet_theme")
        .ok_or("row")?;
    assert!(!hidden(row, &s));
    s.set(catalog::SCENE, "aurora");
    assert!(hidden(row, &s));
    let _ = std::fs::remove_dir_all(root);
    Ok(())
}
#[test]
fn hidden_calendar_rows_take_no_space() -> Result<()> {
    let ui = Ui::new_proof()?;
    let root = crate::fixture_root("calendar-rows")?;
    let mut s = Store::open(&root, None)?;
    let page = pages()
        .iter()
        .position(|p| p.name == "Calendar")
        .ok_or("page")?;
    let v = View {
        page,
        tall: true,
        ..Default::default()
    };
    let shown = |s: &Store| -> Result<(Vec<&'static str>, u32, usize)> {
        let f = frame(&ui, Theme::new(s, 0xc9d6e8), s, &v, false)?;
        let mut keys = vec![];
        let mut clear = 0;
        for h in &f.hits {
            if let Action::Button(k) = h.action {
                if k == "calendar_clear" {
                    clear = h.id;
                } else if k.starts_with("calendar_") {
                    keys.push(k);
                }
            }
        }
        Ok((keys, f.height, clear))
    };
    let (none, short, clear) = shown(&s)?;
    assert!(none.is_empty(), "{none:?}");
    assert_eq!(clear, 0, "nothing to remove, no Remove all");
    s.show("calendar_1", "calendar.google.com".into());
    let (_, _, clear) = shown(&s)?;
    s.show("calendar_1", "calendar.google.com".into());
    s.show("calendar_2", "outlook.live.com".into());
    let (two, taller, same) = shown(&s)?;
    assert_eq!(two, ["calendar_1", "calendar_2"]);
    assert!(taller > short);
    assert_eq!(clear, same, "a later row keeps its id");
    drop(s);
    let _ = std::fs::remove_dir_all(root);
    Ok(())
}
#[test]
fn a_refused_shortcut_says_so_on_its_own_row_while_on() -> Result<()> {
    let all = [true; 5];
    let rows = || pages().iter().flat_map(|p| p.sections).flat_map(|s| s.rows);
    for (i, (key, _, _)) in TOLD.into_iter().enumerate() {
        // The keys the row names are the ones in the note.
        let row = rows().find(|r| r.key == key).ok_or("a row")?;
        let note = taken_note(key, true, all).ok_or("a note")?;
        assert!(row.caption.starts_with(&note[..10]), "{key}: {note}");
        assert_eq!(taken_note(key, false, all), None, "switched off");
        let mut others = all;
        others[i] = false;
        assert_eq!(taken_note(key, true, others), None);
    }
    assert_eq!(taken_note("key_apps", true, all), None);
    // On the page itself, with no saved value: "Selected text" is on by default, the pin is off.
    let ui = Ui::new_proof()?;
    let root = crate::fixture_root("keys-taken")?;
    let s = Store::open(&root, None)?;
    let page = pages().iter().position(|p| p.name == "Keyboard Shortcuts");
    let mut v = View {
        page: page.ok_or("page")?,
        tall: true,
        ..Default::default()
    };
    let mut shown = |i: usize, taken: bool| -> Result<Vec<u8>> {
        v.keys_taken = [false; 5];
        v.keys_taken[i] = taken;
        let f = frame(&ui, Theme::new(&s, 0xc9d6e8), &s, &v, false)?;
        Ok(ui.offscreen(&f.tree, 100)?)
    };
    assert!(shown(4, true)? != shown(4, false)?);
    assert!(shown(2, true)? == shown(2, false)?);
    drop(s);
    let _ = std::fs::remove_dir_all(root);
    Ok(())
}
