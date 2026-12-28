use super::*;
use glass_core::dock::{Edge, Fixed};
use glass_sys::pilot_data::Image;
use glass_ui::{Appear, Material, Paint};

/// The whole dock, for its entrance after a fullscreen app leaves.
pub(super) const ROOT: usize = 2;
pub(super) const PLATE: usize = 4 * SEPARATOR;
pub(super) const PAD: u32 = 9;
/// Key base of the divider in front of a slot (`SEPARATOR + slot id`); its line inside,
/// which follows the magnify spread, is `2 * SEPARATOR + slot id`.
pub(super) const SEPARATOR: usize = 1 << 20;
/// Key base of a running app's dot inside its holder (`slot id + 1`): it rides along with
/// its icon's magnify spread.
pub(super) const DOT: usize = 3 * SEPARATOR;
/// Key base of the glow under an app's icon, clear until a file it opens is dragged over it.
pub(super) const LIT: usize = 8 * SEPARATOR;
pub(super) const GLOW: u32 = 0x73ff_ffff;
/// Key base of the strip round a divider (`SPLIT + slot id`): it answers the pointer itself, so
/// what lights up is what a click there acts on.
pub(super) const SPLIT: usize = 9 * SEPARATOR;
/// Key bases of the download bar on an icon: its track, and in it the fill (size known) or the
/// sliding segment. Two layers, so a loop leaves with the segment it moves.
const BAR: usize = 5 * SEPARATOR;
/// Key bases of what a folder's look adds to its tile (`folder::LAYERS` of them).
pub(super) const WORN: usize = 10 * SEPARATOR;
/// The key of layer `n` of a look on the tile `id`.
pub(super) fn worn(id: usize) -> impl Fn(usize) -> usize {
    move |n| WORN + n * SEPARATOR + id
}
/// The side of a tile's coloured face, in a tile of `n` DIP.
pub(super) fn face(n: u32) -> u32 {
    n - 4
}
/// Key bases of the speaker on an icon (sound.rs): heard, and muted. `CHIP` on top: the layer
/// inside, which pops.
pub(super) const PLAYS: usize = (10 + folder::LAYERS) * SEPARATOR;
pub(super) const MUTED: usize = PLAYS + SEPARATOR;
pub(super) const CHIP: usize = 2 * SEPARATOR;
pub(super) const FILL: usize = 6 * SEPARATOR;
pub(super) const SLIDE: usize = 7 * SEPARATOR;
pub(super) struct Frame {
    pub tree: Node,
    pub areas: Vec<(usize, [u32; 4])>,
}
fn rect(w: u32, h: u32, color: u32, r: f32, rim: Option<u32>) -> Result<Node> {
    Ok(Node::leaf(
        w,
        h,
        Paint::Rect {
            argb: color,
            radius: r,
            border: rim,
        },
    )?
    .continuous(true))
}
fn center(size: u32, node: Node) -> (u32, u32, Node) {
    let (w, h) = node.size();
    (size.saturating_sub(w) / 2, size.saturating_sub(h) / 2, node)
}
pub(super) fn symbol(key: &Key) -> (char, u32) {
    match key {
        Key::Fixed(Fixed::Apps) => ('\u{e71d}', 0xff5964cb),
        Key::Fixed(Fixed::Mission) => ('\u{e7c4}', 0xff2376cd),
        Key::Fixed(Fixed::Games) => ('\u{e7fc}', 0xffa43e97),
        Key::Fixed(Fixed::Downloads) => ('\u{e896}', 0xff198bc6),
        Key::Fixed(Fixed::Control) => ('\u{e713}', 0xff58647a),
        Key::Fixed(Fixed::Trash) => ('\u{e74d}', 0xff768091),
        Key::Folder(_) => ('\u{e8b7}', 0xff278ccb),
        _ => ('\u{e737}', 0xff546984),
    }
}
/// The longest side of a tile's art in pixels: the biggest Dock draws 136 at 200%.
const ART: u32 = 128;
/// A shell icon made ready for a tile: premultiplied, without its transparent padding (the aspect
/// ratio of the visible ink stays) and no larger than `ART`.
pub(super) fn crop(mut src: Image) -> Option<Image> {
    let pixels = src.pixels.as_chunks::<4>().0;
    // The shell hands some icons over with straight alpha. Drawn as premultiplied, their soft
    // edge pixels keep their whole colour and shine as a ragged light line.
    if pixels.iter().any(|p| p[..3].iter().any(|c| *c > p[3])) {
        let by = |c: u8, a: u8| ((u32::from(c) * u32::from(a) + 127) / 255) as u8;
        src.pixels = pixels
            .iter()
            .flat_map(|&[b, g, r, a]| [by(b, a), by(g, a), by(r, a), a])
            .collect();
    }
    let w = src.width;
    let (mut left, mut top, mut right, mut bottom) = (w, src.height, 0, 0);
    for (i, p) in src.pixels.as_chunks::<4>().0.iter().enumerate() {
        if p[3] < 12 {
            continue;
        }
        let (x, y) = (i as u32 % w, i as u32 / w);
        left = left.min(x);
        top = top.min(y);
        right = right.max(x + 1);
        bottom = bottom.max(y + 1);
    }
    if right <= left {
        return None;
    }
    let mut pixels = Vec::new();
    for y in top..bottom {
        pixels.extend_from_slice(
            &src.pixels[((y * w + left) * 4) as usize..((y * w + right) * 4) as usize],
        );
    }
    Some(shrink(Image {
        width: right - left,
        height: bottom - top,
        pixels: pixels.into(),
    }))
}
/// Each pixel is the mean of all it covers, parts of source pixels included: drawing a large icon
/// small skips pixels and leaves steps on its curves.
fn shrink(src: Image) -> Image {
    let (w, h) = (src.width, src.height);
    let long = w.max(h);
    if long <= ART {
        return src;
    }
    // Under each new pixel: the old ones and their shares.
    let under = |from: u32, to: u32| -> Vec<Vec<(u32, f32)>> {
        let k = from as f32 / to as f32;
        let part = |i: u32| {
            let (a, b) = (i as f32 * k, (i + 1) as f32 * k);
            (a as u32..(b.ceil() as u32).min(from))
                .map(|p| (p, (b.min(p as f32 + 1.) - a.max(p as f32)) / k))
                .collect()
        };
        (0..to).map(part).collect()
    };
    let to = |side: u32| (side * ART / long).max(1);
    let (columns, rows) = (under(w, to(w)), under(h, to(h)));
    let mut pixels = Vec::with_capacity(columns.len() * rows.len() * 4);
    for row in &rows {
        for column in &columns {
            let mut sum = [0f32; 4];
            for &(y, a) in row {
                for &(x, b) in column {
                    let at = ((y * w + x) * 4) as usize;
                    for (s, c) in sum.iter_mut().zip(&src.pixels[at..at + 4]) {
                        *s += f32::from(*c) * a * b;
                    }
                }
            }
            pixels.extend(sum.map(|v| v.round() as u8));
        }
    }
    Image {
        width: to(w),
        height: to(h),
        pixels: pixels.into(),
    }
}
#[test]
fn icon_edges_are_smooth_and_never_brighter_than_the_icon() {
    // A red disc of 240 px in a 256 px icon with straight alpha, white where it is clear.
    let soft = |i: u32| {
        let (x, y) = ((i % 256) as f32 - 127.5, (i / 256) as f32 - 127.5);
        ((120.5 - x.hypot(y)).clamp(0., 1.) * 255.) as u8
    };
    let pixels = (0..256 * 256).flat_map(|i| match soft(i) {
        0 => [255, 255, 255, 0],
        a => [40, 40, 220, a],
    });
    let art = crop(Image {
        width: 256,
        height: 256,
        pixels: pixels.collect(),
    })
    .expect("art");
    assert_eq!((art.width, art.height), (ART, ART));
    let all = art.pixels.as_chunks::<4>().0;
    for p in all {
        let [b, _, r, a] = p.map(i32::from);
        assert!((r - a * 220 / 255).abs() <= 2 && (b - a * 40 / 255).abs() <= 2);
    }
    // Round, to a part of a pixel, on every row.
    for (y, row) in all.chunks(ART as usize).enumerate() {
        let half = ART as f32 / 2.;
        let wide = row.iter().map(|p| f32::from(p[3]) / 255.).sum::<f32>();
        let up = y as f32 + 0.5 - half;
        let want = 2. * (half * half - up * up).sqrt();
        assert!((3..125).contains(&y).then(|| (wide - want).abs() < 0.6) != Some(false));
    }
    // One that is premultiplied already, and small enough, is left as it is.
    let ready = Image {
        width: 2,
        height: 1,
        pixels: [9, 9, 9, 20, 0, 0, 200, 255].into(),
    };
    let same = ready.pixels.clone();
    assert_eq!(crop(ready).expect("art").pixels, same);
}
fn download_disc(size: u32, tint: u32) -> Result<Node> {
    let pixels = size * 3;
    let mut bgra = Vec::new();
    let radius = pixels as f32 / 2.;
    for y in 0..pixels {
        for x in 0..pixels {
            let (dx, dy) = (x as f32 + 0.5 - radius, y as f32 + 0.5 - radius);
            let d = dx.hypot(dy);
            let color = if dx >= 0. && dy <= 0. && (radius - 6.0..radius - 1.).contains(&d) {
                0xff1686ff
            } else if d > radius - 2. {
                0xdaedf4ff
            } else {
                0xf0000000 | tint
            };
            let a = ((color >> 24) as f32 * (radius + 0.5 - d).clamp(0., 1.)) as u32;
            for c in color.to_le_bytes().iter().take(3) {
                bgra.push((u32::from(*c) * a / 255) as u8)
            }
            bgra.push(a as u8);
        }
    }
    Ok(Node::leaf(
        size,
        size,
        Paint::Image {
            width: pixels,
            height: pixels,
            bgra: bgra.into(),
        },
    )?)
}
/// 4 DIP high; a segment is 40% of the track and rests in its middle (`Loop::Slide`).
fn download_bar(id: usize, w: u32, known: Option<f32>) -> Result<Node> {
    let part = |w, argb| {
        Node::leaf(
            w,
            4,
            Paint::Rect {
                argb,
                radius: 2.,
                border: None,
            },
        )
    };
    let blue = glass_sys::tint::hue(0xff1686ff, 0xffffffff);
    let inside = match known {
        Some(f) => (0, 0, part(w, blue)?.filled(f)?.keyed(FILL + id)),
        None => {
            let seg = w * 2 / 5;
            ((w - seg) / 2, 0, part(seg, blue)?.keyed(SLIDE + id))
        }
    };
    Ok(part(w, 0x78000000)?
        .keyed(BAR + id)
        .with_children(vec![inside])?)
}
/// `on`: the plate's tone. An icon as light (or dark) as it gets its own contact shadow.
fn tile(ui: &Ui, s: &Slot, n: u32, tint: u32, on: glass_ui::Tone) -> Result<Node> {
    let inner = face(n);
    let art = if let Some(img) = &s.image {
        let lifted = glass_ui::lift_icon(&img.pixels, img.width as usize, img.height as usize, on);
        let m = img.width.max(img.height);
        Node::leaf(
            (img.width * inner / m).max(1),
            (img.height * inner / m).max(1),
            Paint::Image {
                width: img.width,
                height: img.height,
                bgra: lifted.map_or_else(|| img.pixels.clone(), Into::into),
            },
        )?
    } else {
        let (code, color) = symbol(&s.item.key);
        let (size, radius) = (inner as f32 * 0.57, inner as f32 * 0.26);
        let mut on_face = vec![];
        if s.look.symbol().is_none() {
            let icon = ui.symbol(code, size, 0xffffffff)?.keyed(s.id + 3);
            on_face.push(center(inner, folder::fading(icon)));
        }
        on_face.extend(folder::worn(
            ui,
            s.look,
            (inner, radius),
            (size, 0xffffffff),
            s.turn,
            worn(s.id),
        )?);
        let color = folder::colour(s.look).unwrap_or(color);
        rect(inner, inner, color, radius, Some(0x55ffffff))?
            .tint_duration(folder::MELT)
            .with_children(on_face)?
    };
    let mut parts = vec![];
    if matches!(s.item.key, Key::App(_)) {
        let glow = rect(n, n, 0x00ff_ffff, n as f32 * 0.26, None)?;
        parts.push((0, 0, glow.keyed(LIT + s.id)));
    }
    parts.push(center(n, art.keyed(s.id + 4)));
    if let Some(known) = s.bar {
        let w = n * 62 / 100;
        parts.push(((n - w) / 2, n - 7, download_bar(s.id, w, known)?));
    }
    // Gated here too, so the switch takes the ring off at once.
    if s.downloading && glass_sys::tint::dock_download() {
        let size = (n * 36 + 50) / 100;
        parts.push((
            n - size,
            n - size,
            download_disc(size, tint)?.keyed(s.id + 7),
        ));
    }
    if let Some(chip) = sound::chip(ui, s.sound, s.id)? {
        parts.push((0, 0, chip));
    }
    if s.calm {
        let g = ui.symbol('\u{ec0a}', 11., 0xff062816)?;
        let (w, h) = g.size();
        let leaf = rect(18, 18, 0xff22d47b, 9., Some(0x55ffffff))?.with_children(vec![(
            18u32.saturating_sub(w) / 2,
            18u32.saturating_sub(h) / 2,
            g.keyed(s.id + 9),
        )])?;
        parts.push((
            0,
            n - 18,
            leaf.keyed(s.id + 8)
                .entering(Appear {
                    ms: 520.,
                    offset: [20., -22.],
                    scale: 0.5,
                    curve: glass_ui::Curve::Enter,
                    ..Appear::ENTER
                })
                .leaving(Appear {
                    ms: 260.,
                    offset: [16., 10.],
                    scale: 0.7,
                    ..Appear::EXIT
                }),
        ));
    }
    if s.badge > 0 {
        let count = if s.badge > 99 {
            "99+".to_owned()
        } else {
            s.badge.to_string()
        };
        let label = ui.label(&count, 11., 650, 26, true, 0xffffffff)?;
        let (w, h) = label.size();
        let width = (w + 8).max(18);
        let height = (h + 2).max(18);
        let badge =
            rect(width, height, 0xffed372f, 9., Some(0x88ffffff))?.with_children(vec![(
                (width - w) / 2,
                (height - h) / 2,
                label.keyed(s.id + 5),
            )])?;
        // Pops in after the icon starts its swing (`Host::bell`).
        let pop = Appear {
            ms: 220.,
            delay: 150.,
            scale: 0.4,
            ..Appear::ENTER
        };
        parts.push((
            n - width,
            0,
            badge.keyed(s.id + 6).entering(pop).leaving(Appear {
                scale: 0.6,
                ..Appear::EXIT
            }),
        ));
    }
    Ok(Node::leaf(n, n, Paint::Empty)?
        .keyed(s.id + 2)
        .with_children(parts)?)
}
/// The line between the groups, against a dark or a light plate.
fn separator(ground: u32) -> u32 {
    if glass_core::luminance(ground) > 0.32 {
        0x5018203a
    } else {
        0x50ffffff
    }
}
#[test]
fn the_separator_shows_on_either_plate() {
    let [dark, light] =
        [glass_ui::Tone::Dark, glass_ui::Tone::Light].map(|t| separator(t.ground()));
    assert_eq!(dark, 0x50ffffff);
    assert!(glass_core::luminance(light) < 0.05);
}
/// Slot spacing: icons shrink to fit the screen, down to a 36 px floor (a badge still fits);
/// past that the dock runs longer than the screen instead of vanishing (V1 L94).
fn pitch(size: u32, limit: u32, count: usize) -> u32 {
    (size + 10)
        .min(limit.saturating_sub(2 * PAD) / (count as u32 + 2))
        .max(36)
}
#[test]
fn crowded_dock_shrinks_to_a_floor() {
    assert_eq!(pitch(48, 1920, 10), 58);
    assert_eq!(pitch(48, 1920, 40), 45);
    assert_eq!(pitch(48, 1920, 200), 36);
}
// Keep a small reserve for app arrivals. Moving the HWND to recenter on
// every slot change bypasses the layout spring and jumps by half a slot.
fn reserve_span(needed: u32, pitch: u32, limit: u32, previous: u32) -> u32 {
    if (needed..=needed + 4 * pitch).contains(&previous) && previous <= limit {
        return previous;
    }
    (needed + 2 * pitch).min(limit).max(needed)
}
#[test]
fn entering_and_leaving_apps_keep_the_same_host_origin() {
    let span = reserve_span(720, 58, 1440, 0);
    for count in [1, 2, 1, 0, -1, -2] {
        let needed = (720 + 58 * count) as u32;
        assert_eq!(reserve_span(needed, 58, 1440, span), span);
    }
    assert_eq!(reserve_span(720, 58, 750, 0), 750);
    assert_eq!(reserve_span(720, 58, 1440, 1420), span);
}
pub(super) fn frame(
    ui: &Ui,
    slots: &[Slot],
    size: u32,
    edge: Edge,
    limit: u32,
    material: Material,
    wallpaper: u32,
) -> Result<Frame> {
    layout(ui, slots, (size, material, wallpaper), edge, limit, None, 0)
}
pub(super) fn layout(
    ui: &Ui,
    slots: &[Slot],
    (size, material, wallpaper): (u32, Material, u32),
    edge: Edge,
    limit: u32,
    prior: Option<u32>,
    // Empty DIP under a bottom Dock, down to the screen edge: the tiles answer there too.
    foot: u32,
) -> Result<Frame> {
    let vertical = edge != Edge::Bottom;
    let axes = |x, y| if vertical { (y, x) } else { (x, y) };
    let pitch = pitch(size, limit, slots.len());
    let n = size.min(pitch - 4);
    let length = slots.len() as u32 * pitch + 2 * PAD;
    let head = n + 12;
    let start = if edge == Edge::Left { 0 } else { head };
    // Reserve the bulge in the transparent host only. The glass itself hugs the slots.
    let over = (pitch as f32 * 0.6).ceil() as u32;
    let needed = length + 2 * over + 48;
    let span = prior.map_or(needed, |old| reserve_span(needed, pitch, limit, old));
    let over = over + (span - needed) / 2;
    let (w, h) = axes(length, n + 18);
    let (x, y) = axes(24 + over, start);
    let tint = glass_core::glass_fill(material.wash, wallpaper, material.frosted);
    // (`wallpaper` is the ground tone the plate goes by.)
    let on = if wallpaper == glass_ui::Tone::Light.ground() {
        glass_ui::Tone::Light
    } else {
        glass_ui::Tone::Dark
    };
    let glass = rect(w, h, tint, 22., Some(0x32ffffff))?
        .keyed(PLATE)
        .material(material);
    // Layout FLIP belongs to the holder. Magnification owns the inner transform.
    let holder = Node::leaf(w, h, Paint::Empty)?
        .keyed(1)
        .with_children(vec![(0, 0, glass)])?;
    let mut children = vec![(x, y, holder)];
    let mut areas = Vec::new();
    for (index, slot) in slots.iter().enumerate() {
        let a = 24 + PAD + over + index as u32 * pitch;
        let (x, y) = axes(a, start);
        let (aw, ah) = axes(pitch, n + 18 + foot);
        areas.push((slot.id, [x, y, aw, ah]));
        let (x, y) = axes(a + (pitch - n) / 2, start + 9);
        // A new app grows in from 0.6 and a closed one shrinks out while the rest close up.
        children.push((
            x,
            y,
            Node::leaf(n, n, Paint::Empty)?
                .keyed(slot.id)
                .entering(Appear {
                    ms: 220.,
                    scale: 0.6,
                    ..Appear::ENTER
                })
                .leaving(Appear {
                    ms: 150.,
                    scale: 0.6,
                    ..Appear::EXIT
                })
                .with_children(vec![(0, 0, tile(ui, slot, n, tint, on)?)])?,
        ));
        if slot.item.running() {
            let (x, y) = axes(
                a + pitch / 2 - 3,
                start + if edge == Edge::Left { 2 } else { n + 10 },
            );
            let dot = running_dot(wallpaper)?.keyed(DOT + slot.id);
            children.push((
                x,
                y,
                Node::leaf(6, 6, Paint::Empty)?
                    .keyed(slot.id + 1)
                    .with_children(vec![(0, 0, dot)])?
                    .entering(Appear {
                        ms: 160.,
                        scale: 0.3,
                        ..Appear::ENTER
                    })
                    .leaving(Appear {
                        scale: 0.3,
                        ..Appear::EXIT
                    }),
            ));
        }
        if index > 0
            && (matches!(slot.item.key, Key::Fixed(Fixed::Downloads))
                || (!slot.item.pinned && slots[index - 1].item.pinned))
        {
            let (x, y) = axes(a, start + 15);
            let (w, h) = axes(1, n - 12);
            // Keyed so a separator fades with the group it divides instead of popping.
            children.push((
                x,
                y,
                Node::leaf(w, h, Paint::Empty)?
                    .keyed(SEPARATOR + slot.id)
                    .with_children(vec![(
                        0,
                        0,
                        rect(w, h, separator(wallpaper), 0., None)?.keyed(2 * SEPARATOR + slot.id),
                    )])?,
            ));
        }
    }
    let (w, h) = axes(span, n + 18 + head + foot);
    Ok(Frame {
        tree: Node::leaf(w, h, Paint::Empty)?
            .transparent()
            .keyed(ROOT)
            .with_children(children)?,
        areas,
    })
}
#[test]
fn shell_padding() {
    let mut pixels = vec![0; 64];
    pixels[23] = 255;
    pixels[27] = 255;
    let image = Image {
        pixels: pixels.into(),
        width: 4,
        height: 4,
    };
    assert_eq!(
        crop(image).map(|x| (x.width, x.height, x.pixels.len())),
        Some((2, 1, 8))
    );
}

