/// Only used on explicit Reply / Actions clicks. Windows owns the action UI.
pub fn open_notifications() {
    windows_shortcut(windows::Win32::UI::Input::KeyboardAndMouse::VK_N);
}

/// Let Explorer provide its own localized power-user menu and actions.
pub fn open_power_user() {
    use windows::Win32::UI::Input::KeyboardAndMouse::*;
    // Don't turn a modified right-click into
    // a different chord or release a Windows key the user is holding.
    if [VK_CONTROL, VK_MENU, VK_SHIFT, VK_LWIN, VK_RWIN, VK_X]
        .iter()
        // SAFETY: GetAsyncKeyState only reads the state of a fixed virtual key.
        .all(|v| unsafe { GetAsyncKeyState(v.0.into()) } >= 0)
    {
        windows_shortcut(VK_X);
    }
}
fn windows_shortcut(key: windows::Win32::UI::Input::KeyboardAndMouse::VIRTUAL_KEY) {
    use windows::Win32::UI::Input::KeyboardAndMouse::*;
    let keys =
        [(VK_LWIN, false), (key, false), (key, true), (VK_LWIN, true)].map(|(key, up)| INPUT {
            r#type: INPUT_KEYBOARD,
            Anonymous: INPUT_0 {
                ki: KEYBDINPUT {
                    wVk: key,
                    dwFlags: if up {
                        KEYEVENTF_KEYUP
                    } else {
                        Default::default()
                    },
                    ..Default::default()
                },
            },
        });
    // SAFETY: one fixed shortcut, all key-up events included in this array.
    unsafe {
        SendInput(&keys, size_of::<INPUT>() as i32);
    }
}
// Evict a small batch on overflow so one new shape cannot flush the entire
// working set. Called on misses only, after successful resource creation.
fn make_room<K, V>(cache: &mut std::collections::HashMap<K, V>, limit: usize) {
    if cache.len() >= limit {
        let mut visited = 0;
        cache.retain(|_, _| {
            visited += 1;
            visited > limit.div_ceil(8)
        });
    }
}

mod edit;
pub use edit::*;
mod scroll;
pub use scroll::*;
mod input;
pub use input::*;
mod effects;
pub use effects::{Accent, Appear, Done, Loop, Ring};
mod motion;
pub use motion::*;
mod blur;
mod liquid;
pub use glass_sys::tint::{Surface as GlassSurface, draw_as as glass_surface};
pub use liquid::{Style as Material, optical_mix};
mod native;
pub use native::{Front, Host, MenuFocus, Ui, display_generation, preferences_epoch};
use windows::Win32::Foundation::E_INVALIDARG;
use windows::core::Result;
/// Retained lighting for circular buttons and rounded artwork. Both masks
/// share their pixels across sizes and never depend on a sampled desktop.
pub fn face_light(side: u32, round: bool) -> Result<Node> {
    use std::sync::{Arc, OnceLock};
    static DISC: OnceLock<Arc<[u8]>> = OnceLock::new();
    static ART: OnceLock<Arc<[u8]>> = OnceLock::new();
    const N: u32 = 96;
    let cache = if round { &DISC } else { &ART };
    let bgra = cache.get_or_init(|| {
        let mut pixels = Vec::with_capacity((N * N * 4) as usize);
        let radius = if round { 1. } else { 14. / 32. };
        let pos = |i: u32| (2. * i as f32 + 1.) / N as f32 - 1.;
        let inset = |p: f32| (p.abs() - 1. + radius).max(0.);
        for y in 0..N {
            let v = pos(y);
            for x in 0..N {
                let u = pos(x);
                let d = radius - inset(u).hypot(inset(v));
                let edge = (1. - d / 0.09).clamp(0., 1.);
                let gleam =
                    (1. - ((u + 0.31) / 0.84).powi(2) - ((v + 0.74) / 0.58).powi(2)).max(0.);
                let light = if round { 126. } else { 74. };
                let signed = light * gleam.powi(2)
                    - (v + 0.25 * u) * (edge * 143. + 65. * v.max(0.).powi(3));
                let a = (signed.abs() * (d * 48.).clamp(0., 1.)).round() as u8;
                let c = if signed > 0. { a } else { 0 };
                pixels.extend([c, c, c, a]);
            }
        }
        pixels.into()
    });
    Node::leaf(
        side,
        side,
        Paint::Image {
            width: N,
            height: N,
            bgra: bgra.clone(),
        },
    )
}
#[test]
fn face_light_keeps_glyph_clear_and_lights_one_side() -> Result<()> {
    for round in [false, true] {
        let Paint::Image { bgra, .. } = face_light(48, round)?.paint else {
            unreachable!()
        };
        let px = |x: usize, y: usize| &bgra[(y * 96 + x) * 4..][..4];
        assert_eq!(px(0, 0), &[0; 4]);
        assert_eq!(px(48, 48), &[0; 4]);
        assert!(px(32, 12)[0] > 60);
        assert!(px(48, 93)[3] > 80 && px(48, 93)[0] == 0);
    }
    Ok(())
}

