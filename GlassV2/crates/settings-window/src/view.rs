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
const ROW_W: u32 = 208;
pub const CX: u32 = 252;
pub const CW: u32 = 504;
pub const TOP: u32 = 64;
// Fixed keys.
pub const ROOT: usize = 1;
pub const PANEL: usize = 2;
const SIDE: usize = 3;
const SEL: usize = 4;
pub const FIELD: usize = 5;
pub const CLEAR: usize = 8;
const TITLE: usize = 9;
pub const CLOSE: usize = 10;
pub const VIEW: usize = 12;
pub const ROWS: usize = 13;
const RING_SIDE: usize = 15;
const WARN: usize = 16;
const RING_CONTENT: usize = 17;
/// Region ids: the scrolling page and the rest of the panel (window drag).
pub const CONTENT: usize = 30;
pub const DRAG: usize = 31;
pub fn side_id(page: usize) -> usize {
    100 + page * 10
}
fn row_base(page: usize, n: usize) -> usize {
    10_000 + page * 4000 + n * 40
}
const RESULT: usize = 300_000;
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
    pub tiles: Vec<[u32; 4]>,
    pub tree: Node,
    pub hits: Vec<Hit>,
    pub height: u32,
    pub view: u32,
    pub top: u32,
    pub panel_h: u32,
    /// Page rows: hover fill id, top and height (page DIP).
    pub rows: Vec<(usize, u32, u32)>,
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
    pub tint: u32,
    pub material: Material,
    pub tone: u32,
    pub ink: u32,
    pub muted: u32,
    card: u32,
    line: u32,
    side: u32,
    side_rim: u32,
    field: u32,
    seg: u32,
    seg_on: u32,
    track: u32,
    pub accent: u32,
}
// Keep the text-bearing plate readable on the opposite desktop tone,
// including when the user chooses a saturated wash. The blur supplies hue.
fn readable_plate(fill: u32, light: bool) -> u32 {
    let a = (fill >> 24).clamp(if light { 155 } else { 175 }, 190);
    [0, 8, 16].into_iter().fold(a << 24, |color, n| {
        let v = (fill >> n) & 255;
        let channel = if light {
            v.max((155 * 255_u32).div_ceil(a))
        } else {
            v.min((a - 160) * 255 / a)
        };
        color | (channel << n)
    })
}

