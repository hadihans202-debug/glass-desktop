use crate::*;
use glass_ui::{Node, Paint, Role, Ui};

const BLUE: u32 = 0xff399bff;
const GREEN: u32 = 0xff23d762;
const INK: u32 = 0xffebedf5;
pub const EQ: usize = 600;
/// Drifting colour layers inside the bars: two per bar.
pub const EQ_FLOW: usize = 640;
pub const CHARGE: usize = 700;

pub const STATUS: usize = 51;
/// Island activity ids start here (glyph +2, words +3).
/// The compositor ring of a pill or bubble (activity_draw strokes it at base + 1).
pub(crate) fn ring_key(r: Route) -> usize {
    activity_draw::base(r.key()) + 1
}
pub(crate) fn island_base() -> usize {
    activity_draw::base(Route::Song.key())
}
/// The stroke of ring `key`: her three turning ones are thinner.
pub(crate) fn ring_width(key: usize) -> f32 {
    if GYRO.contains(&((key - 1200) % 32)) {
        GYRO_W
    } else {
        RING_W
    }
}
/// Rasterised bitmaps by their inputs, so a render that changes nothing else
/// does not rebuild them pixel by pixel.
pub(crate) fn cached(key: [u32; 7], make: impl FnOnce() -> Vec<u8>) -> std::sync::Arc<[u8]> {
    thread_local! {
        static CACHE: std::cell::RefCell<std::collections::HashMap<[u32; 7], std::sync::Arc<[u8]>>> =
            Default::default();
    }
    CACHE.with_borrow_mut(|c| {
        if c.len() > 64 {
            c.clear()
        }
        c.entry(key).or_insert_with(|| make().into()).clone()
    })
}
/// Leaving like the entry in reverse (toast 0.91, bubbles from their fan scale).
fn shrink_out(scale: f32) -> glass_ui::Appear {
    glass_ui::Appear {
        ms: 160.,
        scale,
        ..glass_ui::Appear::EXIT
    }
}
/// The size a toast comes from and goes to.
pub(crate) const TOAST: f32 = 0.91;
/// The neck between the island and its first bubble.
pub(crate) const JOIN: usize = 1797;
pub const LEFT: usize = 52;

/// Each bar's own colour, inside its dark or light edge.
pub(crate) const EQ_CORE: usize = EQ_FLOW + 20;
/// The open card's cover shine: the clip in the cover's shape, and the gleam that moves in it.
pub(crate) const SHINE_CLIP: usize = 1848;
pub(crate) const SHINE: usize = 1849;
/// The glass value for the fills this crate thins itself (0, as designed, with "Reduce
/// transparency").
pub(crate) fn glass() -> u8 {
    (glass_ui::optical_mix() * 100.).round() as u8
}
/// Secondary words on glass: never fainter than reads over a white or black window; the halo
/// glass-ui bakes round them does the rest.
fn quiet(ink: u32, a: u32) -> u32 {
    let a = if glass_sys::tint::solid() {
        a
    } else {
        a.max(0xd9)
    };
    (ink & 0xffffff) | a << 24
}
/// What sits right behind a mark that is not text (a battery, a ring, a track), as the halo
/// does behind words: the tone opposite to `ink`. Nothing on the solid plates of "Reduce
/// transparency".
pub(crate) fn behind(ink: u32) -> u32 {
    if glass_sys::tint::solid() {
        0
    } else {
        opposite(ink)
    }
}
fn opposite(ink: u32) -> u32 {
    if config::luminance(ink) > 0.18 {
        0x94000000
    } else {
        0x94ffffff
    }
}
/// Lyric words still to be sung: the faintest that still reads over any window.
const UNSUNG: u32 = 0xc4;
/// The key of a mark inside its own edge, from the edge's key.
const INSIDE: usize = 5000;
/// A progress track (`w` x `h`) with that edge 1 DIP round it: place it 1 DIP up and left.
pub(crate) fn rail(id: usize, w: u32, h: u32, ink: u32) -> Result<Node> {
    track(id, w, h, ink, 0x66)
}
/// `rail` with its line at `alpha` of the ink: fainter under a fill that is not the ink.
fn track(id: usize, w: u32, h: u32, ink: u32, alpha: u32) -> Result<Node> {
    let line = shape(
        rect(0, 0, w, h),
        (ink & 0xffffff) | if glass_sys::tint::solid() { 55 } else { alpha } << 24,
        h as f32 / 2.,
        None,
    )?;
    Ok(shape(
        rect(0, 0, w + 2, h + 2),
        behind(ink),
        h as f32 / 2. + 1.,
        None,
    )?
    .keyed(id)
    .with_children(vec![(1, 1, line.keyed(id + INSIDE))])?)
}
struct Scene {
    bounds: Rect,
    children: Vec<(u32, u32, Node)>,
}
impl Scene {
    fn new(bounds: Rect) -> Self {
        Self {
            bounds,
            children: vec![],
        }
    }
    fn place(&mut self, x: u32, y: u32, node: Node) -> Result<()> {
        let dx = x.checked_sub(self.bounds.x).ok_or("invalid child x")?;
        let dy = y.checked_sub(self.bounds.y).ok_or("invalid child y")?;
        let (w, h) = node.size();
        if dx + w > self.bounds.w || dy + h > self.bounds.h {
            return Err("invalid child bounds".into());
        }
        self.children.push((dx, dy, node));
        Ok(())
    }
    fn centered(&mut self, r: Rect, node: Node) -> Result<()> {
        let (w, h) = node.size();
        if w > r.w || h > r.h {
            return Err("insufficient space".into());
        }
        self.place(r.x + (r.w - w) / 2, r.y + (r.h - h) / 2, node)
    }
    fn add(&mut self, r: Rect, id: usize, argb: u32, radius: f32) -> Result<()> {
        self.place(r.x, r.y, shape(r, argb, radius, None)?.keyed(id))
    }
    /// `mark`'s edge in the tone behind it, 1 DIP round (`tone` 0: none).
    fn edge(&mut self, mark: Rect, id: usize, tone: u32) -> Result<()> {
        if tone == 0 {
            return Ok(());
        }
        let near = rect(mark.x - 1, mark.y - 1, mark.w + 2, mark.h + 2);
        self.add(near, id, tone, 3.5)
    }
    fn finish(self, n: Node) -> Result<Node> {
        Ok(n.with_children(self.children)?)
    }
    /// [`Self::finish`] for a glass plate whose content changes while it is up. A plate that
    /// takes a new size or tint is mounted anew, and that drops the parts still fading out on
    /// it at once: an empty plate until the new ones are in. In a frame of their own (`key`,
    /// in from the plate by left, top, right, bottom) they cross over. A part that reaches past
    /// the frame lies on the plate itself, under the rest.
    fn steady(self, n: Node, key: usize, [l, t, r, b]: [u32; 4]) -> Result<Node> {
        let (w, h) = n.size();
        if w <= l + r || h <= t + b {
            return self.finish(n);
        }
        let inside = |(x, y, n): &(u32, u32, Node)| {
            let (nw, nh) = n.size();
            *x >= l && *y >= t && x + nw <= w - r && y + nh <= h - b
        };
        let (mut parts, mut all): (Vec<_>, Vec<_>) = self.children.into_iter().partition(inside);
        for part in &mut parts {
            (part.0, part.1) = (part.0 - l, part.1 - t);
        }
        let frame = Node::leaf(w - l - r, h - t - b, Paint::Empty)?;
        all.push((l, t, frame.keyed(key).transparent().with_children(parts)?));
        Ok(n.with_children(all)?)
    }
}
fn shape(r: Rect, argb: u32, radius: f32, border: Option<u32>) -> Result<Node> {
    Ok(Node::leaf(
        r.w,
        r.h,
        Paint::Rect {
            argb,
            radius,
            border,
        },
    )?)
}
/// Settings > Menu Bar "Full-screen video and games" = Clock pill (V1): over fullscreen video
/// the bar folds to the time alone, a dark glass pill (readable over any picture).
pub fn clock_pill(ui: &Ui, s: &Settings, t: Time) -> Result<Node> {
    let mut time = String::new();
    for (key, part) in clock_parts(&s.clock, t).into_iter().filter(|p| p.0 >= 310) {
        if key == 320 {
            time.push(' ');
        }
        time.push_str(&part);
    }
    let text = label(ui, &time, true, 160, INK)?;
    let (w, h) = text.size();
    let r = rect(0, 0, w + 24, 24);
    let pill = capsule(r, s, 0xb816161c, Route::Clock.key(), true)?;
    Ok(pill.with_children(vec![(12, (24 - h.min(24)) / 2, text)])?)
}
pub(crate) fn auto_tone(s: &Settings) -> Option<(u32, u32)> {
    if (s.wallpaper == 0 && s.tone.is_none())
        || s.enabled(BARE)
        || s.enabled(LIGHT)
        || matches!(
            s.options.get("bar_colour").map(String::as_str),
            Some("light" | "dark")
        )
    {
        return None;
    }
    // Fixtures give a wallpaper colour only: the same decision, from that colour.
    let tone = s.tone.unwrap_or_else(|| {
        let [b, g, r, _] = s.wallpaper.to_le_bytes().map(f32::from);
        let seen = (0.2126 * r + 0.7152 * g + 0.0722 * b) / 255.;
        glass_ui::tone(glass_ui::Behind::Picture(seen), glass_ui::Tone::Dark)
    });
    Some((
        glass_core::glass_fill(s.bar_wash(), tone.ground(), s.frosted),
        tone.ink(),
    ))
}
/// Dark words lie on the bar (its tone, or the owner's light pills).
fn bright(s: &Settings) -> bool {
    match auto_tone(s) {
        Some((_, ink)) => config::luminance(ink) < 0.18,
        None if s.enabled(BARE) => s.tone == Some(glass_ui::Tone::Light),
        None => s.enabled(LIGHT),
    }
}
/// The tone of an open card after Windows' look changed: from its own picture, from Windows
/// with none to be had ("Reduce transparency"), else as it was.
pub(crate) fn still_tone(host: &glass_ui::Host, was: glass_ui::Tone) -> glass_ui::Tone {
    let windows = glass_sys::tint::solid().then(glass_ui::Tone::windows);
    host.tone().or(windows).unwrap_or(was)
}
/// A coloured mark moved toward the ink until it reads as words do, over any window or, on the
/// `black` bar, over that.
pub(crate) fn legible(black: bool, argb: u32, ink: u32) -> u32 {
    if glass_sys::tint::solid() {
        return argb;
    }
    let fill = if config::luminance(ink) > 0.18 {
        0x0c1016
    } else {
        0xffffff
    };
    let windows: &[u32] = if black { &[0] } else { &[0, 0xffffff] };
    (0..10)
        .map(|part| mix(argb, ink, part * 10))
        .find(|&c| {
            windows
                .iter()
                .all(|&w| glass_edge(c, fill, glass(), false, w) >= 4.5)
        })
        .unwrap_or(ink)
}
/// Contrast of `ink` beside a glyph: a black or white window under the plate's fill at its
/// strength for `g` (glass-ui `look`), with the halo glass-ui bakes round the words (three of
/// its eight 25% copies meet at a stroke).
pub(crate) fn glass_edge(ink: u32, fill: u32, g: u8, song: bool, window: u32) -> f64 {
    let plate = (fill & 0xffffff) | u32::from(glass_ui::plate_alpha(g, song)) << 24;
    let tint = if config::luminance(ink) > 0.18 {
        0
    } else {
        0xffffff
    };
    let halo = tint | u32::from(glass_ui::halo_shade()) << 24;
    let under = glass_ui::over(halo, glass_ui::over(plate, window | 0xff000000));
    let (a, b) = (
        config::luminance(glass_ui::over(ink, under)) + 0.05,
        config::luminance(under) + 0.05,
    );
    a.max(b) / a.min(b)
}
#[test]
fn contrast_on_extreme_backdrops() {
    for g in [0, 25, 50, 75, 100] {
        glass_sys::tint::force_liquid(Some(g));
        for rgb in [0x101010, 0x689ad5, 0xffffff] {
            let mut s = Settings {
                wallpaper: rgb,
                ..Default::default()
            };
            s.looks = 0;
            s.options.insert("bar_colour".into(), "glass".into());
            for name in [
                "clear", "frost", "graphite", "ocean", "teal", "mint", "lavender", "rose",
                "sunset", "ruby",
            ] {
                s.wash = config::color(name);
                let (fill, ink) = auto_tone(&s).expect("auto");
                for window in [0, 0xffffff] {
                    let seen = glass_edge(ink, fill, g, false, window);
                    assert!(
                        seen >= 4.5,
                        "{name} {g} {rgb:06x} on {window:06x}: {seen:.2}"
                    );
                }
            }
            s.looks = BARE;
            assert!(auto_tone(&s).is_none());
        }
    }
    glass_sys::tint::force_liquid(None);
}
/// The owner picked this bar colour by name (not the dark default, the wallpaper's or an
/// app's): it keeps enough strength to read as that colour on clear glass.
fn picked(s: &Settings) -> bool {
    let is = |key: &str| s.options.get(key).map(String::as_str);
    is("bar_colour") == Some("glass")
        && !matches!(is("glass_colour"), Some("wallpaper" | "perapp" | "permenu"))
        && s.bar_wash() != 0
}
/// A bar plate: its colour, at the engine's strength for the one glass value.
fn bar_plate(n: Node, s: &Settings) -> Node {
    let n = n.material(glass_ui::Material {
        wash: s.bar_wash(),
        frosted: s.frosted,
        ..Default::default()
    });
    if picked(s) { n.colour_fill() } else { n }
}
fn capsule(r: Rect, s: &Settings, palette: u32, id: usize, blur: bool) -> Result<Node> {
    let bare = s.enabled(BARE) && id != Route::Song.key();
    let color = if bare { 0 } else { palette };
    let edge = s
        .enabled(OUTLINE)
        .then_some(if s.enabled(LIGHT) && !s.enabled(BARE) {
            0x55262b37
        } else {
            0x75ffffff
        });
    let n = shape(r, color, r.h as f32 / 2., edge)?.keyed(id);
    Ok(if blur && !bare { bar_plate(n, s) } else { n })
}
/// The dim over a paused cover.
const DIM: u32 = 0x50000000;
fn mix(a: u32, b: u32, part: u32) -> u32 {
    let channel = |shift: u32| {
        ((((a >> shift) & 255) * (100 - part) + ((b >> shift) & 255) * part) / 100) << shift
    };
    (a & 0xff000000) | channel(16) | channel(8) | channel(0)
}
// At most one cover, one logo and two card sizes, even if both inputs are 16px.
struct Cached {
    image: Image,
    size: u32,
    mono: bool,
    rounded: bool,
    node: Node,
}
thread_local! {static IMAGES: std::cell::RefCell<std::collections::VecDeque<Cached>> = const { std::cell::RefCell::new(std::collections::VecDeque::new()) };}
/// Give memory back: this thread's prepared pictures go.
pub(crate) fn forget() {
    IMAGES.with_borrow_mut(|cache| *cache = Default::default());
}
pub(crate) fn image(source: Option<&Image>, size: u32, rounded: bool, mono: bool) -> Result<Node> {
    let Some(src) = source else {
        return prepare_image(None, size, rounded, mono);
    };
    IMAGES.with_borrow_mut(|cache| {
        if let Some(old) = cache.iter().find(|old| {
            old.size == size
                && old.mono == mono
                && old.rounded == rounded
                && old.image.width == src.width
                && old.image.height == src.height
                && std::sync::Arc::ptr_eq(&old.image.pixels, &src.pixels)
        }) {
            return Ok(old.node.clone());
        }
        let node = prepare_image(Some(src), size, rounded, mono)?;
        if cache.len() == 4 {
            cache.pop_front();
        }
        cache.push_back(Cached {
            image: src.clone(),
            size,
            rounded,
            mono,
            node: node.clone(),
        });
        Ok(node)
    })
}
fn prepare_image(source: Option<&Image>, size: u32, rounded: bool, mono: bool) -> Result<Node> {
    // Keep one source in the feed. Retained nodes need at most the 200% target.
    let edge = source.map_or(64, |s| {
        s.width.min(s.height).clamp(1, (size * 2).clamp(1, 256))
    });
    let mut data = Vec::with_capacity((edge * edge * 4) as usize);
    for y in 0..edge {
        for x in 0..edge {
            let mut p = if let Some(s) = source {
                // Average premultiplied source pixels rather than aliasing fine album art.
                let mut sum = [0u32; 4];
                let mut count = 0;
                // Crop widescreen thumbnails to the square instead of stretching them.
                let side = s.width.min(s.height);
                let left = (s.width - side) / 2;
                let top = (s.height - side) / 2;
                for py in top + y * side / edge..top + (y + 1) * side / edge {
                    for px in left + x * side / edge..left + (x + 1) * side / edge {
                        let start = ((py * s.width + px) * 4) as usize;
                        let pixel = s.pixels.get(start..start + 4).ok_or("image size")?;
                        for (total, c) in sum.iter_mut().zip(pixel) {
                            *total += u32::from(*c);
                        }
                        count += 1;
                    }
                }
                if count == 0 {
                    return Err("empty source".into());
                }
                sum.map(|total| ((total + count / 2) / count) as u8)
            } else {
                let t = (x + y) * 100 / (edge * 2);
                mix(0xffef6a5b, 0xff9223d1, t).to_le_bytes()
            };
            if mono {
                let g = ((p[0] as u32 + 2 * p[1] as u32 + p[2] as u32) / 4) as u8;
                p = [g, g, g, p[3]]
            }
            if rounded {
                let half = edge as f32 * 0.5;
                let radius = half
                    * match size {
                        64 => 14. / 32.,
                        16 | 18 => 1.,
                        _ => 0.54,
                    };
                let d = |v: u32| ((v as f32 + 0.5 - half).abs() - half + radius).max(0.);
                let f = (radius + 0.5 - d(x).hypot(d(y))).clamp(0., 1.);
                for a in &mut p {
                    *a = (*a as f32 * f).round() as u8
                }
            }
            data.extend(p);
        }
    }
    Ok(Node::leaf(
        size,
        size,
        Paint::Image {
            width: edge,
            height: edge,
            bgra: data.into(),
        },
    )?)
}
fn rect(x: u32, y: u32, w: u32, h: u32) -> Rect {
    Rect { x, y, w, h }
}
fn label(ui: &Ui, s: &str, em: bool, max: u32, color: u32) -> Result<Node> {
    Ok(ui.label(s, 12., if em { 600 } else { 400 }, max.max(1), true, color)?)
}
fn glyph(ui: &Ui, c: char, size: f32, color: u32) -> Result<Node> {
    Ok(ui.symbol(c, size, color)?)
}
/// A tray icon being dragged is drawn faint.
pub(crate) fn dimmed(pixels: &[u8]) -> Vec<u8> {
    // Premultiplied BGRA: every channel fades together.
    pixels
        .iter()
        .map(|&v| (u16::from(v) * 2 / 5) as u8)
        .collect()
}
/// Node keys of the inline tray icons' images.
const TRAY_NODE: usize = 2700;
fn over(ui: &Interaction, r: Route, light: bool) -> u32 {
    // The app name stays lit while its menu's rows are being read (`panels::MenuWait`).
    let waiting = r == Route::App && ui.card == Some(Route::App);
    if ui.hover == Some(r) || ui.pressed == Some(r) || waiting {
        if light { 0x26000000 } else { 0x29ffffff }
    } else {
        0
    }
}
fn target(r: Rect, route: Route, h: &Interaction, s: &Settings) -> Result<Node> {
    Ok(shape(r, over(h, route, bright(s)), r.h as f32 / 2., None)?
        .keyed(route.key())
        .accessible(route.title(), Role::Button))
}
// Four samples per DIP. Keep one cached mask per band like the battery contour.
// The lightning is independent of charge animations, including Reduced Motion.
fn plug_bolt(color: u32) -> Result<Node> {
    let bgra = cached([712, color, 0, 0, 0, 0, 0], || {
        let mut pixels = vec![0; 32 * 48 * 4];
        for y in 0..48 {
            // Two overlapping tapered strokes, rotated 180 degrees about the centre.
            for x in 0..32 {
                let stroke = |x: usize, y: usize| y < 28 && x + y * 3 / 4 >= 20 && x + y / 4 <= 23;
                if stroke(x, y) || stroke(31 - x, 47 - y) {
                    let i = (y * 32 + x) * 4;
                    pixels[i..i + 4].copy_from_slice(&color.to_le_bytes());
                }
            }
        }
        pixels
    });
    Ok(Node::leaf(
        8,
        12,
        Paint::Image {
            width: 32,
            height: 48,
            bgra,
        },
    )?
    .keyed(CHARGE + 12))
}
fn battery_image(
    ui: &Ui,
    scene: &mut Scene,
    r: Rect,
    s: &Settings,
    d: &Data,
    ink: u32,
) -> Result<()> {
    let (segments, level) = battery(d.battery);
    // Bare and automatic tint can override the nominal light setting.
    let dark_ink = config::luminance(ink) < 0.32;
    let color = match level {
        Level::Low if s.low => 0xffff464f,
        Level::Warning if s.low => 0xffff922d,
        Level::Unknown => 0xff9297a3,
        Level::Normal if dark_ink => glass_sys::tint::hue(0xff08783b, ink),
        Level::Normal => glass_sys::tint::hue(GREEN, ink),
        _ => ink,
    };
    let text = d.battery.map_or_else(|| "–".into(), |n| format!("{n}%"));
    let slot = bolt_slot(d);
    if !s.enabled(BARE) && !glass_sys::tint::solid() {
        let w = slot
            + 1
            + if s.battery_style == BatteryStyle::Slim {
                21
            } else {
                26
            }
            + 1;
        let h = if s.battery_style == BatteryStyle::Slim {
            8
        } else {
            14
        };
        let near = rect(r.x + 3, r.y + (r.h - h) / 2, w.min(r.w - 3), h);
        scene.add(near, CHARGE + 9, behind(ink), 4.5)?;
    }
    if slot != 0 {
        scene.place(r.x + 4, r.y + (r.h - 12) / 2, plug_bolt(color)?)?;
    }
    let x = r.x + 4 + slot;
    let style = s.battery_style;
    let body = if style == BatteryStyle::Slim {
        rect(x, r.y + (r.h - 6) / 2, 21, 6)
    } else {
        rect(x, r.y + (r.h - 12) / 2, 23, 12)
    };
    // A 1.25 DIP contour at all scales, independent of device-pixel hairlines.
    let bgra = cached([0, color, 0, 0, 0, 0, 0], || {
        let mut bgra = Vec::with_capacity(92 * 48 * 4);
        for y in 0..48 {
            for x in 0..92 {
                let dx = ((x as f32 + 0.5 - 46.).abs() - 33.).max(0.);
                let dy = ((y as f32 + 0.5 - 24.).abs() - 11.).max(0.);
                let a = ((3. - (dx.hypot(dy) - 10.5).abs()).clamp(0., 1.) * 255.).round() as u32;
                for shift in [0, 8, 16] {
                    bgra.push((((color >> shift) & 255) * a / 255) as u8)
                }
                bgra.push(a as u8);
            }
        }
        bgra
    });
    // One key per colour band: a colour change crossfades the outline in 250 ms
    // (owner pick) like the segments, instead of snapping a remounted bitmap.
    let band = match level {
        Level::Low => 15,
        Level::Warning => 16,
        Level::Normal => 17,
        Level::Unknown => 18,
    };
    let crossfade = glass_ui::Appear {
        ms: band_fade(s, d),
        scale: 1.,
        ..glass_ui::Appear::ENTER
    };
    // Outlined styles take the contour; Solid and Slim a faint body in the level's colour (V1 BuildBattery).
    let shell = if matches!(style, BatteryStyle::Segments | BatteryStyle::Outline) {
        Node::leaf(
            23,
            12,
            Paint::Image {
                width: 92,
                height: 48,
                bgra,
            },
        )?
    } else {
        let radius = if style == BatteryStyle::Slim { 3. } else { 3.5 };
        shape(body, 0x4d000000 | (color & 0xffffff), radius, None)?
    };
    scene.place(
        x,
        body.y,
        shell
            .keyed(CHARGE + band)
            .entering(crossfade)
            .leaving(glass_ui::Appear {
                ms: band_fade(s, d),
                ..glass_ui::Appear::EXIT
            }),
    )?;
    if style != BatteryStyle::Slim {
        scene.add(rect(x + 24, body.y + 4, 2, 4), CHARGE + 11, color, 1.)?;
    }
    let static_charge = d.charging
        && (matches!(s.charge, Charge::None)
            || !crate::animations::resolve(s, d, glass_ui::Preset::Default, "battery_charge").live);
    for i in 0..5 {
        let alpha = if i < segments {
            if static_charge {
                0x82000000
            } else {
                0xca000000
            }
        } else {
            0x30000000
        };
        // Five keyed parts in every style (the charge loops run on CHARGE+0..5):
        // 5 bars, one gapless fill (Outline, Solid), or a thin 5-step bar (Slim).
        let i = u32::from(i);
        let (part, radius) = match style {
            BatteryStyle::Segments => (rect(x + 2 + 4 * i, body.y + 2, 3, 8), 1.),
            BatteryStyle::Outline | BatteryStyle::Solid => (
                rect(x + 2 + 4 * i, body.y + 2, if i == 4 { 3 } else { 4 }, 8),
                0.,
            ),
            BatteryStyle::Slim => (rect(x + 1 + 4 * i, body.y + 1, 3, 4), 1.),
        };
        scene.add(
            part,
            CHARGE + i as usize,
            alpha | (color & 0xffffff),
            radius,
        )?;
    }
    if s.show_percent(d) {
        if inside_percent(s) {
            scene.add(
                body.inset(1, 1),
                713,
                if dark_ink { 0xeaffffff } else { 0xdc151824 },
                2.,
            )?;
            scene.centered(body, ui.label(&text, 8., 600, 22, true, ink)?.keyed(714))?;
        } else {
            let start = x + 30;
            let max = r.end().saturating_sub(start + 1);
            if max > 0 {
                scene.centered(
                    rect(start, r.y, max, r.h),
                    label(ui, &text, false, max, ink)?.keyed(714),
                )?
            }
        }
    }
    Ok(())
}

