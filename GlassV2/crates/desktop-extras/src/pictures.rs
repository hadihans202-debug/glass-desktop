//! Hidden renders for the owner's review. Synthetic wallpapers and fixtures only:
//! no screen capture, no real files, names or device details.
use crate::{Act, Frame, Look, MARGIN, Result, about::Specs, menu, sheets, stacks};
use glass_ui::{Node, Paint, Ui};
use std::path::Path;

/// A calm synthetic wallpaper and its mean colour (the glass rule's input).
pub fn wallpaper(w: u32, h: u32, dark: bool) -> Result<(Node, u32)> {
    let (top, bottom, glow): ([f32; 3], [f32; 3], [f32; 3]) = if dark {
        ([16., 20., 52.], [44., 28., 80.], [90., 70., 160.])
    } else {
        ([186., 222., 246.], [246., 234., 210.], [255., 246., 226.])
    };
    let mut bgra = Vec::with_capacity((w * h * 4) as usize);
    let mut sum = [0f64; 3];
    for y in 0..h {
        for x in 0..w {
            let t = y as f32 / h as f32;
            let (dx, dy) = (x as f32 / w as f32 - 0.7, t - 0.3);
            let g = (-(dx * dx * 6. + dy * dy * 10.)).exp() * 0.55;
            let noise = ((x * 3121 + y * 113 + x * y * 13) % 7) as f32 - 3.;
            let c: [u8; 3] = std::array::from_fn(|i| {
                let base = top[i] + (bottom[i] - top[i]) * t;
                (base + (glow[i] - base) * g + noise).clamp(0., 255.) as u8
            });
            for i in 0..3 {
                sum[i] += f64::from(c[i]);
            }
            bgra.extend([c[2], c[1], c[0], 255]);
        }
    }
    let n = f64::from(w * h);
    let mean = sum.map(|v| (v / n) as u32);
    let node = Node::leaf(
        w,
        h,
        Paint::Image {
            width: w,
            height: h,
            bgra: bgra.into(),
        },
    )?;
    Ok((node, mean[0] << 16 | mean[1] << 8 | mean[2]))
}
fn save(ui: &Ui, dir: &Path, name: &str, scene: &Node, scale: u32, crop: u32) -> Result<()> {
    let (w, h) = scene.size();
    let (pw, ph) = ((w * scale + 50) / 100, (h * scale + 50) / 100);
    let mut px = ui.offscreen(scene, scale)?;
    if px.len() != (pw * ph * 4) as usize {
        return Err("picture size".into());
    }
    let c = crop * scale / 100;
    let (cw, ch) = (pw - 2 * c, ph - 2 * c);
    if c > 0 {
        px = (c..c + ch)
            .flat_map(|y| {
                let start = ((y * pw + c) * 4) as usize;
                px[start..start + (cw * 4) as usize].to_vec()
            })
            .collect();
    }
    glass_ui::diagnostics::png(&dir.join(format!("{name}.png")), cw, ch, px)?;
    Ok(())
}
/// The node over a wallpaper with `pad` around it.
fn scene(node: Node, dark: bool, pad: u32) -> Result<Node> {
    let (w, h) = node.size();
    let (wall, _) = wallpaper(w + 2 * pad, h + 2 * pad, dark)?;
    Ok(Node::leaf(w + 2 * pad, h + 2 * pad, Paint::Empty)?
        .with_children(vec![(0, 0, wall), (pad, pad, node)])?)
}
fn key_of(f: &Frame, act: Act) -> Option<usize> {
    f.hits.iter().find(|h| h.2 == act).map(|h| h.0)
}
fn tone(dark: bool) -> Result<u32> {
    Ok(wallpaper(64, 40, dark)?.1)
}