/// A filled 4 DIP dot in the plate's ink. Its faint 1 DIP halo in the other tone cannot be seen on
/// that plate; it keeps the dot visible over a window nobody may look at (`ground`).
fn running_dot(ground: u32) -> Result<Node> {
    let (dark, light) = (0x10141c, 0xffffff);
    let (ink, halo) = if glass_core::luminance(ground) > 0.32 {
        (dark, light)
    } else {
        (light, dark)
    };
    rect(6, 6, 0x59000000 | halo, 3., None)?
        .with_children(vec![(1, 1, rect(4, 4, 0xff000000 | ink, 2., None)?)])
        .map_err(Into::into)
}

#[test]
fn the_running_mark_is_a_filled_dot() -> Result<()> {
    use glass_ui::Tone::{Dark, Light};
    let ui = Ui::new_proof()?;
    for (tone, plate) in [(Dark, 0xff24262b), (Light, 0xfffafafa)] {
        for behind in [plate, 0xff24262b, 0xfffafafa] {
            let tree = rect(8, 8, behind, 0., None)?.with_children(vec![(
                1,
                1,
                running_dot(tone.ground())?,
            )])?;
            let pixels = ui.offscreen(&tree, 200)?;
            let level = |x: usize, y: usize| i32::from(pixels[(y * 16 + x) * 4 + 1]);
            let ink = level(8, 8);
            assert_eq!(ink > 128, tone == Dark);
            // One colour from side to side, no outline of another one ...
            for i in 5..11 {
                assert!((level(i, 8) - ink).abs() < 8 && (level(8, i) - ink).abs() < 8);
            }
            // ... round, and seen on the other tone too.
            assert!((level(4, 4) - ink).abs() > 40, "a square");
            let edge = level(2, 8);
            assert!((edge - ink).abs() > 40, "{tone:?} over {behind:x}: {edge}");
            if behind == plate {
                assert!((edge - level(0, 0)).abs() < 12, "a ring");
            }
        }
    }
    Ok(())
}