#[derive(Clone, Copy, Debug)]
pub enum Kind {
    Bar,
    Popup,
    Panel,
    Overlay,
}
#[derive(Clone, Copy)]
pub enum Flow {
    Row,
    Column,
    Stack,
    Grid(usize),
}
#[derive(Clone, Copy)]
pub enum Align {
    Start,
    Center,
    End,
}
#[derive(Clone, PartialEq)]
pub enum Paint {
    Empty,
    Rect {
        argb: u32,
        radius: f32,
        border: Option<u32>,
    },
    Text {
        layout: windows::Win32::Graphics::DirectWrite::IDWriteTextLayout,
        argb: u32,
    },
    /// Display-sized premultiplied BGRA, row-major.
    Image {
        width: u32,
        height: u32,
        bgra: std::sync::Arc<[u8]>,
    },
}
#[derive(Clone)]
pub struct Node {
    key: Option<usize>,
    accessible: Option<(String, Role)>,
    width: u32,
    height: u32,
    x: u32,
    ink_offsets: Option<[i8; 5]>,
    // Text drawn this far right inside a fixed-width leaf (`fixed_width`).
    pub(crate) inset: u32,
    y: u32,
    progress: Option<f32>,
    material: Option<Material>,
    pub(crate) tint_cap: u8,
    tint_ms: u16,
    continuous: bool,
    transparent: bool,
    paint: Paint,
    children: Vec<Node>,
    enter: Option<Appear>,
    exit: Option<Appear>,
}
pub const POSITION: usize = 1 << (usize::BITS - 1);
// Icon surfaces can expose their backdrop. Keep the normal liquid ceiling
// and restore the full tint range for deliberate frosting or a thick tint.
fn icon_cap(frost: u8, tint: u8) -> u8 {
    let amount = frost
        .max(tint.saturating_sub(50).saturating_mul(2))
        .min(100);
    let cap = 105 + 85 * u16::from(amount) / 100;
    // The source fill also scales below midpoint. Match it here so a dark
    // wallpaper does not flatten the slider across the 31..50 range.
    (cap * u16::from(tint.min(50)) / 50) as u8
}
#[test]
fn icon_plate_respects_frost_and_tint() {
    assert_eq!(icon_cap(100, 0), 0);
    assert!(icon_cap(0, 40) < icon_cap(0, 50));
    assert_eq!(icon_cap(0, 50), 105);
    assert_eq!(icon_cap(100, 50), 190);
    assert_eq!(icon_cap(0, 100), 190);
    for i in 0..100 {
        assert!(icon_cap(i, 50) <= icon_cap(i + 1, 50));
        assert!(icon_cap(0, i) <= icon_cap(0, i + 1));
    }
}
#[test]
fn preview_preserves_artwork_bounds() -> Result<()> {
    for (w, h) in [(346, 248), (252, 252), (1, 248), (346, 1)] {
        let sheet = Node::leaf(w, h, Paint::Empty)?
            .keyed(23)
            .preview_sheet(24)?;
        assert_eq!(sheet.size(), (w + 12, h + 16));
        let art = &sheet.children()[1].children()[0];
        assert_eq!(
            (art.key, art.x, art.y, art.size()),
            (Some(23), 6, 6, (w, h))
        );
        assert_eq!(sheet.enter.expect("entry").scale, 1.);
    }
    Ok(())
}

impl Node {
    /// The file stays flat and at the requested size. Six DIP around the
    /// content hold the lit edge, with another four below for its shadow.
    pub fn preview_sheet(self, key: usize) -> Result<Self> {
        let (w, h) = (self.width + 12, self.height + 12);
        let plate = |argb, border| {
            Self::leaf(
                w,
                h,
                Paint::Rect {
                    argb,
                    border,
                    radius: 8.,
                },
            )
        };
        let face = plate(0x27ffffff, Some(0x99ffffff))?.with_children(vec![(6, 6, self)])?;
        Self::leaf(w, h + 4, Paint::Empty)?
            .keyed(key)
            .entering(Appear {
                offset: [0., 4.],
                scale: 1.,
                ms: 180.,
                ..Appear::ENTER
            })
            .leaving(Appear {
                offset: [0., 4.],
                scale: 1.,
                ..Appear::EXIT
            })
            .with_children(vec![(0, 4, plate(0x22000000, None)?), (0, 0, face)])
    }