/// Hue (degrees), saturation and lightness of an opaque colour.
fn hsl(argb: u32) -> (f32, f32, f32) {
    let [_, r, g, b] = argb.to_be_bytes().map(|v| f32::from(v) / 255.);
    let (hi, lo) = (r.max(g).max(b), r.min(g).min(b));
    let (l, c) = ((hi + lo) / 2., hi - lo);
    if c < 0.001 {
        return (0., 0., l);
    }
    let h = if hi == r {
        ((g - b) / c).rem_euclid(6.)
    } else if hi == g {
        (b - r) / c + 2.
    } else {
        (r - g) / c + 4.
    };
    (h * 60., c / (1. - (2. * l - 1.).abs()).max(0.001), l)
}
fn from_hsl(h: f32, s: f32, l: f32) -> u32 {
    let c = (1. - (2. * l - 1.).abs()) * s.min(1.);
    let h = h.rem_euclid(360.) / 60.;
    let x = c * (1. - (h % 2. - 1.).abs());
    let (r, g, b) = match h as u32 {
        0 => (c, x, 0.),
        1 => (x, c, 0.),
        2 => (0., c, x),
        3 => (0., x, c),
        4 => (x, 0., c),
        _ => (c, 0., x),
    };
    let v = |v: f32| ((v + l - c / 2.).clamp(0., 1.) * 255.).round() as u32;
    0xff000000 | v(r) << 16 | v(g) << 8 | v(b)
}
/// Dull covers still pop: a saturation floor and a lightness window. A grey stays a grey.
fn vivid(argb: u32) -> u32 {
    let (h, s, l) = hsl(argb);
    let s = if s < 0.12 { 0. } else { s.max(0.8) };
    from_hsl(h, s, l.clamp(0.52, 0.66))
}
fn apart(a: f32, b: f32) -> f32 {
    let d = (a - b).rem_euclid(360.);
    d.min(360. - d)
}
/// The equaliser's three colours, only ever hues the cover has: its clearly different ones (each
/// a tenth of what is coloured in it), the accent's first. Two: the first again; one, or a grey
/// cover: shades of it.
// shortcut: a second small pass over the thumbnail beside glass-sys `accent`; move both there
// when that crate is next open.
fn palette(art: Option<&Image>, accent: u32) -> [u32; 3] {
    const BINS: usize = 36;
    let mut bins = [[0u64; 4]; BINS];
    let (mut seen, mut coloured) = (0, 0);
    for &[b, g, r, a] in art
        .iter()
        .flat_map(|v| v.pixels.as_chunks::<4>().0)
        .filter(|p| p[3] >= 128)
    {
        seen += 1;
        let chroma = r.max(g).max(b) - r.min(g).min(b);
        if chroma < 24 {
            continue;
        }
        coloured += 1;
        let hue = hsl(u32::from_be_bytes([a, r, g, b])).0;
        let bin = &mut bins[(hue / 10.) as usize % BINS];
        for (sum, value) in bin.iter_mut().zip([r, g, b, chroma]) {
            *sum += u64::from(value);
        }
    }
    let total: u64 = bins.iter().map(|v| v[3]).sum();
    let mut found = Vec::new();
    // (A speck of colour on a grey cover does not colour the bars.)
    while found.len() < 3 && coloured * 50 >= seen && total > 0 {
        // The strongest 30 degrees; what lies beside them is the same colour.
        let near = |i: usize, by: usize| (0..=2 * by).map(move |n| (i + BINS - by + n) % BINS);
        let strength = |i: usize| near(i, 1).map(|n| bins[n][3]).sum::<u64>();
        let best = (0..BINS).max_by_key(|&i| strength(i)).unwrap_or(0);
        // (An even rainbow has no strong one: the first is taken anyway.)
        if !found.is_empty() && strength(best) * 10 < total {
            break;
        }
        let [r, g, b] = [0, 1, 2].map(|c| near(best, 1).map(|n| bins[n][c]).sum::<u64>());
        // The channel sums keep their ratios: the hue of the average.
        let top = r.max(g).max(b).max(1);
        let v = |x: u64| (x * 220 / top) as u32;
        let colour = vivid(0xff000000 | v(r) << 16 | v(g) << 8 | v(b));
        // (Around its own hue, which need not be the middle one of the three. The three too, or a
        // window that keeps some of its weight could come round again.)
        let middle = (hsl(colour).0 / 10.) as usize % BINS;
        (near(middle, 3).chain(near(best, 1))).for_each(|n| bins[n] = [0; 4]);
        if found.iter().all(|&o| apart(hsl(o).0, hsl(colour).0) >= 35.) {
            found.push(colour);
        }
    }
    let lead = hsl(accent).0;
    if let Some(i) = found.iter().position(|&c| apart(hsl(c).0, lead) < 30.) {
        found[..=i].rotate_right(1);
    }
    match found[..] {
        [a, b, c, ..] => [a, b, c],
        [a, b] => [a, b, a],
        ref one => {
            let grey = || from_hsl(0., 0., hsl(accent).2.clamp(0.52, 0.66));
            let none = if art.is_some() { grey() } else { vivid(accent) };
            let one = one.first().copied().unwrap_or(none);
            let (h, s, l) = hsl(one);
            [one, from_hsl(h, s, l - 0.12), from_hsl(h, s, l - 0.24)]
        }
    }
}
/// [`palette`] of the song on show, kept for the last cover.
pub(crate) fn cover_colours(d: &Data) -> [u32; 3] {
    type Seen = Option<(Option<std::sync::Arc<[u8]>>, u32, [u32; 3])>;
    thread_local! {static LAST: std::cell::RefCell<Seen> = const {std::cell::RefCell::new(None)};}
    let accent = d
        .accent
        .unwrap_or_else(|| glass_sys::tint::hue(GREEN, 0xff8e8e93));
    let pixels = d.artwork.as_ref().map(|a| a.pixels.clone());
    LAST.with_borrow_mut(|last| {
        if let Some((p, a, out)) = last
            && *a == accent
            && p.as_ref().map(std::sync::Arc::as_ptr) == pixels.as_ref().map(std::sync::Arc::as_ptr)
        {
            return *out;
        }
        let out = palette(d.artwork.as_ref(), accent);
        *last = Some((pixels, accent, out));
        out
    })
}
/// Lighter (on a dark surface) or darker, same hue, until it stands 3:1 off both surfaces.
pub(crate) fn readable_on(argb: u32, ink: u32, surfaces: [u32; 2]) -> u32 {
    let step = if config::luminance(ink) > 0.5 {
        0.03
    } else {
        -0.03
    };
    let (h, s, mut l) = hsl(argb);
    let mut out = argb;
    for _ in 0..24 {
        let y = config::luminance(out) + 0.05;
        if surfaces.iter().all(|&under| {
            let u = config::luminance(under) + 0.05;
            y.max(u) / y.min(u) >= 3.
        }) {
            break;
        }
        l = (l + step).clamp(0., 1.);
        out = from_hsl(h, s, l);
    }
    out
}
/// The bars drift only while music plays with their motion on.
pub(crate) fn flows(s: &Settings, d: &Data, playing: bool) -> bool {
    playing && crate::animations::resolve(s, d, glass_ui::Preset::Default, "now_bars").live
}
#[allow(clippy::too_many_arguments)]
fn eq_bars(
    scene: &mut Scene,
    x: u32,
    y: u32,
    h: u32,
    (colours, ink): ([u32; 3], u32),
    playing: bool,
    expanded: bool,
    flow: bool,
) -> Result<()> {
    // On clear glass anything may be behind the bars: each has an edge of the tone opposite
    // to the ink, and its colour is made to stand off that edge.
    let edge = opposite(ink) & 0xffffff | 0xb8000000;
    let mut colours = colours.map(|c| {
        readable_on(
            c,
            ink,
            [0xff000000, 0xffffffff].map(|w| glass_ui::over(edge, w)),
        )
    });
    if colours[0] == colours[1] {
        // Shades of one dark colour (a deep blue) were all lifted to the same one.
        // (Away from the edge: paler under light ink, deeper under dark.)
        let step = if config::luminance(ink) > 0.5 {
            0.1
        } else {
            -0.1
        };
        let (h, s, l) = hsl(colours[0]);
        colours[1] = from_hsl(h, s, l + step);
    }
    let edge = if glass_sys::tint::solid() { 0 } else { edge };
    let heights: [u32; crate::animations::BAR_PERIODS.len()] =
        if playing { [9, 12, 14, 10, 8] } else { [2; 5] };
    // Across the five bars, never blended: between two hues lies one the cover does not have.
    let across: [u32; 5] = std::array::from_fn(|i| colours[i / 2]);
    for (i, height) in heights.into_iter().enumerate() {
        let r = if expanded {
            let size = if playing { height * 3 / 2 } else { 3 };
            rect(x + i as u32 * 6, y + (h + 22) / 2 - size, 4, size)
        } else {
            rect(x + i as u32 * 4, y + (h + 14) / 2 - height, 2, height)
        };
        let radius = if expanded { 2. } else { 1. };
        let local = rect(0, 0, r.w, r.h);
        let mut layers = vec![(
            1,
            1,
            shape(local, across[i], radius, None)?.keyed(EQ_CORE + i),
        )];
        if flow {
            // Two more colours over it, each whole while it shows; their opacity loops let the
            // colours travel along the bars (animations::flow).
            let layer = |n: usize, argb: u32| -> Result<(u32, u32, Node)> {
                Ok((
                    1,
                    1,
                    shape(local, argb, radius, None)?
                        .keyed(EQ_FLOW + n * 10 + i)
                        .entering(glass_ui::Appear::NONE),
                ))
            };
            layers.push(layer(0, across[(i + 2) % 5])?);
            layers.push(layer(1, across[(i + 4) % 5])?);
        }
        let bar = shape(rect(0, 0, r.w + 2, r.h + 2), edge, radius + 1., None)?;
        scene.place(r.x - 1, r.y - 1, bar.with_children(layers)?.keyed(EQ + i))?;
    }
    Ok(())
}

#[test]
fn radio_colours_follow_link_not_power_alone() {
    let mut d = Data::fixture(false);
    let mut s = Settings::default();
    s.options.insert("oled_protection".into(), "1".into());
    let wifi = |d: &Data| status_symbol(Route::Wifi, d, &s, INK).1;
    let bt = |d: &Data| status_symbol(Route::Bluetooth, d, &s, INK).1;
    assert_eq!(wifi(&d), INK);
    d.wifi_local_only = true;
    assert_eq!(wifi(&d), 0xffff9f0a);
    d.wifi = Some(false);
    assert_eq!(wifi(&d), 0xffff453a);
    d.linking[0] = true;
    assert_eq!(wifi(&d), INK, "on its way is no warning");
    assert_eq!(status_symbol(Route::Wifi, &d, &s, INK).0, '\u{e701}');
    d.wifi_enabled = Some(false);
    assert_eq!(wifi(&d), 0xff929298);
    assert_ne!(bt(&d), INK);
    d.bluetooth_connected = false;
    assert_eq!(bt(&d), INK);
    d.bluetooth = Some(false);
    assert_eq!(bt(&d), 0xff929298);
    // Off, not connected and not yet known: the crossed-out arcs, never the heart (B118).
    let off = |d: &Data| status_symbol(Route::Wifi, d, &s, INK).0;
    assert_eq!(off(&d), '\u{eb5e}');
    d.wifi_enabled = None;
    d.linking[0] = false;
    assert_eq!(off(&d), '\u{eb5e}');
    assert_eq!(off(&Data::default()), '\u{eb5e}');
}

#[test]
fn mono_status_symbols_keep_only_warnings() {
    use glass_sys::tint;
    let mut d = Data::fixture(false);
    let mut s = Settings::default();
    s.options.insert("oled_protection".into(), "1".into());
    tint::force_switches(Some(tint::MONO));
    assert!(d.bluetooth_connected);
    assert_eq!(status_symbol(Route::Bluetooth, &d, &s, INK).1, INK);
    d.wifi_local_only = true;
    assert_eq!(status_symbol(Route::Wifi, &d, &s, INK).1, 0xffff9f0a);
    tint::force_switches(None);
    assert_eq!(status_symbol(Route::Bluetooth, &d, &s, INK).1, BLUE);
}

/// The mode's own icon, the same as on the Control Center's Focus page.
fn focus_glyph(mode: Option<usize>) -> char {
    match mode {
        Some(1) => '\u{e821}',
        Some(2) => '\u{e7fc}',
        Some(3) => '\u{e7e8}',
        _ => '\u{e708}',
    }
}
#[test]
fn each_focus_mode_draws_its_own_icon_and_off_draws_none() -> Result<()> {
    let ui = Ui::new_proof()?;
    let modes = control_center::ui::FOCUS_MODES.map(|m| m.0);
    assert_eq!(
        modes,
        ["dnd", "work", "gaming", "sleep"],
        "focus_glyph's order"
    );
    let mut seen = std::collections::BTreeSet::new();
    for ink in [INK, 0xff000000] {
        for (i, mode) in control_center::ui::FOCUS_MODES.iter().enumerate() {
            let d = Data {
                focus: Some(i),
                ..Data::fixture(false)
            };
            let (glyph, colour) = status_symbol(Route::Focus, &d, &Settings::default(), ink);
            assert_eq!(colour, ink, "the bar's own ink");
            assert_eq!(d.tooltip(Route::Focus), mode.1);
            seen.insert(glyph);
        }
    }
    assert_eq!(seen.len(), 4);
    let key = Route::Focus.key() + 1000;
    for (focus, there) in [(None, false), (Some(0), true), (Some(2), true)] {
        let d = Data {
            focus,
            ..Data::fixture(false)
        };
        let (_, n) = render(
            &ui,
            1440,
            &Settings::default(),
            &d,
            Time::SAMPLE,
            &Interaction::default(),
            0,
        )?;
        assert_eq!(n.rect_of(key).is_some(), there);
    }
    Ok(())
}
#[test]
fn grab_is_drawn_like_its_neighbours_and_only_when_installed() -> Result<()> {
    let ui = Ui::new_proof()?;
    for grab in [false, true] {
        let d = Data {
            focus: Some(1),
            grab,
            ..Data::fixture(false)
        };
        let s = Settings {
            search: true,
            ..Settings::default()
        };
        let (p, n) = render(&ui, 1440, &s, &d, Time::SAMPLE, &Interaction::default(), 0)?;
        // On the left beside Search, the same cell, never among the status icons.
        let size = |r: Route| p.rect(r).map(|b| (b.w, b.h));
        assert!(size(Route::Search).is_some());
        assert_eq!(size(Route::Grab), size(Route::Search).filter(|_| grab));
        assert!(p.icons.iter().all(|i| i.0 != Route::Grab));
        assert_eq!(n.rect_of(Route::Grab.key() + 1000).is_some(), grab);
    }
    Ok(())
}
pub(crate) fn status_symbol(route: Route, d: &Data, s: &Settings, ink: u32) -> (char, u32) {
    match route {
        Route::Wifi => (
            if (d.wifi == Some(true) || d.linking[0]) && d.wifi_enabled != Some(false) {
                // Just connected: the arcs light one by one (alive 16).
                match d.wifi_step {
                    1 => '\u{e872}',
                    2 => '\u{e873}',
                    _ => '\u{e701}',
                }
            } else {
                // The crossed-out arcs (U+EB52 is a heart).
                '\u{eb5e}'
            },
            match (d.wifi_enabled, d.wifi) {
                (Some(false), _) => legible(config::black(&s.options), 0xff929298, ink),
                // On its way: no warning, the glyph breathes instead.
                _ if d.linking[0] => ink,
                (_, None) => legible(config::black(&s.options), 0xff929298, ink),
                (_, Some(false)) => legible(config::black(&s.options), 0xffff453a, ink),
                (_, Some(true)) if d.wifi_local_only => {
                    legible(config::black(&s.options), 0xffff9f0a, ink)
                }
                _ => ink,
            },
        ),
        Route::Bluetooth => (
            '\u{e702}',
            if d.bluetooth != Some(true) {
                legible(config::black(&s.options), 0xff929298, ink)
            } else if d.bluetooth_connected {
                let blue = if s.enabled(BARE) {
                    0xffb7ecff
                } else if bright(s) {
                    0xff125abc
                } else {
                    BLUE
                };
                legible(
                    config::black(&s.options),
                    glass_sys::tint::hue(blue, ink),
                    ink,
                )
            } else {
                ink
            },
        ),
        // The waves step with the level (macOS): 1, 2 or 3 arcs; a step crossfades.
        Route::Sound => (
            match d.volume {
                _ if d.muted => '\u{e74f}',
                Some(0) => '\u{e74f}',
                _ if d.headphones => HEADPHONES,
                Some(1..=33) => '\u{e993}',
                Some(34..=66) => '\u{e994}',
                _ => '\u{e995}',
            },
            ink,
        ),
        // Closed it points down at the More icons page; open it turns up (animations.rs).
        Route::Tray => ('\u{e70d}', ink),
        Route::Focus => (focus_glyph(d.focus), ink),
        _ => ('\u{e713}', ink),
    }
}
/// The glyph a status slot is laid out for: volume steps share the 3-wave width, so a
/// level change only crossfades the glyph and never moves the row.
fn layout_symbol(route: Route, d: &Data, s: &Settings) -> char {
    match status_symbol(route, d, s, INK).0 {
        '\u{e993}' | '\u{e994}' => '\u{e995}',
        '\u{e872}' | '\u{e873}' => '\u{e701}',
        c => c,
    }
}
fn ink_span(pixels: &[u8], width: usize) -> Option<(u32, u32)> {
    let mut columns = pixels
        .as_chunks::<4>()
        .0
        .iter()
        .enumerate()
        .filter_map(|(i, p)| (p[3] >= 48).then_some((i % width) as u32));
    let first = columns.next()?;
    Some(columns.fold((first, first + 1), |(l, r), x| (l.min(x), r.max(x + 1))))
}
/// Exact black box once per Fluent glyph. DirectWrite advance includes
/// invisible side bearings, especially around the narrow Bluetooth mark.
const SCALES: [u32; 5] = [100, 125, 150, 175, 200];
type Ink = [(u32, u32); 5];
fn icon_ink(ui: &Ui, ch: char, size: f32) -> Result<Ink> {
    thread_local! {static CACHE:std::cell::RefCell<std::collections::HashMap<(char,u32),Ink>>=Default::default();}
    let key = (ch, size.to_bits());
    CACHE.with_borrow_mut(|cache| {
        if let Some(&v) = cache.get(&key) {
            return Ok(v);
        }
        let node = glyph(ui, ch, size, 0xffffffff)?.align_ink([0; 5]);
        let mut spans = Ink::default();
        for (span, scale) in spans.iter_mut().zip(SCALES) {
            let width = (node.size().0 * scale + 50) / 100;
            *span = ink_span(&ui.offscreen(&node, scale)?, width as usize).unwrap_or((0, width));
        }
        cache.insert(key, spans);
        Ok(spans)
    })
}
fn px(x: u32, scale: u32) -> i32 {
    ((x * scale + 50) / 100) as i32
}
/// Anchor the row on the battery. The previous icon ends exactly one
/// rounded 9-DIP gap before the next ink, independent of its advance.
fn corrections(ui: &Ui, p: &Placement, s: &Settings, d: &Data) -> Result<[[i8; 5]; 6]> {
    let mut next = None;
    let mut result = [[0; 5]; 6];
    for &(route, r) in p.icons.iter().rev() {
        if route == Route::Battery {
            next = Some(SCALES.map(|scale| px(r.x + 4, scale)));
        } else if matches!(route, Route::Sound | Route::Wifi | Route::Bluetooth) {
            if drawn(route, s) {
                next = Some(SCALES.map(|scale| px(r.x + 4, scale)));
                continue;
            }
            let spans = icon_ink(ui, layout_symbol(route, d, s), symbol_size(route))?;
            let x = r.x + 4u32.saturating_sub(spans[0].0);
            let mut left = [0; 5];
            for (i, scale) in SCALES.into_iter().enumerate() {
                let start = px(x, scale);
                let shift =
                    next.map_or(0, |edge| edge[i] - px(9, scale) - spans[i].1 as i32 - start);
                result[route as usize][i] = shift as i8;
                left[i] = start + shift + spans[i].0 as i32;
            }
            next = Some(left);
        }
    }
    Ok(result)
}
/// Icons drawn from shapes (Wi-Fi bars, Bluetooth badge, sound bars), not one glyph:
/// they sit at the cell's start and take a fixed width.
fn drawn(route: Route, s: &Settings) -> bool {
    match route {
        Route::Wifi => s.wifi_bars,
        Route::Bluetooth => s.bt_badge,
        Route::Sound => s.sound_bars,
        _ => false,
    }
}
/// The stroke drawn across the speaker as it is muted (alive 16).
pub(crate) const MUTE_LINE: usize = 946;
/// The bare speaker glyph the sound bars stand beside.
const SPEAKER: char = '\u{e992}';
/// The sound icon while headphones are the output (alive 18).
const HEADPHONES: char = '\u{e7f6}';
fn speaker(d: &Data) -> char {
    if d.headphones { HEADPHONES } else { SPEAKER }
}
fn symbol_size(r: Route) -> f32 {
    match r {
        Route::Bluetooth => 12.6,
        Route::Sound => 14.25,
        Route::Wifi => 17.,
        _ => 15.,
    }
}
fn metrics(ui: &Ui, s: &Settings, d: &Data) -> Result<[u32; 6]> {
    let mut spans = [0; 6];
    for route in [Route::Wifi, Route::Sound, Route::Bluetooth] {
        let ch = layout_symbol(route, d, s);
        let (l, r) = icon_ink(ui, ch, symbol_size(route))?[0];
        spans[route as usize] = match route {
            Route::Wifi if s.wifi_bars => 16,
            Route::Bluetooth if s.bt_badge => 14,
            Route::Sound if s.sound_bars => {
                let (l, r) = icon_ink(ui, speaker(d), symbol_size(route))?[0];
                r - l + 10
            }
            _ => r - l,
        };
    }
    Ok(spans)
}
fn status(
    ui: &Ui,
    p: &Placement,
    s: &Settings,
    d: &Data,
    h: &Interaction,
    ink: u32,
    fill: u32,
) -> Result<Node> {
    let r = p.right;
    let bubbles = s.enabled(BUBBLES) && !p.full;
    // The group starts at the bar's left edge, so it never moves as it grows: what is new in
    // it (the tray's bubble on hover) would ride along from over the status icons.
    let mut scene = Scene::new(rect(0, r.y, r.end(), r.h));
    if !(p.full || bubbles) {
        scene.place(r.x, r.y, capsule(r, s, fill, STATUS, true)?)?;
    }
    if let Some(area) = p.rect(Route::Privacy) {
        scene.place(
            area.x,
            r.y,
            Node::leaf(area.w, r.h, Paint::Empty)?
                .keyed(Route::Privacy.key())
                .accessible(&d.tooltip(Route::Privacy), Role::Button),
        )?;
        let span = 10 * (u32::from(d.camera) + u32::from(d.mic && !d.mic_muted))
            + u32::from(d.mic_muted) * MUTED_MIC;
        let mut x = area.x + (area.w - span) / 2 + 1;
        let mic = d.mic && !d.mic_muted;
        for (id, show, c) in [(330, mic, 0xffff9e34), (331, d.camera, 0xff37d26b)] {
            if show {
                // The dot pops from 0.4 like macOS's privacy indicator.
                let dot = rect(x, r.y + (r.h - 7) / 2, 7, 7);
                scene.place(
                    dot.x,
                    dot.y,
                    shape(dot, c, 3.5, None)?
                        .keyed(id)
                        .entering(glass_ui::Appear {
                            ms: 220.,
                            scale: 0.4,
                            ..glass_ui::Appear::ENTER
                        }),
                )?;
                x += 10;
            }
        }
        if d.mic_muted {
            // The owner's muted-mic mark: pops in like the dots.
            let icon = glyph(ui, '\u{ec54}', 12., ink)?;
            let slot = rect(x, r.y, MUTED_MIC - 2, r.h);
            scene.centered(
                slot,
                icon.keyed(332).entering(glass_ui::Appear {
                    ms: 220.,
                    scale: 0.4,
                    ..glass_ui::Appear::ENTER
                }),
            )?;
        }
    }
    // Ask the tray for artwork appropriate for the plate actually beneath it.
    let light = bright(s);
    let shared = !s.separate && !p.icons.iter().any(|(r, _)| *r == Route::Center);
    let mut group = Scene::new(p.status);
    let shared_root = if shared {
        let bounds = p.status;
        let hovered = h.hover.is_some_and(Route::status);
        let hover = if hovered && light {
            0x20000000
        } else if hovered {
            0x33ffffff
        } else if light {
            0x0f000000
        } else {
            0x0fffffff
        };
        let root = if bubbles {
            capsule(
                bounds,
                s,
                if hovered { mix(fill, ink, 12) } else { fill },
                Route::Center.key(),
                true,
            )?
        } else {
            shape(bounds, hover, 11., None)?.keyed(Route::Center.key())
        };
        Some(root.accessible("Control Center", Role::Button))
    } else {
        None
    };
    // The tray's own bubble behind its icons and chevron (V1's tray island).
    let chevron = p.icons.iter().find(|(r, _)| *r == Route::Tray).map(|c| c.1);
    let first = p.tray.first().copied().or(chevron);
    let last = chevron.or(p.tray.last().copied());
    if let (Some(a), Some(z)) = (first, last) {
        let pad = crate::TRAY_PAD;
        let bounds = rect(a.x - pad, a.y, z.end() + pad - (a.x - pad), a.h);
        // Inside the status pill it is a wash like the status icons' own: a second glass plate
        // there drew a second rim.
        let bubble = if bubbles {
            capsule(bounds, s, mix(fill, ink, 10), TRAY_NODE + 40, true)?
        } else {
            let wash = if light { 0x0f000000 } else { 0x0fffffff };
            shape(bounds, wash, bounds.h as f32 / 2., None)?.keyed(TRAY_NODE + 40)
        };
        scene.place(bounds.x, bounds.y, bubble)?;
    }
    let correction = corrections(ui, p, s, d)?;
    let near = if s.enabled(BARE) { 0 } else { behind(ink) };
    for &(route, b) in &p.icons {
        // "Status bubbles": an icon of its own sits in a bubble with room at both ends.
        let frame = if bubbles && route != Route::Tray && !(shared && route.status()) {
            rect(b.x - BUBBLE_PAD, b.y, b.w + 2 * BUBBLE_PAD, b.h)
        } else {
            b
        };
        let mut cell = Scene::new(frame);
        if route == Route::Battery {
            battery_image(ui, &mut cell, b, s, d, ink)?
        } else {
            let (symbol, color) = status_symbol(route, d, s, ink);
            if route == Route::Wifi && s.wifi_bars {
                let all = rect(b.x + (b.w - 16) / 2, b.y + (b.h + 14) / 2 - 13, 15, 13);
                cell.edge(all, 924, near)?;
                for i in 0..4 {
                    let h = 4 + 3 * i;
                    cell.add(
                        rect(b.x + (b.w - 16) / 2 + i * 4, b.y + (b.h + 14) / 2 - h, 3, h),
                        920 + i as usize,
                        if d.wifi_step == 0 || i <= u32::from(d.wifi_step) {
                            color
                        } else {
                            mix(color, fill, 68)
                        },
                        1.,
                    )?;
                }
            } else if route == Route::Bluetooth && s.bt_badge {
                // V1 BarIcons badge: the rune cut out of a disc (drawn in the pill's fill).
                let disc = rect(b.x + (b.w - 14) / 2, b.y + (b.h - 14) / 2, 14, 14);
                cell.place(disc.x, disc.y, shape(disc, color, 7., None)?.keyed(940))?;
                let rune = glyph(ui, '\u{e702}', 9., 0xff000000 | fill)?;
                cell.centered(disc, rune.keyed(941))?;
            } else if route == Route::Sound && s.sound_bars {
                // V1 BarIcons sound bars: a speaker and three bars lit by the volume.
                let size = symbol_size(route);
                let (l, r) = icon_ink(ui, speaker(d), size)?[0];
                let x = b.x + (b.w - (r - l + 10)) / 2;
                let speaker = glyph(ui, speaker(d), size, ink)?.keyed(route.key() + 1000);
                let top = b.y + (b.h - speaker.size().1) / 2;
                cell.place(x.saturating_sub(l), top, speaker)?;
                let level = if d.muted {
                    0
                } else {
                    u32::from(d.volume.unwrap_or(0))
                };
                cell.edge(rect(x + r - l + 2, b.y + (b.h - 10) / 2, 8, 10), 942, near)?;
                for i in 0..3u32 {
                    let h = 4 + 3 * i;
                    let lit = level > 0 && level * 3 > i * 100;
                    cell.add(
                        rect(x + r - l + 2 + 3 * i, b.y + (b.h - h) / 2, 2, h),
                        943 + i as usize,
                        if lit { ink } else { mix(ink, fill, 68) },
                        1.,
                    )?;
                }
            } else if route == Route::Center {
                let both = rect(b.x + (b.w - 16) / 2, b.y + (b.h - 12) / 2, 16, 12);
                cell.edge(both, 734, near)?;
                for i in [0u32, 1] {
                    let x = b.x + (b.w - 16) / 2;
                    let y = b.y + (b.h - 12) / 2 + i * 7;
                    let row = rect(x, y, 16, 5);
                    cell.place(x, y, shape(row, 0, 2.5, Some(ink))?.keyed(730 + i as usize))?;
                    cell.add(rect(x + i * 11, y, 5, 5), 732 + i as usize, ink, 2.5)?;
                }
            } else {
                let size = symbol_size(route);
                let node = glyph(ui, symbol, size, color)?.keyed(route.key() + 1000);
                if matches!(route, Route::Sound | Route::Wifi | Route::Bluetooth) {
                    // A half-lit Wi-Fi keeps the full icon's place.
                    let resting = if matches!(symbol, '\u{e872}' | '\u{e873}') {
                        layout_symbol(route, d, s)
                    } else {
                        symbol
                    };
                    let (left, _) = icon_ink(ui, resting, size)?[0];
                    let node = node.align_ink(correction[route as usize]);
                    cell.place(
                        b.x + 4u32.saturating_sub(left),
                        b.y + (b.h - node.size().1) / 2,
                        node,
                    )?;
                } else {
                    cell.centered(b, node)?;
                }
            }
        }
        if route == Route::Sound && d.mute_line {
            let still = glass_ui::Appear::NONE;
            let line = shape(rect(0, 0, 18, 2), ink, 1., None)?.entering(still);
            let line = if s.enabled(BARE) {
                line
            } else {
                shape(rect(0, 0, 20, 4), behind(ink), 2., None)?
                    .entering(still)
                    .with_children(vec![(1, 1, line.keyed(MUTE_LINE + INSIDE))])?
            };
            cell.centered(b, line.keyed(MUTE_LINE))?;
        }
        if shared && route.status() {
            group.place(
                b.x,
                b.y,
                cell.finish(Node::leaf(b.w, b.h, Paint::Empty)?.keyed(route.key()))?,
            )?;
            continue;
        }
        let mut n = target(b, route, h, s)?;
        if bubbles && route != Route::Tray {
            n = capsule(
                frame,
                s,
                if h.hover == Some(route) {
                    mix(fill, ink, 12)
                } else {
                    fill
                },
                route.key(),
                true,
            )?
            .accessible(route.title(), Role::Button);
        }
        scene.place(frame.x, frame.y, cell.finish(n)?)?;
    }
    if let Some(root) = shared_root {
        scene.place(p.status.x, p.status.y, group.finish(root)?)?
    }
    // Other apps' tray icons inline (V1's tray pill): each its own hover wash, as the icons.
    for (i, (b, icon)) in p.tray.iter().zip(&d.tray).enumerate() {
        let wash = if h.tray_hover == Some(i) {
            if light { 0x26000000 } else { 0x29ffffff }
        } else {
            0
        };
        let mut cell = Scene::new(*b);
        if let Some(img) = icon.shown(light) {
            let size = 16;
            let node = Node::leaf(
                size,
                size,
                Paint::Image {
                    width: img.width,
                    height: img.height,
                    bgra: if h.tray_drag.is_some_and(|t| t.0 == crate::TRAY_ID + i) {
                        dimmed(&img.pixels).into()
                    } else {
                        img.pixels.clone()
                    },
                },
            )?
            .keyed(TRAY_NODE + i);
            cell.place(b.x + (b.w - size) / 2, b.y + (b.h - size) / 2, node)?;
        }
        let tip = if icon.tip.is_empty() {
            "Tray icon"
        } else {
            icon.tip.as_str()
        };
        let n = shape(*b, wash, b.h as f32 / 2., None)?
            // (keyed as its hit target, so the press moves this layer)
            .keyed(crate::TRAY_ID + i)
            .accessible(tip, Role::Button);
        scene.place(b.x, b.y, cell.finish(n)?)?;
    }
    // (The clock's own bubble starts CLOCK_GAP before its text: BUBBLE_GAP after the status one.)
    let cx = p
        .clock
        .first()
        .map_or(p.status.end() + CLOCK_GAP, |c| c.2.x);
    let clock = rect(cx - 10, r.y, r.end() - cx + 10, r.h);
    let mut row = Scene::new(clock);
    for (key, text, b) in &p.clock {
        row.centered(*b, label(ui, text, false, b.w, ink)?.keyed(*key))?;
    }
    for route in [Route::Clock, Route::Notifications] {
        if let Some(area) = p.rect(route) {
            // The highlight keeps the same space on both sides of its words; the whole area
            // still takes the click.
            let words = p.clock.iter().map(|c| c.2).filter(|c| {
                let middle = c.x + c.w / 2;
                (area.x..area.end()).contains(&middle)
            });
            let (from, to) = words.fold((u32::MAX, 0), |(l, r), c| (l.min(c.x), r.max(c.end())));
            let b = if to > from {
                rect(from - 5, r.y, to - from + 10, r.h)
            } else {
                rect(area.x, r.y, area.w, r.h)
            };
            row.place(b.x, b.y, target(b, route, h, s)?)?;
        }
    }
    let shell = if bubbles {
        capsule(clock, s, fill, 333, true)?
    } else {
        Node::leaf(clock.w, clock.h, Paint::Empty)?.keyed(333)
    };
    scene.place(clock.x, clock.y, row.finish(shell)?)?;
    scene.finish(Node::leaf(r.end(), r.h, Paint::Empty)?.keyed(TRAY_NODE + 41))
}