pub fn run(dir: &Path) -> Result<usize> {
    std::fs::create_dir_all(dir)?;
    let ui = Ui::new()?;
    let specs = Specs::fixture();
    let files = stacks::fixture();
    let piles = stacks::group(&files, false);
    let mut count = 0;
    for dark in [false, true] {
        let wall = if dark { "dark" } else { "bright" };
        let look = Look::new(|_| None, tone(dark)?);
        // The desktop menu opened at each edge and corner of a 1280 x 800 screen.
        let items = menu::desktop(true, true);
        let first = menu::render(&ui, look, &items, menu::DESKTOP_WIDTH, None)?;
        let (fw, fh) = first.tree.size();
        let plate = [(fw - 2 * MARGIN) as i32, (fh - 2 * MARGIN) as i32];
        let (sw, sh) = (1280u32, 800u32);
        let m = MARGIN as i32;
        for (name, x, y) in [
            ("tl", 2, 2),
            ("top", 640, 2),
            ("tr", 1277, 2),
            ("left", 2, 400),
            ("right", 1277, 400),
            ("bl", 2, 797),
            ("bottom", 640, 797),
            ("br", 1277, 797),
        ] {
            let ([ox, oy], _) = menu::place([x, y], plate, m, [0, 0, sw as i32, sh as i32]);
            // Canvas with room for the shadow margin, cropped back to the screen.
            let (wall_node, _) = wallpaper(sw + 2 * MARGIN, sh + 2 * MARGIN, dark)?;
            let pointer = Node::leaf(
                12,
                12,
                Paint::Rect {
                    argb: 0xccffffff,
                    radius: 6.,
                    border: Some(0xff000000),
                },
            )?;
            let canvas = Node::leaf(sw + 2 * MARGIN, sh + 2 * MARGIN, Paint::Empty)?
                .with_children(vec![
                    (0, 0, wall_node),
                    ((ox + m) as u32, (oy + m) as u32, first.tree.clone()),
                    ((x + m - 6) as u32, (y + m - 6) as u32, pointer),
                ])?;
            save(
                &ui,
                dir,
                &format!("menu-edge-{name}-{wall}"),
                &canvas,
                100,
                MARGIN,
            )?;
            count += 1;
        }
        for scale in [100, 200] {
            let mut shot = |name: &str, node: Node| -> Result<()> {
                save(
                    &ui,
                    dir,
                    &format!("{name}-{wall}-{scale}"),
                    &scene(node, dark, 24)?,
                    scale,
                    0,
                )?;
                count += 1;
                Ok(())
            };
            let hover = key_of(&first, Act::Wallpaper);
            shot(
                "menu",
                menu::render(&ui, look, &items, menu::DESKTOP_WIDTH, hover)?.tree,
            )?;
            let logo_items = menu::logo(&specs, "12 downloads · call · 12 file copies · recording");
            let logo = menu::render(&ui, look, &logo_items, menu::LOGO_WIDTH, None)?;
            let hover = key_of(&logo, Act::Lock);
            shot(
                "logo-menu",
                menu::render(&ui, look, &logo_items, menu::LOGO_WIDTH, hover)?.tree,
            )?;
            // Restart held for 0.33 s of its 0.6 s: the ring is half full.
            let held = key_of(&logo, Act::Restart);
            shot(
                "logo-menu-hold",
                menu::render_held(
                    &ui,
                    look,
                    &logo_items,
                    menu::LOGO_WIDTH,
                    held,
                    held.map(|k| (k, 0.55)),
                )?
                .tree,
            )?;
            // Shut Down held: the little lid half way, and shut with its glow.
            let held = key_of(&logo, Act::ShutDown);
            for (name, now) in [("logo-menu-lid", 280), ("logo-menu-lid-shut", 500)] {
                let mut lid = g14_model::lid::Lid::default();
                lid.press(0);
                let ring = held.map(|k| (k, now as f32 / menu::HOLD_MS as f32));
                let width = menu::LOGO_WIDTH;
                let frame = menu::render_held(&ui, look, &logo_items, width, held, ring)?;
                let picture = menu::lid_picture(&lid, now, scale as f32 / 100.)?;
                shot(name, menu::with_lid(frame, picture)?.tree)?;
            }
            // Windows has an update staged: the power row offers to install it.
            let pending = Specs {
                update_pending: true,
                ..specs.clone()
            };
            shot(
                "logo-menu-update",
                menu::render(&ui, look, &menu::logo(&pending, ""), menu::LOGO_WIDTH, None)?.tree,
            )?;
            // Right-click on a fanned file, hovering the only way to trash it.
            let file = menu::file(true);
            let first = menu::render(&ui, look, &file, menu::DESKTOP_WIDTH, None)?;
            let hover = key_of(&first, Act::Recycle);
            shot(
                "file-menu",
                menu::render(&ui, look, &file, menu::DESKTOP_WIDTH, hover)?.tree,
            )?;
            shot(
                "stacks-note",
                stacks::render_note(
                    &ui,
                    look,
                    &files,
                    &piles,
                    Some(0),
                    None,
                    620,
                    Some("Couldn't move to Recycle Bin"),
                )?
                .tree,
            )?;
            shot("about", sheets::about(&ui, look, &specs, None, None)?.tree)?;
            let laptop = crate::laptop::Laptop::new(2., sheets::accent(), true);
            for (name, hover) in [("about-laptop", None), ("about-chip", Some(120))] {
                let frame = sheets::about(&ui, look, &specs, hover, Some(&laptop))?;
                shot(name, frame.tree)?;
            }
            for (name, over) in [("about-apart", None), ("about-apart-fans", Some(5))] {
                let mut laptop = crate::laptop::Laptop::new(2., sheets::accent(), true);
                laptop.toggle();
                laptop.step(1.);
                laptop.focus(over.and_then(|i| laptop.boxes().get(i).map(|b| b.0)));
                let frame = sheets::about(&ui, look, &specs, None, Some(&laptop))?;
                shot(name, frame.tree)?;
            }
            shot("whats-new", sheets::whats_new(&ui, look, None)?.tree)?;
            shot(
                "stacks",
                stacks::render(&ui, look, &files, &piles, None, None, 620)?.tree,
            )?;
            let open = stacks::render(&ui, look, &files, &piles, Some(0), None, 620)?;
            let hover = open
                .hits
                .iter()
                .find(|h| h.2 == Act::File(piles[0].1[2]))
                .map(|h| h.0);
            shot(
                "stacks-fan",
                stacks::render(&ui, look, &files, &piles, Some(0), hover, 620)?.tree,
            )?;
        }
    }
    Ok(count)
}