#[test]
fn download_indicator_follows_the_switch() -> Result<()> {
    use glass_sys::tint;
    fn count(n: &Node) -> usize {
        1 + n.children().iter().map(count).sum::<usize>()
    }
    let ui = Ui::new_proof()?;
    let mut slots = crate::Cache::default().slots(
        glass_core::dock::FIXED
            .into_iter()
            .map(|k| glass_core::dock::Item {
                key: Key::Fixed(k),
                pinned: true,
                windows: vec![],
            })
            .collect(),
        &Default::default(),
    );
    let nodes = |slots: &[crate::Slot]| -> Result<usize> {
        let f = frame(
            &ui,
            slots,
            48,
            Edge::Bottom,
            900,
            Default::default(),
            0x182233,
        )?;
        Ok(count(&f.tree))
    };
    let plain = nodes(&slots)?;
    slots[3].downloading = true;
    assert!(nodes(&slots)? > plain);
    tint::force_switches(Some(tint::MONO));
    let off = nodes(&slots);
    tint::force_switches(None);
    assert_eq!(off?, plain);
    Ok(())
}

/// The only part of the Dock's window that is drawn and takes input (its window region): the
/// plate (the tiles' areas and its two ends) plus `lift` DIP on the side away from the screen
/// edge for magnified and hopping icons. The rest of the window passes clicks on.
pub(super) fn reach(
    areas: &[(usize, [u32; 4])],
    edge: Edge,
    lift: u32,
    [w, h]: [u32; 2],
) -> [u32; 4] {
    let (mut l, mut t, mut r, mut b) = (w, h, 0, 0);
    for &(_, [x, y, a, c]) in areas {
        (l, t, r, b) = (l.min(x), t.min(y), r.max(x + a), b.max(y + c));
    }
    // 2 DIP for the rim's smoothing.
    let (end, out) = (PAD + 2, lift + 2);
    match edge {
        Edge::Bottom => (l, t, r) = (l.saturating_sub(end), t.saturating_sub(out), r + end),
        Edge::Left => (t, r, b) = (t.saturating_sub(end), r + out, b + end),
        Edge::Right => (t, l, b) = (t.saturating_sub(end), l.saturating_sub(out), b + end),
    }
    [l, t, r.min(w).saturating_sub(l), b.min(h).saturating_sub(t)]
}
/// The smallest rectangle holding both.
pub(super) fn union([x, y, w, h]: [u32; 4], [a, b, c, d]: [u32; 4]) -> [u32; 4] {
    let (l, t) = (x.min(a), y.min(b));
    [l, t, (x + w).max(a + c) - l, (y + h).max(b + d) - t]
}