#[path = "activity_draw.rs"]
mod activity_draw;
pub use activity_draw::Glow;
pub(crate) use activity_draw::SHOT_PICTURE;
pub(crate) use activity_draw::{ASK_MIN, WASH};
pub(crate) use activity_draw::{CHIP_ROOM, UNPLUGGED_ROOM, dots_room};
pub(crate) use activity_draw::{FILM_GAPS, FRAMES as FILM_FRAMES};
pub(crate) use activity_draw::{PAGE, halo_ends, halo_key, trashed};
#[path = "ask_card.rs"]
pub(crate) mod ask_card;
#[path = "charge_card.rs"]
pub(crate) mod charge_card;
#[path = "mic_card.rs"]
mod mic_card;
#[path = "mirror_card.rs"]
pub(crate) mod mirror_card;
#[path = "phone_card.rs"]
pub(crate) mod phone_card;
pub(crate) use mic_card::{MIC_BUTTON, mic_card};
#[path = "shelf_tools.rs"]
mod shelf_tools;
pub use shelf_tools::ShelfTools;
pub(crate) use shelf_tools::{
    JOB_BUTTON, SHELF_MORE, SHELF_PHONE, SHELF_TOOLS, TOOL_BACK, TOOL_ROW,
};
#[cfg(test)]
pub(crate) use shelf_tools::{job, tools_sample};
/// The event toast's own symbol (the bolt of "Plugged in").
pub(crate) fn toast_glyph() -> usize {
    activity_draw::base(139) + 2
}
/// The Resume button in the "headphones out" pill, while that pill has room for it.
pub(crate) fn resume_at(p: &Placement) -> Option<usize> {
    let front = p
        .alternate()
        .is_some_and(|i| i.kind == activities::Kind::Unplugged);
    (front && p.music.w >= activity_draw::UNPLUGGED_MIN)
        .then(|| activity_draw::base(Route::Song.key()) + activity_draw::RESUME)
}
/// The camera chip in the next meeting's pill, while that pill has room for it.
/// (With the switch off the chip is not drawn, so nothing is there to press.)
pub(crate) fn mirror_at(p: &Placement) -> Option<usize> {
    let front = p
        .alternate()
        .is_some_and(|i| i.kind == activities::Kind::Calendar);
    (front && p.music.w >= activity_draw::CHIP_MIN)
        .then(|| activity_draw::base(Route::Song.key()) + activity_draw::RESUME)
}
/// FRIDAY's island or bubble: its layer base and whether it is a bubble.
pub(crate) fn friday_at(p: &Placement) -> Option<(usize, &activities::Item, bool)> {
    // (A held key to speak wears the same island.)
    let is = |i: &&activities::Item| {
        matches!(i.kind, activities::Kind::Friday | activities::Kind::Speak)
    };
    if let Some(item) = p.alternate().filter(is) {
        return Some((activity_draw::base(Route::Song.key()), item, false));
    }
    (0..p.bubbles.len()).find_map(|i| {
        p.items
            .get(i + 1)
            .filter(is)
            .map(|item| (activity_draw::base(Route::SIDE[i].key()), item, true))
    })
}
pub(crate) use activity_draw::{
    BUTTON, CLOCK_BUTTON, GYRO, GYRO_W, RING_W, ROW, SHELF_CLEAR, SHELF_ROW, SHELF_STEP, SHELF_X,
    clock_card, closing_card, count_down, friday_card, shelf_card,
};
/// The shelf card, while it is open and the shelf holds something or a file tool works, in front
/// or not.
pub(crate) fn shelf_panel(p: &Placement, open: bool) -> Option<(Panel, Rect)> {
    use activities::Kind::{Job, Shelf};
    let any = p.items.iter().any(|i| matches!(i.kind, Shelf | Job));
    (open && p.music.w > 0 && any).then_some((Panel::Shelf, p.music))
}
/// FRIDAY's card when one shows: the open answer card, or the Ask card (2nd
/// pick). Anchored on her island or bubble, as painted.
pub(crate) fn friday_panel(
    p: &Placement,
    h: &Interaction,
    look: &activities::FridayLook,
) -> Option<(Panel, Rect)> {
    use crate::friday::Phase;
    // Others see the screen: her words and the ask's text stay away.
    let f = h.activities.friday_now().filter(|_| !h.presenting)?;
    let (base, _, bubble) = friday_at(p)?;
    // (A pill too narrow for Send and Keep local asks in the card as well; beside another
    // pill `p.music` is not hers.)
    let narrow = !bubble && p.music.w < ASK_MIN;
    let ask = match f.phase {
        Phase::Answer if f.open => false,
        Phase::Ask if look.ask_card || f.wordy_ask() || narrow => true,
        _ => return None,
    };
    if !bubble {
        return Some((Panel::Friday(Route::Song, ask), p.music));
    }
    let i = Route::SIDE
        .iter()
        .position(|r| activity_draw::base(r.key()) == base)?;
    Some((Panel::Friday(Route::SIDE[i], ask), *p.bubbles.get(i)?))
}
pub(crate) fn agenda_pill(
    ui: &Ui,
    item: &activities::Item,
    options: &activities::Options,
) -> Result<Node> {
    activity_draw::pill(ui, rect(0, 0, 228, 32), item, options, 82)
}
/// The plate under a cover's colour, before the colour.
fn album_base(light: bool) -> u32 {
    if light { 0xfffdfbff } else { 0xff0b0911 }
}
/// The open card's fill: 16% of the cover's colour when frosted, 60% on clear glass, where the
/// fill itself is faint (`Node::song_fill`). Less where the cover is as dark as the card's dark
/// words, or as light as its white ones: over a mixed background the engine makes this fill
/// stronger until the words read, which no strength of such a colour would do.
fn song_card(accent: u32, light: bool, g: u8) -> u32 {
    let base = album_base(light);
    let ink = config::luminance(album_plate(accent, light, true).1) + 0.05;
    let reads = |fill: &u32| {
        let fill = config::luminance(*fill) + 0.05;
        fill.max(ink) / fill.min(ink) >= 6.5
    };
    (0..=16 + 44 * u32::from(g) / 100)
        .rev()
        .map(|part| mix(base, accent, part))
        .find(reads)
        .unwrap_or(base)
}
// Limit the accent's contribution so white cover art also leaves room for secondary ink
// when "Reduce transparency" makes the plate solid.
fn album_plate(accent: u32, light: bool, strong: bool) -> (u32, u32, u32) {
    let base = album_base(light);
    let ink = if light { 0xff11131a } else { 0xffffffff };
    let amount = if strong && !light {
        if config::luminance(accent) < 0.32 {
            30
        } else {
            16
        }
    } else if strong {
        16
    } else {
        12
    };
    let fill = mix(base, accent, amount);
    (fill, ink, mix(ink, base, 6))
}
fn music(ui: &Ui, p: &Placement, s: &Settings, d: &Data, local: &Player, now: u64) -> Result<Node> {
    let r = p.music;
    let light = bright(s);
    let charcoal = s
        .options
        .get("island_song_colour")
        .is_some_and(|v| v == "charcoal");
    let accent = if charcoal {
        0xff29292f
    } else {
        d.accent
            .unwrap_or_else(|| glass_sys::tint::hue(GREEN, 0xff8e8e93))
    };
    let (background, ink, secondary) = album_plate(accent, light, s.enabled(ALBUM));
    let mut scene = Scene::new(r);
    if let Some(old) = local.pour.as_ref().filter(|p| now < p.until && !charcoal) {
        let (was, ..) = album_plate(old.accent, light, s.enabled(ALBUM));
        // As strong as the pill's own fill, or the wipe would flash.
        let was = if glass_sys::tint::solid() {
            was
        } else {
            was & 0xffffff | u32::from(glass_ui::plate_alpha(glass(), false)) << 24
        };
        let was = shape(r, was, r.h as f32 / 2., None)?.keyed(616);
        scene.place(r.x, r.y, passing(was))?;
    }
    let cover = if s.compact { 16 } else { 18 };
    let x = r.x + ART;
    let mode = if d.presenting {
        // Others see the screen: the bars alone, no cover, title or artist.
        Some("eq")
    } else {
        s.options.get("island_song_icon").map(String::as_str)
    };
    let full = s
        .options
        .get("island_song_details")
        .is_some_and(|v| v == "full");
    let note = mode == Some("note") || d.artwork.is_none() && !d.fixture;
    if mode != Some("eq") {
        // Alive 4: paused, the cover sits back a little and dims.
        let paused = !note
            && !local.playing(d.playing)
            && crate::animations::lively(s, d, glass_ui::Preset::Default, "art_flip").is_some();
        let size = if paused { cover * 5 / 6 } else { cover };
        let song = if note {
            glyph(ui, '\u{e8d6}', 15., glass_sys::tint::hue(GREEN, ink))?
        } else {
            image(d.artwork.as_ref(), size, true, false)?
        };
        scene.centered(rect(x, r.y, cover, r.h), song.keyed(610))?;
        if paused {
            let dim = shape(rect(0, 0, size, size), DIM, 3., None)?.keyed(614);
            scene.centered(rect(x, r.y, cover, r.h), dim)?;
        }
    }
    if full && d.duration > 0 {
        let progress = ((r.w - 2 * ART) as f64
            * (d.position_ms as f64 / (d.duration as f64 * 1000.)).clamp(0., 1.))
            as u32;
        if progress > 0 {
            scene.add(rect(x, r.y + r.h - 3, progress, 1), 615, ink, 0.5)?;
        }
    }
    let eq_only = mode == Some("eq");
    let ex = if eq_only { x } else { r.end() - END - 18 };
    let gap = x + cover + 6;
    let end = if eq_only { r.end() - END } else { ex };
    let budget = end.saturating_sub(gap + 6);
    if budget >= 18 && !d.presenting {
        let artist = if d.artist.is_empty() {
            0
        } else {
            label(ui, &d.artist, false, 100, ink)?.size().0 + 12
        };
        let title_width = budget.saturating_sub(artist).max(budget.min(72));
        let title = label(
            ui,
            &d.title,
            true,
            if d.artist.is_empty() {
                budget
            } else {
                title_width
            },
            ink,
        )?;
        let x2 = gap + title.size().0 + 6;
        // A shrinking pill carries its bars over the words: they are gone first.
        let gone = glass_ui::Appear {
            ms: 60.,
            scale: 1.,
            curve: glass_ui::Curve::Out,
            ..glass_ui::Appear::EXIT
        };
        let words = title.keyed(611).leaving(gone);
        scene.centered(rect(gap, r.y, words.size().0, r.h), words)?;
        // Alive 14: the old words, where they were, until they have left.
        // Measured in the room the old words had, not in the pill's new one (B103).
        if let Some(old) = local.slide.as_ref().filter(|o| o.worded && now < o.until) {
            let room = if old.room == 0 { r.w } else { old.room };
            let was_budget = (budget + room).saturating_sub(r.w);
            if was_budget >= 18 {
                let old_artist = if old.artist.is_empty() {
                    0
                } else {
                    label(ui, &old.artist, false, 100, ink)?.size().0 + 12
                };
                let limit = if old.artist.is_empty() {
                    was_budget
                } else {
                    was_budget
                        .saturating_sub(old_artist)
                        .max(was_budget.min(72))
                };
                let was = label(ui, &old.title, true, limit, ink)?;
                let (was_w, h) = (was.size().0, r.h - 2);
                let after = gap + was_w + 14;
                let old_end = (end + room).saturating_sub(r.w);
                let artist = if old_end > after + 16 && !old.artist.is_empty() {
                    let w = old_end - after - 4;
                    let artist = label(ui, &old.artist, false, w, secondary)?;
                    // It sat in the middle of the room left, as `d.artist` below does. With
                    // no old width that room is the new pill's: then it stays by its title.
                    let slot = if old.room == 0 { artist.size().0 } else { w };
                    Some((artist, slot))
                } else {
                    None
                };
                let wide = was_w + artist.as_ref().map_or(0, |a| 14 + a.1);
                // One strip: the old words may be wider than the new pill.
                let mut strip = Scene::new(rect(0, 0, wide, h));
                strip.centered(rect(0, 0, was_w, h), was.keyed(617))?;
                if let Some((artist, slot)) = artist {
                    strip.centered(rect(was_w + 14, 0, slot, h), artist.keyed(619))?;
                    // And their dot, which leaves with them.
                    let dot = label(ui, "\u{b7}", false, 6, ink)?;
                    strip.centered(rect(was_w + 6, 0, 6, h), dot.keyed(620))?;
                }
                let strip = strip.finish(Node::leaf(wide, h, Paint::Empty)?.transparent())?;
                let shown = wide.min(r.end().saturating_sub(8 + gap));
                let frame = strip.horizontal_viewport(shown)?.keyed(621).transparent();
                scene.place(gap, r.y + 1, passing(frame))?;
            }
        }
        if end > x2 + 24 && !d.artist.is_empty() {
            scene.centered(
                rect(x2, r.y, 6, r.h),
                label(ui, "\u{b7}", false, 6, ink)?.keyed(613).leaving(gone),
            )?;
            let x2 = x2 + 8;
            let w = end - x2 - 4;
            scene.centered(
                rect(x2, r.y, w, r.h),
                label(ui, &d.artist, false, w, secondary)?
                    .keyed(612)
                    .leaving(gone),
            )?;
        }
    }
    eq_bars(
        &mut scene,
        ex,
        r.y,
        r.h,
        (cover_colours(d), ink),
        d.playing,
        false,
        flows(s, d, d.playing && !d.quiet),
    )?;
    let n = capsule(r, s, background, Route::Song.key(), true)?
        .material(glass_ui::Material {
            wash: accent & 0xffffff,
            frosted: s.frosted,
            ..Default::default()
        })
        .accessible("Now playing", Role::Button);
    let key = activity_draw::base(Route::Song.key()) + activity_draw::INNER;
    scene.steady(n, key, activity_draw::PILL_INSET)
}
fn left(
    ui: &Ui,
    p: &Placement,
    s: &Settings,
    d: &Data,
    h: &Interaction,
    ink: u32,
    fill: u32,
) -> Result<Node> {
    let r = p.left;
    let mut scene = Scene::new(r);
    // (Grab's glyph: crop corners.)
    for (route, c) in [
        (Route::Logo, '\u{e782}'),
        (Route::Search, '\u{e721}'),
        (Route::Grab, '\u{e7a8}'),
    ] {
        if let Some(b) = p.rect(route) {
            let b = rect(b.x, r.y, b.w, r.h);
            let mut icon = Scene::new(b);
            if route == Route::Logo {
                let mark = rect(b.x + (b.w - 16) / 2, b.y + (b.h - 16) / 2, 16, 16);
                icon.add(mark, 912, glass_sys::tint::hue(0xff237efa, 0xff8e8e93), 5.)?;
                icon.add(mark.inset(3, 5), 913, 0xffffffff, 2.)?;
            } else {
                icon.centered(b, glyph(ui, c, 14., ink)?.keyed(route.key() + 1000))?;
            }
            scene.place(b.x, b.y, icon.finish(target(b, route, h, s)?)?)?;
        }
    }
    if let Some(app) = p.rect(Route::App) {
        let b = rect(app.x, r.y, app.w, r.h);
        let mut content = Scene::new(b);
        let mut x = b.x + crate::APP_PAD;
        if s.app_icon {
            let logo = if d.logo.is_some() {
                image(d.logo.as_ref(), 16, true, s.mono)?
            } else {
                glyph(ui, '\u{e8a5}', 14., ink)?
            };
            content.centered(rect(x, r.y, 16, r.h), logo.keyed(410))?;
            x += 20;
        }
        if p.app_width >= 8 {
            let title = label(ui, &d.app, true, p.app_width, ink)?;
            content.centered(rect(x, r.y, p.app_width, r.h), title.keyed(411))?;
            x += p.app_width;
        }
        if p.menu {
            for (i, text) in d.menu_labels.iter().take(p.menu_bounds.len()).enumerate() {
                x += 10;
                let n = label(ui, text, false, 90, ink)?;
                let w = n.size().0;
                content.centered(rect(x, r.y, w, r.h), n.keyed(412 + i))?;
                x += w;
            }
        }
        scene.place(b.x, b.y, content.finish(target(b, Route::App, h, s)?)?)?;
    }
    let n = if p.full {
        // Clear, but still a plate: its width keeps following the name while nothing shows it.
        shape(r, 0, r.h as f32 / 2., None)?.keyed(LEFT)
    } else {
        capsule(r, s, fill, LEFT, true)?
    };
    scene.finish(n)
}

// V1 drifts every ten minutes. Move only the two static visual groups by
// one DIP (two physical pixels at 200%). Vertical movement preserves gaps
// to the island, and Placement stays fixed for pointer and keyboard input.
fn orbit(now: u64, enabled: bool) -> i32 {
    if enabled {
        [0, 1, 0, -1][((now / 600_000) % 4) as usize]
    } else {
        0
    }
}

pub fn render(
    ui: &Ui,
    width: u32,
    s: &Settings,
    d: &Data,
    t: Time,
    h: &Interaction,
    now: u64,
) -> Result<(Placement, Node)> {
    // The solid black bar wears white, whatever the light look or the wallpaper asks for.
    let oled = config::black(&s.options);
    let toned;
    let s = if oled {
        toned = s.toned(glass_ui::Tone::Dark);
        &toned
    } else {
        s
    };
    let (fill, ink) = auto_tone(s).unwrap_or_else(|| {
        let light = s.enabled(LIGHT) && !s.enabled(BARE);
        let fill = if light { 0xbeefeff6 } else { 0xb816161c };
        let fill = if s.bar_wash() == 0 {
            fill
        } else {
            mix(fill, s.bar_wash(), 14)
        };
        let ink = if s.enabled(BARE) && bright(s) {
            glass_ui::Tone::Light.ink()
        } else if s.enabled(BARE) {
            0xfffafaff
        } else if light {
            0xff24242b
        } else {
            INK
        };
        (fill, ink)
    });
    let _ = activity_draw::take_rings();
    let mut p = arrange_measured(
        width,
        s,
        d,
        t,
        h,
        now,
        |text, bold| label(ui, text, bold, 1024, ink).map_or(0, |n| n.size().0),
        metrics(ui, s, d)?,
    )?;
    let bounds = rect(0, 0, p.width, p.height);
    let mut scene = Scene::new(bounds);
    let drift = orbit(now, oled && s.animations && !s.reduce);
    if oled {
        scene.place(
            0,
            0,
            shape(bounds, 0xff000000, 0., None)?.keyed(31).transparent(),
        )?;
    } else if p.full && !s.enabled(BARE) {
        scene.place(0, 0, bar_plate(shape(bounds, fill, 0., None)?.keyed(31), s))?;
    }
    if p.left.w >= 44 {
        scene.place(
            p.left.x,
            p.left.y.saturating_add_signed(drift),
            left(ui, &p, s, d, h, ink, fill)?,
        )?;
    }
    if p.music.w > 0 {
        let key = Route::Song.key();
        p.glow = h.glow.turned(p.alternate().map(|item| item.color), now);
        activity_draw::halo(&mut scene, p.music, p.glow, &s.live, key)?;
        let node = if let Some(item) = p.alternate() {
            activity_draw::pill(ui, p.music, item, &s.live, key)?
        } else {
            music(ui, &p, s, d, &h.player, now)?
        };
        // This short bridge sits behind both rims, in the island's own colour. Its opacity is
        // owned by the compositor and returns to zero after separation.
        let fill = match node.paint() {
            Paint::Rect { argb, .. } if glass_sys::tint::solid() => Some(*argb),
            Paint::Rect { argb, .. } => {
                Some(argb & 0xffffff | u32::from(glass_ui::plate_alpha(glass(), false)) << 24)
            }
            _ => None,
        };
        activity_draw::join(&mut scene, p.music, crate::SIDE_GAP, fill)?;
        scene.place(p.music.x, p.music.y, node)?;
        // Alive 2: the rim in the event's colour; animations.rs fades it once.
        if let Some((color, _)) = h.activities.rim(now)
            && crate::animations::edge_light(s, d).is_some()
        {
            let m = p.music;
            let ring = shape(rect(0, 0, m.w, m.h), 0, m.h as f32 / 2., Some(color))?.keyed(618);
            scene.place(m.x, m.y, passing(ring))?;
        }
    }
    for (i, r) in p.bubbles.iter().copied().enumerate().rev() {
        let key = Route::SIDE[i].key();
        scene.place(
            r.x,
            r.y,
            if p.items[i + 1].kind == activities::Kind::Music
                && d.artwork.is_some()
                && !d.presenting
            {
                let mut cover = Scene::new(r);
                cover.centered(
                    r,
                    image(d.artwork.as_ref(), r.h - 4, true, false)?.keyed(1700 + i),
                )?;
                cover.finish(
                    shape(r, 0xff15151b, r.h as f32 / 2., None)?
                        .keyed(key)
                        .accessible("Music", Role::Button),
                )?
            } else {
                activity_draw::bubble(ui, r, &p.items[i + 1], &s.live, key)?
            }
            // The drop goes back by the law it came by: it shrinks about the point it grew
            // from, stays whole on the way and so ends inside the neck.
            .leaving_about(
                glass_ui::Appear {
                    ms: 220.,
                    curve: glass_ui::Curve::Leave,
                    ..shrink_out(0.35)
                },
                [-0.35, 0.5],
            ),
        )?;
    }
    if let Some(badge) = p.badge {
        let mut g = Scene::new(badge);
        let extra = p.items.len() - 1 - p.spread;
        let b = rect(badge.x + 5, badge.y + 2, badge.w - 5, badge.h - 4);
        g.add(b, 1591, 0xf515151b, b.h as f32 / 2.)?;
        g.centered(
            b,
            label(ui, &format!("+{extra}"), true, b.w, 0xffffffff)?.keyed(1592),
        )?;
        scene.place(
            badge.x,
            badge.y,
            g.finish(Node::leaf(badge.w, badge.h, Paint::Empty)?.keyed(1590))?,
        )?;
    }
    if let Some((r, item)) = &p.toast {
        activity_draw::halo(&mut scene, *r, Glow::of(item.color), &s.live, 139)?;
        scene.place(
            r.x,
            r.y,
            activity_draw::pill(ui, *r, item, &s.live, 139)?.leaving(shrink_out(TOAST)),
        )?;
    }
    scene.place(
        0,
        p.right.y.saturating_add_signed(drift),
        status(ui, &p, s, d, h, ink, fill)?,
    )?;
    p.rings = activity_draw::take_rings();
    // OLED care: black sheets over the words, seen only while the bar rests (the loop sets how
    // much of each). On the black plate they only dim; clicks go by the layout, not by them.
    if oled {
        for (i, r) in rest_sheets(&p, drift).into_iter().enumerate() {
            if let Some((r, radius)) = r {
                scene.place(
                    r.x,
                    r.y,
                    shape(rect(0, 0, r.w, r.h), 0xff000000, radius, None)?
                        .keyed(REST + i)
                        .transparent()
                        .entering(glass_ui::Appear::NONE),
                )?;
            }
        }
    }
    let root = scene.finish(
        Node::leaf(p.width, p.height, Paint::Empty)?
            .keyed(1)
            .transparent(),
    )?;
    Ok((p, root))
}
/// The three sheets' layers: left words, right words, the island with its bubbles.
pub(crate) const REST: usize = 5390;
/// Where they lie, and how round. The island's stays apart from the sides'.
fn rest_sheets(p: &Placement, drift: i32) -> [Option<(Rect, f32)>; 3] {
    let moved = |r: Rect| Rect {
        y: r.y.saturating_add_signed(drift),
        ..r
    };
    let island = (p.music.w > 0).then(|| {
        let right = p.bubbles.iter().map(|r| r.end()).max();
        let end = right.unwrap_or(0).max(p.badge.map_or(0, |r| r.end()));
        let w = end.max(p.music.end()) - p.music.x;
        (Rect { w, ..p.music }, p.music.h as f32 / 2.)
    });
    let side = |r: Rect| (r.w > 0).then(|| (moved(r), 0.));
    [side(p.left), side(p.right), island]
}
pub fn pictures(dir: &std::path::Path, pref: &Settings) -> Result<usize> {
    std::fs::create_dir_all(dir)?;
    let ui = Ui::new()?;
    let mut n = 0usize;
    let mut save = |name: &str, scale: u32, tree: Node| -> Result<()> {
        let (w, h) = tree.size();
        let bg = wallpaper(w, h)?;
        let root = Node::leaf(w, h, Paint::Empty)?.with_children(vec![(0, 0, bg), (0, 0, tree)])?;
        let pixels = ui.offscreen(&root, scale)?;
        glass_ui::diagnostics::png(
            &dir.join(format!("{name}-{scale}.png")),
            (w * scale + 50) / 100,
            (h * scale + 50) / 100,
            pixels,
        )?;
        n += 1;
        Ok(())
    };
    for scale in [100, 125, 150, 175, 200] {
        let mut shot = |name: &str, width, s: &Settings, d: &Data, h: &Interaction| -> Result<()> {
            let (_, tree) = render(&ui, width, s, d, Time::SAMPLE, h, 0)?;
            save(name, scale, tree)
        };
        for mask in 0..32 {
            for separate in [false, true] {
                for music in [false, true] {
                    let s = Settings {
                        looks: mask,
                        separate,
                        ..pref.clone()
                    };
                    let name = format!(
                        "look-{mask:02}-{}-{}",
                        if separate { "separate" } else { "one" },
                        if music { "music" } else { "idle" }
                    );
                    shot(
                        &name,
                        1440,
                        &s,
                        &Data::fixture(music),
                        &Interaction::default(),
                    )?;
                }
            }
        }
        let base = Data::fixture(true);
        let idle = Interaction::default();
        shot("sample", 1440, pref, &base, &idle)?;
        shot(
            "logo",
            1440,
            &Settings {
                logo: true,
                search: true,
                ..pref.clone()
            },
            &base,
            &idle,
        )?;
        shot(
            "expanded",
            1440,
            pref,
            &base,
            &Interaction {
                peek_until: 3000,
                ..Default::default()
            },
        )?;
        let low = Settings {
            percent: BatteryText::Low,
            ..pref.clone()
        };
        shot(
            "battery-80-ac-limit",
            1440,
            &low,
            &Data {
                ac: true,
                charging: false,
                battery: Some(80),
                ..base.clone()
            },
            &idle,
        )?;
        for pct in [100, 80, 60, 41, 40, 39, 21, 20, 19, 5] {
            for charging in [true, false] {
                shot(
                    &format!(
                        "battery-{pct}-{}",
                        if charging { "charging" } else { "idle" }
                    ),
                    1440,
                    &low,
                    &Data {
                        ac: charging,
                        on_battery: !charging,
                        battery: Some(pct),
                        charging,
                        ..base.clone()
                    },
                    &idle,
                )?;
            }
        }
        for (i, clock) in [
            Clock {
                seconds: true,
                ampm: true,
                ..Default::default()
            },
            Clock {
                year: true,
                weekday: Length::Long,
                month: Length::Long,
                h24: true,
                ..Default::default()
            },
            Clock {
                day: false,
                weekday: Length::Off,
                month: Length::Off,
                ..Default::default()
            },
        ]
        .into_iter()
        .enumerate()
        {
            shot(
                &format!("clock-{i}"),
                1440,
                &Settings {
                    clock,
                    ..pref.clone()
                },
                &base,
                &idle,
            )?;
        }
        let long = Data {
            app: "Audio Studio · Untitled Presentation for the Winter Recital".into(),
            mic: true,
            camera: true,
            ..base.clone()
        };
        shot("long", 1440, pref, &long, &idle)?;
        for percent in [218u32, 256] {
            shot(
                &format!("overflow-{percent}"),
                288000 / percent,
                pref,
                &Data {
                    overflow: true,
                    ..long.clone()
                },
                &idle,
            )?;
        }
        shot(
            "compact",
            1440,
            &Settings {
                compact: true,
                ..pref.clone()
            },
            &base,
            &idle,
        )?;
        for (name, kind) in [
            ("song-card", Panel::Song),
            ("pinned", Panel::Player),
            ("placeholder", Panel::Menu(Route::Center)),
            ("tooltip", Panel::Tip(Route::Battery)),
        ] {
            save(
                name,
                scale,
                panel(&ui, kind, pref, &base, &Player::default())?,
            )?;
        }
    }
    Ok(n)
}

