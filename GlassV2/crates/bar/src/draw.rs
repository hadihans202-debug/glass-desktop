use crate::*;
use glass_ui::{Node, Paint, Role, Ui};

const BLUE: u32 = 0xff399bff;
const GREEN: u32 = 0xff23d762;
const INK: u32 = 0xffebedf5;
pub const EQ: usize = 600;
pub const CHARGE: usize = 700;

pub const STATUS: usize = 51;
/// Island activity ids start here (glyph +2, words +3).
pub(crate) fn island_base() -> usize {
    activity_draw::base(Route::Song.key())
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
pub const LEFT: usize = 52;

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
    fn finish(self, n: Node) -> Result<Node> {
        Ok(n.with_children(self.children)?)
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
    if s.wallpaper == 0
        || s.enabled(BARE)
        || s.enabled(LIGHT)
        || matches!(
            s.options.get("bar_colour").map(String::as_str),
            Some("light" | "dark")
        )
    {
        return None;
    }
    let ink = if config::luminance(s.wallpaper) > 0.32 {
        0xff16181e
    } else {
        0xffffffff
    };
    Some((
        glass_core::glass_fill(s.bar_wash(), s.wallpaper, s.frosted),
        ink,
    ))
}
#[test]
fn contrast_on_extreme_backdrops() {
    for rgb in [0x101010, 0x689ad5, 0xffffff] {
        let mut s = Settings {
            wallpaper: rgb,
            ..Default::default()
        };
        s.looks = 0;
        s.options.insert("bar_colour".into(), "glass".into());
        for name in [
            "clear", "frost", "graphite", "ocean", "teal", "mint", "lavender", "rose", "sunset",
            "ruby",
        ] {
            s.wash = config::color(name);
            let (fill, ink) = auto_tone(&s).expect("auto");
            for bg in [0, 0xffffff] {
                let surface = mix(bg, fill, (fill >> 24) * 100 / 255);
                let a = config::luminance(surface) + 0.05;
                let b = config::luminance(ink) + 0.05;
                assert!(a.max(b) / a.min(b) >= 4.5);
            }
        }
        s.looks = BARE;
        assert!(auto_tone(&s).is_none());
    }
    // At the liquid glass level the plate keeps the floor that the check above assumes.
    let was = glass_sys::tint::draw_as(Some(glass_sys::tint::Surface::Bar));
    glass_sys::tint::set_glass_level(Some(glass_sys::tint::Surface::Bar), Some(0));
    for rgb in [0x101010, 0x689ad5, 0xffffff] {
        let mut s = Settings {
            wallpaper: rgb,
            ..Default::default()
        };
        s.looks = 0;
        s.options.insert("bar_colour".into(), "glass".into());
        s.wash = config::color("clear");
        let (fill, ink) = auto_tone(&s).expect("auto");
        let fill = legible(fill);
        for bg in [0, 0xffffff] {
            let surface = mix(bg, fill, (fill >> 24) * 100 / 255);
            let a = config::luminance(surface) + 0.05;
            let b = config::luminance(ink) + 0.05;
            assert!(a.max(b) / a.min(b) >= 4.5, "liquid {rgb:06x} on {bg:06x}");
        }
    }
    glass_sys::tint::set_glass_level(Some(glass_sys::tint::Surface::Bar), None);
    glass_sys::tint::draw_as(was);
}
/// Pills whose ink was picked against their own fill keep that fill opaque enough to read on
/// any wallpaper, whatever the bar's glass level.
fn legible(fill: u32) -> u32 {
    (fill & 0xffffff) | ((fill >> 24).max(140) << 24)
}
fn capsule(r: Rect, s: &Settings, palette: u32, id: usize, blur: bool) -> Result<Node> {
    let bare = s.enabled(BARE) && id != Route::Song.key();
    let readable = blur && !bare;
    let color = match () {
        _ if bare => 0,
        _ if readable => legible(palette),
        _ => palette,
    };
    let edge = s
        .enabled(OUTLINE)
        .then_some(if s.enabled(LIGHT) && !s.enabled(BARE) {
            0x55262b37
        } else {
            0x75ffffff
        });
    let n = shape(r, color, r.h as f32 / 2., edge)?.keyed(id);
    Ok(if blur && !bare {
        let n = n.readable_tint();
        n.material(glass_ui::Material {
            wash: s.bar_wash(),
            frosted: s.frosted,
            squircle: false,
            active: false,
        })
    } else {
        n
    })
}
fn mix(a: u32, b: u32, part: u32) -> u32 {
    let channel = |shift: u32| {
        ((((a >> shift) & 255) * (100 - part) + ((b >> shift) & 255) * part) / 100) << shift
    };
    (a & 0xff000000) | channel(16) | channel(8) | channel(0)
}
pub(crate) fn image(source: Option<&Image>, size: u32, rounded: bool, mono: bool) -> Result<Node> {
    let Some(src) = source else {
        return prepare_image(None, size, rounded, mono);
    };
    // At most one cover, one logo and two card sizes, even if both inputs are 16px.
    struct Cached {
        image: Image,
        size: u32,
        mono: bool,
        rounded: bool,
        node: Node,
    }
    thread_local! {static CACHE:std::cell::RefCell<std::collections::VecDeque<Cached>>=const{std::cell::RefCell::new(std::collections::VecDeque::new())};}
    CACHE.with_borrow_mut(|cache| {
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
/// Node keys of the inline tray icons (images, then their hover washes).
const TRAY_NODE: usize = 2700;
fn over(ui: &Interaction, r: Route, light: bool) -> u32 {
    if ui.hover == Some(r) || ui.pressed == Some(r) {
        if light { 0x26000000 } else { 0x29ffffff }
    } else {
        0
    }
}
fn target(r: Rect, route: Route, h: &Interaction, s: &Settings) -> Result<Node> {
    Ok(
        shape(r, over(h, route, s.enabled(LIGHT)), r.h as f32 / 2., None)?
            .keyed(route.key())
            .accessible(route.title(), Role::Button),
    )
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
        Level::Normal if dark_ink => 0xff08783b,
        Level::Normal => GREEN,
        _ => ink,
    };
    let text = d.battery.map_or_else(|| "–".into(), |n| format!("{n}%"));
    let slot = bolt_slot(d);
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
        ms: 250.,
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
                ms: 250.,
                ..glass_ui::Appear::EXIT
            }),
    )?;
    if style != BatteryStyle::Slim {
        scene.add(rect(x + 24, body.y + 4, 2, 4), CHARGE + 11, color, 1.)?;
    }
    let static_charge = d.charging
        && (matches!(s.charge, Charge::None)
            || !crate::animations::resolve(s, d, glass_ui::Preset::Default, "charging").live);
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

fn put_eq(scene: &mut Scene, x: u32, y: u32, h: u32, accent: u32, playing: bool) -> Result<()> {
    eq_bars(scene, x, y, h, accent, playing, false)
}
fn eq_bars(
    scene: &mut Scene,
    x: u32,
    y: u32,
    h: u32,
    accent: u32,
    playing: bool,
    expanded: bool,
) -> Result<()> {
    let heights: [u32; crate::animations::BAR_PERIODS.len()] =
        if playing { [9, 12, 14, 10, 8] } else { [2; 5] };
    for (i, height) in heights.into_iter().enumerate() {
        scene.add(
            if expanded {
                let size = if playing { height * 3 / 2 } else { 3 };
                rect(x + i as u32 * 6, y + (h + 22) / 2 - size, 4, size)
            } else {
                rect(x + i as u32 * 4, y + (h + 14) / 2 - height, 2, height)
            },
            EQ + i,
            accent,
            if expanded { 2. } else { 1. },
        )?;
    }
    Ok(())
}

#[test]
fn radio_colours_follow_link_not_power_alone() {
    let mut d = Data::fixture(false);
    let s = Settings::default();
    let wifi = |d: &Data| status_symbol(Route::Wifi, d, &s, INK).1;
    let bt = |d: &Data| status_symbol(Route::Bluetooth, d, &s, INK).1;
    assert_eq!(wifi(&d), INK);
    d.wifi_local_only = true;
    assert_eq!(wifi(&d), 0xffff9f0a);
    d.wifi = Some(false);
    assert_eq!(wifi(&d), 0xffff453a);
    d.wifi_enabled = Some(false);
    assert_eq!(wifi(&d), 0xff929298);
    assert_ne!(bt(&d), INK);
    d.bluetooth_connected = false;
    assert_eq!(bt(&d), INK);
    d.bluetooth = Some(false);
    assert_eq!(bt(&d), 0xff929298);
}

pub(crate) fn status_symbol(route: Route, d: &Data, s: &Settings, ink: u32) -> (char, u32) {
    match route {
        Route::Wifi => (
            if d.wifi == Some(true) && d.wifi_enabled != Some(false) {
                '\u{e701}'
            } else {
                '\u{eb52}'
            },
            match (d.wifi_enabled, d.wifi) {
                (Some(false), _) | (_, None) => 0xff929298,
                (_, Some(false)) => 0xffff453a,
                (_, Some(true)) if d.wifi_local_only => 0xffff9f0a,
                _ => ink,
            },
        ),
        Route::Bluetooth => (
            '\u{e702}',
            if d.bluetooth != Some(true) {
                0xff929298
            } else if d.bluetooth_connected {
                if s.enabled(BARE) {
                    0xffb7ecff
                } else if s.enabled(LIGHT) && ink != INK {
                    0xff125abc
                } else {
                    BLUE
                }
            } else {
                ink
            },
        ),
        // The waves step with the level (macOS): 1, 2 or 3 arcs; a step crossfades.
        Route::Sound => (
            match d.volume {
                _ if d.muted => '\u{e74f}',
                Some(0) => '\u{e74f}',
                Some(1..=33) => '\u{e993}',
                Some(34..=66) => '\u{e994}',
                _ => '\u{e995}',
            },
            ink,
        ),
        // Closed it points down at the More icons page; open it turns up (animations.rs).
        Route::Tray => ('\u{e70d}', ink),
        Route::Focus => ('\u{e708}', ink),
        _ => ('\u{e713}', ink),
    }
}
/// The glyph a status slot is laid out for: volume steps share the 3-wave width, so a
/// level change only crossfades the glyph and never moves the row.
fn layout_symbol(route: Route, d: &Data, s: &Settings) -> char {
    match status_symbol(route, d, s, INK).0 {
        '\u{e993}' | '\u{e994}' => '\u{e995}',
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
/// The bare speaker glyph the sound bars stand beside.
const SPEAKER: char = '\u{e992}';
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
                let (l, r) = icon_ink(ui, SPEAKER, symbol_size(route))?[0];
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
    let mut scene = Scene::new(r);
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
    // Full-width OLED plates use pale ink even when the island theme is light.
    // Ask the tray for artwork appropriate for the plate actually beneath it.
    let light = s.enabled(LIGHT) && ink != INK;
    let bubbles = s.enabled(BUBBLES) && !p.full;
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
        scene.place(
            bounds.x,
            bounds.y,
            capsule(bounds, s, mix(fill, ink, 10), TRAY_NODE + 40, true)?,
        )?;
    }
    let correction = corrections(ui, p, s, d)?;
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
                for i in 0..4 {
                    let h = 4 + 3 * i;
                    cell.add(
                        rect(b.x + (b.w - 16) / 2 + i * 4, b.y + (b.h + 14) / 2 - h, 3, h),
                        920 + i as usize,
                        color,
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
                let (l, r) = icon_ink(ui, SPEAKER, size)?[0];
                let x = b.x + (b.w - (r - l + 10)) / 2;
                let speaker = glyph(ui, SPEAKER, size, ink)?.keyed(route.key() + 1000);
                let top = b.y + (b.h - speaker.size().1) / 2;
                cell.place(x.saturating_sub(l), top, speaker)?;
                let level = if d.muted {
                    0
                } else {
                    u32::from(d.volume.unwrap_or(0))
                };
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
                    let (left, _) = icon_ink(ui, symbol, size)?[0];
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
                    bgra: img.pixels.clone(),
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
            .keyed(TRAY_NODE + 10 + i)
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
            let b = rect(area.x, r.y, area.w, r.h);
            row.place(b.x, b.y, target(b, route, h, s)?)?;
        }
    }
    let shell = if bubbles {
        capsule(clock, s, fill, 333, true)?
    } else {
        Node::leaf(clock.w, clock.h, Paint::Empty)?.keyed(333)
    };
    scene.place(clock.x, clock.y, row.finish(shell)?)?;
    let root = if p.full || bubbles {
        Node::leaf(r.w, r.h, Paint::Empty)?.keyed(STATUS)
    } else {
        capsule(r, s, fill, STATUS, true)?
    };
    scene.finish(root)
}

#[path = "activity_draw.rs"]
mod activity_draw;
pub(crate) use activity_draw::dots_room;
/// FRIDAY's island or bubble: its layer base and whether it is a bubble.
pub(crate) fn friday_at(p: &Placement) -> Option<(usize, &activities::Item, bool)> {
    let is = |i: &&activities::Item| i.kind == activities::Kind::Friday;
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
    BUTTON, RING_W, ROW, SHELF_CLEAR, SHELF_ROW, SHELF_ROWS, SHELF_X, friday_card, shelf_card,
};
/// The shelf card, while it is open and the shelf is the island's front pill.
pub(crate) fn shelf_panel(p: &Placement, open: bool) -> Option<(Panel, Rect)> {
    p.alternate()
        .filter(|i| open && i.kind == activities::Kind::Shelf)
        .map(|_| (Panel::Shelf, p.music))
}
/// FRIDAY's card when one shows: the open answer card, or the Ask card (2nd
/// pick). Anchored on her island or bubble, as painted.
pub(crate) fn friday_panel(
    p: &Placement,
    deck: &activities::Deck,
    look: &activities::FridayLook,
) -> Option<(Panel, Rect)> {
    use crate::friday::Phase;
    let f = deck.friday_now()?;
    let ask = match f.phase {
        Phase::Answer if f.open => false,
        Phase::Ask if look.ask_card => true,
        _ => return None,
    };
    let (base, _, bubble) = friday_at(p)?;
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
// A 190/255 plate still admits the backdrop. Limit the accent's contribution
// so white cover art on white wallpaper also leaves room for secondary ink.
fn album_plate(accent: u32, light: bool, strong: bool) -> (u32, u32, u32) {
    let base = if light { 0xfffdfbff } else { 0xff0b0911 };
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
fn music(ui: &Ui, p: &Placement, s: &Settings, d: &Data) -> Result<Node> {
    let r = p.music;
    let light = s.enabled(LIGHT) && !s.enabled(BARE);
    let charcoal = s
        .options
        .get("island_song_colour")
        .is_some_and(|v| v == "charcoal");
    let accent = if charcoal {
        0xff29292f
    } else {
        d.accent.unwrap_or(GREEN)
    };
    let (background, ink, secondary) = album_plate(accent, light, s.enabled(ALBUM));
    let mut scene = Scene::new(r);
    let cover = if s.compact { 16 } else { 18 };
    let x = r.x + ART;
    let mode = s.options.get("island_song_icon").map(String::as_str);
    let full = s
        .options
        .get("island_song_details")
        .is_some_and(|v| v == "full");
    let note = mode == Some("note") || d.artwork.is_none() && !d.fixture;
    if mode != Some("eq") {
        let song = if note {
            glyph(ui, '\u{e8d6}', 15., GREEN)?
        } else {
            image(d.artwork.as_ref(), cover, true, false)?
        };
        scene.centered(rect(x, r.y, cover, r.h), song.keyed(610))?;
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
    if budget >= 18 {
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
        scene.centered(rect(gap, r.y, title.size().0, r.h), title.keyed(611))?;
        if end > x2 + 24 && !d.artist.is_empty() {
            scene.centered(
                rect(x2, r.y, 6, r.h),
                label(ui, "\u{b7}", false, 6, ink)?.keyed(613),
            )?;
            let x2 = x2 + 8;
            let w = end - x2 - 4;
            scene.centered(
                rect(x2, r.y, w, r.h),
                label(ui, &d.artist, false, w, secondary)?.keyed(612),
            )?;
        }
    }
    put_eq(
        &mut scene,
        ex,
        r.y,
        r.h,
        if note {
            GREEN
        } else if light {
            mix(0xff451b39, accent, 38)
        } else {
            mix(0xffffba81, accent, 40)
        },
        d.playing,
    )?;
    let n = capsule(r, s, background, Route::Song.key(), true)?
        .material(glass_ui::Material {
            wash: accent & 0xffffff,
            frosted: s.frosted,
            ..Default::default()
        })
        .accessible("Now playing", Role::Button);
    scene.finish(n)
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
    for (route, c) in [(Route::Logo, '\u{e782}'), (Route::Search, '\u{e721}')] {
        if let Some(b) = p.rect(route) {
            let b = rect(b.x, r.y, b.w, r.h);
            let mut icon = Scene::new(b);
            if route == Route::Logo {
                let mark = rect(b.x + (b.w - 16) / 2, b.y + (b.h - 16) / 2, 16, 16);
                icon.add(mark, 912, 0xff237efa, 5.)?;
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
        Node::leaf(r.w, r.h, Paint::Empty)?.keyed(LEFT)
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
    let auto = auto_tone(s);
    let (fill, ink) = auto.unwrap_or_else(|| {
        let light = s.enabled(LIGHT) && !s.enabled(BARE);
        let fill = if light { 0xbeefeff6 } else { 0xb816161c };
        let fill = if s.bar_wash() == 0 {
            fill
        } else {
            mix(fill, s.bar_wash(), 14)
        };
        let ink = if s.enabled(BARE) {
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
    let oled = s
        .options
        .get("oled_protection")
        .is_some_and(|v| !matches!(v.as_str(), "0" | "off" | "false"));
    let drift = orbit(now, oled && s.animations && !s.reduce);
    let ink = if oled && p.full { INK } else { ink };
    if oled {
        scene.place(
            0,
            0,
            shape(bounds, 0xff000000, 0., None)?.keyed(31).transparent(),
        )?;
    } else if p.full && !s.enabled(BARE) {
        scene.place(
            0,
            0,
            shape(bounds, fill, 0., None)?
                .readable_tint()
                .keyed(31)
                .material(glass_ui::Material {
                    wash: s.bar_wash(),
                    frosted: s.frosted,
                    ..Default::default()
                }),
        )?;
    }
    if p.left.w >= 44 {
        scene.place(
            p.left.x,
            p.left.y.saturating_add_signed(drift),
            left(ui, &p, s, d, h, ink, fill)?,
        )?;
    }
    if let Some(side) = p.bubbles.first() {
        // This short bridge sits behind both rims. Its opacity is owned by
        // the compositor and returns to zero after separation.
        let neck = rect(side.x - 9, side.y + (side.h - 10) / 2, 13, 10);
        scene.place(
            neck.x,
            neck.y,
            shape(neck, 0xff15151b, 5., None)?
                .keyed(1797)
                .entering(glass_ui::Appear::NONE),
        )?;
    }
    if p.music.w > 0 {
        let key = Route::Song.key();
        let node = if let Some(item) = p.alternate() {
            activity_draw::halo(&mut scene, p.music, item, &s.live, key)?;
            activity_draw::pill(ui, p.music, item, &s.live, key)?
        } else {
            music(ui, &p, s, d)?
        };
        scene.place(p.music.x, p.music.y, node)?;
    }
    for (i, r) in p.bubbles.iter().copied().enumerate().rev() {
        let key = Route::SIDE[i].key();
        scene.place(
            r.x,
            r.y,
            if p.items[i + 1].kind == activities::Kind::Music && d.artwork.is_some() {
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
            .leaving(glass_ui::Appear {
                offset: [-0.65 * r.w as f32, 0.],
                ..shrink_out(0.52)
            }),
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
        activity_draw::halo(&mut scene, *r, item, &s.live, 139)?;
        scene.place(
            r.x,
            r.y,
            activity_draw::pill(ui, *r, item, &s.live, 139)?.leaving(shrink_out(0.91)),
        )?;
    }
    scene.place(
        p.right.x,
        p.right.y.saturating_add_signed(drift),
        status(ui, &p, s, d, h, ink, fill)?,
    )?;
    p.rings = activity_draw::take_rings();
    let root = scene.finish(
        Node::leaf(p.width, p.height, Paint::Empty)?
            .keyed(1)
            .transparent(),
    )?;
    Ok((p, root))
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
}
impl Panel {
    pub fn route(self) -> Route {
        match self {
            Self::Player | Self::Song | Self::Shelf | Self::Call(_) => Route::Song,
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
    let detail = if light { 0xff42515c } else { 0xffc1cbd7 };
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
    call: Option<(&str, &str, Option<bool>, bool)>,
) -> Result<Node> {
    let light = s.enabled(LIGHT);
    let ink = if light { 0xff1b1e26 } else { INK };
    let fill = if light { 0xeef5f6fa } else { 0xed191c24 };
    let album = panel.route() == Route::Song && !matches!(panel, Panel::Call(_));
    let (fill, ink, muted) = if album {
        album_plate(d.accent.unwrap_or(0xff634769), light, true)
    } else {
        (fill, ink, mix(ink, fill, 23))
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
            if call.is_some_and(|v| v.2.is_some() && !v.3) {
                204
            } else {
                148
            },
            30.,
        ),
        Panel::Song | Panel::Player => (320, if s.lyrics.enabled { 296 } else { 236 }, 26.),
        Panel::Friday(..) => return Err("FRIDAY's card draws with friday_card".into()),
        Panel::Shelf => return Err("the shelf's card draws with shelf_card".into()),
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
            let (heading, elapsed, mute, app_muted) = call.ok_or("missing call status")?;
            call_body(ui, &mut plate, heading, elapsed, mute, app_muted, light)?;
        }
        Panel::Friday(..) | Panel::Shelf => {}
        Panel::Song | Panel::Player
            if crate::listening::spotify(&d.media_id)
                && local.listening.page != crate::listening::Page::Player =>
        {
            listening_view::render(ui, &mut plate, local, h, ink)?;
            eq_bars(
                &mut plate,
                280,
                27,
                26,
                d.accent.unwrap_or(GREEN),
                local.playing(d.playing),
                true,
            )?;
        }
        Panel::Song | Panel::Player => {
            let spotify = crate::listening::spotify(&d.media_id);
            let secondary = |a: u32| (ink & 0xffffff) | (a << 24);
            if d.artwork.is_none() && !d.fixture {
                let art = rect(30, 30, 64, 64);
                plate.add(art, 855, 0x2030d158, 14.)?;
                plate.centered(art, glyph(ui, '\u{e8d6}', 34., GREEN)?.keyed(854))?;
            } else {
                // Only the cover is raised. Leave playback controls and their hit areas flat.
                plate.add(rect(31, 34, 64, 64), 847, 0x85000000, 14.)?;
                plate.place(
                    30,
                    30,
                    image(d.artwork.as_ref(), 64, true, false)?.keyed(855),
                )?;

                plate.place(30, 30, glass_ui::face_light(64, false)?.keyed(848))?;
            }
            plate.place(
                108,
                30,
                ui.label(
                    &d.title,
                    17.,
                    600,
                    if spotify { 122 } else { 164 },
                    false,
                    ink,
                )?
                .keyed(851),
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
            let status = if spotify && local.notice.is_empty() {
                format!("Devices · {output}  ›")
            } else {
                match local.notice {
                    "Repeat off" | "Repeat all" | "Repeat one" | "Shuffle on" | "Shuffle off" => {
                        format!("{}…", local.notice)
                    }
                    "Next track" => "Requesting next track…".into(),
                    "Previous track" => "Requesting previous track…".into(),
                    _ => format!("♪ {source} → {output}"),
                }
            };
            plate.place(
                108,
                75,
                ui.label(&status, 12., 400, 202, false, secondary(128))?
                    .keyed(if spotify { 885 } else { 853 })
                    .accessible(
                        if spotify { "Devices" } else { "Open player" },
                        Role::Button,
                    ),
            )?;
            eq_bars(
                &mut plate,
                280,
                27,
                26,
                d.accent.unwrap_or(GREEN),
                local.playing(d.playing),
                true,
            )?;
            let position = local.position_ms(d) / 1000;
            let time = |n: u64| format!("{}:{:02}", n / 60, n % 60);
            if let Some(duration) = std::num::NonZeroU64::new(d.duration) {
                let track = rect(30, 110, 280, 4);
                plate.place(
                    30,
                    100,
                    shape(rect(30, 100, 280, 24), 0, 12., None)?
                        .keyed(866)
                        .accessible("Seek", Role::Slider),
                )?;
                plate.add(track, 856, secondary(55), 2.)?;
                plate.place(
                    30,
                    110,
                    shape(track, ink, 2., None)?
                        .keyed(857)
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
            controls(ui, &mut plate, local, d.playing, ink)?;
            if s.lyrics.enabled {
                lyric_line(ui, &mut plate, d, local, ink, secondary(115))?
            }
            if spotify {
                listening_view::render(ui, &mut plate, local, h, ink)?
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
    let shell = shell.readable_tint();
    let bounds = rect(0, 0, w + 20, h + 20);
    let mut scene = Scene::new(bounds);
    for (i, spread) in [8, 6, 4, 2].into_iter().enumerate() {
        let shadow = rect(10 - spread, 12 - spread, w + spread * 2, h + spread * 2);
        let continuous = panel.route() == Route::Song || s.squircle;
        let expansion = spread as f32 / if continuous { 1.25 } else { 1. };
        scene.place(
            shadow.x,
            shadow.y,
            shape(
                shadow,
                0x09000000 + (i as u32) * 0x05000000,
                radius + expansion,
                None,
            )?
            .continuous(continuous)
            .keyed(840 + i),
        )?;
    }
    scene.place(b.x, b.y, plate.finish(shell)?)?;
    scene.finish(
        Node::leaf(bounds.w, bounds.h, Paint::Empty)?
            .transparent()
            .keyed(800),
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
    pub seek: Option<u64>,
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
    pub(crate) fn position_ms(&self, d: &Data) -> u64 {
        self.seek
            .map(|s| s.saturating_mul(1000))
            .unwrap_or_else(|| d.position_ms.saturating_add(self.elapsed_ms))
            .min(d.duration.saturating_mul(1000))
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
pub const LYRIC_BUTTONS: [(usize, u32, u32, &str); 5] = [
    (870, 24, 55, "−0.25 s"),
    (871, 83, 55, "+0.25 s"),
    (872, 142, 56, "Search"),
    (873, 202, 40, "Add"),
    (874, 246, 64, "Latin"),
];
fn lyric_line(
    ui: &Ui,
    plate: &mut Scene,
    d: &Data,
    p: &Player,
    ink: u32,
    muted: u32,
) -> Result<()> {
    if p.lyric_menu {
        for (id, x, w, text) in LYRIC_BUTTONS {
            let text = if id == 874 && p.latin {
                "Original"
            } else {
                text
            };
            let r = rect(x, 212, w, 36);
            let mut g = Scene::new(r);
            // The button owns the hit key. Keying its decorative label at
            // id + 10 collides with Spotify's 880–884 controls on the same card.
            g.centered(r, ui.label(text, 12., 500, w - 4, false, ink)?)?;
            plate.place(
                x,
                212,
                g.finish(
                    shape(r, (ink & 0xffffff) | 0x16000000, 14., None)?
                        .keyed(id)
                        .accessible(text, Role::Button),
                )?,
            )?;
        }
        return Ok(());
    }
    let ms = p.position_ms(d);
    if let Some((text, lit)) = lyrics::fit(d, ms, |t| {
        ui.label(t, 15., 600, 512, false, ink)
            .map_or(512, |n| n.size().0)
    }) {
        let all = ui
            .label(&text, 15., 600, 280, false, muted)?
            .keyed(875)
            .accessible("Lyrics and script options", Role::Button);
        let width = all.size().0;
        let x = 170 - width / 2;
        plate.place(x, 208, all)?;
        if lyrics::rtl(&text) {
            if !lit.is_empty() {
                let prefix = ui.label(&lit, 15., 600, 280, false, ink)?.keyed(876);
                plate.place(x + width.saturating_sub(prefix.size().0), 208, prefix)?;
            }
        } else {
            // Karaoke: a bright copy of the whole line, revealed left to right by a
            // compositor clip that glides to each next word (preview.rs `karaoke`).
            let bright = ui.label(&text, 15., 600, 280, false, ink)?.keyed(876);
            plate.place(x, 208, bright.entering(glass_ui::Appear::NONE))?;
        }
    } else {
        let msg = if p.searching {
            "Searching…"
        } else if d.lyrics.script_blocked {
            "Run Glass without admin for lyrics"
        } else if d.lyrics.is_loaded() {
            "♪"
        } else {
            "Search or add lyrics"
        };
        plate.centered(
            rect(30, 208, 280, 22),
            label(ui, msg, true, 280, ink)?
                .keyed(875)
                .accessible("Lyrics and script options", Role::Button),
        )?;
    }
    if let Some(line) = d.lyrics.next_line(ms) {
        plate.centered(
            rect(30, 232, 280, 20),
            ui.label(line, 13., 400, 280, false, muted)?.keyed(877),
        )?;
    }
    Ok(())
}
fn transport_icon(id: usize, playing: bool, ink: u32) -> Result<Node> {
    let size = if id == 862 { 32 } else { 22 };
    let edge = size * 4;
    let mut bgra = Vec::with_capacity((edge * edge * 4) as usize);
    for y in 0..edge {
        for x in 0..edge {
            let mut u = (x as f32 + 0.5) / edge as f32;
            let v = ((y as f32 + 0.5) / edge as f32 - 0.5).abs();
            if id == 861 {
                u = 1. - u;
            }
            let on = if id == 862 && playing {
                (0.11..0.36).contains(&(u - 0.5).abs()) && v < 0.45
            } else if id == 862 {
                u >= 0.17 && v < (0.94 - u) * 0.58
            } else {
                ((0.79..0.93).contains(&u) && v < 0.42) || (u >= 0.08 && v < (0.79 - u) * 0.59)
            };
            bgra.extend(if on { ink.to_le_bytes() } else { [0; 4] });
        }
    }
    Ok(Node::leaf(
        size,
        size,
        Paint::Image {
            width: edge,
            height: edge,
            bgra: bgra.into(),
        },
    )?)
}
fn controls(ui: &Ui, plate: &mut Scene, local: &Player, playing: bool, ink: u32) -> Result<()> {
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
        let title = match id {
            864 => local.repeat.label(),
            860 if local.shuffle => "Shuffle on",
            860 => "Shuffle off",
            _ => title,
        };
        let r = rect(x, 148, 44, 44);
        let mut group = Scene::new(r);
        let color = if id == 864 && local.repeat != glass_sys::controls::RepeatMode::Off
            || id == 860 && local.shuffle
        {
            0xffff829e
        } else if matches!(id, 860 | 864) {
            (ink & 0xffffff) | 0x99000000
        } else {
            ink
        };
        let symbol = if (861..=863).contains(&id) {
            transport_icon(id, local.playing(playing), ink)?
        } else {
            glyph(ui, icon, 16., color)?
        };
        group.centered(r, symbol.keyed(id + 100))?;
        if id == 864 && local.repeat == glass_sys::controls::RepeatMode::One {
            let badge = rect(r.x + 26, r.y + 1, 17, 17);
            let mut one = Scene::new(badge);
            one.centered(badge, ui.label("1", 11., 700, 13, false, 0xff21101b)?)?;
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
        for key in [840, 841, 842, 843, 849, 860, 862, 866] {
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
        put_eq(&mut scene, 0, 0, 22, 0xffffffff, playing)?;
        assert_eq!(scene.children.len(), 5);
        for (_, y, n) in scene.children {
            assert_eq!(n.size().1 > 2, playing);
            assert_eq!(y + n.size().1, 18);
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
                    assert_eq!(
                        friday_panel(&p, &h.activities, &s.live.friday).is_some(),
                        !inline
                    );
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
            let (kind, anchor) =
                friday_panel(&p, &h.activities, &s.live.friday).ok_or("FRIDAY's card")?;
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
    meeting.meetings(vec![(now + 240_000, "Design review".into())]);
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
        let (card, hits) = shelf_card(&ui, &s, &h.activities.shelf(0))?;
        let (cw, ch) = card.size();
        assert_eq!(hits.len(), 1 + 2 * files.len());
        for (_, [x, y, w, h]) in &hits {
            assert!(*x >= 18 && x + w <= cw - 18 && *y >= 18 && y + h <= ch - 18);
        }
        for (i, pair) in hits[1..].chunks(2).enumerate() {
            let ([xx, ..], [rx, _, rw, _]) = (pair[0].1, pair[1].1);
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
