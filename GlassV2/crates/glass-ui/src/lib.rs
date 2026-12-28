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
mod typing;
pub use typing::*;
mod scroll;
pub use scroll::*;
mod input;
pub use input::*;
mod effects;
pub use effects::{Accent, Appear, Axis, Done, Loop, Ring};
mod motion;
pub use motion::*;
mod bake;
mod blur;
mod faces;
pub mod fade;
pub mod fog;
mod handoff;
mod laptop_side;
pub use laptop_side::{LAPTOP_SIDE, laptop_side};
mod liquid;
pub use glass_sys::tint::{Surface as GlassSurface, draw_as as glass_surface};
pub use liquid::sample::LiveImage;
pub use liquid::wall::{Backing, backing_step};
pub use liquid::{CLEAR_END, Style as Material, effects_on, optical_mix, plate_alpha};
mod native;
mod spin;
pub use spin::Spin;
mod tone;
pub use native::{
    Front, Host, MenuFocus, Ui, allow_over_game, dismiss_front_menu, display_generation,
    halo_shade, preferences_epoch,
};
pub use tone::{Behind, Tone, expect_panel, lift_icon, tone, tone_at, wall_tone};
use windows::Win32::Foundation::E_INVALIDARG;
use windows::core::Result;
/// The rim of a glass drop, for the solid pill under the chosen option of a segmented control:
/// part of the pill's own picture, so it follows the round corners and lifts with
/// [`Host::swell`]. Bright, but soft dark round a solid white pill, where a bright one would
/// not show. The pill keeps its fill, so its ink stays readable.
pub fn drop_rim(mut pill: Node) -> Node {
    let Paint::Rect { argb, border, .. } = &mut pill.paint else {
        return pill;
    };
    // (A see-through white pill, a dark look's, keeps the bright edge.)
    let white = argb.to_be_bytes().iter().all(|&v| v >= 0xf0);
    *border = Some(if white { 0x1400_0000 } else { 0x66ff_ffff });
    pill
}
#[test]
fn a_drop_keeps_its_pill_and_gains_one_round_rim() -> Result<()> {
    let pill = |w, h, argb| {
        Node::leaf(
            w,
            h,
            Paint::Rect {
                argb,
                radius: 14.,
                border: None,
            },
        )
        .map(|n| n.keyed(7))
    };
    for (w, h) in [(90, 28), (200, 40), (10, 28), (90, 2)] {
        for (fill, rim) in [
            (0xff0a_84ff, 0x66ff_ffff),
            (0x47ff_ffff, 0x66ff_ffff),
            (0xffff_ffff, 0x1400_0000),
        ] {
            let drop = drop_rim(pill(w, h, fill)?);
            assert_eq!((drop.key, drop.size()), (Some(7), (w, h)), "the same layer");
            assert!(matches!(
                drop.paint,
                Paint::Rect { argb, radius, border: Some(b) }
                    if argb == fill && radius == 14. && b == rim
            ));
            assert!(drop.children.is_empty(), "no straight line on top");
        }
    }
    let bare = Node::leaf(4, 4, Paint::Empty)?;
    assert!(drop_rim(bare).children.is_empty());
    Ok(())
}
/// Retained lighting for circular buttons and rounded artwork. Both masks
/// share their pixels across sizes and never depend on a sampled desktop.
pub fn face_light(side: u32, round: bool) -> Result<Node> {
    use std::sync::{Arc, OnceLock};
    static DISC: OnceLock<Arc<[u8]>> = OnceLock::new();
    static ART: OnceLock<Arc<[u8]>> = OnceLock::new();
    let cache = if round { &DISC } else { &ART };
    face_image(side, cache.get_or_init(|| face_pixels(round, true, true)))
}
/// A cover's edge light alone: `face_light(side, false)` without its gleam, for a cover
/// whose gleam moves ([`face_gleam`]).
pub fn face_edge(side: u32) -> Result<Node> {
    use std::sync::{Arc, OnceLock};
    static EDGE: OnceLock<Arc<[u8]>> = OnceLock::new();
    face_image(side, EDGE.get_or_init(|| face_pixels(false, true, false)))
}
/// A cover's gleam alone, in a clip with the cover's corners: place it over the cover
/// (`radius`: the cover's, DIP). `id` keys the moving layer, which rests where `face_light`
/// draws its gleam; [`Host::gleam_sweep`] and [`Host::gleam_lean`] move it.
pub fn face_gleam(side: u32, radius: f32, id: usize) -> Result<Node> {
    use std::sync::{Arc, OnceLock};
    static GLEAM: OnceLock<Arc<[u8]>> = OnceLock::new();
    let gleam = face_image(side, GLEAM.get_or_init(|| face_pixels(false, false, true)))?;
    Node::leaf(
        side,
        side,
        Paint::Rect {
            argb: 0,
            radius,
            border: None,
        },
    )?
    .continuous(true)
    .with_children(vec![(0, 0, gleam.keyed(id))])
}
const FACE: u32 = 96;
fn face_image(side: u32, bgra: &std::sync::Arc<[u8]>) -> Result<Node> {
    Node::leaf(
        side,
        side,
        Paint::Image {
            width: FACE,
            height: FACE,
            bgra: bgra.clone(),
        },
    )
}
fn face_pixels(round: bool, shade: bool, gleam: bool) -> std::sync::Arc<[u8]> {
    const N: u32 = FACE;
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
            let glint = (1. - ((u + 0.31) / 0.84).powi(2) - ((v + 0.74) / 0.58).powi(2)).max(0.);
            let light = if round { 126. } else { 74. };
            let mut signed = 0.;
            if gleam {
                signed += light * glint.powi(2);
            }
            if shade {
                signed -= (v + 0.25 * u) * (edge * 143. + 65. * v.max(0.).powi(3));
            }
            let a = (signed.abs() * (d * 48.).clamp(0., 1.)).round() as u8;
            let c = if signed > 0. { a } else { 0 };
            pixels.extend([c, c, c, a]);
        }
    }
    pixels.into()
}
#[test]
fn the_cover_light_splits_into_a_still_edge_and_a_gleam_of_its_own() -> Result<()> {
    let image = |n: &Node| match &n.paint {
        Paint::Image { bgra, .. } => bgra.to_vec(),
        _ => Vec::new(),
    };
    let edge = image(&face_edge(64)?);
    let clip = face_gleam(64, 14., 900)?;
    assert!(clip.continuous && matches!(clip.paint, Paint::Rect { argb: 0, .. }));
    let gleam = &clip.children[0];
    assert_eq!((gleam.key, gleam.size()), (Some(900), (64, 64)));
    let gleam = image(gleam);
    let at = |p: &[u8], x: usize, y: usize| p[(y * 96 + x) * 4 + 3];
    // The gleam is only ever white light, top left; the edge keeps the dark foot.
    assert!(gleam.as_chunks::<4>().0.iter().all(|p| p[0] == p[3]));
    assert!(at(&gleam, 32, 12) > 30 && at(&gleam, 48, 93) == 0);
    assert!(
        at(&edge, 48, 93) > 80 && at(&edge, 32, 12) < at(&image(&face_light(64, false)?), 32, 12)
    );
    Ok(())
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
    /// The soft shadow round a plate whose corner radius is `radius`: see [`Node::shadow`].
    Shadow {
        radius: f32,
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
    /// The id of a node with no key (`stamp`); 0 before it is mounted.
    place: usize,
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
    pub(crate) fill: liquid::Fill,
    tint_ms: u16,
    continuous: bool,
    transparent: bool,
    paint: Paint,
    children: Vec<Node>,
    enter: Option<Appear>,
    exit: Option<Appear>,
    // `leaving_about`: where the exit shrinks about.
    exit_pivot: Option<[f32; 2]>,
}
pub const POSITION: usize = 1 << (usize::BITS - 1);
/// The one plate shadow: how far it reaches, how far down it falls (DIP) and its key.
pub const SHADOW_REACH: u32 = 8;
pub const SHADOW_DROP: u32 = 2;
pub const SHADOW: usize = 840;
/// An inner card or tile on a glass plate: as designed when frosted, thinned with the plate
/// ([`CLEAR_END`]) towards alpha 26, so no white sheet sits behind the text.
pub fn inner(argb: u32, g: u8) -> u32 {
    let a = argb >> 24;
    let thin = (a - a.min(0x1a)) as f32 * CLEAR_END * f32::from(g.min(100)) / 100.;
    let a = a - thin.round() as u32;
    (argb & 0xffffff) | a << 24
}
#[test]
fn inner_cards_thin_with_the_glass() {
    assert_eq!(inner(0xaaffffff, 0), 0xaaffffff);
    assert_eq!(inner(0xaaffffff, 100), 0x70ffffff);
    assert_eq!(inner(0xaaffffff, 50), 0x8dffffff);
    assert_eq!(inner(0x10123456, 100), 0x10123456, "already fainter");
    assert_eq!(inner(0, 100), 0);
    for g in 0..100 {
        assert!(inner(0xbaffffff, g) >> 24 >= inner(0xbaffffff, g + 1) >> 24);
    }
}
#[test]
fn preview_preserves_artwork_bounds() -> Result<()> {
    for (w, h) in [(346, 248), (252, 252), (1, 248), (346, 1)] {
        let sheet = Node::leaf(w, h, Paint::Empty)?
            .keyed(23)
            .preview_sheet(24)?;
        assert_eq!(sheet.size(), (w + 28, h + 30));
        let face = &sheet.children()[1];
        assert_eq!((face.x, face.y), (8, 8));
        let art = &face.children()[0];
        assert_eq!(
            (art.key, art.x, art.y, art.size()),
            (Some(23), 6, 6, (w, h))
        );
        assert_eq!(sheet.enter.expect("entry").scale, 1.);
    }
    Ok(())
}
/// Over white: the frame round the picture stays white, and the shadow outside it fades out.
/// Composited frames, as the raster path draws no shadow.
#[test]
fn a_preview_sheet_has_a_soft_shadow() -> Result<()> {
    use diagnostics::Observer;
    use std::time::{Duration, Instant};
    let ui = Ui::new_proof()?;
    let sheet = Node::leaf(100, 100, Paint::Empty)?.preview_sheet(24)?;
    let face = &sheet.children()[1];
    let (left, right) = (36 + face.x as usize, 36 + (face.x + face.width) as usize);
    let white = Paint::Rect {
        argb: u32::MAX,
        radius: 0.,
        border: None,
    };
    let tree = Node::leaf(200, 200, white)?
        .keyed(1)
        .with_children(vec![(36, 36, sheet)])?;
    let host = ui.host(Kind::Bar, &tree, 100, false)?;
    let mut observer = Observer::proof(&host)?;
    // The green of the middle row, in the last frame after the sheet's 180 ms entrance.
    let mut row = Vec::new();
    let start = Instant::now();
    while start.elapsed() < Duration::from_millis(400) {
        Input::pump(&mut [])?;
        Input::wait(&host, Duration::from_millis(5))?;
        observer.inspect_fixture(None, |w, h, px| {
            let at = (h / 2 * w * 4) as usize;
            row = (0..w as usize).map(|x| px[at + x * 4 + 1]).collect();
        })?;
    }
    let band = [&row[left + 1..left + 5], &row[right - 5..right - 1]].concat();
    assert!(band.iter().all(|&v| v >= 250), "grey frame: {row:?}");
    // From the frame outwards: never darker again, and white in the end.
    for outside in [
        row[left - 8..left]
            .iter()
            .rev()
            .copied()
            .collect::<Vec<_>>(),
        row[right..right + 8].to_vec(),
    ] {
        assert!(outside.windows(2).all(|p| p[1] >= p[0]), "a step: {row:?}");
        let mut greys = outside.clone();
        greys.dedup();
        assert!(greys.len() >= 4, "a hard edge: {row:?}");
        assert!(outside.last().is_some_and(|&v| v >= 252), "{row:?}");
    }
    Ok(())
}

impl Node {
    /// The file stays flat and at the requested size. Six DIP around it hold the lit edge, and
    /// the plate's soft shadow lies round that: the picture lies [`SHADOW_REACH`] + 6 inside the
    /// returned node, which is that much wider on each side and [`SHADOW_DROP`] more below.
    pub fn preview_sheet(self, key: usize) -> Result<Self> {
        let (w, h) = (self.width + 12, self.height + 12);
        let face = Self::leaf(
            w,
            h,
            Paint::Rect {
                argb: 0x27ffffff,
                border: Some(0x99ffffff),
                radius: 8.,
            },
        )?
        .with_children(vec![(6, 6, self)])?;
        let (reach, drop) = (SHADOW_REACH, SHADOW_DROP);
        let (w, h) = (w + 2 * reach, h + 2 * reach);
        // Not `Node::shadow`: its fixed key could meet another plate's in the same stack.
        let shadow = Self::leaf(w, h, Paint::Shadow { radius: 8. })?;
        Self::leaf(w, h + drop, Paint::Empty)?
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
            .with_children(vec![(0, drop, shadow), (reach, reach, face)])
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
    /// The soft shadow of a `width` x `height` plate, keyed [`SHADOW`]. Place it below the
    /// plate at `(x - SHADOW_REACH, y - SHADOW_REACH + SHADOW_DROP)`: it has no paint inside
    /// the plate, and follows the plate's animated size like any keyed shape. A squircle
    /// plate's shadow takes `.continuous(true)`.
    pub fn shadow(width: u32, height: u32, radius: f32) -> Result<Self> {
        let grow = 2 * SHADOW_REACH;
        Ok(Self::leaf(width + grow, height + grow, Paint::Shadow { radius })?.keyed(SHADOW))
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
    /// This fill's colour means something (the user picked it, or it marks a state: on,
    /// selected, warning, accent button): it stays at least 35% at any glass value.
    pub fn colour_fill(mut self) -> Self {
        self.fill = liquid::Fill::Colour;
        self
    }
    /// The ink most of the words in here are drawn in (the halo's rule); `None`: no words.
    pub(crate) fn ink(&self) -> Option<Tone> {
        fn count(n: &Node, votes: &mut i32) {
            if let Paint::Text { argb, .. } = n.paint {
                let [a, r, g, b] = argb.to_be_bytes();
                // (Faint words follow the primary ones.)
                if a >= 0xc0 {
                    let light = u32::from(r) * 2 + u32::from(g) * 7 + u32::from(b) > 1400;
                    *votes += if light { 1 } else { -1 };
                }
            }
            n.children.iter().for_each(|c| count(c, votes));
        }
        let mut votes = 0;
        count(self, &mut votes);
        match votes {
            0 => None,
            v if v > 0 => Some(Tone::Dark),
            _ => Some(Tone::Light),
        }
    }
    /// The music card: its cover colour shows a little more than a plain plate's.
    pub fn song_fill(mut self) -> Self {
        self.fill = liquid::Fill::Song;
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
        self.exit_pivot = None;
        self
    }
    /// `leaving`, shrinking about `pivot` (in the layer's own widths and heights) and staying
    /// whole for the first 60 % of the time: a drop that goes back into its neighbour.
    pub fn leaving_about(mut self, a: Appear, pivot: [f32; 2]) -> Self {
        self.exit = Some(a);
        self.exit_pivot = Some(pivot);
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
    /// Where the character after `before` (the text up to it) starts in this text leaf, DIP
    /// from its left edge: the right side of a right-to-left character.
    pub fn caret_x(&self, before: &str) -> Option<f32> {
        let Paint::Text { layout, .. } = &self.paint else {
            return None;
        };
        let at = before.encode_utf16().count() as u32;
        let (mut x, mut y, mut hit) = (0., 0., Default::default());
        // SAFETY: the node retains the layout; the out-pointers are live locals.
        unsafe { layout.HitTestTextPosition(at, false, &mut x, &mut y, &mut hit) }.ok()?;
        Some(x + self.inset as f32)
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
        match (self.key, self.place) {
            (Some(key), _) => key,
            (None, 0) => index | POSITION,
            (None, place) => place,
        }
    }
    /// The id of the `nth` child without a key under the node `parent`.
    fn placed(parent: usize, nth: usize) -> usize {
        const MIX: u64 = 0x9e37_79b9_7f4a_7c15;
        let h = (parent as u64).wrapping_mul(MIX) ^ (nth as u64 + 1);
        POSITION | (h.wrapping_mul(MIX) >> 1) as usize
    }
    /// Name every node without a key after its parent and its place among that parent's other
    /// keyless children, never by its count in the whole tree: a highlight or a row added
    /// somewhere must not hand one label another's layer, or it flies over from there.
    pub(crate) fn stamp(&mut self) {
        fn walk(n: &mut Node, id: usize) {
            let mut nth = 0;
            for c in &mut n.children {
                if c.key.is_none() {
                    c.place = Node::placed(id, nth);
                    nth += 1;
                }
                let id = c.key.unwrap_or(c.place);
                walk(c, id);
            }
        }
        self.place = POSITION;
        walk(self, self.key.unwrap_or(POSITION));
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
            place: 0,
            accessible: None,
            width,
            height,
            x: 0,
            ink_offsets: None,
            inset: 0,
            y: 0,
            progress: None,
            material: None,
            fill: Default::default(),
            tint_ms: 0,
            continuous: false,
            transparent: false,
            paint,
            children: vec![],
            enter: None,
            exit: None,
            exit_pivot: None,
        })
    }
    /// An empty, see-through node up to 40000 high: the length of a long list that only mounts
    /// the rows in view. It has no picture, so it costs no memory.
    pub fn tall(width: u32, height: u32) -> Result<Self> {
        if height == 0 || height > 40_000 {
            return Err(E_INVALIDARG.into());
        }
        let mut node = Self::leaf(width, 1, Paint::Empty)?;
        node.height = height;
        Ok(node)
    }
    pub fn size(&self) -> (u32, u32) {
        (self.width, self.height)
    }
    pub fn key(&self) -> Option<usize> {
        self.key
    }
    /// Where a keyed node sits inside this one: [x, y, width, height] in logical px.
    pub fn rect_of(&self, key: usize) -> Option<[u32; 4]> {
        if self.key == Some(key) {
            return Some([0, 0, self.width, self.height]);
        }
        self.children
            .iter()
            .find_map(|c| c.rect_of(key).map(|[x, y, w, h]| [x + c.x, y + c.y, w, h]))
    }
    /// How long the keyed node inside this one takes to leave, where it says so itself.
    pub fn exit_ms(&self, key: usize) -> Option<f32> {
        if self.key == Some(key) {
            return self.exit.map(|a| a.ms);
        }
        self.children.iter().find_map(|c| c.exit_ms(key))
    }
    /// What this node draws (tests read the colours a tree was built with).
    pub fn paint(&self) -> &Paint {
        &self.paint
    }
    pub fn children(&self) -> &[Self] {
        &self.children
    }
    /// What a screen reader is told this node is.
    pub fn accessibility(&self) -> Option<(&str, Role)> {
        self.accessible.as_ref().map(|(n, r)| (n.as_str(), *r))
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