/// Every glyph used, for a font check (dev aid, not an owner picture).
pub fn glyphs(dir: &Path) -> Result<()> {
    let ui = Ui::new()?;
    let list = [
        '\u{e8f4}', '\u{e8a5}', '\u{e77f}', '\u{e91b}', '\u{e8a9}', '\u{e81e}', '\u{eca5}',
        '\u{e7f4}', '\u{e713}', '\u{e719}', '\u{e895}', '\u{e9d9}', '\u{e790}', '\u{e734}',
        '\u{e711}', '\u{f3b1}', '\u{e708}', '\u{e777}', '\u{e7e8}', '\u{e73e}', '\u{e7f8}',
        '\u{e950}', '\u{e7fc}', '\u{e964}', '\u{e945}', '\u{e8a1}', '\u{ea8f}', '\u{e72e}',
        '\u{e714}', '\u{e8d6}', '\u{e7b8}', '\u{ecaa}', '\u{e71b}', '\u{e8b7}', '\u{e7c3}',
    ];
    let mut kids = vec![];
    for (i, g) in list.iter().enumerate() {
        let (x, y) = ((i as u32 % 9) * 90, (i as u32 / 9) * 60);
        kids.push((x + 8, y + 4, ui.symbol(*g, 24., 0xff000000)?));
        kids.push((
            x + 8,
            y + 36,
            ui.label(&format!("{:x}", *g as u32), 11., 400, 80, false, 0xff444444)?,
        ));
    }
    let node = Node::leaf(
        810,
        240,
        Paint::Rect {
            argb: 0xffffffff,
            radius: 0.,
            border: None,
        },
    )?
    .with_children(kids)?;
    save(&ui, dir, "glyphs", &node, 100, 0)
}