    fn same_accessibility(&self, other: &Node) -> bool {
        fn walk<'a>(node: &'a Node, origin: [u32; 2], out: &mut Vec<(&'a str, Role, [u32; 4])>) {
            let (x, y) = (origin[0] + node.x, origin[1] + node.y);
            if let Some((name, role)) = &node.accessible {
                out.push((name, *role, [x, y, node.width, node.height]));
            }
            for child in &node.children {
                walk(child, [x, y], out);
            }
        }
        let (mut a, mut b) = (vec![], vec![]);
        walk(self, [0, 0], &mut a);
        walk(other, [0, 0], &mut b);
        a == b
    }
    /// A fixed-width rounded track whose fill is independent from its hit area.
    pub fn filled(mut self, value: f32) -> Result<Self> {
        if !(0.0..=1.0).contains(&value) || !matches!(self.paint, Paint::Rect { .. }) {
            return Err(E_INVALIDARG.into());
        }
        self.progress = Some(value);
        Ok(self)
    }
    /// Locate child nodes in measured logical rectangles. Offsets are always
    /// relative to this parent, including for input and retained relayout.
    pub fn with_children(mut self, children: Vec<(u32, u32, Node)>) -> Result<Self> {
        if children.len() > 8192 || !matches!(self.paint, Paint::Empty | Paint::Rect { .. }) {
            return Err(E_INVALIDARG.into());
        }
        self.children.clear();
        for (x, y, mut child) in children {
            if x > self.width
                || y > self.height
                || child.width > self.width - x
                || child.height > self.height - y
            {
                return Err(E_INVALIDARG.into());
            }
            child.x = x;
            child.y = y;
            self.children.push(child);
        }
        Ok(self)
    }
    /// A local plate has its own backdrop clipped to the same rounded geometry.
    /// Give a plain rectangular layer the same continuous corners as a glass plate.
    pub fn continuous(mut self, enabled: bool) -> Self {
        self.continuous = enabled;
        self
    }
    pub fn material(mut self, style: Material) -> Self {
        // Trees are rebuilt when the glass level moves: this thread's plates take it now.
        liquid::follow();
        self.material = Some(style);
        self
    }
    /// Apps and Dock use local contrast on their controls. No plate-wide
    /// alpha floor: a zero slider must remain clear even at maximum blur.
    pub fn icon_tint(mut self) -> Self {
        let fallback = if self.material.is_some_and(|m| m.frosted) {
            100
        } else {
            0
        };
        self.tint_cap = liquid::optical_cap(
            icon_cap(
                glass_sys::tint::thread_level().unwrap_or(fallback),
                glass_sys::tint::level(),
            ),
            true,
        );
        self
    }
    /// Use a readable plate even at liquid level. The Dock's icon-only plate
    /// can still follow its clear-to-frosted setting without a text floor.
    pub fn readable_tint(mut self) -> Self {
        let floor = match glass_sys::tint::drawing() {
            Some(GlassSurface::Dock) => {
                140 * u32::from(glass_sys::tint::thread_level().unwrap_or(0)) / 100
            }
            _ => 140,
        };
        self.tint_cap = liquid::optical_cap(190, false);
        if let Paint::Rect { argb, .. } = &mut self.paint {
            *argb = (*argb & 0xffffff) | ((*argb >> 24).max(floor) << 24);
        }
        self
    }
    pub const MENU_TINT_CAP: u8 = 230;
    /// Text-dense menus supply their own contrast-tested slider range.
    pub fn menu_tint(mut self) -> Self {
        self.tint_cap = liquid::optical_cap(Self::MENU_TINT_CAP, false);
        self
    }
    /// A root without a full rectangular backdrop, e.g. an island bar.
    pub fn transparent(mut self) -> Self {
        self.transparent = true;
        self
    }

