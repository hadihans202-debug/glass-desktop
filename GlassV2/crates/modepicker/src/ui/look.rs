//! V1's look (Ui: colours, fonts, spacing) on glass-ui nodes: a canvas that places text, shapes and
//! hit targets in card coordinates, and the glass card around them.
use super::Act;
use glass_ui::{Appear, Material, Node, Paint, Role, Ui};

pub type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

/// The card itself; stable across views so a page change resizes it in place.
pub const SHELL: usize = 1;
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
    glass_ui::glass_surface(Some(glass_ui::GlassSurface::Menus));
    let value = |key: &str| {
        text.lines()
            .filter_map(|l| l.split_once('='))
            .find(|(k, _)| k.trim() == key)
            .map(|(_, v)| v.trim())
            .unwrap_or("")
    };
    let on = |k: &str| matches!(value(k), "true" | "1" | "on");
    let wash = match value("glass_colour") {
        "wallpaper" => wallpaper_wash().unwrap_or(0),
        "permenu" => glass_core::glass_color("graphite"),
        name => glass_core::glass_color(name),
    };
    MENU_MATERIAL.set((!on("solid_glass")).then_some(Material {
        wash,
        active: true,
        squircle: on("iphone_style"),
        frosted: value("glass_material") == "frosted",
    }));
}