pub(crate) fn wallpaper(w: u32, h: u32) -> Result<Node> {
    let mut bgra = Vec::with_capacity((w * h * 4) as usize);
    for _ in 0..h {
        for x in 0..w {
            let channels = [(0x31u32, 0x91u32), (0x4b, 0x53), (0x93, 0x9e)];
            let [r, g, b] = channels.map(|(a, b)| ((a * (w - x) + b * x) / w) as u8);
            bgra.extend([b, g, r, 255])
        }
    }
    Ok(Node::leaf(
        w,
        h,
        Paint::Image {
            width: w,
            height: h,
            bgra: bgra.into(),
        },
    )?)
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Panel {
    Tip(Route),
    Menu(Route),
    /// True only after explicit activation.
    Call(bool),
    Song,
    Player,
    /// FRIDAY's card under her island or bubble; true for the Ask card.
    Friday(Route, bool),
    /// The file shelf's card under the island.
    Shelf,
    /// The timer's or stopwatch's card under the island.
    Clock(activities::Kind),
    /// "Shut down when done" counts down, or says why not; true: it has the keyboard.
    Closing(bool),
    /// The battery card under the island after a plug.
    Charge,
    /// The camera mirror under the island.
    Mirror,
    /// An AI helper asks: Allow or Deny. Never takes the keyboard.
    Ask,
    /// "Send a file to your phone": the code to scan.
    Phone,
}
impl Panel {
    pub fn route(self) -> Route {
        match self {
            Self::Player
            | Self::Song
            | Self::Charge
            | Self::Mirror
            | Self::Ask
            | Self::Phone
            | Self::Shelf
            | Self::Clock(_)
            | Self::Closing(_)
            | Self::Call(_) => Route::Song,
            Self::Menu(r) | Self::Tip(r) | Self::Friday(r, _) => r,
        }
    }
}
#[path = "listening_view.rs"]
mod listening_view;
pub fn panel(ui: &Ui, panel: Panel, s: &Settings, d: &Data, local: &Player) -> Result<Node> {
    panel_content(ui, panel, s, d, local, None)
}
pub(super) const CALL_BUTTON: usize = 1090;
pub(super) const CALL_RECT: [u32; 4] = [28, 154, 296, 42];
/// The call card's "Teleprompter" button, there while a script is saved.
pub(super) const PROMPT_BUTTON: usize = 5380;
/// Where it stands: under the mute button when the card has one.
pub(super) fn prompt_rect(mute_button: bool) -> [u32; 4] {
    [28, if mute_button { 204 } else { 148 }, 296, 42]
}
/// The call card's height, without the teleprompter button's 50.
fn call_height(mute_button: bool) -> u32 {
    if mute_button { 204 } else { 148 }
}
pub(super) const VOICE_START: usize = 1100;
pub(super) const VOICE_COUNT: usize = 29;
#[test]
fn island_call_app_mute_keeps_voice_strip_at_double_scale() -> Result<()> {
    let ui = Ui::new_proof()?;
    for (system, app) in [(false, true), (true, false), (false, false)] {
        let h = if app { 148 } else { 204 };
        let b = rect(10, 10, 332, h);
        let mut plate = Scene::new(b);
        call_body(&ui, &mut plate, "Meet", "00:05", Some(system), app, false)?;
        let node = plate.finish(shape(b, 0xff202020, 30., None)?.keyed(849))?;
        let host = ui.host(glass_ui::Kind::Bar, &node, 200, false)?;
        assert_eq!(host.layer(VOICE_START).is_ok(), !system);
        assert_eq!(host.layer(856).is_ok(), system);
        assert_eq!(host.layer(CALL_BUTTON).is_ok(), !app);
    }
    Ok(())
}
fn call_body(
    ui: &Ui,
    plate: &mut Scene,
    heading: &str,
    elapsed: &str,
    mute: Option<bool>,
    app_muted: bool,
    light: bool,
) -> Result<()> {
    let off = mute == Some(true);
    let ink = if light { 0xff151d26 } else { INK };
    let detail = if light { 0xff333842 } else { 0xffdededf };
    let (badge, accent, button, text) = if off {
        (0xff42282a, 0xffffd2b7, 0xffffcfba, 0xff532612)
    } else {
        (0xff135743, 0xff8dffcc, 0xffbcf4d9, 0xff124436)
    };
    let icon = rect(28, 28, 46, 46);
    plate.add(icon, 850, badge, 23.)?;
    plate.centered(
        icon,
        glyph(ui, if off { '\u{ec54}' } else { '\u{e714}' }, 20., accent)?.keyed(851),
    )?;
    let time = ui.label(elapsed, 24., 500, 112, false, ink)?.keyed(852);
    let right = 324 - time.size().0;
    plate.place(right, 35, time)?;
    plate.place(
        84,
        28,
        ui.label(heading, 16., 600, right - 92, false, ink)?
            .keyed(853),
    )?;
    let state = if app_muted && !off {
        "Muted in app"
    } else if off {
        "Microphone muted"
    } else {
        "Microphone on"
    };
    plate.place(
        84,
        52,
        label(ui, state, false, right - 92, detail)?.keyed(854),
    )?;
    let track = rect(28, 88, 296, 52);
    plate.add(
        track,
        855,
        if off {
            badge
        } else if light {
            0x11000000
        } else {
            0x13ffffff
        },
        18.,
    )?;
    if off {
        plate.centered(
            rect(92, 88, 24, 52),
            glyph(ui, '\u{ec54}', 16., accent)?.keyed(856),
        )?;
        plate.centered(
            rect(118, 88, 144, 52),
            label(ui, state, true, 144, accent)?.keyed(857),
        )?;
    } else {
        for i in 0..VOICE_COUNT {
            plate.add(
                rect(90 + i as u32 * 6, 100, 4, 28),
                VOICE_START + i,
                if light { 0xff126444 } else { accent },
                2.,
            )?;
        }
    }
    if mute.is_some() && !app_muted {
        let [x, y, w, h] = CALL_RECT;
        let r = rect(x, y, w, h);
        let action = if off { "Unmute mic" } else { "Mute mic" };
        let mut controls = Scene::new(r);
        controls.centered(
            rect(x + w / 2 - 57, y, 24, h),
            glyph(ui, if off { '\u{ec54}' } else { '\u{e720}' }, 15., text)?.keyed(CALL_BUTTON + 1),
        )?;
        controls.centered(
            rect(x + w / 2 - 31, y, 90, h),
            ui.label(action, 14., 600, 90, false, text)?
                .keyed(CALL_BUTTON + 2),
        )?;
        plate.place(
            x,
            y,
            controls.finish(
                shape(r, button, 21., None)?
                    .keyed(CALL_BUTTON)
                    .accessible(action, Role::Button),
            )?,
        )?;
    }
    Ok(())
}
pub(super) fn panel_content(
    ui: &Ui,
    panel: Panel,
    s: &Settings,
    d: &Data,
    local: &Player,
    call: Option<(&str, &str, Option<bool>, bool, bool)>,
) -> Result<Node> {
    let light = s.enabled(LIGHT);
    let ink = if light { 0xff1b1e26 } else { INK };
    let fill = if light { 0xeef5f6fa } else { 0xed191c24 };
    let album = panel.route() == Route::Song && !matches!(panel, Panel::Call(_));
    let (fill, ink, muted) = if album {
        let accent = d
            .accent
            .unwrap_or_else(|| glass_sys::tint::hue(0xff634769, 0xff55565c));
        let (_, ink, muted) = album_plate(accent, light, true);
        (song_card(accent, light, glass()), ink, muted)
    } else {
        (fill, ink, mix(ink, fill, 5))
    };
    let (w, h, radius) = match panel {
        Panel::Tip(r) => (
            label(ui, &d.tooltip(r), false, 290, ink)?.size().0 + 28,
            32,
            16.,
        ),
        Panel::Menu(_) => (220, 80, 18.),
        Panel::Call(_) => (
            332,
            call_height(call.is_some_and(|v| v.2.is_some() && !v.3))
                + 50 * u32::from(call.is_some_and(|v| v.4)),
            30.,
        ),
        Panel::Song | Panel::Player => (320, if s.lyrics.enabled { 296 } else { 236 }, 26.),
        Panel::Friday(..) => return Err("FRIDAY's card draws with friday_card".into()),
        Panel::Shelf
        | Panel::Clock(_)
        | Panel::Closing(_)
        | Panel::Charge
        | Panel::Mirror
        | Panel::Ask
        | Panel::Phone => {
            return Err("this card draws itself".into());
        }
    };
    let b = rect(10, 10, w, h);
    let mut plate = Scene::new(b);
    match panel {
        Panel::Tip(r) => {
            plate.centered(b, label(ui, &d.tooltip(r), false, w - 20, ink)?.keyed(851))?
        }
        Panel::Menu(r) => {
            plate.place(
                28,
                25,
                ui.label(r.title(), 15., 600, w - 36, false, ink)?
                    .keyed(851),
            )?;
            plate.place(
                28,
                52,
                label(ui, "Nothing here yet", false, w - 36, muted)?.keyed(852),
            )?;
        }
        Panel::Call(_) => {
            let (heading, elapsed, mute, app_muted, script) = call.ok_or("missing call status")?;
            call_body(ui, &mut plate, heading, elapsed, mute, app_muted, light)?;
            if script {
                let [x, y, w, h] = prompt_rect(mute.is_some() && !app_muted);
                let ink = if light { 0xff151d26 } else { INK };
                activity_draw::wide_button(
                    ui,
                    &mut plate,
                    rect(x, y, w, h),
                    PROMPT_BUTTON,
                    "Teleprompter",
                    ink,
                )?;
            }
        }
        Panel::Friday(..)
        | Panel::Shelf
        | Panel::Clock(_)
        | Panel::Closing(_)
        | Panel::Charge
        | Panel::Mirror
        | Panel::Ask
        | Panel::Phone => {}
        Panel::Song | Panel::Player
            if crate::listening::spotify(&d.media_id)
                && local.listening.page != crate::listening::Page::Player =>
        {
            listening_view::render(ui, &mut plate, local, h, ink)?;
            let playing = local.playing(d.playing);
            eq_bars(
                &mut plate,
                280,
                27,
                26,
                (cover_colours(d), ink),
                playing,
                true,
                flows(s, d, playing),
            )?;
        }
        Panel::Song | Panel::Player => {
            let spotify = crate::listening::spotify(&d.media_id);
            let secondary = |a: u32| quiet(ink, a);
            if d.artwork.is_none() && !d.fixture {
                let art = rect(30, 30, 64, 64);
                plate.add(art, 855, 0x2030d158, 14.)?;
                plate.centered(
                    art,
                    glyph(ui, '\u{e8d6}', 34., glass_sys::tint::hue(GREEN, ink))?.keyed(854),
                )?;
            } else {
                // Only the cover is raised. Leave playback controls and their hit areas flat.
                let paused = !local.playing(d.playing)
                    && crate::animations::lively(s, d, glass_ui::Preset::Default, "art_flip")
                        .is_some();
                let size = if paused { 58 } else { 64 };
                let at = 30 + (64 - size) / 2;
                plate.add(rect(at + 1, at + 4, size, size), 847, 0x85000000, 14.)?;
                plate.place(
                    at,
                    at,
                    image(d.artwork.as_ref(), size, true, false)?.keyed(855),
                )?;
                if paused {
                    plate.add(rect(at, at, size, size), 846, DIM, 12.)?;
                }

                plate.place(at, at, glass_ui::face_edge(size)?.keyed(848))?;
                let radius = 14. * size as f32 / 64.;
                plate.place(
                    at,
                    at,
                    glass_ui::face_gleam(size, radius, SHINE)?.keyed(SHINE_CLIP),
                )?;
            }
            plate.place(
                108,
                30,
                ui.label(&d.title, 17., 600, 164, false, ink)?.keyed(851),
            )?;
            let byline = [d.artist.as_str(), d.album.as_str()]
                .into_iter()
                .filter(|s| !s.is_empty())
                .collect::<Vec<_>>()
                .join(" · ");
            plate.place(
                108,
                55,
                ui.label(&byline, 13., 400, 202, false, secondary(179))?
                    .keyed(852),
            )?;
            if let Some(old) = &local.slide {
                let was = ui.label(&old.title, 17., 600, 164, false, ink)?;
                plate.place(108, 30, passing(was.keyed(1190)))?;
                let by = [old.artist.as_str(), old.album.as_str()]
                    .into_iter()
                    .filter(|s| !s.is_empty())
                    .collect::<Vec<_>>()
                    .join(" · ");
                let by = ui.label(&by, 13., 400, 202, false, secondary(179))?;
                plate.place(108, 55, passing(by.keyed(1191)))?;
            }
            let source = d
                .media_id
                .strip_suffix(".exe")
                .unwrap_or(&d.media_id)
                .split(['!', '_'])
                .next()
                .unwrap_or_default()
                .rsplit(['.', '\\'])
                .next()
                .filter(|v| !v.is_empty())
                .unwrap_or("Music");
            let output = if d.output.is_empty() {
                "Default output"
            } else {
                &d.output
            };
            let status = if spotify {
                format!("Devices · {output}  ›")
            } else {
                match local.notice {
                    "Repeat off" | "Repeat all" | "Repeat one" | "Shuffle on" | "Shuffle off" => {
                        format!("{}…", local.notice)
                    }
                    "Next track" if local.slow => "Requesting next track…".into(),
                    "Previous track" if local.slow => "Requesting previous track…".into(),
                    _ => format!("♪ {source} → {output}"),
                }
            };
            plate.place(
                108,
                75,
                ui.label(
                    &status,
                    12.,
                    400,
                    if spotify && local.sleep_minutes != 0 {
                        146
                    } else {
                        202
                    },
                    false,
                    secondary(128),
                )?
                .keyed(if spotify { 885 } else { 853 })
                .accessible(
                    if spotify { "Devices" } else { "Open player" },
                    Role::Button,
                ),
            )?;
            let playing = local.playing(d.playing);
            eq_bars(
                &mut plate,
                280,
                27,
                26,
                (cover_colours(d), ink),
                playing,
                true,
                flows(s, d, playing),
            )?;
            // The cover's vivid colour: the word being sung and the time gone by.
            let word = readable_on(
                cover_colours(d)[0],
                ink,
                [0xff000000, 0xffffffff].map(|w| glass_ui::over(opposite(ink), w)),
            );
            let position = local.position_ms(d) / 1000;
            let time = |n: u64| format!("{}:{:02}", n / 60, n % 60);
            if let Some(duration) = std::num::NonZeroU64::new(d.duration) {
                let bar = rect(30, 110, 280, 4);
                plate.place(
                    30,
                    100,
                    shape(rect(30, 100, 280, 24), 0, 12., None)?
                        .keyed(866)
                        .accessible("Seek", Role::Slider),
                )?;
                plate.place(29, 109, track(856, 280, 4, ink, 0x40)?)?;
                plate.place(
                    30,
                    110,
                    shape(bar, word, 2., None)?
                        .keyed(857)
                        .tint_duration(450)
                        .filled(position as f32 / duration.get() as f32)?,
                )?;
                plate.place(
                    30,
                    118,
                    ui.label(&time(position), 11., 400, 110, true, secondary(140))?
                        .keyed(858),
                )?;
                let remaining = ui
                    .label(
                        &format!("-{}", time(d.duration - position)),
                        11.,
                        400,
                        110,
                        true,
                        secondary(140),
                    )?
                    .keyed(859);
                plate.place(310 - remaining.size().0, 118, remaining)?;
            } else {
                plate.place(30, 110, label(ui, "Live", false, 200, muted)?.keyed(858))?;
            }
            controls(
                ui,
                &mut plate,
                local,
                d.playing,
                ink,
                [d.no_shuffle, d.no_repeat],
            )?;
            if s.lyrics.enabled {
                // Words still to be sung stay fainter than the sung ones.
                let unsung = (ink & 0xffffff) | UNSUNG << 24;
                lyric_line(ui, &mut plate, d, local, ink, unsung, word)?
            }
            if spotify {
                listening_view::render(ui, &mut plate, local, h, ink)?;
                if local.sleep_minutes != 0 {
                    let moon = glyph(ui, '\u{e708}', 12., ink)?.keyed(869);
                    plate.place(258, 75, moon)?;
                    let left = format!("{} min", local.sleep_minutes);
                    plate.place(
                        274,
                        75,
                        ui.label(&left, 12., 500, 46, false, ink)?.keyed(868),
                    )?;
                }
            } else {
                let y = h - 26;
                plate.place(
                    30,
                    y,
                    glyph(
                        ui,
                        '\u{e708}',
                        16.,
                        if local.sleep_minutes == 0 {
                            secondary(160)
                        } else {
                            ink
                        },
                    )?
                    .keyed(867)
                    .accessible("Sleep timer", Role::Button),
                )?;
                if local.sleep_minutes != 0 {
                    plate.place(
                        54,
                        y,
                        ui.label(
                            &format!("{} min", local.sleep_minutes),
                            12.,
                            500,
                            80,
                            false,
                            ink,
                        )?
                        .keyed(868),
                    )?;
                }
                if d.fixture {
                    let badge = ui
                        .label("Preview", 11., 500, 80, false, secondary(150))?
                        .keyed(865);
                    plate.place(310 - badge.size().0, y, badge)?;
                }
            }
        }
    }
    let shell = shape(b, fill, radius, Some(0x42ffffff))?
        .material(glass_ui::Material {
            wash: if album {
                // The album plate carries one even tint across the entire panel.
                0
            } else {
                s.menu_wash(panel.route())
            },
            frosted: s.frosted,
            squircle: panel.route() == Route::Song || s.squircle,
            active: false,
        })
        .keyed(849);
    // A new song's colour flows in over the old one, on the same plate.
    let shell = if album {
        shell.song_fill().tint_duration(450)
    } else {
        shell
    };
    let bounds = rect(0, 0, w + 20, h + 20);
    let mut scene = Scene::new(bounds);
    let continuous = panel.route() == Route::Song || s.squircle;
    shadow(&mut scene, b, radius, continuous)?;
    scene.place(b.x, b.y, plate.finish(shell)?)?;
    scene.finish(
        Node::leaf(bounds.w, bounds.h, Paint::Empty)?
            .transparent()
            .keyed(800),
    )
}
/// The engine's one soft shadow under a card's plate `b`.
fn shadow(scene: &mut Scene, b: Rect, radius: f32, continuous: bool) -> Result<()> {
    use glass_ui::{SHADOW_DROP, SHADOW_REACH};
    scene.place(
        b.x - SHADOW_REACH,
        b.y - SHADOW_REACH + SHADOW_DROP,
        Node::shadow(b.w, b.h, radius)?.continuous(continuous),
    )
}
#[derive(Clone, Default)]
pub struct Player {
    pub(crate) listening: crate::listening::View,
    pub elapsed_ms: u64,
    pub lyric_menu: bool,
    pub latin: bool,
    pub sleep_minutes: u64,
    pub sleep_until: Option<u64>,
    pub searching: bool,
    pub shuffle: bool,
    pub repeat: glass_sys::controls::RepeatMode,
    pub toggle: bool,
    pub notice: &'static str,
    /// The player has not answered a skip for a while.
    pub slow: bool,
    pub seek: Option<u64>,
    /// A paste that failed or was only guessed, shown in the lyric area until then.
    pub lyric_note: Option<(&'static str, u64)>,
    /// The card button under the pointer (tinted on its own layer).
    pub hovered: Option<usize>,
    pub slide: Option<Slide>,
    pub pour: Option<Pour>,
}
/// A new song on show (alive 14): the old words leave until `until`.
#[derive(Clone, Debug, PartialEq)]
pub struct Slide {
    pub title: String,
    pub artist: String,
    pub album: String,
    /// Next: the old words leave left and the new come from the right. Previous: the reverse.
    pub forward: bool,
    pub until: u64,
    pub seq: u32,
    /// The pill showed the old words.
    pub worded: bool,
    /// The pill's width while it did (0: not known, the same as now).
    pub room: u32,
}
/// A new cover colour (alive 9): the old one is wiped off the island until `until`.
#[derive(Clone, Debug, PartialEq)]
pub struct Pour {
    pub accent: u32,
    pub until: u64,
    pub seq: u32,
}
const SWAP_MS: u64 = 600;
/// The same player before and after: its first song has nothing to leave from.
fn same_player(old: &Data, new: &Data) -> bool {
    old.media_id == new.media_id && !old.title.is_empty() && !new.title.is_empty()
}
/// A layer painted only while a moment plays: it comes and goes without the engine's fade.
/// Key of what is drawn on button `id`. Unkeyed, the engine takes it for whatever sat at the
/// same place in the last tree and flies it across the card.
fn face(id: usize, n: usize) -> usize {
    1_000_000 + id * 10 + n
}
fn passing(node: Node) -> Node {
    node.entering(glass_ui::Appear::NONE)
        .leaving(glass_ui::Appear::NONE)
}
impl Slide {
    pub fn between(old: &Data, new: &Data, forward: bool, now: u64, seq: u32) -> Option<Self> {
        (same_player(old, new) && (old.title != new.title || old.artist != new.artist)).then(|| {
            Self {
                title: old.title.clone(),
                artist: old.artist.clone(),
                album: old.album.clone(),
                forward,
                until: now.saturating_add(SWAP_MS),
                seq,
                worded: true,
                room: 0,
            }
        })
    }
}
impl Pour {
    pub fn between(old: &Data, new: &Data, now: u64, seq: u32) -> Option<Self> {
        let accent = old.accent?;
        (same_player(old, new) && new.accent.is_some_and(|a| a != accent)).then(|| Self {
            accent,
            until: now.saturating_add(SWAP_MS),
            seq,
        })
    }
}
pub const ACTIONS: [(usize, u32, &str); 5] = [
    (860, 30, "Shuffle"),
    (861, 89, "Previous"),
    (862, 148, "Play or pause"),
    (863, 207, "Next"),
    (864, 266, "Repeat"),
];
impl Player {
    pub fn playing(&self, session: bool) -> bool {
        session ^ self.toggle
    }
    /// The old song's words or colour are still leaving.
    pub(crate) fn moving(&self) -> bool {
        self.slide.is_some() || self.pour.is_some()
    }
    pub(crate) fn position_ms(&self, d: &Data) -> u64 {
        self.seek
            .map(|s| s.saturating_mul(1000))
            .unwrap_or_else(|| d.position_ms.saturating_add(self.elapsed_ms))
            .min(d.duration.saturating_mul(1000))
    }
    /// Where the lyrics are: a little ahead, so a word lights as it is sung.
    pub(crate) fn lyric_ms(&self, d: &Data) -> u64 {
        (self.position_ms(d) + 200).min(d.duration.saturating_mul(1000))
    }
    pub fn action(&mut self, id: usize) {
        self.notice = match id {
            860 => {
                self.shuffle = !self.shuffle;
                if self.shuffle {
                    "Shuffle on"
                } else {
                    "Shuffle off"
                }
            }
            861 => "Previous track",
            862 => {
                self.toggle = !self.toggle;
                "Play or pause"
            }
            863 => "Next track",
            864 => {
                self.repeat = self.repeat.next();
                self.repeat.label()
            }
            _ => "",
        }
    }
    pub fn seek_fraction(&mut self, ratio: f32, duration: u64) {
        self.seek = Some((f64::from(ratio.clamp(0., 1.)) * duration as f64).round() as u64)
    }
}
/// The top of the card's play row; its buttons are 44 high.
pub(crate) const TRANSPORT_Y: u32 = 142;
/// The lyric line and the next one under it.
pub(crate) const LYRIC_LINES: [u32; 4] = [22, 196, 296, 52];
/// The box of one lyric line, and where the line being sung is: a little higher over the
/// lyric options, whose buttons start at `LYRIC_TOOLS`.
pub(crate) const LYRIC_W: u32 = 296;
const LYRIC_H: u32 = 26;
const LYRIC_Y: u32 = 198;
const LYRIC_NEXT_Y: u32 = 226;
const LYRIC_TOOLS_Y: u32 = 188;
pub(crate) const LYRIC_TOOLS: u32 = 214;
/// The words of the line being sung. Everything that measures them must use this too.
pub(crate) fn lyric_words(ui: &Ui, text: &str, max: u32, argb: u32) -> Result<Node> {
    Ok(ui.label(text, 17., 700, max, false, argb)?)
}
/// The page of the lyric line on show (`lyrics::fit`).
pub(crate) fn lyric_page(ui: &Ui, d: &Data, ms: u64) -> Option<(String, String, usize)> {
    lyrics::fit(d, ms, |t| {
        lyric_words(ui, t, 512, 0).map_or(512, |n| n.size().0)
    })
}
/// The card's hit areas as this player and lyric state show them: no hidden mode buttons, and
/// with the lyric options closed only the line itself opens them.
pub(crate) fn card_hits(hits: &mut Vec<(usize, [u32; 4])>, d: &Data, menu: bool) {
    hits.retain(|h| !(h.0 == 860 && d.no_shuffle || h.0 == 864 && d.no_repeat));
    if !menu && hits.iter().any(|h| h.0 == 870) {
        hits.retain(|h| !LYRIC_BUTTONS.iter().any(|b| b.0 == h.0));
        hits.push((875, LYRIC_LINES));
    }
    hits.retain(|h| h.0 != 879);
    // 866, the seek bar: only the player page has it, so only there is the pill drawn.
    if menu && d.lyrics.adjustment() != 0 && hits.iter().any(|h| h.0 == 866) {
        for h in hits.iter_mut() {
            if LYRIC_BUTTONS.iter().any(|b| b.0 == h.0) {
                h.1[3] = TIMING_RESET[1] - h.1[1];
            }
        }
        hits.push((879, TIMING_RESET));
    }
}
/// M9: the timing fix in force, and the button that drops it (V1 "Reset timing").
fn timing_label(ms: i64) -> String {
    let way = if ms > 0 { "sooner" } else { "later" };
    format!("{:.2} s {way} · Reset", ms.abs() as f32 / 1000.)
}
/// What a timing button adds to the fix, ms: more of it lights the words sooner. 0 resets.
pub(crate) fn lyric_step(id: usize) -> i64 {
    match id {
        870 => 250,
        871 => -250,
        _ => 0,
    }
}
// Between the lyric buttons and the card's bottom row at y 260.
const TIMING_RESET: [u32; 4] = [90, 242, 160, 16];
pub const LYRIC_BUTTONS: [(usize, u32, u32, &str); 6] = [
    (878, 24, 30, "Back to lyrics"),
    (870, 56, 52, "Sooner"),
    (871, 110, 52, "Later"),
    (872, 164, 50, "Search"),
    (873, 216, 36, "Add"),
    (874, 254, 60, "Latin"),
];
/// Lyric line `i` draws in box 940 + k, with its dim, white and coloured copies at 944, 948 and
/// 952 + k (k = i % 4), so the next line keeps its nodes and only glides up.
pub(crate) fn line_keys(i: usize) -> [usize; 4] {
    [940, 944, 948, 952].map(|base| base + i % 4)
}
fn line_box(parts: Vec<(u32, u32, Node)>, i: usize) -> Result<Node> {
    Ok(Node::leaf(LYRIC_W, LYRIC_H, Paint::Empty)?
        .transparent()
        .with_children(parts)?
        .keyed(line_keys(i)[0])
        .entering(glass_ui::Appear {
            offset: [0., 8.],
            scale: 1.,
            ms: 220.,
            curve: glass_ui::Curve::Enter,
            ..glass_ui::Appear::ENTER
        })
        .leaving(glass_ui::Appear {
            offset: [0., -12.],
            scale: 1.,
            ms: 150.,
            curve: glass_ui::Curve::Leave,
            ..glass_ui::Appear::EXIT
        }))
}
fn lyric_line(
    ui: &Ui,
    plate: &mut Scene,
    d: &Data,
    p: &Player,
    ink: u32,
    muted: u32,
    word: u32,
) -> Result<()> {
    let at = if p.lyric_menu { LYRIC_TOOLS_Y } else { LYRIC_Y };
    if p.lyric_menu {
        // Under the line, so a timing fix is seen at once; the timing pill fits below.
        let (top, height) = (LYRIC_TOOLS, 26);
        for (id, x, w, text) in LYRIC_BUTTONS {
            let title = if id == 874 && p.latin {
                "Original"
            } else {
                text
            };
            let r = rect(x, top, w, height);
            let mut g = Scene::new(r);
            // The button owns the hit key. Keying its decorative label at
            // id + 10 collides with Spotify's 880–884 controls on the same card.
            let label = if id == 878 {
                glyph(ui, '\u{e72b}', 14., ink)?
            } else {
                ui.label(title, 12., 500, w - 4, false, ink)?
            };
            g.centered(r, label.keyed(self::face(id, 0)))?;
            plate.place(
                x,
                top,
                g.finish(
                    shape(r, (ink & 0xffffff) | 0x16000000, 14., None)?
                        .keyed(id)
                        .accessible(title, Role::Button),
                )?,
            )?;
        }
        if d.lyrics.adjustment() != 0 {
            let [x, y, w, h] = TIMING_RESET;
            let r = rect(x, y, w, h);
            let mut g = Scene::new(r);
            let title = timing_label(d.lyrics.adjustment());
            g.centered(
                r,
                ui.label(&title, 11., 500, w - 4, false, ink)?
                    .keyed(face(879, 0)),
            )?;
            plate.place(
                x,
                y,
                g.finish(
                    shape(r, (ink & 0xffffff) | 0x16000000, 10., None)?
                        .keyed(879)
                        .accessible(&title, Role::Button),
                )?,
            )?;
        }
    }
    let ms = p.lyric_ms(d);
    let index = d.lyrics.index(ms);
    let fitted = lyric_page(ui, d, ms);
    if let (None, Some(i), Some((text, _, _))) = (p.lyric_note, index, &fitted) {
        let [_, dim_key, white_key, word_key] = line_keys(i);
        // Three whole copies: to come, being sung (in the cover's colour) and sung. The upper
        // two are revealed along the line by `Popup::karaoke`.
        let mut parts = vec![];
        for (key, argb) in [(dim_key, muted), (word_key, word), (white_key, ink)] {
            let node = lyric_words(ui, text, LYRIC_W, argb)?
                .fixed_width(LYRIC_W, glass_ui::Align::Center)?
                .keyed(key);
            let node = if key == dim_key {
                node
            } else {
                node.entering(glass_ui::Appear::NONE)
            };
            parts.push((0, 0, node));
        }
        plate.place(LYRIC_LINES[0], at, line_box(parts, i)?)?;
    } else {
        let msg = if let Some((note, _)) = p.lyric_note {
            note
        } else if p.searching {
            "Searching…"
        } else if d.lyrics.script_blocked {
            "Run Glass without admin for lyrics"
        } else if d.lyrics.is_loaded() {
            "♪"
        } else {
            "Search or add lyrics"
        };
        plate.centered(
            rect(30, at, 280, 22),
            label(ui, msg, true, 280, ink)?.keyed(956),
        )?;
    }
    if p.lyric_menu {
        return Ok(());
    }
    // A still, clear target over the line: a click on it opens the lyric options.
    let [x, y, w, h] = LYRIC_LINES;
    plate.place(
        x,
        y,
        shape(rect(x, y, w, h), 0, 11., None)?
            .keyed(875)
            .accessible("Lyrics and script options", Role::Button),
    )?;
    if p.lyric_note.is_none()
        && let Some(text) = d.lyrics.next_line(ms)
    {
        let next = index.map_or(0, |i| i + 1);
        let dim = ui
            .label(text, 14., 600, LYRIC_W, false, muted)?
            .fixed_width(LYRIC_W, glass_ui::Align::Center)?
            .keyed(line_keys(next)[1]);
        plate.place(
            LYRIC_LINES[0],
            LYRIC_NEXT_Y,
            line_box(vec![(0, 0, dim)], next)?,
        )?;
    }
    Ok(())
}
fn transport_icon(id: usize, playing: bool, ink: u32) -> Result<Node> {
    let size = if id == 862 { 32 } else { 22 };
    let edge = size * 4;
    let on = |x: i32, y: i32| {
        let mut u = (x as f32 + 0.5) / edge as f32;
        let v = ((y as f32 + 0.5) / edge as f32 - 0.5).abs();
        if id == 861 {
            u = 1. - u;
        }
        if id == 862 && playing {
            (0.11..0.36).contains(&(u - 0.5).abs()) && v < 0.45
        } else if id == 862 {
            u >= 0.17 && v < (0.94 - u) * 0.58
        } else {
            ((0.79..0.93).contains(&u) && v < 0.42) || (u >= 0.08 && v < (0.79 - u) * 0.59)
        }
    };
    // A picture gets no halo from glass-ui: the same edge, 1 DIP (4 samples) round the shape.
    let [b, g, r, a] = behind(ink).to_le_bytes();
    let near = [b.min(a), g.min(a), r.min(a), a];
    let key = [3, id as u32, playing.into(), ink, a.into(), 0, 0];
    let bgra = cached(key, || {
        let mut bgra = Vec::with_capacity((edge * edge * 4) as usize);
        for y in 0..edge as i32 {
            for x in 0..edge as i32 {
                bgra.extend(if on(x, y) {
                    ink.to_le_bytes()
                } else if [
                    (-4, 0),
                    (4, 0),
                    (0, -4),
                    (0, 4),
                    (-3, -3),
                    (3, -3),
                    (-3, 3),
                    (3, 3),
                ]
                .iter()
                .any(|(dx, dy)| on(x + dx, y + dy))
                {
                    near
                } else {
                    [0; 4]
                });
            }
        }
        bgra
    });
    Ok(Node::leaf(
        size,
        size,
        Paint::Image {
            width: edge,
            height: edge,
            bgra,
        },
    )?)
}
fn controls(
    ui: &Ui,
    plate: &mut Scene,
    local: &Player,
    playing: bool,
    ink: u32,
    hidden: [bool; 2],
) -> Result<()> {
    let icons = [
        '\u{e8b1}',
        '\u{e892}',
        if local.playing(playing) {
            '\u{e769}'
        } else {
            '\u{e768}'
        },
        '\u{e893}',
        '\u{e8ee}',
    ];
    for ((id, x, title), icon) in ACTIONS.into_iter().zip(icons) {
        if id == 860 && hidden[0] || id == 864 && hidden[1] {
            continue;
        }
        let title = match id {
            864 => local.repeat.label(),
            860 if local.shuffle => "Shuffle on",
            860 => "Shuffle off",
            _ => title,
        };
        let r = rect(x, TRANSPORT_Y, 44, 44);
        let mut group = Scene::new(r);
        let color = if id == 864 && local.repeat != glass_sys::controls::RepeatMode::Off
            || id == 860 && local.shuffle
        {
            legible(false, 0xffff829e, ink)
        } else if matches!(id, 860 | 864) {
            quiet(ink, 0x99)
        } else {
            ink
        };
        let symbol = if (861..=863).contains(&id) {
            transport_icon(id, local.playing(playing), ink)?
        } else {
            glyph(ui, icon, 16., color)?
        };
        // Play and pause are different nodes, so the old one fades out as the new one fades in.
        let key = if id == 862 && local.playing(playing) {
            966
        } else {
            id + 100
        };
        group.centered(r, symbol.keyed(key))?;
        if id == 864 && local.repeat == glass_sys::controls::RepeatMode::One {
            let badge = rect(r.x + 26, r.y + 1, 17, 17);
            let mut one = Scene::new(badge);
            one.centered(
                badge,
                ui.label("1", 11., 700, 13, false, 0xff21101b)?
                    .keyed(face(id, 0)),
            )?;
            group.place(
                badge.x,
                badge.y,
                one.finish(shape(badge, color, 8.5, None)?.keyed(965).entering(
                    glass_ui::Appear {
                        scale: 0.68,
                        ..glass_ui::Appear::ENTER
                    },
                ))?,
            )?;
        }
        plate.place(
            x,
            r.y,
            group.finish(
                shape(r, 0, 22., None)?
                    .keyed(id)
                    .accessible(title, Role::Button),
            )?,
        )?;
    }
    Ok(())
}
#[test]
fn spotify_lyrics_and_drawer_share_one_card() -> Result<()> {
    let ui = Ui::new_proof()?;
    let d = Data {
        media_id: "Spotify.exe".into(),
        ..Default::default()
    };
    check_lyric_layers(&ui, &Settings::default(), &d)
}

#[test]
#[ignore = "Requires owner consent and Spotify playback, reads only the Windows media session"]
fn spotify_lyrics_real_session() -> Result<()> {
    let ui = Ui::new_proof()?;
    let profile = crate::config::Profile::open(Default::default())?;
    let mut feed = glass_sys::pilot_data::Feed::new(|| {})?;
    feed.request()?;
    feed.check_track();
    let start = std::time::Instant::now();
    while start.elapsed() < std::time::Duration::from_secs(8) {
        if let Some(sample) = feed.try_take()? {
            let d = Data::from(sample);
            if !d.title.is_empty() && crate::listening::spotify(&d.media_id) {
                return check_lyric_layers(&ui, &profile.initial, &d);
            }
        }
        std::thread::sleep(std::time::Duration::from_millis(30));
    }
    Err("Spotify session not available".into())
}
#[cfg(test)]
fn check_lyric_layers(ui: &Ui, s: &Settings, d: &Data) -> Result<()> {
    assert!(s.lyrics.enabled && crate::listening::spotify(&d.media_id));
    for kind in [Panel::Song, Panel::Player] {
        let mut p = Player::default();
        let first = panel(ui, kind, s, d, &p)?;
        let mut host = ui.host(glass_ui::Kind::Bar, &first, 200, false)?;
        for open in [true, false, true, false] {
            p.lyric_menu = open;
            let tree = panel(ui, kind, s, d, &p)?;
            assert_eq!(tree.size(), first.size());
            host.set_tree(tree)?;
            for (id, _, _, _) in LYRIC_BUTTONS {
                assert_eq!(host.layer(id).is_ok(), open);
            }
            for id in [880, 881, 882, 883] {
                host.layer(id)?;
            }
        }
    }
    Ok(())
}
#[test]
fn hover_and_pin_share_the_full_continuous_card() -> Result<()> {
    let ui = Ui::new()?;
    let d = Data::fixture(true);
    for panel_kind in [Panel::Song, Panel::Player] {
        let player = Player {
            repeat: if panel_kind == Panel::Player {
                glass_sys::controls::RepeatMode::One
            } else {
                glass_sys::controls::RepeatMode::Off
            },
            ..Default::default()
        };
        let card = panel(&ui, panel_kind, &Settings::default(), &d, &player)?;
        assert_eq!(card.size(), (340, 316));
        let host = ui.host(glass_ui::Kind::Bar, &card, 200, false)?;
        for key in [glass_ui::SHADOW, 849, 860, 862, 866] {
            host.layer(key)?;
        }
        for scale in [100, 150, 200] {
            let pixels = ui.offscreen(&card, scale)?;
            let stride = (340 * scale / 100) as usize;
            let last = pixels.len() / 4 - 1;
            for i in [0, stride - 1, last + 1 - stride, last] {
                assert_eq!(pixels[i * 4 + 3], 0);
            }
            assert!(pixels[(stride * (stride / 4) + stride / 2) * 4 + 3] > 200);
            let dir = std::path::Path::new("../../target/island-pictures");
            std::fs::create_dir_all(dir)?;
            let name = if panel_kind == Panel::Song {
                "hover"
            } else {
                "pinned"
            };
            glass_ui::diagnostics::png(
                &dir.join(format!("{name}-{scale}.png")),
                stride as u32,
                316 * scale / 100,
                pixels,
            )?;
        }
    }
    Ok(())
}

pub(crate) fn check_gaps(ui: &Ui, scale: u32, ac: bool) -> Result<Vec<f32>> {
    let s = Settings {
        looks: BARE,
        privacy: false,
        tray: false,
        ..Default::default()
    };
    let d = Data {
        ac,
        charging: false,
        overflow: false,
        ..Data::fixture(false)
    };
    let (p, tree) = render(ui, 1280, &s, &d, Time::SAMPLE, &Interaction::default(), 0)?;
    let px = |x: u32| ((x * scale + 50) / 100) as usize;
    let pixels = ui.offscreen(&tree, scale)?;
    let mut ends = vec![];
    for (_route, r) in p.icons {
        let cols = pixels
            .as_chunks::<4>()
            .0
            .iter()
            .enumerate()
            .filter_map(|(i, v)| {
                let x = i % px(1280);
                (v[3] >= 48 && (px(r.x)..px(r.end())).contains(&x)).then_some(x)
            })
            .collect::<Vec<_>>();
        ends.push((
            *cols.iter().min().ok_or("missing icon")?,
            cols.iter().max().ok_or("missing icon")? + 1,
        ));
    }
    Ok(ends
        .windows(2)
        .map(|v| (v[1].0 - v[0].1) as f32 * 100. / scale as f32)
        .collect())
}
#[test]
fn status_gaps() -> Result<()> {
    let ui = Ui::new()?;
    for ac in [true, false] {
        for scale in [100, 125, 150, 175, 200] {
            let gaps = check_gaps(&ui, scale, ac)?;
            println!("ac={ac} scale={scale} gaps={gaps:?}");
            assert_eq!(gaps.len(), 3);
            assert!(
                gaps.windows(2).all(|w| w[0] == w[1])
                    && gaps.iter().all(|&x| (x - 9.).abs() <= 0.5),
                "ac={ac} scale={scale} gaps={gaps:?}"
            );
        }
    }
    Ok(())
}

#[test]
fn island_sizes() -> Result<()> {
    let ui = Ui::new()?;
    let data = Data::fixture(true);
    let dir = std::path::Path::new("../../target/island-pictures");
    std::fs::create_dir_all(dir)?;
    for (name, peek_until) in [("small", 0), ("title", 3000)] {
        let h = Interaction {
            peek_until,
            ..Default::default()
        };
        let (p, tree) = render(&ui, 1280, &Settings::default(), &data, Time::SAMPLE, &h, 0)?;
        assert!((p.music.x * 2 + p.music.w).abs_diff(1280) <= 1);
        assert_eq!(p.music.w > 80, peek_until != 0);
        for scale in [100, 150, 200] {
            let pixels = ui.offscreen(&tree, scale)?;
            glass_ui::diagnostics::png(
                &dir.join(format!("{name}-{scale}.png")),
                1280 * scale / 100,
                p.height * scale / 100,
                pixels,
            )?;
        }
    }
    Ok(())
}

#[test]
fn paused_equalizer_is_flat() -> Result<()> {
    for playing in [true, false] {
        let b = rect(0, 0, 24, 22);
        let mut scene = Scene::new(b);
        let look = ([0xffffffff; 3], 0xffffffff);
        eq_bars(&mut scene, 1, 0, 22, look, playing, false, false)?;
        assert_eq!(scene.children.len(), 5);
        for (_, y, n) in scene.children {
            // Each bar with its 1 DIP edge: a dot at rest.
            assert_eq!(n.size().1 > 4, playing);
            assert_eq!(y + n.size().1, 19);
        }
    }
    Ok(())
}

#[test]
fn activity_styles_and_hit_bounds() -> Result<()> {
    let ui = Ui::new()?;
    let d = Data::fixture(false);
    for style in ["glow", "tinted"] {
        let s = config::settings([("live_style".into(), style.into())].into());
        for name in [
            "timer",
            "stopwatch",
            "battery",
            "charging",
            "focus",
            "calendar",
            "call",
            "download",
            "copy",
            "earbuds",
            "bluetooth",
            "vpn",
            "hotspot",
            "copied",
            "shelf",
            "port",
            "job",
        ] {
            let h = Interaction {
                activities: activities::Deck::preview(name, 0),
                ..Default::default()
            };
            for width in [720, 1440] {
                let (p, node) = render(&ui, width, &s, &d, Time::SAMPLE, &h, 0)?;
                let item = p.alternate().expect("nonmusic");
                assert_eq!(
                    p.at(p.music.x + p.music.w / 2, p.music.y + 4),
                    Some(Route::Song)
                );
                assert!(p.music.end() + 8 <= p.right.x && p.left.end() + 8 <= p.music.x);
                let host = ui.host(glass_ui::Kind::Bar, &node, 150, false)?;
                host.layer(Route::Song.key())?;
                let r = rect(0, 0, 26, 26);
                activity_draw::bubble(&ui, r, item, &s.live, 130)?;
                if width == 720 {
                    let dir = std::path::Path::new("../../target/island-pictures");
                    std::fs::create_dir_all(dir)?;
                    glass_ui::diagnostics::png(
                        &dir.join(format!("{name}-{style}.png")),
                        width * 2,
                        p.height * 2,
                        ui.offscreen(&node, 200)?,
                    )?;
                }
            }
        }
    }
    Ok(())
}

#[test]
fn toast_uses_only_free_space() -> Result<()> {
    let ui = Ui::new()?;
    let s = Settings::default();
    for song in [false, true] {
        let d = Data::fixture(song);
        let h = Interaction {
            activities: activities::Deck::preview("toast", 0),
            peek_until: 3000,
            ..Default::default()
        };
        for width in [512, 720, 1200] {
            let (p, tree) = render(&ui, width, &s, &d, Time::SAMPLE, &h, 1499)?;
            if let Some((notice, _)) = p.toast {
                assert!(notice.x >= p.left.end() + 8 && notice.end() + 8 <= p.right.x);
                if song {
                    assert!(p.music.end() + 8 <= notice.x);
                }
                let host = ui.host(glass_ui::Kind::Bar, &tree, 200, false)?;
                host.layer(139)?;
            } else {
                assert!(width < 720);
            }
            let (p, _) = render(&ui, width, &s, &d, Time::SAMPLE, &h, 1500)?;
            assert!(p.toast.is_none());
        }
    }
    Ok(())
}

#[test]
fn expanded_song_has_even_tint_beside_cover_at_200_percent() -> Result<()> {
    let ui = Ui::new()?;
    let mut d = Data::fixture(true);
    d.accent = Some(0xfffe8c32);
    let s = config::settings(Default::default());
    for kind in [Panel::Song, Panel::Player] {
        let node = panel_content(&ui, kind, &s, &d, &Player::default(), None)?;
        let pixels = ui.offscreen(&node, 200)?;
        let sample = |x: usize| {
            let i = (120 * node.size().0 as usize * 2 + x * 2) * 4;
            &pixels[i..i + 4]
        };
        assert_eq!(sample(22), sample(318));
    }
    Ok(())
}
#[test]
fn album_text_survives_cover_and_wallpaper_extremes() {
    for light in [true, false] {
        for accent in [0, 0xffffff, 0xff0000, 0x00ff00, 0x0000ff] {
            let (fill, ink, dim) = album_plate(accent, light, true);
            for bg in [0, 0xffffff] {
                let surface = config::luminance(mix(bg, fill, 74)) + 0.05;
                for fg in [ink, dim] {
                    let text = config::luminance(fg) + 0.05;
                    assert!(surface.max(text) / surface.min(text) >= 4.5);
                }
            }
        }
    }
}

#[test]
fn glow_profile_pixels() -> Result<()> {
    let ui = Ui::new()?;
    let d = Data::fixture(false);
    let h = Interaction {
        activities: activities::Deck::preview("timer", 0),
        ..Default::default()
    };
    for glow in [0, 14, 28] {
        let s = config::settings(
            [
                ("live_style".into(), "glow".into()),
                ("live_glow".into(), glow.to_string()),
            ]
            .into(),
        );
        let (p, n) = render(&ui, 720, &s, &d, Time::SAMPLE, &h, 0)?;
        for scale in [100, 150, 200] {
            let pixels = ui.offscreen(&n, scale)?;
            let y = p.height * scale / 200;
            let edge = p.music.x * scale / 100;
            let alpha = |x: u32| pixels[((y * 720 * scale / 100 + x) * 4 + 3) as usize];
            let far = edge - 8 * scale / 100;
            let peak = (far..edge - 1).map(alpha).max().unwrap_or_default();
            assert!(alpha(far) < 26 && peak <= 127, "peak {peak} at {scale}");
            assert_eq!(peak > 0, glow > 0);
        }
    }
    Ok(())
}

#[test]
fn charging_bolt_all_styles() -> Result<()> {
    let ui = Ui::new()?;
    let mut sheet = vec![0u8; 880 * 224 * 4];
    for (row, style) in [
        BatteryStyle::Segments,
        BatteryStyle::Outline,
        BatteryStyle::Solid,
        BatteryStyle::Slim,
    ]
    .into_iter()
    .enumerate()
    {
        for (column, (ac, charging, charge, percent, inside)) in [
            (true, false, Charge::None, BatteryText::Icon, false),
            (true, true, Charge::Pulse, BatteryText::Both, false),
            (true, true, Charge::Shimmer, BatteryText::Both, true),
            (false, false, Charge::None, BatteryText::Low, false),
            (true, false, Charge::None, BatteryText::Both, true),
        ]
        .into_iter()
        .enumerate()
        {
            let s = Settings {
                battery_style: style,
                charge,
                percent,
                inside,
                looks: if column == 4 { LIGHT } else { BARE },
                privacy: false,
                tray: false,
                ..Default::default()
            };
            let d = Data {
                ac,
                charging,
                on_battery: !ac,
                battery: Some(if column == 4 { 100 } else { 80 }),
                ..Data::fixture(false)
            };
            let (p, tree) = render(&ui, 1440, &s, &d, Time::SAMPLE, &Interaction::default(), 0)?;
            let r = p.rect(Route::Battery).ok_or("battery hidden")?;
            let pixels = ui.offscreen(&tree, 200)?;
            let mut lit = 0;
            for (y, line) in pixels
                .as_chunks::<{ 2880 * 4 }>()
                .0
                .iter()
                .enumerate()
                .take(56)
            {
                let start = 2 * r.x as usize;
                for (x, pix) in line.as_chunks::<4>().0[start..start + 2 * r.w as usize]
                    .iter()
                    .enumerate()
                {
                    if (8..24).contains(&x) && pix[1].saturating_sub(pix[2]) > 60 {
                        lit += 1;
                    }
                    let i = ((row * 56 + y) * 880 + column * 176 + x) * 4;
                    for ch in 0..3 {
                        sheet[i + ch] = pix[ch].saturating_add(
                            ((255 - pix[3] as u16) * if column == 4 { 240 } else { 32 } / 255)
                                as u8,
                        );
                    }
                    sheet[i + 3] = 255;
                }
            }
            if ac {
                assert!(lit > 65, "missing bolt: {style:?}, column {column}");
            } else {
                assert_eq!(bolt_slot(&d), 0);
            }
        }
    }
    let dir = std::path::Path::new("../../target/island-pictures");
    std::fs::create_dir_all(dir)?;
    glass_ui::diagnostics::png(&dir.join("battery-matrix-200.png"), 880, 224, sheet)?;
    Ok(())
}

#[test]
fn status_family_at_owner_scales() -> Result<()> {
    let ui = Ui::new()?;
    let s = Settings {
        looks: BARE,
        privacy: false,
        tray: false,
        ..Default::default()
    };
    let dir = std::path::Path::new("../../target/island-pictures");
    std::fs::create_dir_all(dir)?;
    for level in [20, 21, 40, 41, 80] {
        let d = Data {
            battery: Some(level),
            charging: true,
            overflow: false,
            ..Data::fixture(false)
        };
        let (p, n) = render(&ui, 1280, &s, &d, Time::SAMPLE, &Interaction::default(), 0)?;
        for scale in [100, 150, 200] {
            let px = |v: u32| ((v * scale + 50) / 100) as usize;
            let width = px(1280);
            let pixels = ui.offscreen(&n, scale)?;
            let mut heights = Vec::new();
            for &(route, r) in &p.icons {
                let mut rows = Vec::new();
                for (y, row) in pixels.chunks_exact(width * 4).enumerate() {
                    if row[px(r.x) * 4..px(r.end()) * 4]
                        .as_chunks::<4>()
                        .0
                        .iter()
                        .any(|c| c[3] >= 64)
                    {
                        rows.push(y)
                    }
                }
                let height =
                    (rows.last().ok_or("missing ink")? - rows[0] + 1) as f32 * 100. / scale as f32;
                heights.push(height);
                assert!((11.5..=14.).contains(&height), "height {height}");
                if route == Route::Battery {
                    let i = (px(r.y + r.h / 2) * width + px(r.x + bolt_slot(&d) + 28)) * 4;
                    let c = &pixels[i..i + 4];
                    assert_eq!(c[1] > c[2], level > 40);
                }
            }
            if level == 80 {
                println!("scale={scale} heights={heights:?}");
                let x = px(p.right.x);
                let mut crop: Vec<u8> = pixels
                    .chunks_exact(width * 4)
                    .flat_map(|row| row[x * 4..].iter().copied())
                    .collect();
                for p in crop.as_chunks_mut::<4>().0 {
                    let a = 255 - p[3] as u16;
                    for (c, b) in p.iter_mut().zip([46u16, 31, 24]) {
                        *c = c.saturating_add((b * a / 255) as u8)
                    }
                    p[3] = 255;
                }
                glass_ui::diagnostics::png(
                    &dir.join(format!("status-{scale}.png")),
                    (width - x) as u32,
                    px(p.height) as u32,
                    crop,
                )?;
            }
        }
    }
    Ok(())
}

#[test]
fn widescreen_cover_preserves_the_center_square() -> Result<()> {
    let ui = Ui::new()?;
    let solid = Image {
        width: 128,
        height: 128,
        pixels: [0, 127, 255, 255].repeat(128 * 128).into(),
    };
    let row = [
        [0; 4].repeat(64),
        [0, 127, 255, 255].repeat(128),
        [0; 4].repeat(64),
    ]
    .concat();
    let wide = Image {
        width: 256,
        height: 128,
        pixels: row.repeat(128).into(),
    };
    for size in [16, 18, 64] {
        let draw = |img: &Image| -> Result<_> {
            Ok(ui.offscreen(&image(Some(img), size, true, false)?, 200)?)
        };
        assert!(draw(&wide)? == draw(&solid)?);
    }
    Ok(())
}

#[test]
#[ignore = "offscreen, writes synthetic song pictures"]
fn song_pictures() -> Result<()> {
    let dir = std::path::PathBuf::from(std::env::var("GLASS_PICTURES")?);
    std::fs::create_dir_all(&dir)?;
    let ui = Ui::new()?;
    let d = Data::fixture(true);
    let s = config::settings(
        [
            ("bar_style".into(), "islands".into()),
            ("bar_look".into(), "mock".into()),
            ("island_song_colour".into(), "album".into()),
            ("island_song_details".into(), "simple".into()),
            ("island_song_icon".into(), "cover".into()),
        ]
        .into(),
    );
    let save = |name: &str, node: Node| -> Result<()> {
        let (w, h) = node.size();
        let tree = Node::leaf(w, h, Paint::Empty)?
            .with_children(vec![(0, 0, wallpaper(w, h)?), (0, 0, node)])?;
        glass_ui::diagnostics::png(
            &dir.join(format!("song-{name}.png")),
            w * 2,
            h * 2,
            ui.offscreen(&tree, 200)?,
        )?;
        Ok(())
    };
    let mut h = Interaction {
        peek_until: 3000,
        ..Default::default()
    };
    for (name, now) in [("expanded", 0), ("mini", 4000)] {
        save(name, render(&ui, 1440, &s, &d, Time::SAMPLE, &h, now)?.1)?;
    }
    h.player.action(863);
    save("request", panel(&ui, Panel::Song, &s, &d, &h.player)?)?;
    Ok(())
}

#[test]
fn presenting_leaves_only_the_bars_on_the_song_pill() -> Result<()> {
    let ui = Ui::new()?;
    let s = config::settings([("bar_detail".into(), "1".into())].into());
    let mut d = Data::fixture(true);
    let mut h = Interaction {
        hover: Some(Route::Song),
        pinned: true,
        ..Default::default()
    };
    let (open, _) = render(&ui, 1280, &s, &d, Time::SAMPLE, &h, 5000)?;
    d.presenting = true;
    h.present(true);
    let (shut, n) = render(&ui, 1280, &s, &d, Time::SAMPLE, &h, 5000)?;
    let host = ui.host(glass_ui::Kind::Bar, &n, 150, false)?;
    for key in [610, 611, 612, 613, 614, 617, 619] {
        assert!(host.layer(key).is_err(), "{key}");
    }
    host.layer(EQ)?;
    // No empty room as wide as the hidden title.
    assert!(shut.music.w + 40 < open.music.w && shut.music.w > 0);
    // Nor the cover where the song waits in a side bubble.
    for presenting in [false, true] {
        d.presenting = presenting;
        d.artwork = Some(Image {
            width: 1,
            height: 1,
            pixels: vec![255; 4].into(),
        });
        let side = Interaction {
            activities: activities::Deck::fixture(
                &[activities::Kind::Timer, activities::Kind::Music],
                0,
            ),
            ..Default::default()
        };
        let (p, n) = render(&ui, 1280, &s, &d, Time::SAMPLE, &side, 5000)?;
        let at = (p.items.iter().skip(1))
            .position(|i| i.kind == activities::Kind::Music)
            .expect("the song's bubble");
        let host = ui.host(glass_ui::Kind::Bar, &n, 150, false)?;
        assert_eq!(host.layer(1700 + at).is_err(), presenting);
    }
    // A click meanwhile opens nothing, then or once the mode ends.
    h.pinned = true;
    assert!(!h.song_card(5000));
    h.present(true);
    h.present(false);
    h.hover = None;
    assert!(!h.song_card(6000));
    Ok(())
}
#[test]
fn music_options_change_rendered_pill() -> Result<()> {
    let ui = Ui::new()?;
    let mut d = Data::fixture(true);
    let mut previous = None;
    for (mode, tint, detail) in [
        ("cover", "album", "simple"),
        ("note", "album", "simple"),
        ("eq", "album", "simple"),
        ("cover", "charcoal", "full"),
    ] {
        let s = config::settings(
            [
                ("island_song_icon".into(), mode.into()),
                ("island_song_colour".into(), tint.into()),
                ("island_song_details".into(), detail.into()),
            ]
            .into(),
        );
        for now in [0, 4000] {
            let h = Interaction {
                peek_until: 3000,
                ..Default::default()
            };
            let (_, n) = render(&ui, 1280, &s, &d, Time::SAMPLE, &h, now)?;
            let host = ui.host(glass_ui::Kind::Bar, &n, 150, false)?;
            assert_eq!(host.layer(610).is_ok(), mode != "eq");
            for i in 0..5 {
                host.layer(EQ + i)?;
            }
            assert_eq!(host.layer(615).is_ok(), detail == "full");
            if now == 0 {
                let pixels = ui.offscreen(&n, 150)?;
                assert!(previous.as_ref() != Some(&pixels));
                previous = Some(pixels);
            }
        }
    }
    d.fixture = false;
    let fallback = panel(
        &ui,
        Panel::Player,
        &Settings::default(),
        &d,
        &Player::default(),
    )?;
    let host = ui.host(glass_ui::Kind::Bar, &fallback, 200, false)?;
    assert!(host.layer(854).is_ok() && host.layer(865).is_err());
    let (_, n) = render(
        &ui,
        1280,
        &Settings::default(),
        &d,
        Time::SAMPLE,
        &Interaction::default(),
        0,
    )?;
    ui.offscreen(&n, 200)?;
    Ok(())
}

#[test]
fn pinned_night_tint_and_playback_reversal() -> Result<()> {
    let ui = Ui::new()?;
    let d = Data::fixture(true);
    let s = Settings::default();
    let mut player = Player::default();
    let mut frames = Vec::new();
    for i in 0..3 {
        let tree = panel(&ui, Panel::Player, &s, &d, &player)?;
        let pixels = ui.offscreen(&tree, 200)?;
        if i == 0 {
            let mut night = pixels.clone();
            for p in night.as_chunks_mut::<4>().0 {
                let a = 255 - p[3] as u16;
                for (c, b) in p.iter_mut().zip([57u16, 23, 20]) {
                    *c = c.saturating_add((b * a / 255) as u8)
                }
                p[3] = 255;
            }
            let sample = &night[4 * (680 * 192 + 340)..][..4];
            assert!(sample[2] > sample[1] + 24 && sample[0] > sample[1]);
            let dir = std::path::Path::new("../../target/island-pictures");
            std::fs::create_dir_all(dir)?;
            glass_ui::diagnostics::png(&dir.join("pinned-night-200.png"), 680, 632, night)?;
        }
        let meter = pixels
            .as_chunks::<2720>()
            .0
            .iter()
            .skip(66)
            .take(32)
            .flat_map(|row| row[584 * 4..620 * 4].iter().copied())
            .collect::<Vec<_>>();
        frames.push(meter);
        player.action(862);
    }
    assert!(frames[0] != frames[1] && frames[0] == frames[2]);
    Ok(())
}

#[test]
fn friday_states_fit_and_animate() -> Result<()> {
    let ui = Ui::new()?;
    let dir = std::path::Path::new("../../target/friday-pictures");
    std::fs::create_dir_all(dir)?;
    let firsts: Vec<(String, String)> = vec![];
    let seconds: Vec<(String, String)> = [
        ("friday_listen", "bars"),
        ("friday_think", "orbit"),
        ("friday_speak_look", "bars"),
        ("friday_ask", "card"),
        ("friday_down", "dot"),
    ]
    .map(|(k, v)| (k.into(), v.into()))
    .into();
    for (look, values, song) in [
        ("first", firsts.clone(), false),
        ("second", seconds, false),
        ("split", vec![("friday_look".into(), "split".into())], true),
        (
            "split-card",
            vec![
                ("friday_look".into(), "split".into()),
                ("friday_ask".into(), "card".into()),
            ],
            true,
        ),
    ] {
        let s = config::settings(values.into_iter().collect());
        let d = Data::fixture(song);
        for name in [
            "friday",
            "friday_think",
            "friday_speak",
            "friday_answer",
            "friday_ask",
            "friday_down",
            "friday_hint",
        ] {
            let h = Interaction {
                activities: activities::Deck::preview(name, 0),
                ..Default::default()
            };
            for width in [720, 1440] {
                let (p, node) = render(&ui, width, &s, &d, Time::SAMPLE, &h, 0)?;
                let (base, item, bubble) = friday_at(&p).expect("FRIDAY shown");
                // An icon-only side cannot show a hint or the two inline
                // decisions. Music moves to that side until the prompt ends.
                let inline = name == "friday_ask" && look != "split-card" && look != "second";
                let side = song && name != "friday_hint" && !inline;
                assert_eq!(bubble, side, "{look} {name} {width}");
                if song {
                    use activities::Kind::{Friday, Music};
                    assert_eq!(p.bubbles.len(), 1, "{look} {name} {width}");
                    let expected = if side {
                        [Music, Friday]
                    } else {
                        [Friday, Music]
                    };
                    assert_eq!(
                        [p.items[0].kind, p.items[1].kind],
                        expected,
                        "{look} {name} {width}"
                    );
                }
                if name == "friday_ask" {
                    assert_eq!(friday_panel(&p, &h, &s.live.friday).is_some(), !inline);
                }
                if !bubble {
                    assert!(p.music.w <= 340, "{look} {name} {}", p.music.w);
                    assert!(p.music.end() + 8 <= p.right.x && p.left.end() + 8 <= p.music.x);
                    // Room for the ring, padding, parts and the words.
                    let parts = item
                        .friday
                        .map_or(0, |ph| crate::friday::extra(ph, &s.live.friday));
                    assert!(p.music.w >= 39 + parts, "{look} {name}");
                }
                let mut host = ui.host(glass_ui::Kind::Bar, &node, 150, false)?;
                if inline {
                    host.layer(base + 15)?;
                    host.layer(base + 18)?;
                }
                animations::Effects::default().apply(&mut host, None, &p, &s, &d, &h)?;
                // The hint's text is the longest: it is checked at both widths.
                if width == 720 || name == "friday_hint" {
                    glass_ui::diagnostics::png(
                        &dir.join(format!("{name}-{look}-{width}.png")),
                        width * 2,
                        p.height * 2,
                        ui.offscreen(&node, 200)?,
                    )?;
                }
            }
        }
    }
    Ok(())
}

/// A pill too narrow for Send and Keep local asks in her card instead.
#[test]
fn a_narrow_pill_asks_in_her_card() -> Result<()> {
    let ui = Ui::new()?;
    let s = Settings::default();
    let h = Interaction {
        activities: activities::Deck::preview("friday_ask", 0),
        ..Default::default()
    };
    let d = Data::fixture(false);
    let (mut p, _) = render(&ui, 1440, &s, &d, Time::SAMPLE, &h, 0)?;
    for (w, card) in [(120, true), (155, false)] {
        p.music.w = w;
        let panel = friday_panel(&p, &h, &s.live.friday).map(|v| v.0);
        let want = card.then_some(Panel::Friday(Route::Song, true));
        assert!(panel == want, "{w}");
    }
    Ok(())
}

#[test]
fn friday_loops_hand_over_cleanly() -> Result<()> {
    let ui = Ui::new()?;
    let s = Settings::default();
    let d = Data::fixture(false);
    // FRIDAY's phases, then other activities on the same layer ids, at a
    // normal and a narrow width (narrow islands draw no bars or wash).
    for width in [1440, 420] {
        let mut fx = animations::Effects::default();
        let mut old: Option<Placement> = None;
        for name in [
            "friday",
            "friday_think",
            "friday_speak",
            "friday_think",
            "charging",
            "friday",
            "battery",
            "timer",
        ] {
            let h = Interaction {
                activities: activities::Deck::preview(name, 0),
                ..Default::default()
            };
            let (p, node) = render(&ui, width, &s, &d, Time::SAMPLE, &h, 0)?;
            let mut host = ui.host(glass_ui::Kind::Bar, &node, 150, false)?;
            fx.apply(&mut host, old.as_ref(), &p, &s, &d, &h)?;
            old = Some(p);
        }
    }
    Ok(())
}

#[test]
fn friday_cards_fit_the_screen() -> Result<()> {
    use crate::preview::friday_xy;
    use glass_sys::preview::Display;
    let ui = Ui::new()?;
    let dir = std::path::Path::new("../../target/friday-pictures");
    std::fs::create_dir_all(dir)?;
    let d = Data::fixture(false);
    for (name, values) in [
        ("answer-grow", vec![]),
        ("answer-below", vec![("friday_answer", "below")]),
        ("ask-card", vec![("friday_ask", "card")]),
        ("answer-grow-light", vec![("bar_light", "1")]),
    ] {
        let s = config::settings(
            values
                .iter()
                .map(|(k, v)| (k.to_string(), v.to_string()))
                .collect(),
        );
        let ask = name.starts_with("ask");
        let mut h = Interaction {
            activities: activities::Deck::preview(
                if ask { "friday_ask" } else { "friday_answer" },
                0,
            ),
            ..Default::default()
        };
        if !ask {
            h.activities.friday_tap();
        }
        for width in [720, 1440] {
            let (p, bar) = render(&ui, width, &s, &d, Time::SAMPLE, &h, 0)?;
            let (kind, anchor) = friday_panel(&p, &h, &s.live.friday).ok_or("FRIDAY's card")?;
            let f = h.activities.friday_now().ok_or("FRIDAY")?;
            let (card, hits) = friday_card(&ui, &s, f, ask)?;
            let (cw, ch) = card.size();
            // Every hit area sits inside the plate, clear of its rounded corners.
            for (_, [x, y, w, h]) in &hits {
                assert!(
                    *x >= 18 && x + w <= cw - 18 && *y >= 18 && y + h <= ch - 18,
                    "{name}"
                );
            }
            let grow = kind == Panel::Friday(Route::Song, false) && name.contains("grow");
            let display = Display {
                width,
                percent: 100,
                pixels: width as i32,
                maximized: false,
            };
            // A 10 px band above the bar holds the shadow of a card grown from the island.
            let (xy, _) = friday_xy(display, 10, anchor, p.height, cw, grow);
            let (x, y) = (u32::try_from(xy[0])?, u32::try_from(xy[1])?);
            assert!(x + cw <= width, "{name} {width}: card off screen");
            assert!(
                x + 10 <= anchor.x && anchor.end() <= x + cw - 10,
                "{name} {width}: not over the island"
            );
            let height = y + ch;
            let screen = Node::leaf(width, height, Paint::Empty)?.with_children(vec![
                (0, 0, wallpaper(width, height)?),
                (0, 10, bar),
                (x, y, card),
            ])?;
            glass_ui::diagnostics::png(
                &dir.join(format!("card-{name}-{width}.png")),
                width * 2,
                height * 2,
                ui.offscreen(&screen, 200)?,
            )?;
        }
    }
    Ok(())
}
/// Off-screen pictures of every live island activity (P10 W2c), light and dark, 100 %.
/// `GLASS_PICTURES=<dir> cargo test -p bar live_activity_pictures -- --ignored`.
#[test]
#[ignore = "writes pictures"]
fn live_activity_pictures() -> Result<()> {
    use glass_sys::live::{Call, Copying, Download, Earbuds, Snapshot};
    let dir = std::path::PathBuf::from(std::env::var("GLASS_PICTURES")?);
    std::fs::create_dir_all(&dir)?;
    let ui = Ui::new()?;
    let since = std::time::Instant::now() - std::time::Duration::from_secs(754);
    let dl = |name: &str, done, total, finished| Download {
        key: name.into(),
        name: name.into(),
        source: "Browser",
        done,
        total,
        speed: if finished { 0. } else { 3_400_000. },
        finished,
    };
    let call = |muted| Snapshot {
        call: Some(Call {
            app: "Teams".into(),
            since,
            muted,
        }),
        ..Default::default()
    };
    let buds = |level| Earbuds {
        name: "WH-1000XM5".into(),
        level: Some(level),
    };
    let cases: Vec<(&str, Snapshot)> = vec![
        ("call", call(false)),
        ("call-muted", call(true)),
        (
            "copy",
            Snapshot {
                copy: Some(Copying {
                    jobs: 2,
                    percent: Some(45),
                }),
                ..Default::default()
            },
        ),
        (
            "download",
            Snapshot {
                downloads: vec![dl("ubuntu-24.04.iso", 1_200_000_000, 0, false)],
                ..Default::default()
            },
        ),
        (
            "download-two",
            Snapshot {
                downloads: vec![
                    dl("a.zip", 40_000_000, 100_000_000, false),
                    dl("b.zip", 20_000_000, 100_000_000, false),
                ],
                ..Default::default()
            },
        ),
        (
            "download-done",
            Snapshot {
                downloads: vec![dl("report.pdf", 2_000_000, 2_000_000, true)],
                ..Default::default()
            },
        ),
        (
            "vpn",
            Snapshot {
                vpn: Some("NordLynx".into()),
                ..Default::default()
            },
        ),
        (
            "hotspot",
            Snapshot {
                hotspot: Some(2),
                ..Default::default()
            },
        ),
        (
            "earbuds",
            Snapshot {
                earbuds: Some(buds(78)),
                ..Default::default()
            },
        ),
        (
            "earbuds-low",
            Snapshot {
                earbuds: Some(buds(15)),
                ..Default::default()
            },
        ),
    ];
    let now = 100_000;
    let mut shots: Vec<(String, activities::Deck)> = cases
        .into_iter()
        .map(|(name, snap)| {
            let mut deck = activities::Deck::default();
            // (as the worker reports it: first nothing, then this; "connected" bumps once)
            deck.live(snap, now);
            (name.to_string(), deck)
        })
        .collect();
    let mut connected = activities::Deck::default();
    connected.live(
        Snapshot {
            earbuds: Some(buds(82)),
            connected: 1,
            ..Default::default()
        },
        now,
    );
    // The "connected" moment outranks nothing else here; show it alone.
    shots.push(("bluetooth-connected".into(), connected));
    let mut meeting = activities::Deck::default();
    meeting.meetings(vec![(now + 240_000, "Design review".into(), None)]);
    shots.push(("meeting".into(), meeting));
    let mut n = 0;
    for (name, deck) in shots {
        for (look, looks) in [("dark", 0), ("light", LIGHT)] {
            let s = Settings {
                looks,
                ..Settings::default()
            };
            let h = Interaction {
                activities: deck.clone(),
                ..Default::default()
            };
            let (_, tree) = render(&ui, 1440, &s, &Data::fixture(false), Time::SAMPLE, &h, now)?;
            let (w, ht) = tree.size();
            let root = Node::leaf(w, ht, Paint::Empty)?
                .with_children(vec![(0, 0, wallpaper(w, ht)?), (0, 0, tree)])?;
            glass_ui::diagnostics::png(
                &dir.join(format!("island-{name}-{look}-100.png")),
                w,
                ht,
                ui.offscreen(&root, 100)?,
            )?;
            n += 1;
        }
    }
    assert_eq!(n, 24);
    Ok(())
}
/// P10 M1: timer, stopwatch, Undo, Copied, recording, game and the inline tray, light and dark,
/// 100 %. `GLASS_PICTURES=<dir> cargo test -p bar m1_pictures -- --ignored`.
#[test]
#[ignore = "writes pictures"]
fn m1_pictures() -> Result<()> {
    use glass_sys::live::{Confirm, Request, Snapshot};
    let dir = std::path::PathBuf::from(std::env::var("GLASS_PICTURES")?);
    std::fs::create_dir_all(&dir)?;
    let ui = Ui::new()?;
    let now = 200_000;
    let deck = |f: &dyn Fn(&mut activities::Deck)| {
        let mut d = activities::Deck::default();
        f(&mut d);
        d
    };
    let shots: Vec<(&str, activities::Deck)> = vec![
        (
            "timer",
            deck(&|d| d.request(Request::Timer(600), now - 74_000)),
        ),
        ("timer-ending", deck(&|d| d.request(Request::Timer(9), now))),
        (
            "timer-done",
            deck(&|d| d.request(Request::Timer(5), now - 6000)),
        ),
        (
            "stopwatch",
            deck(&|d| d.request(Request::Stopwatch, now - 83_000)),
        ),
        (
            "undo-trash",
            deck(&|d| {
                d.request(
                    Request::Confirm(Confirm {
                        paste: None,
                        what: "trash".into(),
                        count: 3,
                        undo: vec![r"C:\x".into()],
                        since: 1,
                    }),
                    now,
                )
            }),
        ),
        (
            "copied",
            deck(&|d| {
                d.live(
                    Snapshot {
                        copied: Some((1, "\u{201c}Meeting notes for Mon\u{2026}\u{201d}".into())),
                        ..Default::default()
                    },
                    now,
                )
            }),
        ),
        (
            "recording",
            deck(&|d| {
                d.live(
                    Snapshot {
                        recording: Some(
                            std::time::Instant::now() - std::time::Duration::from_secs(83),
                        ),
                        ..Default::default()
                    },
                    now,
                )
            }),
        ),
        (
            "game",
            deck(&|d| d.game_ended("Elden Ring".into(), 130 * 60_000, now)),
        ),
    ];
    let mut n = 0;
    let save = |name: String, tree: Node| -> Result<()> {
        let (w, ht) = tree.size();
        let root = Node::leaf(w, ht, Paint::Empty)?
            .with_children(vec![(0, 0, wallpaper(w, ht)?), (0, 0, tree)])?;
        glass_ui::diagnostics::png(&dir.join(name), w, ht, ui.offscreen(&root, 100)?)?;
        Ok(())
    };
    for (look, looks) in [("dark", 0), ("light", LIGHT)] {
        let s = Settings {
            looks,
            ..Settings::default()
        };
        for (name, deck) in &shots {
            let h = Interaction {
                activities: deck.clone(),
                ..Default::default()
            };
            let (_, tree) = render(&ui, 1440, &s, &Data::fixture(false), Time::SAMPLE, &h, now)?;
            save(format!("island-{name}-{look}-100.png"), tree)?;
            n += 1;
        }
        // Tray icons inline ("Always"): three synthetic icons.
        let square = |argb: u32| {
            let px: Vec<u8> = (0..16 * 16).flat_map(|_| argb.to_le_bytes()).collect();
            Some(glass_sys::pilot_data::Image {
                width: 16,
                height: 16,
                pixels: px.into(),
            })
        };
        let mut d = Data::fixture(false);
        d.tray = [0xff2d8cff, 0xff30d158, 0xffff9f0a]
            .into_iter()
            .enumerate()
            .map(|(i, c)| glass_sys::controls::tray::Icon {
                key: i.to_string(),
                tip: "App".into(),
                exe: String::new(),
                image: square(c),
                inverted: None,
            })
            .collect();
        let mut s = Settings {
            looks,
            tray: true,
            ..Settings::default()
        };
        s.options.insert("bar_tray".into(), "always".into());
        let (p, tree) = render(
            &ui,
            1440,
            &s,
            &d,
            Time::SAMPLE,
            &Interaction::default(),
            now,
        )?;
        assert_eq!(p.tray.len(), 3);
        save(format!("bar-tray-inline-{look}-100.png"), tree)?;
        n += 1;
    }
    assert_eq!(n, 18);
    Ok(())
}
/// The shelf: its pill opens the card under the island; every hit sits inside the plate,
/// a row's drag area never covers its x. With `GLASS_PICTURES=<dir>` (and `--ignored`
/// `m4_shelf_pictures`) it also writes the pill and the card, light and dark.
#[cfg(test)]
fn shelf_shots(dir: Option<&std::path::Path>) -> Result<usize> {
    let ui = Ui::new()?;
    let mut deck = activities::Deck::default();
    let files = [
        r"C:\Users\Public\Documents\Quarterly report final.pdf",
        r"C:\Users\Public\Pictures",
        r"C:\Users\Public\Documents\a-very-long-file-name-that-has-to-end-in-an-ellipsis-here.zip",
    ];
    deck.shelve(files.iter().map(Into::into).collect(), 0);
    let h = Interaction {
        activities: deck,
        shelf: true,
        ..Default::default()
    };
    let mut n = 0;
    for (look, looks) in [("dark", 0), ("light", LIGHT)] {
        let s = Settings {
            looks,
            ..Settings::default()
        };
        let (p, bar) = render(&ui, 1440, &s, &Data::fixture(false), Time::SAMPLE, &h, 0)?;
        assert_eq!(p.alternate().map(|i| i.label.as_str()), Some("3 files"));
        assert!(shelf_panel(&p, true).is_some() && shelf_panel(&p, false).is_none());
        let (card, hits) = shelf_card(&ui, &s, &h.activities.shelf_rows(0), None, &h.tools)?;
        let (cw, ch) = card.size();
        assert_eq!(hits.len(), 1 + 2 * files.len());
        for (_, [x, y, w, h]) in &hits {
            assert!(*x >= 18 && x + w <= cw - 18 && *y >= 18 && y + h <= ch - 18);
        }
        for (i, pair) in hits[1..].chunks(2).enumerate() {
            let ([xx, ..], [rx, _, rw, _]) = (pair[0].1, pair[1].1);
            let i = SHELF_STEP * i;
            assert!(pair[0].0 == SHELF_X + i && pair[1].0 == SHELF_ROW + i && rx + rw < xx);
        }
        if let Some(dir) = dir {
            for (name, tree) in [("island-shelf", bar), ("shelf-card", card)] {
                let (w, ht) = tree.size();
                let root = Node::leaf(w, ht, Paint::Empty)?
                    .with_children(vec![(0, 0, wallpaper(w, ht)?), (0, 0, tree)])?;
                let path = dir.join(format!("{name}-{look}-100.png"));
                glass_ui::diagnostics::png(&path, w, ht, ui.offscreen(&root, 100)?)?;
                n += 1;
            }
        }
    }
    Ok(n)
}
#[test]
fn shelf_pill_opens_a_card_that_fits() -> Result<()> {
    shelf_shots(None).map(|_| ())
}
#[test]
#[ignore = "writes pictures"]
fn m4_shelf_pictures() -> Result<()> {
    let dir = std::path::PathBuf::from(std::env::var("GLASS_PICTURES")?);
    std::fs::create_dir_all(&dir)?;
    assert_eq!(shelf_shots(Some(&dir))?, 4);
    Ok(())
}

/// "Status bubbles" in every bar look, light and dark, one or separate status: equal gaps
/// between bubbles, equal heights, and no icon's ink within 8 DIP of its bubble's edge.
#[test]
fn status_bubbles_spacing() -> Result<()> {
    let ui = Ui::new()?;
    let dir = std::env::var_os("LIVE_F_PICTURES").map(std::path::PathBuf::from);
    let mut d = Data::fixture(true);
    d.overflow = true;
    for status in ["one", "separate"] {
        for look in ["bubbles"] {
            for tray in ["never", "always"] {
                let v: std::collections::BTreeMap<String, String> = [
                    ("bar_island_look".into(), look.into()),
                    ("bar_status".into(), status.into()),
                    ("bar_tray".into(), tray.into()),
                ]
                .into();
                let s = config::settings(v);
                let (p, tree) =
                    render(&ui, 1440, &s, &d, Time::SAMPLE, &Interaction::default(), 0)?;
                let name = format!("bubbles-{status}-{look}-{tray}");
                // Each bubble on the right, in order: icons of their own, the shared status one, the clock.
                let shared = !p.icons.iter().any(|(r, _)| *r == Route::Center);
                let mut bubbles: Vec<Rect> = p
                    .icons
                    .iter()
                    .filter(|(r, _)| !(shared && r.status()))
                    .map(|&(r, b)| {
                        // The chevron sits in the tray's bubble (its own, narrower ends).
                        let pad = if r == Route::Tray {
                            crate::TRAY_PAD
                        } else {
                            BUBBLE_PAD
                        };
                        rect(b.x - pad, b.y, b.w + 2 * pad, b.h)
                    })
                    .collect();
                if shared {
                    bubbles.push(p.status);
                }
                let clock = p.clock.first().expect("clock").2;
                bubbles.push(rect(clock.x - 10, p.status.y, 0, p.status.h));
                bubbles.sort_by_key(|b| b.x);
                for pair in bubbles.windows(2) {
                    assert_eq!(pair[1].x - pair[0].end(), BUBBLE_GAP, "{name}: gap");
                    assert_eq!(
                        (pair[0].y, pair[0].h),
                        (pair[1].y, pair[1].h),
                        "{name}: height"
                    );
                }
                // Ink: every icon cell keeps at least 3 DIP to its own ink (4 to 5 as drawn).
                for &(route, b) in &p.icons {
                    let bubble = bubbles
                        .iter()
                        .find(|o| o.x <= b.x && b.end() <= o.end())
                        .unwrap_or_else(|| panic!("{name}: {route:?} outside every bubble"));
                    // (The chevron's glyph is ~10 DIP wide in its 24 DIP cell: 7 DIP each side.)
                    let inset = if route == Route::Tray { 7 } else { 3 };
                    let (ink_l, ink_r) = (b.x + inset, b.end() - inset);
                    assert!(
                        ink_l - bubble.x >= 8 && bubble.end() - ink_r >= 8,
                        "{name}: {route:?} {b:?} in {bubble:?}"
                    );
                }
                if let Some(dir) = &dir {
                    std::fs::create_dir_all(dir)?;
                    let from = p
                        .icons
                        .first()
                        .map_or(p.status.x, |c| c.1.x)
                        .saturating_sub(40);
                    let (w, h) = tree.size();
                    let bg = wallpaper(w, h)?;
                    let root = Node::leaf(w, h, Paint::Empty)?
                        .with_children(vec![(0, 0, bg), (0, 0, tree)])?;
                    let pixels = ui.offscreen(&root, 200)?;
                    let row = (w * 2 * 4) as usize;
                    let cut: Vec<u8> = pixels
                        .chunks(row)
                        .flat_map(|r| r[from as usize * 8..].to_vec())
                        .collect();
                    glass_ui::diagnostics::png(
                        &dir.join(format!("{name}.png")),
                        (w - from) * 2,
                        h * 2,
                        cut,
                    )?;
                }
            }
        }
    }
    Ok(())
}
/// A flat grey bar background (dark or light desktop) for pixel measurements.
#[cfg(test)]
fn flat(w: u32, h: u32, grey: u8) -> Result<Node> {
    let bgra: Vec<u8> = (0..w * h).flat_map(|_| [grey, grey, grey, 255]).collect();
    Ok(Node::leaf(
        w,
        h,
        Paint::Image {
            width: w,
            height: h,
            bgra: bgra.into(),
        },
    )?)
}
/// Runs of `true` in `cols`, as (start, end) exclusive, merging holes shorter than `merge`.
#[cfg(test)]
fn runs(cols: &[bool], merge: usize) -> Vec<(usize, usize)> {
    let mut out: Vec<(usize, usize)> = vec![];
    for x in (0..cols.len()).filter(|&x| cols[x]) {
        match out.last_mut() {
            Some(last) if x < last.1 + merge => last.1 = x + 1,
            _ => out.push((x, x + 1)),
        }
    }
    out
}
/// Every look, dark and light desktop, every tray mode, one or separate status, 100 and 200 %:
/// measured on RENDERED pixels of the status row (not layout cells). Pills/bubbles keep 8 DIP
/// apart, icon ink keeps 6 DIP from its pill's edge and from the next icon's ink.
/// `STYLE_PICTURES=<dir>` also writes the picture sheet (looks x idle/music, dark/light).
#[test]
fn every_look_keeps_clear() -> Result<()> {
    let ui = Ui::new()?;
    let dir = std::env::var_os("STYLE_PICTURES").map(std::path::PathBuf::from);
    let mut worst = [u32::MAX; 3];
    let mut bad: Vec<String> = vec![];
    for look in ["default", "light", "outlined", "bubbles", "album", "bare"] {
        for grey in [40u8, 215] {
            for music in [false, true] {
                for tray in ["never", "hover", "always"] {
                    for status in ["one", "separate"] {
                        let mut d = Data::fixture(music);
                        d.overflow = true;
                        let v: std::collections::BTreeMap<String, String> = [
                            ("bar_island_look".into(), look.into()),
                            ("bar_status".into(), status.into()),
                            ("bar_tray".into(), tray.into()),
                        ]
                        .into();
                        let s = config::settings(v);
                        let (p, tree) =
                            render(&ui, 1440, &s, &d, Time::SAMPLE, &Interaction::default(), 0)?;
                        let (w, h) = tree.size();
                        let root = Node::leaf(w, h, Paint::Empty)?
                            .with_children(vec![(0, 0, flat(w, h, grey)?), (0, 0, tree)])?;
                        for scale in [100u32, 200] {
                            let name = format!("{look}-{grey}-{music}-{tray}-{status}-{scale}");
                            let px = ui.offscreen(&root, scale)?;
                            let (pw, ph) = ((w * scale + 50) / 100, (h * scale + 50) / 100);
                            let dip = |n: u32| (n * scale / 100) as usize;
                            let mid = (p.status.y + p.status.h / 2) as usize * scale as usize / 100;
                            let at = |x: usize, y: usize| {
                                let i = (y * pw as usize + x) * 4;
                                [px[i], px[i + 1], px[i + 2]].map(i32::from)
                            };
                            let band: Vec<usize> = (mid.saturating_sub(dip(4))
                                ..=(mid + dip(4)).min(ph as usize - 1))
                                .collect();
                            let touched = |x: usize, y: usize, thr: i32| {
                                at(x, y).iter().any(|c| (c - i32::from(grey)).abs() > thr)
                            };
                            // The right group only (status icons and clock).
                            let from = dip(p.right.x.saturating_sub(12));
                            let cols: Vec<bool> = (0..pw as usize)
                                .map(|x| x >= from && band.iter().any(|&y| touched(x, y, 3)))
                                .collect();
                            let bare = look == "bare";
                            // No background: the whole right side is one run of bare icons.
                            let pills = if bare {
                                vec![(from, pw as usize)]
                            } else {
                                runs(&cols, 1)
                            };
                            for pair in pills.windows(2) {
                                let gap = (pair[1].0 - pair[0].1) as u32 * 100 / scale;
                                worst[0] = worst[0].min(gap);
                                if gap < if bare { 6 } else { 8 } {
                                    bad.push(format!("{name}: pills {pair:?} gap {gap}"))
                                }
                            }
                            // Ink: differs from its pill's own median colour, outside the 3 DIP rim
                            // (outline strokes and anti-aliasing are not icons).
                            let mut ink = vec![false; pw as usize];
                            for &(a, b) in &pills {
                                let mut row: Vec<i32> =
                                    (a..b).map(|x| at(x, mid).iter().sum()).collect();
                                row.sort();
                                let reference = row[row.len() / 2];
                                #[allow(clippy::needless_range_loop)]
                                // `at(x, y)` reads pixels by column too
                                for x in a + dip(3)..b.saturating_sub(dip(3)) {
                                    ink[x] = band.iter().any(|&y| {
                                        if bare {
                                            touched(x, y, 40)
                                        } else {
                                            (at(x, y).iter().sum::<i32>() - reference).abs() > 180
                                        }
                                    });
                                }
                                if !bare {
                                    let (Some(first), Some(last)) =
                                        ((a..b).find(|&x| ink[x]), (a..b).rev().find(|&x| ink[x]))
                                    else {
                                        continue;
                                    };
                                    let edge = ((first - a).min(b - 1 - last)) as u32 * 100 / scale;
                                    worst[1] = worst[1].min(edge);
                                    if edge < 6 {
                                        bad.push(format!(
                                            "{name}: ink {edge} DIP from pill edge {a}..{b}"
                                        ))
                                    }
                                }
                            }
                            // Icons and the clock, left to right: each one's ink against the next one's.
                            let mut cells: Vec<(u32, u32)> =
                                p.icons.iter().map(|(_, r)| (r.x, r.end())).collect();
                            cells.extend(p.clock.first().map(|c| (c.2.x, c.2.end())));
                            cells.sort();
                            let extent = |lo: usize, hi: usize| {
                                let hit = |x: &usize| ink.get(*x).copied().unwrap_or(false);
                                Some(((lo..hi).find(hit)?, (lo..hi).rev().find(hit)?))
                            };
                            let mut ends: Vec<(usize, usize)> = vec![];
                            for (i, &(x0, x1)) in cells.iter().enumerate() {
                                let lo = cells
                                    .get(i.wrapping_sub(1))
                                    .map_or(dip(x0) - dip(6), |c| (dip(c.1) + dip(x0)) / 2);
                                let hi = cells
                                    .get(i + 1)
                                    .map_or(dip(x1) + dip(6), |c| (dip(x1) + dip(c.0)) / 2);
                                ends.extend(extent(lo, hi));
                            }
                            for g in ends.windows(2) {
                                let gap = (g[1].0 - g[0].1 - 1) as u32 * 100 / scale;
                                worst[2] = worst[2].min(gap);
                                if gap < 6 {
                                    bad.push(format!("{name}: icons {g:?} are {gap} DIP apart"))
                                }
                            }
                            if let (Some(dir), 200, "always" | "hover", "separate") =
                                (&dir, scale, tray, status)
                            {
                                std::fs::create_dir_all(dir)?;
                                let cut = |from: usize, to: usize| -> Vec<u8> {
                                    (0..ph as usize)
                                        .flat_map(|y| {
                                            px[(y * pw as usize + from) * 4
                                                ..(y * pw as usize + to) * 4]
                                                .to_vec()
                                        })
                                        .collect()
                                };
                                let side = 1100.min(pw as usize / 2);
                                let tag = format!(
                                    "{look}-{tray}-{}-{}",
                                    if grey < 100 { "dark" } else { "light" },
                                    if music { "music" } else { "idle" }
                                );
                                glass_ui::diagnostics::png(
                                    &dir.join(format!("{tag}-right.png")),
                                    side as u32,
                                    ph,
                                    cut(pw as usize - side, pw as usize),
                                )?;
                                glass_ui::diagnostics::png(
                                    &dir.join(format!("{tag}-left.png")),
                                    side as u32,
                                    ph,
                                    cut(0, side),
                                )?;
                            }
                        }
                    }
                }
            }
        }
    }
    eprintln!(
        "worst: pill gap {} DIP, ink to edge {} DIP, ink to ink {} DIP",
        worst[0], worst[1], worst[2]
    );
    bad.sort();
    assert!(
        bad.is_empty(),
        "{} failures:\n{}",
        bad.len(),
        bad.join("\n")
    );
    Ok(())
}
/// The clock pill over fullscreen video, on a wallpaper, at 100 and 200 %:
/// `PILL_PICTURES=<dir> cargo test -p bar --lib -- --ignored clock_pill_pictures`.
#[test]
#[ignore = "writes pictures"]
fn clock_pill_pictures() -> Result<()> {
    let Some(dir) = std::env::var_os("PILL_PICTURES").map(std::path::PathBuf::from) else {
        return Ok(());
    };
    std::fs::create_dir_all(&dir)?;
    let ui = Ui::new()?;
    for (name, ampm) in [("24h", false), ("ampm", true)] {
        let mut s = Settings::default();
        s.clock.h24 = !ampm;
        s.clock.ampm = ampm;
        let pill = clock_pill(&ui, &s, Time::SAMPLE)?;
        let (w, h) = (pill.size().0 + 40, 40);
        let root = Node::leaf(w, h, Paint::Empty)?
            .with_children(vec![(0, 0, wallpaper(w, h)?), (20, 8, pill)])?;
        for scale in [100, 200] {
            glass_ui::diagnostics::png(
                &dir.join(format!("clock-pill-{name}-{scale}.png")),
                (w * scale + 50) / 100,
                (h * scale + 50) / 100,
                ui.offscreen(&root, scale)?,
            )?;
        }
    }
    Ok(())
}
/// The owner's live bar (Pilot settings of 2026-12-20, 2880 px at 200 % = 1440 DIP) with ten
/// tray icons, the tray closed and revealed by hover: every bubble and the chevron stay ≥ 8 DIP
/// apart, the revealed icons sit inside a bubble and the clock ends ≥ 8 DIP inside the screen.
/// `OWNER_BAR_PICTURES=<dir>` writes the frames.
#[test]
fn owner_bar_fits_with_the_tray_open_or_closed() -> Result<()> {
    let ui = Ui::new()?;
    let owner = "bar_app_icon=mono bar_battery_pct_at=beside bar_battery_text=low bar_cc=0 bar_charge_anim=pulse bar_clock=full bar_colour=glass bar_icon_wifi=fan bar_island_look=mock bar_left=name bar_light_follow=0 bar_logo=1 bar_maximised=melt bar_month=off bar_search=1 bar_size=regular bar_sound=1 bar_spacing=flush bar_style=auto bar_tray=hover glass_colour=default islands=1";
    let s = config::settings(
        owner
            .split_whitespace()
            .filter_map(|kv| kv.split_once('='))
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect(),
    );
    let square = |argb: u32| {
        let px: Vec<u8> = (0..16 * 16).flat_map(|_| argb.to_le_bytes()).collect();
        Some(glass_sys::pilot_data::Image {
            width: 16,
            height: 16,
            pixels: px.into(),
        })
    };
    let mut d = Data::fixture(false);
    d.app = "Claude".into();
    d.mic = true;
    d.tray = (0..10u32)
        .map(|i| glass_sys::controls::tray::Icon {
            key: i.to_string(),
            tip: "App".into(),
            exe: format!(r"C:\Apps\app{i}.exe"),
            image: square(0xff2d8cff ^ (i * 0x00251307)),
            inverted: None,
        })
        .collect();
    d.overflow = true;
    let dir = std::env::var_os("OWNER_BAR_PICTURES").map(std::path::PathBuf::from);
    let mut failures = vec![];
    for (name, open) in [("closed", false), ("open", true)] {
        let now = 5_000;
        let h = Interaction {
            tray_until: if open { now + 1000 } else { 0 },
            ..Default::default()
        };
        let (p, tree) = render(&ui, 1440, &s, &d, Time::SAMPLE, &h, now)?;
        if let Some(dir) = &dir {
            std::fs::create_dir_all(dir)?;
            let (w, ht) = tree.size();
            let bg = wallpaper(w, ht)?;
            let root =
                Node::leaf(w, ht, Paint::Empty)?.with_children(vec![(0, 0, bg), (0, 0, tree)])?;
            glass_ui::diagnostics::png(
                &dir.join(format!("owner-bar-{name}-200.png")),
                w * 2,
                ht * 2,
                ui.offscreen(&root, 200)?,
            )?;
        }
        let end = p.clock.iter().map(|c| c.2.end()).max().unwrap_or(0);
        if end + 8 > p.width {
            failures.push(format!("{name}: clock ends at {end} of {}", p.width));
        }
        if open && p.tray.is_empty() {
            failures.push(format!("{name}: no tray icons revealed"));
        }
        let chevron = p.icons.iter().find(|(r, _)| *r == Route::Tray).map(|c| c.1);
        if !open && chevron.is_some() {
            failures.push(format!("{name}: the chevron shows before a hover (V1)"));
        }
        if let Some(end) = chevron
            .or(p.tray.last().copied())
            .map(|r| r.end() + crate::TRAY_PAD)
            && p.status.x < end + 8
        {
            failures.push(format!(
                "{name}: tray bubble ends {end}, status starts {}",
                p.status.x
            ));
        }
        if let (Some(t), Some(c)) = (p.tray.first(), chevron)
            && (t.x < crate::TRAY_PAD || c.x < t.x)
        {
            failures.push(format!("{name}: icons not inside their bubble"));
        }
        eprintln!(
            "{name}: tray {:?} icons {:?} status {:?} right {:?} clock end {end}",
            p.tray.iter().map(|r| (r.x, r.w)).collect::<Vec<_>>(),
            p.icons
                .iter()
                .map(|(r, b)| (*r, b.x, b.w))
                .collect::<Vec<_>>(),
            (p.status.x, p.status.w),
            (p.right.x, p.right.w)
        );
    }
    assert!(failures.is_empty(), "{failures:#?}");
    Ok(())
}
/// The bar's fill is steady (owner, 2026-12-20): opening a bar menu or switching to another
/// app leaves the plates' colour as it was (only a hovered item washes).
#[test]
fn bar_fill_holds_across_clicks_and_apps() -> Result<()> {
    let ui = Ui::new()?;
    let s = config::settings(
        [
            ("bar_colour", "glass"),
            ("bar_maximised", "melt"),
            ("bar_style", "auto"),
            ("bar_left", "name"),
        ]
        .into_iter()
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .collect(),
    );
    let sample = |d: &Data, h: &Interaction| -> Result<[u32; 2]> {
        let (p, tree) = render(&ui, 1440, &s, d, Time::SAMPLE, h, 0)?;
        let (w, ht) = tree.size();
        let px = ui.offscreen(&tree, 100)?;
        let at = |x: u32| {
            let i = ((ht / 2 * w + x) * 4) as usize;
            u32::from_le_bytes([px[i], px[i + 1], px[i + 2], px[i + 3]])
        };
        // Inside each plate, clear of its ink: the left plate's last 3 DIP, the clock's last 3.
        Ok([at(p.left.end() - 3), at(p.right.end() - 3)])
    };
    let mut d = Data::fixture(false);
    let base = sample(&d, &Interaction::default())?;
    for card in [Route::Clock, Route::Wifi, Route::Logo] {
        let h = Interaction {
            card: Some(card),
            ..Default::default()
        };
        assert_eq!(sample(&d, &h)?, base, "{card:?} open");
    }
    d.app = "Microsoft Teams".into();
    d.logo = None;
    assert_eq!(sample(&d, &Interaction::default())?, base, "another app");
    Ok(())
}

#[test]
fn oled_keeps_the_island_and_hit_regions_still_at_200_percent() -> Result<()> {
    let ui = Ui::new()?;
    let d = Data::default();
    let h = Interaction::default();
    for style in [Style::Full, Style::Automatic] {
        let mut s = Settings {
            style,
            animations: true,
            reduce: false,
            ..Settings::default()
        };
        s.options.insert("oled_protection".into(), "1".into());
        let (before, tree) = render(&ui, 1440, &s, &d, Time::SAMPLE, &h, 0)?;
        let pixels = ui.offscreen(&tree, 200)?;
        assert_eq!(&pixels[..4], &[0, 0, 0, 255]);
        for minute in [10, 20, 30, 40] {
            let now = minute * 60_000;
            let (after, _) = render(&ui, 1440, &s, &d, Time::SAMPLE, &h, now)?;
            assert_eq!(before.music, after.music);
            assert!(before.regions().eq(after.regions()));
            assert_eq!(orbit(now, false), 0);
        }
    }
    assert_eq!(
        [0, 600_000, 1_200_000, 1_800_000].map(|t| orbit(t, true)),
        [0, 1, 0, -1]
    );
    Ok(())
}
/// "Battery colour" off: a new band swaps in at once.
fn band_fade(s: &Settings, d: &Data) -> f32 {
    let row = crate::animations::resolve(s, d, glass_ui::Preset::Default, "battery_color");
    if row.instant { 0. } else { 250. }
}
#[test]
fn battery_colour_row_stops_the_band_crossfade() {
    let mut s = Settings::default();
    let d = Data::fixture(true);
    assert_eq!(band_fade(&s, &d), 250.);
    s.options.insert("anim_battery_color".into(), "0".into());
    assert_eq!(band_fade(&s, &d), 0.);
}

#[cfg(test)]
mod card_tests {
    use super::*;
    pub(super) fn find(n: &Node, key: usize) -> Option<&Node> {
        (n.key() == Some(key))
            .then_some(n)
            .or_else(|| n.children().iter().find_map(|c| find(c, key)))
    }
    /// Where a keyed node sits in the tree.
    fn at(n: &Node, key: usize) -> Option<(u32, u32)> {
        if n.key() == Some(key) {
            return Some((0, 0));
        }
        n.children().iter().find_map(|c| {
            let (x, y) = at(c, key)?;
            Some((x + c.origin().0, y + c.origin().1))
        })
    }
    fn colour(n: &Node, key: usize) -> u32 {
        match find(n, key).map(Node::paint) {
            Some(Paint::Rect { argb, .. }) => *argb,
            _ => 0,
        }
    }
    /// Thirds of red, green and blue (BGRA).
    fn cover(colours: [[u8; 3]; 3]) -> Image {
        let pixels: Vec<u8> = (0..48 * 48)
            .flat_map(|i| {
                let [r, g, b] = colours[i % 48 / 16];
                [b, g, r, 255]
            })
            .collect();
        Image {
            width: 48,
            height: 48,
            pixels: pixels.into(),
        }
    }
    fn contrast(a: u32, b: u32) -> f64 {
        let (a, b) = (config::luminance(a) + 0.05, config::luminance(b) + 0.05);
        a.max(b) / a.min(b)
    }
    #[test]
    fn a_paused_cover_shrinks_and_dims_on_the_pill_and_the_card() -> Result<()> {
        let ui = Ui::new_proof()?;
        let s = Settings::default();
        let mut d = Data::fixture(true);
        d.artwork = Some(cover([[128, 32, 32], [32, 128, 32], [32, 32, 128]]));
        let sizes = |d: &Data| -> Result<_> {
            let h = Interaction::default();
            let (_, pill) = render(&ui, 1280, &s, d, Time::SAMPLE, &h, 0)?;
            let card = panel(&ui, Panel::Song, &s, d, &h.player)?;
            let size = |n: &Node, key| find(n, key).map(|n| n.size().0);
            Ok((
                [size(&pill, 610), size(&pill, 614)],
                [size(&card, 855), size(&card, 846)],
            ))
        };
        let (pill, card) = sizes(&d)?;
        assert_eq!((pill, card), ([Some(18), None], [Some(64), None]));
        d.playing = false;
        let (pill, card) = sizes(&d)?;
        assert_eq!((pill, card), ([Some(15), Some(15)], [Some(58), Some(58)]));
        Ok(())
    }
    #[test]
    fn a_new_song_and_colour_leave_one_old_layer_each() -> Result<()> {
        let ui = Ui::new_proof()?;
        let s = Settings::default();
        let mut old = Data::fixture(true);
        old.accent = Some(0xff802020);
        let mut new = old.clone();
        (new.title, new.accent) = ("Another".into(), Some(0xff203080));
        let slide = Slide::between(&old, &new, false, 100, 7).expect("new words");
        assert_eq!(
            (&slide.title, slide.forward, slide.seq),
            (&old.title, false, 7)
        );
        let pour = Pour::between(&old, &new, 100, 8).expect("new colour");
        assert_eq!((pour.accent, pour.seq), (0xff802020, 8));
        assert!(Slide::between(&old, &old, true, 0, 1).is_none());
        assert!(Pour::between(&old, &old, 0, 1).is_none());
        // Another player, or the first song: nothing to leave from.
        let mut other = new.clone();
        other.media_id = "Other".into();
        assert!(Slide::between(&old, &other, true, 0, 1).is_none());
        assert!(Slide::between(&Data::default(), &new, true, 0, 1).is_none());
        let mut h = Interaction::default();
        (h.player.slide, h.player.pour) = (Some(slide), Some(pour));
        // The words show while the island peeks at the new song.
        h.peek_until = 10_000;
        let (_, n) = render(&ui, 1280, &s, &new, Time::SAMPLE, &h, 100)?;
        assert!([611, 616, 617].iter().all(|&k| find(&n, k).is_some()));
        let card = panel(&ui, Panel::Song, &s, &new, &h.player)?;
        assert!(find(&card, 1190).is_some());
        // The real layers take every one-off moment (a hidden host; nothing is shown).
        let was = Data {
            battery: Some(50),
            ..old.clone()
        };
        let plugged = Data {
            ac: !was.ac,
            ..was.clone()
        };
        h.activities.update(&was, &plugged, 100);
        let (_, lit) = render(&ui, 1280, &s, &new, Time::SAMPLE, &h, 100)?;
        assert!(find(&lit, 618).is_some(), "the rim");
        let motion = glass_ui::Motion {
            preset: glass_ui::Preset::Default,
            live: true,
            fade: false,
            instant: false,
            speed: 1.,
        };
        for tree in [lit, card] {
            let host = ui.host(glass_ui::Kind::Bar, &tree, 100, false)?;
            crate::animations::slide(&host, true, true, motion)?;
            crate::animations::pour(&host, motion)?;
            crate::animations::rim(&host, motion)?;
        }
        let (_, n) = render(&ui, 1280, &s, &new, Time::SAMPLE, &h, 2000)?;
        assert!(
            [616, 617].iter().all(|&k| find(&n, k).is_none()),
            "gone after"
        );
        Ok(())
    }
    #[test]
    fn pill_bars_take_only_colours_the_cover_has() -> Result<()> {
        const WHITE: [u8; 3] = [230; 3];
        const BLACK: [u8; 3] = [12; 3];
        const RED: [u8; 3] = [128, 32, 32];
        const BLUE: [u8; 3] = [32, 32, 128];
        let ui = Ui::new_proof()?;
        let s = Settings::default();
        let mut seen = Vec::new();
        // The accent as Windows' cover gives it (None: a player that sends none), the cover,
        // and how many different hues it has.
        for (accent, art, hues) in [
            (Some(0xff802020), [RED, [32, 128, 32], BLUE], 3),
            (
                Some(0xff303060),
                [[48, 48, 96], [96, 90, 40], [70, 40, 80]],
                3,
            ),
            (Some(0xff802020), [RED, RED, BLUE], 2),
            (None, [RED, WHITE, BLUE], 2),
            // Orange and blue: a mix of them is a green or a pink neither has.
            (Some(0xffe08020), [[224, 128, 32], BLUE, BLACK], 2),
            (Some(0xff202080), [BLUE, BLACK, BLACK], 1),
            (None, [[90, 60, 40], [180, 120, 80], WHITE], 1),
            (Some(0xff808080), [[128; 3], WHITE, BLACK], 0),
            (None, [BLACK, BLACK, WHITE], 0),
        ] {
            let hue = |c: u32| {
                let (h, s, _) = hsl(c);
                (s >= 0.12).then_some(h)
            };
            let own: Vec<f32> = art
                .iter()
                .filter_map(|&[r, g, b]| hue(u32::from_be_bytes([255, r, g, b])))
                .collect();
            let mut d = Data::fixture(true);
            (d.artwork, d.accent) = (Some(cover(art)), accent);
            let (_, n) = render(&ui, 1280, &s, &d, Time::SAMPLE, &Interaction::default(), 0)?;
            // Every bar and every colour that travels over it.
            let shown: Vec<u32> = (0..5)
                .flat_map(|i| [EQ_CORE + i, EQ_FLOW + i, EQ_FLOW + 10 + i])
                .map(|key| colour(&n, key))
                .collect();
            let mut found: Vec<f32> = Vec::new();
            for &bar in &shown {
                assert_eq!(bar >> 24, 0xff, "a see-through bar is a mix");
                match hue(bar) {
                    None => assert_eq!(hues, 0, "{art:?}: grey {bar:08x}"),
                    Some(h) => {
                        let near = |v: &&f32| apart(**v, h) <= 4.;
                        assert!(own.iter().any(|v| near(&v)), "{art:?}: invented {bar:08x}");
                        if !found.iter().any(|v| near(&v)) {
                            found.push(h);
                        }
                        let [_, r, g, b] = bar.to_be_bytes();
                        assert!(r.max(g).max(b) - r.min(g).min(b) >= 60, "dull {bar:08x}");
                    }
                }
                for window in [0xff000000, 0xffffffff] {
                    let under = glass_ui::over(colour(&n, EQ), window);
                    assert!(contrast(bar, under) >= 2.9, "{bar:08x}");
                }
            }
            assert_eq!(found.len(), hues, "{art:?}");
            // One colour or none still flows: in shades.
            assert!(shown.iter().any(|&c| c != shown[0]), "{art:?}");
            let bars = [0, 2, 4].map(|i| colour(&n, EQ_CORE + i));
            seen.push(bars);
            d.playing = false;
            let (_, n) = render(&ui, 1280, &s, &d, Time::SAMPLE, &Interaction::default(), 0)?;
            assert!(find(&n, EQ_FLOW).is_none());
        }
        assert_ne!(seen[0], seen[1]);
        Ok(())
    }
    #[test]
    fn a_blended_edge_or_a_speck_is_no_colour_of_the_cover() {
        let art = |at: &dyn Fn(usize, usize) -> [u8; 3]| {
            let pixels: Vec<u8> = (0..48 * 48)
                .flat_map(|i| {
                    let [r, g, b] = at(i % 48, i / 48);
                    [b, g, r, 255]
                })
                .collect();
            Image {
                width: 48,
                height: 48,
                pixels: pixels.into(),
            }
        };
        // Red runs into blue over three purple columns.
        let edge = art(&|x, _| match x {
            0..=22 => [160, 30, 30],
            23..=25 => [95, 30, 95],
            _ => [30, 30, 160],
        });
        let hues = palette(Some(&edge), 0xffa01e1e).map(|c| hsl(c).0);
        assert!(apart(hues[0], 0.) < 4. && apart(hues[1], 240.) < 4. && hues[2] == hues[0]);
        let speck = art(&|x, y| {
            if x < 5 && y < 5 {
                [200, 30, 30]
            } else {
                [90; 3]
            }
        });
        assert!(
            palette(Some(&speck), 0xffc81e1e)
                .iter()
                .all(|&c| hsl(c).1 == 0.)
        );
        // Twelve hues in equal parts: none holds a tenth, and it is no grey cover.
        let rainbow = art(&|x, _| {
            let wheel = [
                [200, 40, 40],
                [200, 120, 40],
                [200, 200, 40],
                [120, 200, 40],
                [40, 200, 40],
                [40, 200, 120],
                [40, 200, 200],
                [40, 120, 200],
                [40, 40, 200],
                [120, 40, 200],
                [200, 40, 200],
                [200, 40, 120],
            ];
            wheel[x / 4]
        });
        assert!(
            palette(Some(&rainbow), 0xffc81e1e)
                .iter()
                .all(|&c| hsl(c).1 > 0.5)
        );
    }
    /// Whatever the song is called and whatever the pill leaves out, all it shows lies inside it
    /// and no word runs into the bars, also while an old song's words leave.
    #[test]
    fn everything_on_the_song_pill_lies_inside_it() -> Result<()> {
        fn inside(n: &Node, [w, h]: [u32; 2]) {
            for child in n.children() {
                let ((x, y), (cw, ch)) = (child.origin(), child.size());
                assert!(x + cw <= w && y + ch <= h, "a part reaches out of the pill");
                inside(child, [cw, ch]);
            }
        }
        let ui = Ui::new_proof()?;
        let long = "An endless name that no pill has the room for, ever";
        let names = [
            "",
            "I",
            "Departure Lane",
            long,
            "\u{645}\u{631}\u{62d}\u{628}\u{627} \u{628}\u{643}",
            "\u{591c}\u{306b}\u{99c6}\u{3051}\u{308b}",
        ];
        let mut wordy = 0;
        for (icon, details) in [("cover", "line"), ("note", "full"), ("eq", "full")] {
            for compact in [false, true] {
                let mut s = Settings {
                    compact,
                    ..Settings::default()
                };
                s.options.insert("island_song_icon".into(), icon.into());
                s.options
                    .insert("island_song_details".into(), details.into());
                for width in [420, 640, 700, 760, 840, 1440] {
                    for title in &names[1..] {
                        for artist in names {
                            for playing in [true, false] {
                                let mut d = Data::fixture(true);
                                (d.title, d.artist) = (title.to_string(), artist.into());
                                d.playing = playing;
                                let mut h = Interaction {
                                    peek_until: 10_000,
                                    ..Default::default()
                                };
                                h.player.slide = Some(Slide {
                                    title: long.into(),
                                    artist: long.into(),
                                    album: String::new(),
                                    forward: true,
                                    until: 9_000,
                                    seq: 1,
                                    worded: true,
                                    room: 0,
                                });
                                let (p, n) = render(&ui, width, &s, &d, Time::SAMPLE, &h, 100)?;
                                let Some(pill) = find(&n, Route::Song.key()) else {
                                    continue;
                                };
                                assert_eq!(pill.size().0, p.music.w);
                                inside(pill, [p.music.w, p.music.h]);
                                let span = |k| pill.rect_of(k).map(|[x, _, w, _]| [x, x + w]);
                                let bars = [EQ, EQ + 4].map(|k| span(k).expect("the bars"));
                                for key in [611, 612, 613, 617, 619] {
                                    if let Some([a, b]) = span(key) {
                                        wordy += 1;
                                        assert!(
                                            b <= bars[0][0] || a >= bars[1][1],
                                            "{key} runs into the bars at {width}"
                                        );
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
        assert!(wordy > 1000, "{wordy}");
        Ok(())
    }
    /// The old words leave only when the pill showed them, and the old artist stays beside its
    /// title, not centred in the new pill's free room.
    #[test]
    fn old_song_words_show_only_where_they_were_read() -> Result<()> {
        let ui = Ui::new_proof()?;
        let s = Settings::default();
        let mut d = Data::fixture(true);
        d.title = "A much longer title than the old".into();
        d.artist = "And a much longer artist name".into();
        let mut h = Interaction {
            peek_until: 10_000,
            ..Default::default()
        };
        for worded in [false, true] {
            h.player.slide = Some(Slide {
                title: "Ab".into(),
                artist: "Cd".into(),
                album: String::new(),
                forward: true,
                until: 9_000,
                seq: 1,
                worded,
                room: 0,
            });
            let (_, n) = render(&ui, 1440, &s, &d, Time::SAMPLE, &h, 100)?;
            let pill = find(&n, Route::Song.key()).ok_or("no pill")?;
            assert!(pill.rect_of(611).is_some());
            let [old, artist] = [617, 619].map(|k| pill.rect_of(k));
            assert_eq!([old.is_some(), artist.is_some()], [worded; 2]);
            assert_eq!(pill.rect_of(620).is_some(), worded, "the old dot");
            if let (Some([x, _, w, _]), Some([a, ..])) = (old, artist) {
                assert!(a <= x + w + 15, "{a} is far past {}", x + w);
            }
        }
        Ok(())
    }
    /// The old words stand exactly as they stood, though the new pill is much shorter (B103).
    #[test]
    fn old_song_words_keep_the_layout_of_the_old_pill() -> Result<()> {
        let ui = Ui::new_proof()?;
        let s = Settings::default();
        let song = |title: &str| {
            let mut d = Data::fixture(true);
            (d.title, d.artist) = (title.into(), "Glass Tester".into());
            d
        };
        let (long, short) = (song("A rather long song title here"), song("Hi"));
        let mut h = Interaction {
            peek_until: 10_000,
            ..Default::default()
        };
        let (p, n) = render(&ui, 1440, &s, &long, Time::SAMPLE, &h, 100)?;
        let pill = find(&n, Route::Song.key()).ok_or("no pill")?;
        let at = |n: &Node, k| n.rect_of(k).ok_or("no words");
        let (title, artist) = (at(pill, 611)?, at(pill, 612)?);
        let mut slide = Slide::between(&long, &short, true, 0, 1).ok_or("a new song")?;
        slide.room = p.music.w;
        h.player.slide = Some(slide);
        let (narrow, n) = render(&ui, 1440, &s, &short, Time::SAMPLE, &h, 100)?;
        assert!(narrow.music.w + 40 < p.music.w, "the pill shrinks");
        let pill = find(&n, Route::Song.key()).ok_or("no pill")?;
        let (was, by) = (at(pill, 617)?, at(pill, 619)?);
        assert_eq!(was[2], title[2], "the title kept its width");
        let gap = |a: [u32; 4], b: [u32; 4]| i64::from(b[0]) - i64::from(a[0] + a[2]);
        assert!(
            (gap(was, by) - gap(title, artist)).abs() <= 1,
            "{title:?} {artist:?} {was:?} {by:?}"
        );
        Ok(())
    }
    /// A drop going back shrinks about the point it grew from and takes no shift of its own
    /// (the engine proves the pixels of `leaving_about`).
    #[test]
    fn a_drop_leaves_about_the_point_it_grew_from() {
        let code = include_str!("draw.rs").replace('\r', "");
        let from = &code[code
            .find(concat!("activity_draw::bubble(ui, r, &p.items", "[i + 1]"))
            .expect("the bubbles")..];
        let leaving = &from[..from
            .find(concat!("if let Some(badge)", " = p.badge"))
            .expect("end")];
        assert!(leaving.contains(".leaving_about(") && leaving.contains("[-0.35, 0.5]"));
        assert!(!leaving.contains("offset:"));
    }
    /// A skip says "Requesting" only once the player has been slow about it.
    #[test]
    fn a_quick_skip_leaves_the_cards_source_line_alone() -> Result<()> {
        let ui = Ui::new_proof()?;
        let (s, d) = (Settings::default(), Data::fixture(true));
        let shot = |p: &Player| -> Result<Vec<u8>> {
            Ok(ui.offscreen(&panel(&ui, Panel::Song, &s, &d, p)?, 100)?)
        };
        let mut p = Player::default();
        let plain = shot(&p)?;
        let same = |b: Vec<u8>| plain.iter().zip(b).all(|(a, b)| a.abs_diff(b) <= 1);
        p.notice = "Next track";
        assert!(same(shot(&p)?), "the click alone changes no words");
        p.slow = true;
        assert!(!same(shot(&p)?), "a slow player says so");
        Ok(())
    }
    /// Every frame of a song change on the real layers of a hidden host: the name first, its cover
    /// (and so another colour) while the pill still moves. The rim ends where the pill does, and
    /// no word or bar is ever past it.
    #[test]
    fn a_song_change_never_draws_past_the_pills_end() -> Result<()> {
        let ui = Ui::new_proof()?;
        let s = Settings::default();
        let song = |title: &str, artist: &str, accent: u32| {
            let mut d = Data::fixture(true);
            (d.title, d.artist, d.accent) = (title.into(), artist.into(), Some(accent));
            d.app = "A".into();
            d
        };
        let songs = [
            song("Khoj", "Ali", 0xff802020),
            song("Departure Lane", "Talha Anjum", 0xff203080),
            song("I", "", 0xff208030),
            song(
                "A name far too long for the pill",
                "And a band as long",
                0xff808020,
            ),
        ];
        let h = Interaction {
            peek_until: 1 << 40,
            ..Default::default()
        };
        let tree = |d: &Data| render(&ui, 1100, &s, d, Time::SAMPLE, &h, 100);
        let (mut was, first) = tree(&songs[0])?;
        let mut host = ui.host(glass_ui::Kind::Bar, &first, 200, false)?;
        let mut fx = crate::animations::Effects::default();
        fx.apply(&mut host, None, &was, &s, &songs[0], &h)?;
        let mut shot = glass_ui::diagnostics::Observer::proof(&host)?;
        let mut ends = Vec::new();
        for (old, new) in songs.iter().zip(&songs[1..]) {
            let mut named = new.clone();
            named.accent = old.accent;
            for (d, ms) in [(&named, 90), (new, 700)] {
                let (p, node) = tree(d)?;
                let m = crate::animations::redraw_motion(&s, d, false, p.music != was.music);
                host.animate_tree(node, m)?;
                fx.apply(&mut host, Some(&was), &p, &s, d, &h)?;
                was = p;
                let start = std::time::Instant::now();
                while start.elapsed() < std::time::Duration::from_millis(ms) {
                    glass_ui::Input::pump(&mut [])?;
                    glass_ui::Input::wait(&host, std::time::Duration::from_millis(3))?;
                    shot.inspect_fading(None, |w, _, px| {
                        let px = px.as_chunks::<4>().0;
                        let mid = w as usize / 2;
                        // The last column round the island with a pixel this light in these rows.
                        let last = |rows: std::ops::Range<usize>, light: u8| {
                            (mid - 420..mid + 420).rposition(|x| {
                                let lit = |y: usize| {
                                    px[y * w as usize + x][..3].iter().max() > Some(&light)
                                };
                                rows.clone().any(lit)
                            })
                        };
                        let y = was.music.y as usize * 2;
                        // The rim along the top ends 7 DIP or more before the pill's round end.
                        ends.push((last(y..y + 3, 60), last(y + 14..y + 40, 150)));
                    })?;
                }
            }
        }
        assert!(ends.len() > 20, "{}", ends.len());
        assert!(
            ends.iter()
                .all(|(rim, shown)| shown.is_some() && *shown <= rim.map(|x| x + 14)),
            "shown past the rim: {ends:?}"
        );
        Ok(())
    }
    fn spotify() -> Data {
        let mut d = Data::fixture(true);
        d.media_id = "Spotify.exe".into();
        d
    }
    #[test]
    fn lyric_options_have_a_way_back_and_closed_lines_catch_only_their_own_row() {
        assert!(LYRIC_BUTTONS.iter().any(|b| b.0 == 878));
        let mut d = spotify();
        d.no_shuffle = true;
        let player = Player::default();
        let all = player.listening.hits(296, true);
        assert!(all.iter().all(|h| h.0 != 889), "the heart is gone");
        let mut closed = all.clone();
        card_hits(&mut closed, &d, false);
        assert!(
            closed
                .iter()
                .all(|h| !(870..=874).contains(&h.0) && h.0 != 878)
        );
        // The line that comes next is drawn under the current one, and is as good to click.
        assert!(closed.contains(&(875, LYRIC_LINES)));
        assert!(closed.iter().all(|h| h.0 != 860) && closed.iter().any(|h| h.0 == 864));
        let mut open = all;
        card_hits(&mut open, &d, true);
        assert!(open.iter().any(|h| h.0 == 878) && open.iter().all(|h| h.0 != 875));
    }
    #[test]
    fn a_lyric_timing_fix_can_be_read_and_reset() {
        let mut d = spotify();
        let mut hits = vec![];
        card_hits(&mut hits, &d, true);
        assert!(hits.iter().all(|h| h.0 != 879), "nothing to reset");
        d.lyrics.nudge(250);
        d.lyrics.nudge(250);
        card_hits(&mut hits, &d, true);
        assert!(hits.iter().all(|h| h.0 != 879), "not on a sub-page");
        hits.push((866, [30, 100, 280, 24]));
        hits.push((870, [56, LYRIC_TOOLS - 2, 52, 44]));
        card_hits(&mut hits, &d, true);
        assert!(hits.iter().any(|h| h.0 == 879));
        // Clear of the lyric buttons above and the card's bottom row (y 260) below.
        let bottom = |id| hits.iter().find(|h| h.0 == id).map(|h| h.1[1] + h.1[3]);
        assert!(bottom(879) <= Some(260) && bottom(870) <= Some(TIMING_RESET[1]));
        assert_eq!(timing_label(d.lyrics.adjustment()), "0.50 s sooner · Reset");
        assert_eq!(timing_label(-1250), "1.25 s later · Reset");
        // The left button makes late words come sooner; the saved sign is the widget's too.
        assert_eq!([870, 871, 879].map(lyric_step), [250, -250, 0]);
        d.lyrics.nudge(0);
        assert_eq!(d.lyrics.adjustment(), 0);
    }
    #[test]
    fn hidden_modes_draw_nothing_and_the_playing_icon_has_its_own_layer() -> Result<()> {
        let ui = Ui::new_proof()?;
        let s = Settings::default();
        let mut d = spotify();
        (d.no_shuffle, d.no_repeat) = (true, true);
        let tree = panel(&ui, Panel::Player, &s, &d, &Player::default())?;
        assert!(find(&tree, 860).is_none() && find(&tree, 864).is_none());
        assert!(find(&tree, 889).is_none());
        // Play and pause are different nodes, so the old one fades out.
        assert!(find(&tree, 966).is_some() && find(&tree, 962).is_none());
        d.playing = false;
        let tree = panel(&ui, Panel::Player, &s, &d, &Player::default())?;
        assert!(find(&tree, 962).is_some() && find(&tree, 966).is_none());
        Ok(())
    }
    #[test]
    fn spotify_keeps_devices_and_shows_the_sleep_timer_and_paste_result() -> Result<()> {
        let ui = Ui::new_proof()?;
        let s = Settings::default();
        let d = spotify();
        let shot = |p: &Player| -> Result<Vec<u8>> {
            Ok(ui.offscreen(&panel(&ui, Panel::Player, &s, &d, p)?, 100)?)
        };
        let mut p = Player::default();
        let plain = shot(&p)?;
        p.notice = "Next track";
        // The see-through bar edges can round one step apart between two rasters.
        let same = |b: Vec<u8>| plain.iter().zip(b).all(|(a, b)| a.abs_diff(b) <= 1);
        assert!(same(shot(&p)?), "the Devices line keeps its text");
        p.sleep_minutes = 15;
        let tree = panel(&ui, Panel::Player, &s, &d, &p)?;
        assert!(find(&tree, 868).is_some());
        p.lyric_note = Some(("No usable text", 3000));
        let tree = panel(&ui, Panel::Player, &s, &d, &p)?;
        assert!(find(&tree, 956).is_some());
        Ok(())
    }
    #[test]
    fn a_lyric_line_keeps_its_box_and_only_moves_up() -> Result<()> {
        let ui = Ui::new_proof()?;
        let s = Settings::default();
        let mut d = spotify();
        d.lyrics = Default::default();
        assert!(d.lyrics.add(
            "[00:10]<00:10>A <00:11>much longer opening line here\n[00:20]<00:20>short <00:21>one\n[00:30]end",
            195
        ));
        let tree = |ms: u64, d: &mut Data| {
            d.position_ms = ms;
            panel(&ui, Panel::Player, &s, d, &Player::default())
        };
        let before = tree(12_000, &mut d)?;
        let after = tree(21_500, &mut d)?;
        // Line 1 (box 941) is "next", then "current": same x, 28 DIP higher.
        let (a, b) = (at(&before, 941), at(&after, 941));
        let (a, b) = (a.expect("next line"), b.expect("current line"));
        assert_eq!(a.0, b.0);
        assert_eq!(a.1, b.1 + 28);
        for key in [944, 948, 952] {
            assert_eq!(find(&before, key).expect("label").size().0, LYRIC_W);
        }
        assert_eq!(before.size(), after.size());
        // The current word is in the cover colour, over sung words in white.
        assert!(find(&after, 953).is_some() && find(&after, 949).is_some());
        // The lead: the highlight runs 200 ms ahead of the seek bar.
        d.position_ms = 1000;
        assert_eq!(Player::default().lyric_ms(&d), 1200);
        assert_eq!(Player::default().position_ms(&d), 1000);
        Ok(())
    }
    #[test]
    fn the_play_row_leaves_the_lyrics_room_and_its_clicks_follow_it() -> Result<()> {
        let ui = Ui::new_proof()?;
        let s = Settings::default();
        let mut d = spotify();
        d.lyrics = Default::default();
        // As long as the line of the owner's picture: one page, though not in the old 264.
        let line = "And I hope you left a key for us all";
        let wide = lyric_words(&ui, line, 512, 0)?.size().0;
        assert!((265..=lyrics::PAGE).contains(&wide), "{wide}");
        assert!(d.lyrics.add(&format!("[00:01]{line}\n[00:09]next"), 195));
        assert_eq!(
            lyric_page(&ui, &d, 2000).map(|p| p.0).as_deref(),
            Some(line)
        );
        d.position_ms = 2000;
        let mut p = Player::default();
        let tree = |p: &Player| panel(&ui, Panel::Player, &s, &d, p);
        let closed = tree(&p)?;
        let mut hits = p.listening.hits(296, true);
        for (id, [x, y, w, h]) in hits.iter().filter(|h| (860..=864).contains(&h.0)) {
            assert_eq!(closed.rect_of(*id), Some([*x, *y, *w, *h]), "{id}");
        }
        let foot = |n: &Node, id| n.rect_of(id).map(|r| r[1] + r[3]);
        // Times, play row, the line, the next line, the bottom row: none touches the next.
        assert!(foot(&closed, 858) <= Some(TRANSPORT_Y));
        assert!(foot(&closed, 862) <= Some(LYRIC_TOOLS_Y));
        assert!(foot(&closed, 940) <= closed.rect_of(941).map(|r| r[1]));
        assert!(foot(&closed, 941) <= Some(260) && LYRIC_LINES[1] + LYRIC_LINES[3] <= 260);
        // The options open under the line, which stays on show, with room for "Reset".
        d.lyrics.nudge(250);
        p.lyric_menu = true;
        let open = panel(&ui, Panel::Player, &s, &d, &p)?;
        card_hits(&mut hits, &d, true);
        for id in [870, 871, 872, 873, 874, 878, 879] {
            let [x, y, w, h] = open.rect_of(id).ok_or("button")?;
            let hit = hits.iter().find(|h| h.0 == id).ok_or("hit")?.1;
            assert!(
                hit[0] == x && hit[2] == w && hit[1] <= y && hit[1] + hit[3] >= y + h,
                "{id} {hit:?}"
            );
            assert!(foot(&open, 940) <= Some(y) && y + h <= 260);
        }
        assert!(open.rect_of(875).is_none() && open.rect_of(941).is_none());
        assert_eq!(open.size(), closed.size());
        Ok(())
    }
    #[test]
    fn the_time_gone_by_takes_the_covers_colour() -> Result<()> {
        let ui = Ui::new_proof()?;
        let mut seen = vec![];
        for (looks, ink) in [(0, 0xffffffff), (LIGHT, 0xff000000)] {
            let s = Settings {
                looks,
                ..Default::default()
            };
            for accent in [0xffc04020, 0xff2040c0, 0xff303030] {
                let mut d = Data::fixture(true);
                d.accent = Some(accent);
                let card = panel(&ui, Panel::Song, &s, &d, &Player::default())?;
                let fill = colour(&card, 857);
                assert_eq!(fill, text(&card, 953), "the sung word's colour");
                let rail = colour(&card, 856 + INSIDE);
                assert_eq!(rail & 0xffffff, text(&card, 949) & 0xffffff, "neutral");
                for window in [0xff000000, 0xffffffff] {
                    let under = glass_ui::over(opposite(ink), window);
                    assert!(contrast(fill, under) >= 2.9, "{fill:08x}");
                    let rest = glass_ui::over(rail, under);
                    assert!(contrast(fill, rest) >= 1.75, "{fill:08x} on its track");
                }
                seen.push(fill);
            }
        }
        assert!(seen[0] != seen[1] && seen[3] != seen[4]);
        Ok(())
    }
    #[test]
    fn a_long_line_is_shown_in_still_pages() {
        let mut d = Data::default();
        assert!(d.lyrics.add(
            "[00:00]<00:00>one <00:01>two <00:02>three <00:03>four <00:04>five <00:05>six",
            10
        ));
        let measure = |t: &str| t.split_whitespace().count() as u32 * 80;
        let page = |ms| lyrics::fit(&d, ms, measure).expect("page").0;
        for ms in [100, 1100, 2100] {
            assert_eq!(page(ms), "one two three", "{ms}");
        }
        for ms in [3100, 4100, 5100] {
            assert_eq!(page(ms), "four five six", "{ms}");
        }
        assert_eq!(
            lyrics::fit(&d, 4100, measure).expect("page").1.trim_end(),
            "four five"
        );
    }
    fn text(n: &Node, key: usize) -> u32 {
        match find(n, key).map(Node::paint) {
            Some(Paint::Text { argb, .. }) => *argb,
            _ => 0,
        }
    }
    fn at_glass<T>(g: u8, f: impl FnOnce() -> T) -> T {
        glass_sys::tint::force_liquid(Some(g));
        let out = f();
        glass_sys::tint::force_liquid(None);
        out
    }
    #[test]
    fn the_open_card_takes_more_of_the_cover_colour_as_the_glass_clears() -> Result<()> {
        let ui = Ui::new_proof()?;
        let mut d = Data::fixture(true);
        d.accent = Some(0xffc04020);
        for (light, base) in [(true, 0xfffdfbff), (false, 0xff0b0911)] {
            let s = Settings {
                looks: if light { LIGHT } else { 0 },
                ..Default::default()
            };
            for (g, share) in [(0, 16), (50, 38), (100, 60)] {
                let card = at_glass(g, || panel(&ui, Panel::Song, &s, &d, &Player::default()))?;
                assert_eq!(
                    colour(&card, 849),
                    mix(base, 0xffc04020, share),
                    "{light} {g}"
                );
            }
        }
        Ok(())
    }
    /// Black on the dark card, white on the light one: any cover leaves a fill that, made strong
    /// enough, carries the card's words over the wrong half of a mixed background.
    #[test]
    fn any_covers_colour_can_carry_the_open_cards_words() {
        for light in [true, false] {
            for accent in [0xff000000, 0xffffffff, 0xff301808, 0xffe8d020, 0xff2040c0] {
                let ink = album_plate(accent, light, true).1;
                let wrong = if light { 0xff000000 } else { 0xffffffff };
                for g in [0, 50, 100] {
                    let fill = song_card(accent, light, g) & 0xffffff | 0xd9 << 24;
                    let y = |c| config::luminance(c) + 0.05;
                    let (a, b) = (y(ink), y(glass_ui::over(fill, wrong)));
                    let seen = a.max(b) / a.min(b);
                    assert!(seen >= 4.5, "{accent:x} {light} {g}: {seen:.2}");
                }
            }
        }
    }
    /// Hidden proof: the open card over a half white, half black window. Its glass carries its
    /// words over the half they are wrong for. `BAR_CARD_PICTURES` keeps the pictures.
    #[test]
    fn the_open_card_reads_over_a_half_dark_window() -> Result<()> {
        use glass_sys::tint;
        use std::time::{Duration, Instant};
        let ui = Ui::new_proof()?;
        let pictures = std::env::var_os("BAR_CARD_PICTURES").map(std::path::PathBuf::from);
        if let Some(dir) = &pictures {
            std::fs::create_dir_all(dir)?;
        }
        tint::draw_as(Some(tint::Surface::Menus));
        tint::force_liquid(Some(100));
        tint::force_lens(Some((75, true)));
        let mut d = Data::fixture(true);
        for (name, looks, accent) in [
            ("light-dark-cover", LIGHT, 0xff301808),
            ("dark-yellow-cover", 0, 0xffe8d020),
        ] {
            d.accent = Some(accent);
            let s = Settings {
                looks,
                ..Default::default()
            };
            let card = panel(&ui, Panel::Song, &s, &d, &Player::default())?;
            let ink = text(&card, 851);
            let (w, h) = card.size();
            let half = |x: u32| if x < w { 255 } else { 20 };
            let wall: Vec<u8> = (0..w * h * 4)
                .flat_map(|i| [half(i % (w * 2)), half(i % (w * 2)), half(i % (w * 2)), 255])
                .collect();
            let back = Paint::Image {
                width: w * 2,
                height: h * 2,
                bgra: wall.clone().into(),
            };
            let scene = Node::leaf(w, h, Paint::Empty)?
                .transparent()
                .with_children(vec![(0, 0, Node::leaf(w, h, back)?), (0, 0, card)])?;
            let host = ui.host(glass_ui::Kind::Bar, &scene, 200, false)?;
            host.proof_lens(&wall, [w * 2, h * 2])?;
            let (mut seen, start) = (
                glass_ui::diagnostics::Observer::proof(&host)?,
                Instant::now(),
            );
            let mut plate = None;
            let picture = (pictures.as_ref()).map(|dir| dir.join(format!("{name}.png")));
            while start.elapsed() < Duration::from_secs(5)
                && (plate.is_none() || start.elapsed() < Duration::from_millis(500))
            {
                glass_ui::Input::pump(&mut [])?;
                glass_ui::Input::wait(&host, Duration::from_millis(12))?;
                seen.inspect_fixture(picture.as_deref(), |wide, _, px| {
                    // The glass itself: the middle one of all pixels between the rims.
                    let xs = if looks == LIGHT {
                        w + 40..w * 2 - 90
                    } else {
                        90..w - 40
                    };
                    let mut all: Vec<[u8; 3]> = (h / 4..h * 2 - 100)
                        .flat_map(|y| xs.clone().map(move |x| ((y * wide + x) * 4) as usize))
                        .map(|i| [px[i + 2], px[i + 1], px[i]])
                        .collect();
                    all.sort_by_key(|p| p[1]);
                    plate = Some(all[all.len() / 2]);
                })?;
            }
            let [r, g, b] = plate.ok_or("no frame")?;
            let y = |c| config::luminance(c) + 0.05;
            let (a, b) = (y(ink), y(u32::from_be_bytes([255, r, g, b])));
            let ratio = a.max(b) / a.min(b);
            assert!(ratio >= 4.5, "{name}: {ratio:.2} on {plate:?}");
        }
        tint::force_lens(None);
        tint::force_liquid(None);
        tint::draw_as(None);
        Ok(())
    }
    #[test]
    fn a_song_change_retints_the_card_without_a_remount() -> Result<()> {
        let ui = Ui::new_proof()?;
        let s = Settings::default();
        let mut d = Data::fixture(true);
        d.accent = Some(0xffc04020);
        let mut host = ui.host(
            glass_ui::Kind::Bar,
            &panel(&ui, Panel::Song, &s, &d, &Player::default())?,
            200,
            false,
        )?;
        let parts = |host: &glass_ui::Host| -> Result<Vec<_>> {
            Ok(host.layer(849)?.Children()?.into_iter().collect())
        };
        let before = parts(&host)?;
        d.accent = Some(0xff2040c0);
        let motion = crate::animations::resolve(&s, &d, glass_ui::Preset::Default, "layout");
        host.animate_tree(panel(&ui, Panel::Song, &s, &d, &Player::default())?, motion)?;
        let after = parts(&host)?;
        assert!(
            !before.is_empty() && before[0] == after[0],
            "the plate was mounted again"
        );
        Ok(())
    }
    #[test]
    fn pill_and_pour_follow_the_glass_and_no_shadow_rings_are_left() -> Result<()> {
        let ui = Ui::new_proof()?;
        let s = Settings::default();
        let d = Data::fixture(true);
        let mut h = Interaction::default();
        h.player.pour = Some(Pour {
            accent: 0xff802020,
            until: 9_000,
            seq: 1,
        });
        for (g, alpha) in [
            (0, 0x59),
            (100, u32::from(glass_ui::plate_alpha(100, false))),
        ] {
            let (_, n) = at_glass(g, || render(&ui, 1280, &s, &d, Time::SAMPLE, &h, 100))?;
            assert_eq!(colour(&n, 616) >> 24, alpha, "{g}");
        }
        let card = panel(&ui, Panel::Song, &s, &d, &Player::default())?;
        let (clock, _) = activity_draw::shelf_card(&ui, &s, &[], None, &ShelfTools::default())?;
        for n in [card, clock] {
            assert!(matches!(
                find(&n, glass_ui::SHADOW).map(Node::paint),
                Some(Paint::Shadow { .. })
            ));
            assert!((841..=843).all(|k| find(&n, k).is_none()));
        }
        Ok(())
    }
    #[test]
    fn quiet_words_and_tracks_stay_readable_on_clear_glass() -> Result<()> {
        let ui = Ui::new_proof()?;
        let mut d = Data::fixture(true);
        d.media_id = "Player.exe".into();
        for looks in [0, LIGHT] {
            let s = Settings {
                looks,
                ..Default::default()
            };
            for (g, least) in [(0, 0xd9), (50, 0xd9), (100, 0xd9)] {
                let card = at_glass(g, || panel(&ui, Panel::Song, &s, &d, &Player::default()))?;
                for key in [852, 853, 858, 859, 867, 960, 964] {
                    let argb = text(&card, key);
                    assert!(argb >> 24 >= least, "{key} at {g}: {argb:08x}");
                    for window in [0, 0xffffff] {
                        let seen = glass_edge(argb, colour(&card, 849), g, true, window);
                        assert!(seen >= 4.5, "{key} g {g} on {window:06x}: {seen:.2}");
                    }
                }
            }
        }
        Ok(())
    }
    /// The pixels of the smallest card words (11, thin), through the real halo and plate.
    #[test]
    fn thin_marks_and_chosen_chips_show_on_clear_glass() -> Result<()> {
        let ui = Ui::new_proof()?;
        let s = Settings::default();
        let mut d = Data::fixture(true);
        d.media_id = "Player.exe".into();
        let card = panel(&ui, Panel::Song, &s, &d, &Player::default())?;
        assert_eq!(colour(&card, 856), 0x94000000, "the seek track's edge");
        // The stroke over a muted speaker.
        (d.muted, d.volume, d.mute_line) = (true, Some(50), true);
        let bar = |looks| -> Result<Node> {
            let s = Settings { looks, ..s.clone() };
            Ok(render(&ui, 1440, &s, &d, Time::SAMPLE, &Interaction::default(), 0)?.1)
        };
        let n = bar(0)?;
        assert_eq!(colour(&n, MUTE_LINE), 0x94000000);
        assert_eq!(colour(&n, MUTE_LINE + INSIDE) >> 24, 0xff);
        assert_eq!(
            colour(&bar(BARE)?, MUTE_LINE) >> 24,
            0xff,
            "no plate, no edge"
        );
        // Drawn marks beside the words: the icons made of shapes, and FRIDAY's bars and ring.
        let marks = Settings {
            wifi_bars: true,
            sound_bars: true,
            separate: true,
            ..Settings::default()
        };
        let friday = Interaction {
            activities: activities::Deck::preview("friday_speak", 0),
            ..Default::default()
        };
        let marked = |looks| -> Result<Node> {
            let s = Settings {
                looks,
                ..marks.clone()
            };
            Ok(render(&ui, 1440, &s, &d, Time::SAMPLE, &friday, 0)?.1)
        };
        let n = marked(0)?;
        for id in [734, 924, 942] {
            assert_eq!(colour(&n, id), 0x94000000, "{id}");
            assert_eq!(colour(&marked(BARE)?, id), 0, "{id}: no plate, no edge");
        }
        for id in [28, 29] {
            assert_eq!(colour(&n, island_base() + id), 0x94000000, "{id}");
        }
        // "Reduce transparency": the plate is solid, and nothing wears an edge.
        glass_sys::tint::force_switches(Some(glass_sys::tint::SOLID));
        let (n, card) = (
            marked(0)?,
            panel(&ui, Panel::Song, &s, &d, &Player::default())?,
        );
        glass_sys::tint::force_switches(None);
        for id in [734, 924, 942, MUTE_LINE, EQ, CHARGE + 9] {
            assert_eq!(colour(&n, id), 0, "{id} on a solid plate");
        }
        assert_eq!((colour(&card, 856), colour(&card, EQ)), (0, 0));
        assert_eq!(colour(&card, 856 + INSIDE) >> 24, 55, "the track as it was");
        // The chosen page of the save sheet.
        let mut p = Player::default();
        p.listening.page = crate::listening::Page::Snapshot;
        p.listening.top = true;
        for (g, chosen) in [(0, 60), (100, 0x59)] {
            let n = at_glass(g, || panel(&ui, Panel::Player, &s, &spotify(), &p))?;
            assert_eq!((colour(&n, 895) >> 24, colour(&n, 894) >> 24), (chosen, 23));
        }
        Ok(())
    }
    /// The bar draws its plates as leaves and the words beside them.
    #[test]
    fn the_bar_s_words_and_icons_carry_their_halo() -> Result<()> {
        let ui = Ui::new_proof()?;
        let d = Data::fixture(true);
        for (style, looks, wide) in [
            (Style::Islands, 0, true),
            (Style::Full, 0, true),
            (Style::Islands, BARE, false),
        ] {
            let s = Settings {
                style,
                looks,
                ..Default::default()
            };
            let (p, tree) = render(&ui, 1440, &s, &d, Time::SAMPLE, &Interaction::default(), 0)?;
            let host = ui.host(glass_ui::Kind::Bar, &tree, 200, false)?;
            for id in [p.clock[0].0, Route::Wifi.key() + 1000] {
                let layer = host.layer(id)?;
                let drawn = layer.Children()?.First()?.Current()?.Size()?.X;
                assert_eq!(drawn > layer.Size()?.X, wide, "{style:?} {looks} {id}");
            }
        }
        Ok(())
    }
    #[test]
    fn small_words_need_no_scrim_of_their_own() -> Result<()> {
        use glass_ui::{Input, Kind, diagnostics::Observer};
        use std::time::{Duration, Instant};
        let ui = Ui::new_proof()?;
        let small = [
            (0, 100, 0xffffffff),
            (0, 50, 0xffffffff),
            (0, 0, 0xffffffff),
            (LIGHT, 100, 0xff000000),
            (LIGHT, 50, 0xff000000),
            (LIGHT, 0, 0xff000000),
        ];
        // A quiet small line and a song card's title.
        let sizes = [(11., 400, 140), (17., 600, 255)];
        for ((looks, g, window), (size, weight, alpha)) in
            small.into_iter().flat_map(|c| sizes.map(|s| (c, s)))
        {
            glass_sys::tint::force_liquid(Some(g));
            let (fill, ink, _) = album_plate(0xff808080, looks == LIGHT, true);
            let words = ui
                .label("illicit 1:11", size, weight, 120, true, quiet(ink, alpha))?
                .keyed(3);
            let (w, h) = words.size();
            let plate = shape(rect(0, 0, 160, 60), fill, 20., None)?
                .material(glass_ui::Material::default())
                .keyed(2)
                .with_children(vec![(20, 20, words)])?;
            let back = shape(rect(0, 0, 200, 100), window, 0., None)?.keyed(4);
            let tree = Node::leaf(200, 100, Paint::Empty)?
                .keyed(1)
                .transparent()
                .with_children(vec![(0, 0, back), (20, 20, plate)])?;
            let host = ui.host(Kind::Bar, &tree, 200, false)?;
            let mut shot = Observer::proof(&host)?;
            let start = Instant::now();
            let mut seen = 0f64;
            while start.elapsed() < Duration::from_millis(400) {
                Input::pump(&mut [])?;
                Input::wait(&host, Duration::from_millis(8))?;
                shot.inspect_fixture(None, |across, _, px| {
                    let (mut lo, mut hi) = (1f64, 0f64);
                    for y in 80..(40 + h) * 2 {
                        for x in 80..(40 + w) * 2 {
                            let i = ((y * across + x) * 4) as usize;
                            let v = u32::from_le_bytes([px[i], px[i + 1], px[i + 2], 255]);
                            let v = config::luminance(v);
                            (lo, hi) = (lo.min(v), hi.max(v));
                        }
                    }
                    seen = (hi + 0.05) / (lo + 0.05);
                })?;
            }
            glass_sys::tint::force_liquid(None);
            assert!(seen >= 4.5, "{size} g {g} on {window:08x}: {seen:.2}");
        }
        Ok(())
    }
    #[test]
    fn the_equaliser_carries_its_own_edge_on_clear_glass() -> Result<()> {
        let ui = Ui::new_proof()?;
        for looks in [0, LIGHT] {
            let s = Settings {
                looks,
                ..Default::default()
            };
            for accent in [0xff101010, 0xfff0f0f0, 0xff802020, 0xff2030a0] {
                let mut d = Data::fixture(true);
                (d.artwork, d.accent) = (None, Some(accent));
                let card = panel(&ui, Panel::Song, &s, &d, &Player::default())?;
                let (_, pill) =
                    render(&ui, 1280, &s, &d, Time::SAMPLE, &Interaction::default(), 0)?;
                for n in [card, pill] {
                    // (Bar 2 is the second shade of a cover with one colour.)
                    for i in [0, 2, 4] {
                        let (edge, bar) = (colour(&n, EQ + i), colour(&n, EQ_CORE + i));
                        for window in [0xff000000, 0xffffffff] {
                            let under = glass_ui::over(edge, window);
                            let seen = contrast(bar, under);
                            assert!(seen >= 2.9, "{looks} {accent:08x} {window:08x}: {seen:.2}");
                        }
                    }
                }
            }
        }
        Ok(())
    }
    #[test]
    fn only_a_chosen_glass_colour_keeps_its_strength() {
        let with = |bar: &str, glass: &str| {
            let mut s = Settings {
                wash: config::color("ocean"),
                wallpaper: 0x101820,
                ..Default::default()
            };
            s.options.insert("bar_colour".into(), bar.into());
            s.options.insert("glass_colour".into(), glass.into());
            s
        };
        assert!(picked(&with("glass", "ocean")));
        for (bar, glass) in [
            ("dark", "ocean"),
            ("wallpaper", "ocean"),
            ("glass", "wallpaper"),
            ("glass", "perapp"),
        ] {
            assert!(!picked(&with(bar, glass)), "{bar} {glass}");
        }
    }
    #[test]
    fn the_cover_shines_on_a_layer_of_its_own() -> Result<()> {
        let ui = Ui::new_proof()?;
        let s = Settings::default();
        let mut d = Data::fixture(true);
        for playing in [true, false] {
            d.playing = playing;
            let card = panel(&ui, Panel::Song, &s, &d, &Player::default())?;
            let size = find(&card, 855).ok_or("cover")?.size();
            assert_eq!(
                at(&card, SHINE_CLIP),
                at(&card, 855),
                "clipped to the cover"
            );
            for key in [848, SHINE_CLIP, SHINE] {
                assert_eq!(find(&card, key).ok_or("shine")?.size(), size);
            }
        }
        (d.artwork, d.fixture) = (None, false);
        let card = panel(&ui, Panel::Song, &s, &d, &Player::default())?;
        assert!(find(&card, SHINE).is_none() && find(&card, SHINE_CLIP).is_none());
        Ok(())
    }
}
#[test]
fn headphones_wifi_steps_and_the_mute_stroke_keep_the_still_look() -> Result<()> {
    let ui = Ui::new()?;
    let s = Settings::default();
    let mut d = Data::fixture(false);
    (d.volume, d.wifi, d.wifi_enabled) = (Some(50), Some(true), Some(true));
    let sound = |d: &Data| status_symbol(Route::Sound, d, &s, INK).0;
    let wifi = |d: &Data| status_symbol(Route::Wifi, d, &s, INK).0;
    let (still_wifi, mut plain) = (wifi(&d), d.clone());
    d.headphones = true;
    assert_eq!(sound(&d), '\u{e7f6}');
    assert_eq!(layout_symbol(Route::Sound, &d, &s), '\u{e7f6}');
    d.muted = true;
    assert_eq!(sound(&d), '\u{e74f}', "muted reads muted");
    d.wifi_step = 1;
    assert_eq!(wifi(&d), '\u{e872}');
    assert_eq!(
        layout_symbol(Route::Wifi, &d, &s),
        still_wifi,
        "no row shift"
    );
    d.wifi_step = 2;
    assert_eq!(wifi(&d), '\u{e873}');
    let stroke = |d: &Data| -> Result<bool> {
        let (_, tree) = render(&ui, 1440, &s, d, Time::SAMPLE, &Interaction::default(), 0)?;
        let host = ui.host(glass_ui::Kind::Bar, &tree, 100, false)?;
        Ok(host.layer(MUTE_LINE).is_ok())
    };
    plain.muted = true;
    assert!(!stroke(&plain)?);
    plain.mute_line = true;
    assert!(stroke(&plain)?);
    Ok(())
}

/// The bubble that comes out on hover is new: were its parent to move as it grew, the new
/// layers would ride along from over the status icons.
#[test]
fn the_tray_bubble_does_not_ride_the_right_group() -> Result<()> {
    fn parent(n: &Node, key: usize) -> Option<&Node> {
        if n.children().iter().any(|c| c.key() == Some(key)) {
            return Some(n);
        }
        n.children().iter().find_map(|c| parent(c, key))
    }
    fn find(n: &Node, key: usize) -> Option<&Node> {
        if n.key() == Some(key) {
            return Some(n);
        }
        n.children().iter().find_map(|c| find(c, key))
    }
    let ui = Ui::new()?;
    let mut d = Data::fixture(false);
    d.tray = vec![glass_sys::controls::tray::Icon {
        key: "a".into(),
        tip: "App".into(),
        exe: "a.exe".into(),
        image: None,
        inverted: None,
    }];
    for bubbles in ["0", "1"] {
        let s = config::settings(
            [("bar_tray", "hover"), ("bar_bubbles", bubbles)]
                .map(|(k, v)| (k.to_string(), v.to_string()))
                .into(),
        );
        let off = render(
            &ui,
            1440,
            &s,
            &d,
            Time::SAMPLE,
            &Interaction::default(),
            5000,
        )?
        .1;
        let h = Interaction {
            hover: Some(Route::Sound),
            ..Default::default()
        };
        let on = render(&ui, 1440, &s, &d, Time::SAMPLE, &h, 5000)?.1;
        let group = parent(&on, TRAY_NODE + 40).ok_or("tray bubble")?;
        let key = group.key().ok_or("keyed group")?;
        let was = find(&off, key).ok_or("group")?;
        assert_eq!(was.origin(), group.origin(), "bubbles {bubbles}");
        // One pill, one plate: inside it the bubble is only a wash.
        let Paint::Rect { argb, .. } = find(&on, TRAY_NODE + 40).ok_or("bubble")?.paint() else {
            return Err("bubble paint".into());
        };
        assert_eq!(
            argb >> 24 <= 0x0f,
            bubbles == "0",
            "bubbles {bubbles}: {argb:08x}"
        );
    }
    Ok(())
}

/// The iPhone way (R13.3, R13.4): the solid black bar is always white on black, any other
/// takes dark or light from what lies behind it, and its words read at every glass value.
#[test]
fn the_bar_wears_the_tone_of_what_lies_behind_it() -> Result<()> {
    use glass_ui::Tone;
    let ui = Ui::new_proof()?;
    let d = Data::fixture(false);
    for looks in [0, LIGHT, BARE] {
        for tone in [None, Some(Tone::Dark), Some(Tone::Light)] {
            let mut s = Settings {
                looks,
                tone,
                ..Default::default()
            };
            s.options.insert("oled_protection".into(), "1".into());
            let (_, n) = render(&ui, 1440, &s, &d, Time::SAMPLE, &Interaction::default(), 0)?;
            let ink = words(&n);
            assert!(!ink.is_empty());
            assert!(
                ink.iter().all(|&c| config::luminance(c) > 0.18),
                "dark words on the black bar: {looks} {tone:?} {ink:08x?}"
            );
        }
    }
    let mut s = Settings {
        looks: 0,
        ..Default::default()
    };
    s.options.insert("oled_protection".into(), "0".into());
    for tone in [Tone::Dark, Tone::Light] {
        s.tone = Some(tone);
        let (_, ink) = auto_tone(&s).ok_or("auto")?;
        assert_eq!(ink, tone.ink());
        assert_eq!(bright(&s), tone == Tone::Light);
        for g in [0, 40, 100] {
            glass_sys::tint::force_liquid(Some(g));
            for colour in [0xffff453a, 0xffff9f0a, 0xff929298, 0xff3b82f6] {
                let seen = legible(false, colour, ink);
                let fill = if ink == 0xffffffff {
                    0x0c1016
                } else {
                    0xffffff
                };
                for window in [0, 0xffffff] {
                    let ratio = glass_edge(seen, fill, g, false, window);
                    assert!(ratio >= 4.5, "{colour:08x} {tone:?} {g}: {ratio:.2}");
                }
            }
            glass_sys::tint::force_liquid(None);
        }
    }
    Ok(())
}
/// The colours of every word under `n`.
#[cfg(test)]
fn words(n: &Node) -> Vec<u32> {
    let mut all: Vec<u32> = match n.paint() {
        Paint::Text { argb, .. } if argb >> 24 > 0 => vec![*argb],
        _ => vec![],
    };
    all.extend(n.children().iter().flat_map(words));
    all
}
#[test]
fn the_date_highlight_is_even_on_both_sides() -> Result<()> {
    let ui = Ui::new_proof()?;
    let mut s = Settings::default();
    s.options.insert("bar_bubbles".into(), "0".into());
    let d = Data::fixture(false);
    let (p, n) = render(&ui, 1440, &s, &d, Time::SAMPLE, &Interaction::default(), 0)?;
    fn at(n: &Node, key: usize, x: u32) -> Option<(u32, u32)> {
        let x = x + n.origin().0;
        if n.key() == Some(key) {
            return Some((x, x + n.size().0));
        }
        n.children().iter().find_map(|c| at(c, key, x))
    }
    for route in [Route::Clock, Route::Notifications] {
        let Some(area) = p.rect(route) else { continue };
        let (from, to) = at(&n, route.key(), 0).ok_or("highlight")?;
        let words = p.clock.iter().map(|c| c.2);
        let mine: Vec<_> = words
            .filter(|c| (area.x..area.end()).contains(&(c.x + c.w / 2)))
            .collect();
        let first = mine.iter().map(|c| c.x).min().ok_or("words")?;
        let last = mine.iter().map(|c| c.end()).max().ok_or("words")?;
        assert_eq!(first - from, to - last, "{route:?}");
    }
    Ok(())
}