    /// How this keyed node appears when `animate_tree` first mounts it under an
    /// existing parent (default `Appear::ENTER`; `Appear::NONE` to pop in).
    pub fn entering(mut self, a: Appear) -> Self {
        self.enter = Some(a);
        self
    }
    /// How this keyed node leaves when `animate_tree` drops it (default `Appear::EXIT`).
    pub fn leaving(mut self, a: Appear) -> Self {
        self.exit = Some(a);
        self
    }
    /// Give a text leaf a fixed width with its text aligned inside, so a value that
    /// gains or loses a digit ("9%" to "10%") stays the same size and `Host::replace`
    /// repaints only its sprite. Fails if the text is wider than `width`.
    pub fn fixed_width(mut self, width: u32, align: Align) -> Result<Self> {
        if !matches!(self.paint, Paint::Text { .. }) || width < self.width || width > 8192 {
            return Err(E_INVALIDARG.into());
        }
        let room = width - self.width + self.inset;
        self.inset = match align {
            Align::Start => 0,
            Align::Center => room / 2,
            Align::End => room,
        };
        self.width = width;
        Ok(self)
    }
    /// Match a retained fill to a longer color transition. Zero keeps the
    /// default hover timing. Reduced motion still uses its short crossfade.
    pub fn tint_duration(mut self, ms: u16) -> Self {
        self.tint_ms = ms;
        self
    }
    /// Supply persistent IDs for dynamic trees. Static fixtures default to preorder.
    pub fn keyed(mut self, key: usize) -> Self {
        self.key = Some(key);
        self
    }
    pub fn accessible(mut self, name: &str, role: Role) -> Self {
        self.accessible = Some((name.to_owned(), role));
        self
    }
    fn id(&self, index: usize) -> usize {
        self.key.unwrap_or(index | POSITION)
    }

    pub fn leaf(width: u32, height: u32, paint: Paint) -> Result<Self> {
        if width == 0 || height == 0 || width > 8192 || height > 8192 {
            return Err(E_INVALIDARG.into());
        }
        match &paint {
            Paint::Image {
                width: w,
                height: h,
                bgra,
            } if *w == 0
                || *h == 0
                || *w > 8192
                || *h > 8192
                || bgra.len() != *w as usize * *h as usize * 4 =>
            {
                return Err(E_INVALIDARG.into());
            }
            Paint::Rect { radius, .. } if !radius.is_finite() || *radius < 0. => {
                return Err(E_INVALIDARG.into());
            }
            _ => {}
        }
        Ok(Self {
            key: None,
            accessible: None,
            width,
            height,
            x: 0,
            ink_offsets: None,
            inset: 0,
            y: 0,
            progress: None,
            material: None,
            tint_cap: 105,
            tint_ms: 0,
            continuous: false,
            transparent: false,
            paint,
            children: vec![],
            enter: None,
            exit: None,
        })
    }
    pub fn size(&self) -> (u32, u32) {
        (self.width, self.height)
    }
    pub fn children(&self) -> &[Self] {
        &self.children
    }
    /// Small physical corrections for optical alignment at 100–200% in 25% increments.
    pub fn align_ink(mut self, offsets: [i8; 5]) -> Self {
        // A fractional final pixel can extend past the rounded advance.
        if self.ink_offsets.is_none()
            && matches!(self.paint, Paint::Text { .. })
            && self.width < 8192
        {
            self.width += 1;
        }
        self.ink_offsets = Some(offsets.map(|x| x.clamp(-6, 6)));
        self
    }
    fn ink_offset(&self, scale: f32) -> f32 {
        let step = (4. * scale).round() as usize;
        self.ink_offsets
            .and_then(|v| v.get(step.wrapping_sub(4)).copied())
            .unwrap_or_default() as f32
    }
    pub fn origin(&self) -> (u32, u32) {
        (self.x, self.y)
    }
    pub fn group(
        flow: Flow,
        pad: u32,
        gap: u32,
        align: Align,
        mut children: Vec<Self>,
    ) -> Result<Self> {
        if children.is_empty()
            || children.len() > 8192
            || pad > 4096
            || gap > 8192
            || matches!(flow, Flow::Grid(0))
        {
            return Err(E_INVALIDARG.into());
        }
        let count = children.len() as u32;
        let w = children.iter().map(|v| v.width).max().unwrap_or_default();
        let h = children.iter().map(|v| v.height).max().unwrap_or_default();
        let offset = |d| match align {
            Align::Start => 0,
            Align::Center => d / 2,
            Align::End => d,
        };
        let mut cursor = 0;
        for (i, v) in children.iter_mut().enumerate() {
            let (x, y) = match flow {
                Flow::Row => {
                    let x = cursor;
                    cursor += v.width + gap;
                    (x, offset(h - v.height))
                }
                Flow::Column => {
                    let y = cursor;
                    cursor += v.height + gap;
                    (offset(w - v.width), y)
                }
                Flow::Stack => (offset(w - v.width), offset(h - v.height)),
                Flow::Grid(cols) => (
                    (i % cols) as u32 * (w + gap) + offset(w - v.width),
                    (i / cols) as u32 * (h + gap) + offset(h - v.height),
                ),
            };
            v.x = x + pad;
            v.y = y + pad;
        }
        let (width, height) = match flow {
            Flow::Row => (cursor - gap, h),
            Flow::Column => (w, cursor - gap),
            Flow::Stack => (w, h),
            Flow::Grid(cols) => {
                let n = cols.min(children.len()) as u32;
                (n * (w + gap) - gap, count.div_ceil(n) * (h + gap) - gap)
            }
        };
        let mut parent = Self::leaf(width + 2 * pad, height + 2 * pad, Paint::Empty)?;
        parent.children = children;
        Ok(parent)
    }
}
#[test]
fn layouts() -> Result<()> {
    let odd = Node::group(
        Flow::Stack,
        1,
        0,
        Align::Center,
        vec![
            Node::leaf(9, 7, Paint::Empty)?,
            Node::leaf(4, 4, Paint::Empty)?,
        ],
    )?;
    assert_eq!(odd.children()[1].origin(), (3, 2));
    assert!(Node::leaf(0, 1, Paint::Empty).is_err());
    let items = || -> Result<Vec<Node>> {
        Ok(vec![
            Node::leaf(10, 20, Paint::Empty)?,
            Node::leaf(20, 10, Paint::Empty)?,
            Node::leaf(8, 8, Paint::Empty)?,
        ])
    };
    for (flow, size, last) in [
        (Flow::Row, (48, 24), (38, 8)),
        (Flow::Column, (24, 48), (8, 38)),
        (Flow::Grid(2), (47, 47), (8, 31)),
        (Flow::Stack, (24, 24), (8, 8)),
    ] {
        let group = Node::group(flow, 2, 3, Align::Center, items()?)?;
        assert_eq!(group.size(), size);
        assert_eq!(group.children()[2].origin(), last)
    }
    assert!(Node::group(Flow::Grid(0), 0, 0, Align::Start, items()?).is_err());
    assert!(
        Node::leaf(
            1,
            1,
            Paint::Image {
                width: 1,
                height: 1,
                bgra: vec![0; 3].into()
            }
        )
        .is_err()
    );
    Ok(())
}