#[test]
fn only_the_plate_and_its_lifted_icons_take_input() {
    let areas = [(8, [40, 60, 58, 66]), (16, [98, 60, 58, 66])];
    let size = [200, 126];
    assert_eq!(reach(&areas, Edge::Bottom, 0, size), [29, 58, 138, 68]);
    // Magnified: room above for the raised icons and a hop.
    assert_eq!(reach(&areas, Edge::Bottom, 13, size), [29, 45, 138, 81]);
    let left = [(8, [0, 40, 66, 58])];
    assert_eq!(reach(&left, Edge::Left, 13, [126, 140]), [0, 29, 81, 80]);
    let right = [(8, [60, 40, 66, 58])];
    assert_eq!(reach(&right, Edge::Right, 13, [126, 140]), [45, 29, 81, 80]);
    // While the plate shrinks, the old one is still drawn whole.
    assert_eq!(
        union([10, 20, 100, 50], [30, 10, 40, 50]),
        [10, 10, 100, 60]
    );
}

#[test]
fn the_bottom_edge_under_the_plate_belongs_to_its_icon() -> Result<()> {
    let ui = Ui::new_proof()?;
    let slots = crate::Cache::default().slots(
        glass_core::dock::FIXED
            .into_iter()
            .map(|k| glass_core::dock::Item {
                key: Key::Fixed(k),
                pinned: true,
                windows: vec![],
            })
            .collect(),
        &Default::default(),
    );
    let style = (48, Material::default(), 0x182233);
    let flush = layout(&ui, &slots, style, Edge::Bottom, 900, None, 0)?;
    let lifted = layout(&ui, &slots, style, Edge::Bottom, 900, None, 8)?;
    let (w, h) = flush.tree.size();
    assert_eq!(lifted.tree.size(), (w, h + 8));
    for ((_, a), (_, b)) in flush.areas.iter().zip(&lifted.areas) {
        assert_eq!([b[0], b[1], b[2], b[3]], [a[0], a[1], a[2], a[3] + 8]);
        assert_eq!(b[1] + b[3], h + 8, "down to the screen edge");
    }
    Ok(())
}

