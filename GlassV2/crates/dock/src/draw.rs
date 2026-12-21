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
fn symbol(key: &Key) -> (char, u32) {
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
// Ignore transparent shell padding but retain the aspect ratio of visible ink.
pub(super) fn crop(src: Image) -> Option<Image> {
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
    Some(Image {
        width: right - left,
        height: bottom - top,
        pixels: pixels.into(),
    })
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
fn tile(ui: &Ui, s: &Slot, n: u32, tint: u32) -> Result<Node> {
    let inner = n - 4;
    let art = if let Some(img) = &s.image {
        let m = img.width.max(img.height);
        Node::leaf(
            (img.width * inner / m).max(1),
            (img.height * inner / m).max(1),
            Paint::Image {
                width: img.width,
                height: img.height,
                bgra: img.pixels.clone(),
            },
        )?
    } else {
        let (code, color) = symbol(&s.item.key);
        let icon = ui.symbol(code, inner as f32 * 0.57, 0xffffffff)?;
        rect(inner, inner, color, inner as f32 * 0.26, Some(0x55ffffff))?
            .with_children(vec![center(inner, icon.keyed(s.id + 3))])?
    };
    let mut parts = vec![center(n, art.keyed(s.id + 4))];
    if s.downloading {
        let size = (n * 36 + 50) / 100;
        parts.push((
            n - size,
            n - size,
            download_disc(size, tint)?.keyed(s.id + 7),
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
    layout(ui, slots, (size, material, wallpaper), edge, limit, None)
}
pub(super) fn layout(
    ui: &Ui,
    slots: &[Slot],
    (size, material, wallpaper): (u32, Material, u32),
    edge: Edge,
    limit: u32,
    prior: Option<u32>,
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
    let glass = rect(w, h, tint, 22., Some(0x32ffffff))?
        .keyed(PLATE)
        .material(material)
        .icon_tint();
    // Layout FLIP belongs to the holder. Magnification owns the inner transform.
    let holder = Node::leaf(w, h, Paint::Empty)?
        .keyed(1)
        .with_children(vec![(0, 0, glass)])?;
    let mut children = vec![(x, y, holder)];
    let mut areas = Vec::new();
    for (index, slot) in slots.iter().enumerate() {
        let a = 24 + PAD + over + index as u32 * pitch;
        let (x, y) = axes(a, start);
        let (aw, ah) = axes(pitch, n + 18);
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
                .with_children(vec![(0, 0, tile(ui, slot, n, tint)?)])?,
        ));
        if slot.item.running() {
            let (x, y) = axes(
                a + pitch / 2 - 2,
                start + if edge == Edge::Left { 3 } else { n + 11 },
            );
            let dot = running_dot()?.keyed(DOT + slot.id);
            children.push((
                x,
                y,
                Node::leaf(4, 4, Paint::Empty)?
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
                        rect(w, h, 0x50ffffff, 0., None)?.keyed(2 * SEPARATOR + slot.id),
                    )])?,
            ));
        }
    }
    let (w, h) = axes(span, n + 18 + head);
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

// The glass can sit over a window with the opposite brightness to the wallpaper.
// Keep both tones in the same 4 DIP footprint, with a one-device-pixel rim.
fn running_dot() -> Result<Node> {
    rect(4, 4, 0xffffffff, 2., Some(0xff10141c))
}

#[test]
fn running_dot_survives_both_glass_extremes() -> Result<()> {
    let ui = Ui::new_proof()?;
    for background in [0xff24262b, 0xfffafafa] {
        let plate =
            rect(8, 8, background, 0., None)?.with_children(vec![(2, 2, running_dot()?)])?;
        let pixels = ui.offscreen(&plate, 200)?;
        let row = &pixels[(8 * 16 + 4) * 4..(8 * 16 + 12) * 4];
        let level = |x: usize| row[4 * x + 1];
        assert!(level(3) > 240 && level(4) > 240);
        assert!(level(0) < 95 && level(7) < 95);
    }
    Ok(())
}