impl Node {
    /// Clips a column at its natural width without shortening its contents.
    /// A translating strip keeps its full layout inside a narrower clipped parent.
    pub fn horizontal_viewport(self, width: u32) -> Result<Self> {
        let mut frame = Self::leaf(width, self.height, Paint::Empty)?;
        frame.children.push(self);
        Ok(frame)
    }
    pub fn viewport(self, height: u32) -> Result<Self> {
        let mut frame = Self::leaf(self.width, height, Paint::Empty)?;
        frame.children.push(self);
        Ok(frame)
    }
}
pub mod diagnostics;
pub mod pacing;

#[test]
fn separate_namespaces() -> Result<()> {
    for i in 0..14 {
        let node = Node::leaf(8, 8, Paint::Empty)?;
        assert_ne!(node.id(i), node.keyed(12).id(i));
    }
    Ok(())
}

#[test]
fn absolute_children() {
    let node = || Node::leaf(10, 8, Paint::Empty).expect("test");
    assert!(node().with_children(vec![(1, 0, node())]).is_err());
    assert!(node().with_children(vec![(u32::MAX, 0, node())]).is_err());
    let parent = Node::leaf(30, 20, Paint::Empty)
        .expect("test")
        .with_children(vec![(6, 4, node().keyed(99))])
        .expect("layout");
    assert_eq!(parent.hit(6, 4, &[99]), Some(99));
    assert_eq!(parent.hit(16, 4, &[99]), None);
}

/// Wait for the next DWM composition boundary. Pace CPU-driven motion (count-up,
/// genie, thumbnails, OSD fades) on this instead of a fixed 6 or 16 ms sleep.
/// It blocks up to one refresh, so call it only while such motion runs.
pub fn flush_frame() -> windows::core::Result<()> {
    // SAFETY: no arguments, handles or caller-owned storage.
    unsafe { windows::Win32::Graphics::Dwm::DwmFlush() }
}