impl Theme {
    /// Rings need a brighter blue to read on dark glass.
    fn focus(&self) -> u32 {
        if self.light { 0xe60764c4 } else { 0xff5aa2ff }
    }
    pub(super) fn menu_level(s: &Store) -> u8 {
        ["glass_level_menus", "glass_level"]
            .iter()
            .find_map(|key| s.get(key)?.parse::<f32>().ok().filter(|n| n.is_finite()))
            .map(|v| v.clamp(0., 100.).round() as u8)
            .unwrap_or(if s.get("glass_material") == Some("frosted") {
                100
            } else {
                0
            })
    }
    pub fn new(s: &Store, tone: u32) -> Self {
        let tone = tone & 0xffffff;
        let wash = match s.get("glass_colour").unwrap_or("default") {
            "wallpaper" => tone,
            name => glass_core::glass_color(name),
        };
        let level = Self::menu_level(s);
        let solid = s.on("solid_glass", false);
        let frosted = level == 100;
        // The shared Review 12 rule: bright wallpaper gives light glass and dark text.
        let light = glass_core::luminance(tone) > 0.32;
        let tint = if solid {
            if light { 0xf4f2f3f7 } else { 0xf41e2029 }
        } else {
            readable_plate(glass_core::glass_fill_level(wash, tone, level), light)
        };
        let base = Self {
            light,
            tint,
            material: Material {
                wash,
                frosted,
                squircle: s.on("iphone_style", false),
                active: true,
            },
            tone,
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
        if light {
            Self {
                ink: 0xff1d1d1f,
                muted: 0xff252832,
                card: if solid {
                    0xc4ffffff
                } else {
                    ((54 + u32::from(level) * 142 / 100) << 24) | 0xffffff
                },
                line: 0x1c000000,
                side: 0x68ffffff,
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
                card: 0x11ffffff,
                line: 0x1fffffff,
                side: 0x12ffffff,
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
#[derive(Default)]
pub struct View {
    pub page: usize,
    pub collapsed: bool,
    pub compare: bool,
    pub magnified: Option<usize>,
    pub query: String,
    pub awake_open: bool,
    pub velvet_result: Option<(&'static str, &'static str)>,
    pub release_result: Option<&'static str>,
    pub island_preview: Option<&'static str>,
    pub island_undo: Option<String>,
    pub focus: Option<usize>,
    pub flash: Option<usize>,
    pub field: bool,
    /// A slider being dragged: id and live value.
    pub slider: Option<(usize, u32)>,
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
    /// Page change direction for the next build: +1 forward, -1 back, 0 none.
    pub slide: f32,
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
/// A slider's value label (tabular digits, so a drag can repaint it in place).
pub fn slider_value(ui: &Ui, value: u32, unit: &str, ink: u32) -> Result<Node> {
    // Always 44 wide: a digit more or less repaints the sprite, no relayout.
    Ok(ui
        .label(&format!("{value} {unit}"), 12., 400, 44, true, ink)?
        .fixed_width(44, Align::Start)?)
}
/// Page rows on a page change: in 220 ms + 16 px slide, 30 ms per 48 px band (8 steps at
/// most); out 100 ms + 8 px. Other new rows keep the default entrance.
fn page_motion(n: Node, y: u32, slide: f32) -> Node {
    let n = n.leaving(Appear {
        ms: 100.,
        offset: [-8., 0.],
        ..Appear::EXIT
    });
    if slide == 0. {
        return n;
    }
    n.entering(Appear {
        ms: 220.,
        delay: (y / 48).min(8) as f32 * 30.,
        offset: [16. * slide, 0.],
        scale: 1.,
        ..Appear::ENTER
    })
}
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
    scroll: bool,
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
    fn hit(&mut self, id: usize, r: [u32; 4], action: Action) {
        self.hits.push(Hit {
            id,
            r,
            scroll: self.scroll,
            action,
        })
    }
    fn tile(&mut self, key: usize, x: u32, y: u32, p: &catalog::Page) -> Result<()> {
        self.put(key, x, y, rect(22, 22, p.color, 6.)?.continuous(true));
        self.glyph(key + 1, x, y, 22, p.glyph, 13., 0xffffffff)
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
/// A row's parts at local coordinates, its height and its hits.
fn row(b: &mut B, id: usize, r: &'static Row, s: &Store, v: &View, w: u32) -> Result<u32> {
    let t = b.t;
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
    };
    let fixed = match r.key {
        "keep_awake" => Some(('\u{e708}', 0xff7155ab)),
        "anim_battery_simple" => Some(('\u{e9d9}', 0xff11786c)),
        "appearance_battery" => Some(('\u{e706}', 0xff995015)),
        "gfx_free_game" => Some(('\u{e950}', 0xff3262a4)),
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
    let wrap_choices =
        island || matches!(r.ctl, Ctl::Choice(o, _) if o.len() >= 5 && ctl_w > w - 32);
    let wide = island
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
        let caption = if r.key == "release_panels" {
            v.release_result.unwrap_or(r.caption)
        } else if let Some((key, msg)) = v.velvet_result
            && r.key == key
        {
            msg
        } else {
            r.caption
        };
        b.wrap(caption, 11., 400, max, t.muted)?
    };
    let text_h = 18 * title.len() as u32
        + if caption.is_empty() {
            0
        } else {
            1 + 16 * caption.len() as u32
        };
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
    if let Some((glyph, color)) = fixed {
        b.put(
            id + 36,
            16,
            (base - 24) / 2,
            rect(24, 24, color, 7.)?.continuous(true),
        );
        b.glyph(id + 37, 16, (base - 24) / 2, 24, glyph, 13., 0xffffffff)?;
    }
    let mut ty = if colours { 20 } else { (base - text_h) / 2 };
    for (i, line) in title.into_iter().enumerate() {
        let lh = line.size().1;
        b.put(
            [id + 30, id + 35][i.min(1)],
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
            [id + 31, id + 36, id + 37][i.min(2)],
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
        Ctl::Switch(def) => {
            let on = s.on(r.key, def);
            b.put(
                id,
                x,
                y,
                rect(40, 24, if on { t.accent } else { t.track }, 12.)?
                    .accessible(r.title, Role::CheckBox),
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
        Ctl::Choice(options, def) if r.key == "keep_awake" => {
            let selected = options
                .iter()
                .find(|o| Some(o.1) == s.get(r.key))
                .or_else(|| options.iter().find(|o| o.1 == def))
                .unwrap_or(&options[0]);
            let bg = if t.light { 0x17000000 } else { 0x29ffffff };
            let label = b.label(selected.0, 13., 400, ctl_w - 40, t.ink)?;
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
            b.put(
                id + 1,
                x + 2 + offset,
                selected_y + 2,
                Node::leaf(
                    widths[pick],
                    24,
                    Paint::Rect {
                        argb: t.seg_on,
                        radius: 6.,
                        border: t.light.then_some(0x14000000),
                    },
                )?
                .continuous(true),
            );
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
                b.put(id + 2 + i, sx + (seg - lw) / 2, y + 2 + (24 - lh) / 2, l);
                b.put(
                    id + 14 + i,
                    sx,
                    y + 2,
                    Node::leaf(seg, 24, Paint::Empty)?.accessible(label, Role::Button),
                );
                b.hit(id + 14 + i, [sx, y, seg, 28], Action::Set(r.key, value));
                sx += seg;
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
                    b.put(
                        id + i,
                        left,
                        top + 5,
                        rect(70, 28, if on { t.accent } else { t.seg }, 9.)?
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
                Some((d, val)) if d == id => val,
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
            b.put(
                id,
                x,
                y,
                rect(
                    lw + 28,
                    28,
                    if t.light { 0x17000000 } else { 0x29ffffff },
                    8.,
                )?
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
                    id + i,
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
            for (i, line) in lines.into_iter().enumerate() {
                let (lw, lh) = line.size();
                let ly = y + 5 + 18 * i as u32;
                caret = (x + 11 + lw, ly + 1);
                b.put(id + 2 + i, x + 10, ly + 18_u32.saturating_sub(lh) / 2, line);
            }
            if editing {
                b.put(id + 12, caret.0, caret.1, rect(2, 16, t.accent, 1.)?);
            }
            b.hit(id, [x, y, ctl_w, fh], Action::Edit(r));
        }
    }
    Ok(h)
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
            scroll: b.scroll,
        };
        let h = build(&mut inner)?;
        // Hover fill behind the row (inset, so the card's corners stay clean).
        b.put(id + 39, 6, *y + top + 1, rect(CW - 12, h - 2, 0, 8.)?);
        b.rows.push((id + 39, *y + top, h));
        for (x, ly, node) in inner.nodes {
            b.nodes.push((x, *y + top + ly, node));
        }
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
    *y += top + 16;
    Ok(())
}
fn page_body(b: &mut B, s: &Store, v: &View) -> Result<u32> {
    let mut y = 0;
    let query = v.query.trim();
    if !query.is_empty() {
        let found = catalog::search(query);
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
                let id = RESULT + i * 40;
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
        card(b, 299_000, &mut y, &header, rows)?;
        return Ok(y);
    }
    let page = &pages()[v.page];
    let mut n = 0;
    for (si, section) in page.sections.iter().enumerate() {
        let rows = section
            .rows
            .iter()
            .map(|r| {
                let id = row_base(v.page, n);
                n += 1;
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
        scroll: true,
    };
    let height = page_body(&mut body, s, v)?;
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
    let preview = if browsing && !v.collapsed {
        let scene = if v.compare {
            Theme::new(s, if t.light { 0x172034 } else { 0xe5edff })
        } else {
            t
        };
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
    let top = TOP + preview.as_ref().map_or(0, |n| n.node.size().1 + 16);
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
        scroll: false,
    };
    let mut tiles = Vec::new();
    if let Some(preview) = preview {
        let (w, h) = preview.node.size();
        let hint = if v.compare {
            "Restore backdrop"
        } else if t.light {
            "Try dark backdrop"
        } else {
            "Try light backdrop"
        };
        let x = CX + (CW - w) / 2;
        tiles = preview.tiles;
        // A desktop-sized image is a region, not a pressable control. Give
        // its caption the button layer so pressing anywhere scales the hint
        // without disturbing the Dock hover springs inside the picture.
        b.put(298_002, x, TOP, preview.node);
        b.hit(
            298_001,
            [x, TOP, w, h + 16],
            Action::Button("compare_preview"),
        );
        // Put the hint below the preview, clear of the side Dock and the full-width bar.
        let label = b.label(hint, 11., 500, 142, t.muted)?;
        let (lw, lh) = label.size();
        b.put(
            298_001,
            CX + CW - lw,
            TOP + h + 16_u32.saturating_sub(lh) / 2,
            label.accessible(hint, Role::Button),
        );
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
    let mut y = 60;
    for (i, p) in pages().iter().enumerate() {
        if p.group && i > 0 {
            y += 12;
        }
        let id = side_id(i);
        let selected = i == v.page && v.query.trim().is_empty();
        if i == v.page {
            b.put(
                SEL,
                ROW_X,
                y,
                rect(ROW_W, step, if selected { t.accent } else { t.field }, 8.)?.continuous(true),
            );
        }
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
            if selected { 0xffffffff } else { t.ink },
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
        y += step;
    }
    // Header: the page title on the content's left edge, close on the right.
    let title = if v.query.trim().is_empty() {
        pages()[v.page].name
    } else {
        "Search"
    };
    b.text(TITLE, CX, 16, 32, title, 20., 600, CW - 165, t.ink)?;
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
    let page_nodes = page_nodes
        .into_iter()
        .map(|(x, y, n)| (x, y, page_motion(n, y, v.slide)))
        .collect();
    let rows = Node::leaf(CW, height.max(view), Paint::Empty)?
        .keyed(ROWS)
        .with_children(page_nodes)?
        .viewport(view)?
        .keyed(VIEW);
    b.nodes.push((CX, top, rows));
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
    .readable_tint()
    .material(t.material)
    .with_children(b.nodes)?;
    let mut shell = vec![];
    for (i, spread) in [8u32, 6, 4, 2].into_iter().enumerate() {
        shell.push((
            M - spread,
            M + 3 - spread,
            rect(
                W + spread * 2,
                panel_h + spread * 2,
                0x07000000 + i as u32 * 0x05000000,
                22. + spread as f32,
            )?
            .keyed(20 + i),
        ));
    }
    shell.push((M, M, glass));
    let tree = Node::leaf(W + 2 * M, panel_h + 2 * M, Paint::Empty)?
        .keyed(ROOT)
        .transparent()
        .with_children(shell)?;
    Ok(Frame {
        tiles,
        tree,
        hits: b.hits,
        height,
        top,
        view,
        panel_h,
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
                    scroll: true,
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

#[test]
fn settings_glass_respects_surface_override_and_reduced_transparency() -> Result<()> {
    let root = crate::fixture_root("settings-glass")?;
    let mut store = Store::open(&root, None)?;
    store.show("glass_level", "100".into());
    store.show("glass_level_menus", "follow".into());
    let thick = Theme::new(&store, 0xffffff);
    assert!(thick.material.frosted);
    store.show("glass_level_menus", "0".into());
    let clear = Theme::new(&store, 0xffffff);
    assert!(!clear.material.frosted);
    assert!(clear.card >> 24 < thick.card >> 24);
    store.show("solid_glass", "1".into());
    let solid = Theme::new(&store, 0xffffff);
    assert_eq!(solid.card, thick.card);
    Ok(())
}

#[test]
fn settings_plate_contrast_at_worst_backdrop() -> Result<()> {
    let root = crate::fixture_root("settings-contrast")?;
    let mut store = Store::open(&root, None)?;
    for light in [false, true] {
        for wash in ["default", "mint", "rose", "ocean"] {
            store.show("glass_colour", wash.into());
            for level in ["0", "50", "100"] {
                store.show("glass_level_menus", level.into());
                let t = Theme::new(&store, if light { 0xffffff } else { 0 });
                let edge = if light { 155 } else { 95 };
                let value = if light {
                    edge
                } else {
                    edge + (255 - edge) * (t.card >> 24) / 255
                };
                let l = glass_core::luminance(value * 0x10101) + 0.05;
                for ink in [t.ink, t.muted] {
                    let k = glass_core::luminance(ink) + 0.05;
                    assert!(k.max(l) / k.min(l) >= 4.5);
                }
                let a = t.tint >> 24;
                for shift in [0, 8, 16] {
                    let channel = (t.tint >> shift) & 255;
                    assert!(if light {
                        channel * a >= edge * 255
                    } else {
                        channel * a + (255 - a) * 255 <= edge * 255
                    });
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
            let hit = f.find(298_001).ok_or("missing preview")?;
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