impl Theme {
    pub(super) fn configured(light: bool, enabled: bool) -> Self {
        let mut t = Self::new(light);
        t.material = MENU_MATERIAL.get().filter(|_| enabled);
        if let Some(mat) = t.material {
            let level = glass_sys::tint::glass_level(glass_ui::GlassSurface::Menus);
            let floor = if light { 178 } else { 192 };
            let a = floor + (230 - floor) * u32::from(level) / 100;
            if mat.wash & 0xffffff != 0 {
                t.bg = mix(t.bg, mat.wash, 0.12);
            }
            t.bg = alpha(t.bg, a as u8);
            if light {
                t.card = alpha(t.card, 104 + level / 2);
                t.muted = 0xff393f50;
            } else {
                t.muted = 0xffe4e5ee;
            }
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
    /// An accent used as text or a thin mark: V1's pastel accents are too pale on light glass.
    pub fn ink(&self, accent: u32) -> u32 {
        if self.light {
            mix(accent, 0xff000000, 0.42)
        } else {
            accent
        }
    }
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

#[test]
fn disabled_glass_stays_solid() {
    let old = MENU_MATERIAL.replace(Some(Material::default()));
    for light in [true, false] {
        let solid = Theme::configured(light, false);
        let glass = Theme::configured(light, true);
        assert!(solid.material.is_none());
        assert_eq!(solid.bg >> 24, 255);
        assert!(glass.material.is_some());
        assert!((178..=230).contains(&(glass.bg >> 24)));
    }
    MENU_MATERIAL.set(old);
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
/// one comes in from 16 px right in 220 ms, rows 30 ms apart.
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
/// Rows of a page that turns in start once the old page has mostly gone (80 ms), then 30 ms
/// apart (at most 8 steps): no old text over the new page.
pub fn page_in(y: u32) -> Appear {
    Appear {
        delay: 80. + (y / 48).min(8) as f32 * 30.,
        ..PAGE_IN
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
    /// The speaker glyph (muted at 0).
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
/// Parts the app animates without a full re-render (keys in this frame).
#[derive(Clone, Debug, Default)]
pub struct Marks {
    pub art: Option<(crate::core::Plan, u32, bool)>,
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
    /// The label beside the plan track: key, fixed width, text when no plan icon is hovered.
    pub plan_label: Option<(usize, u32, &'static str)>,
    /// The plan track's icon targets (hovering one names its plan in `plan_label`).
    pub plan_icons: Vec<usize>,
    /// Every top-level content node with its top (DIP): rows rise in 30 ms apart on first open.
    pub rows: Vec<(usize, u32)>,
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
    pub fn close_release(&self, id: usize, [x, y]: [f32; 2]) -> bool {
        self.find(&Act::Close).is_some_and(|hit| {
            let [l, t, w, h] = hit.r.map(|v| v as f32);
            hit.id == id && (l..l + w).contains(&x) && (t..t + h).contains(&y)
        })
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
    /// The same frame with `d` empty DIP above it (a window taller than its page).
    pub fn padded(&self, d: u32) -> Result<Self> {
        if d == 0 {
            return Ok(self.clone());
        }
        let (w, h) = self.tree.size();
        let shift = |n: &Node| {
            let (x, y) = n.origin();
            (x, y + d, n.clone())
        };
        // The body stays at the origin (no FLIP) and grows; its rows move down inside it.
        let kids = self
            .tree
            .children()
            .iter()
            .map(|n| match (n.origin(), n.size()) {
                ((0, 0), size) if size == (w, h) => Ok((
                    0,
                    0,
                    Node::leaf(w, h + d, Paint::Empty)?
                        .keyed(BODY)
                        .with_children(n.children().iter().map(shift).collect())?,
                )),
                _ => Ok(shift(n)),
            })
            .collect::<Result<_>>()?;
        let mut f = self.clone();
        f.tree = Node::leaf(w, h + d, Paint::Empty)?
            .keyed(ROOT)
            .transparent()
            .with_children(kids)?;
        f.card[1] += d;
        if let Some(s) = &mut f.scroll {
            s.0 += d;
        }
        for hit in &mut f.hits {
            hit.r[1] += d;
        }
        Ok(f)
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

/// Binds the card's content to the card's animated shape (the engine clips SHELL to a geometry
/// that springs on a resize, but sizes its frosted backdrop to the end state at once, and our
/// rows are not inside it). On the compositor, no per-frame work:
/// - SHELL's size follows that geometry, so the backdrop shrinks with the plate (it used to
///   jump to the new size and ride the moving top edge, leaving the tint alone below it);
/// - BODY is clipped to the same rounded shape at SHELL's moving offset, so old rows leaving
///   and new rows arriving never draw outside the plate.
///
/// Bind during a resize and remove the body mask when all batches complete.
/// shortcut: raw composition on engine layers until glass-ui offers it (motion-b-handoffs H-D2-1, H-D2-2).
pub fn clip_to_plate(host: &glass_ui::Host) -> Result<()> {
    use windows::UI::Composition::{CompositionGeometricClip, CompositionRoundedRectangleGeometry};
    use windows_core::{Interface, h};
    let shell = host.layer(SHELL)?;
    // A plate with a continuous outline has no geometric clip: leave it as it is.
    let Ok(clip) = shell
        .Clip()
        .and_then(|c| c.cast::<CompositionGeometricClip>())
    else {
        return Ok(());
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
    /// This render is a page turning in (see `page_in`) or the one about to turn out.
    pub page_in: bool,
    pub page_out: bool,
    probed: std::cell::RefCell<Vec<usize>>,
    hovers: Vec<Hover>,
    pub marks: Marks,
    /// The fixed header's height: below it a page taller than `limit` scrolls (0 = never).
    pub head: u32,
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
            page_in: false,
            page_out: false,
            probed: Default::default(),
            hovers: Vec::new(),
            marks: Marks::default(),
            head: 0,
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
        self.hovers.push(Hover { id, key, off, on });
        if self.hover == Some(id) { on } else { off }
    }
    pub fn put(&mut self, key: usize, x: u32, y: u32, node: Node) {
        let mut node = node.keyed(key);
        if self.page_out {
            node = node.leaving(PAGE_OUT);
        }
        if self.page_in {
            node = node.entering(page_in(y));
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
    /// A Segoe Fluent glyph centred in the box.
    pub fn glyph(&mut self, [x, y, w, h]: [u32; 4], g: char, size: f32, argb: u32) -> Result<()> {
        let k = self.key();
        let n = relief(self.ui, g, size, argb)?;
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
    /// A click target over what is drawn under it; `id` from `key()` taken before drawing.
    pub fn hit(
        &mut self,
        id: usize,
        [x, y, w, h]: [u32; 4],
        act: Act,
        name: &str,
        role: Role,
    ) -> Result<()> {
        let n = Node::leaf(w.max(1), h.max(1), Paint::Empty)?.accessible(name, role);
        // What was drawn for this target since its key rides inside it: a press scales it as one.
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
        let n = if kids.is_empty() {
            n
        } else {
            n.with_children(kids)?
        };
        self.put(id, x, y, n);
        self.hits.push(Hit {
            id,
            r: [x, y, w, h],
            act,
        });
        Ok(())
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

    /// The glass card of `w` x `h` with a soft shadow; `top` is empty room above it (a panel
    /// shrinking towards the bottom of the screen keeps its old height for the animation).
    pub fn finish(mut self, w: u32, full: u32, radius: f32, top: u32) -> Result<Frame> {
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
        let (tw, th) = (w + 2 * OUTER, h + 2 * OUTER + top);
        let (cx, cy) = (OUTER, OUTER + top);
        let mut nodes = Vec::new();
        for (i, spread) in [8u32, 5, 2].into_iter().enumerate() {
            let s = spread.min(OUTER);
            nodes.push((
                cx - s,
                cy + 2 - s.min(cy + 2),
                Node::leaf(
                    w + 2 * s,
                    (h + 2 * s).min(th - (cy + 2 - s.min(cy + 2))),
                    Paint::Rect {
                        argb: 0x07000000 + i as u32 * 0x05000000,
                        radius: radius + s as f32,
                        border: None,
                    },
                )?
                .keyed(2 + i),
            ));
        }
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
            plate.material(style).menu_tint()
        } else {
            plate
        };
        nodes.push((cx, cy, plate.keyed(SHELL)));
        let mut body = Vec::new();
        let mut band = Vec::new();
        let mut scroll = None;
        for (x, y, k, n) in self.nodes {
            self.marks.rows.push((k, y));
            if h < full && y >= self.head {
                band.push((x, y - self.head, n));
            } else {
                body.push((x + cx, y + cy, n));
            }
        }
        if h < full {
            let (vp, rows) = (SCROLL + 4 * self.base, SCROLL + 4 * self.base + 1);
            let content = Node::leaf(w, full - self.head, Paint::Empty)?
                .with_children(band)?
                .keyed(rows);
            body.push((
                cx,
                cy + self.head,
                content.viewport(h - self.head)?.keyed(vp),
            ));
            // Soft edges: rows fade out under the header and towards the bottom.
            body.push((cx, cy + self.head, fade(w, self.t.bg, true)?.keyed(vp + 2)));
            body.push((cx, cy + h - FADE, fade(w, self.t.bg, false)?.keyed(vp + 3)));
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
/// The soft edge of a scrolling band, and the room rows keep from it at rest.
pub const FADE: u32 = 12;
/// A strip of the plate's colour fading to clear (`down`: from the top edge), stretched to `w`.
fn fade(w: u32, bg: u32, down: bool) -> Result<Node> {
    let n = 2 * FADE;
    let a = (bg >> 24) as f32 / 255.;
    let bgra: Vec<u8> = (0..n)
        .flat_map(|i| {
            let t = (i as f32 + 0.5) / n as f32;
            let k = a * (if down { 1. - t } else { t }).powf(1.4);
            let ch = |s: u32| (((bg >> s) & 255) as f32 * k).round() as u8;
            [ch(0), ch(8), ch(16), (k * 255.).round() as u8]
        })
        .collect();
    Ok(Node::leaf(
        w,
        FADE,
        Paint::Image {
            width: 1,
            height: n,
            bgra: bgra.into(),
        },
    )?)
}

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