/// A white mark on a light plate is redrawn with its shadow; on a dark plate it stands as it is.
#[test]
fn a_white_icon_is_lifted_off_a_light_plate() -> Result<()> {
    use glass_ui::Tone;
    let ui = Ui::new_proof()?;
    let white: std::sync::Arc<[u8]> = (0..48 * 48usize)
        .flat_map(|i| {
            let inside = (12..36).contains(&(i % 48)) && (12..36).contains(&(i / 48));
            [if inside { 255 } else { 0 }; 4]
        })
        .collect::<Vec<u8>>()
        .into();
    let slot = Slot {
        id: 2000,
        item: glass_core::dock::Item {
            key: Key::Fixed(Fixed::Apps),
            pinned: true,
            windows: vec![],
        },
        image: Some(glass_sys::pilot_data::Image {
            width: 48,
            height: 48,
            pixels: white.clone(),
        }),
        badge: 0,
        calm: false,
        downloading: false,
        bar: None,
        sound: Default::default(),
        look: Default::default(),
        turn: 0,
        name: String::new(),
    };
    let drawn = |on| -> Result<bool> {
        let node = tile(&ui, &slot, 52, 0, on)?;
        fn find(n: &Node, was: &[u8]) -> bool {
            matches!(n.paint(), Paint::Image { bgra, .. } if bgra[..] != *was)
                || n.children().iter().any(|c| find(c, was))
        }
        Ok(find(&node, &white))
    };
    assert!(drawn(Tone::Light)? && !drawn(Tone::Dark)?);
    // A calmed app wears its leaf, and only then.
    let leaf = |calm| -> Result<bool> {
        let slot = Slot {
            calm,
            ..slot.clone()
        };
        Ok(tile(&ui, &slot, 52, 0, Tone::Dark)?.rect_of(2008).is_some())
    };
    assert!(leaf(true)? && !leaf(false)?);
    Ok(())
}
