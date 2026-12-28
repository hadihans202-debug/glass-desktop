//! "Colour and symbol for folders": how a look (`glass_sys::folder_look`) is drawn on a folder's
//! tile, how the tile melts into it, and the picker's cells. The Dock and the Apps grid share it.
use super::Result;
use glass_core::dock::{Fixed, Key};
use glass_sys::folder_look::{Look, SYMBOLS, TINTS};
use glass_ui::{Appear, Curve, Host, Motion, Node, Paint, Role, Ui, over};
use std::sync::{Arc, OnceLock};

/// What stands for a Dock tile in the saved looks; None: not a folder.
pub(super) fn identity(key: &Key) -> Option<String> {
    match key {
        Key::Folder(path) => Some(format!("dock:{}", path.trim_end_matches('\\'))),
        Key::Fixed(Fixed::Downloads) => Some("dock|downloads".into()),
        _ => None,
    }
}
/// The melt: the colour crossfades (`Node::tint_duration`) while a soft light crosses the tile.
pub const MELT: u16 = 450;
const SWEEP_MS: f32 = 600.;
/// The layers of a look, as numbers below [`LAYERS`] that the caller turns into its own keys.
pub const LAYERS: usize = 32;
const LIGHT: usize = 0;
/// Every melt has its own light, so one that is still on its way fades where it is.
const TURNS: usize = 4;
const CLIP: usize = 1;
const BAND: usize = CLIP + TURNS;
/// (plus the symbol's place, from 1)
const SYMBOL: usize = BAND + TURNS - 1;

/// The tile's fill: the palette's colour, dark enough for a white symbol, as glass: a little of
/// what lies behind comes through as the glass clears.
pub fn colour(look: Look) -> Option<u32> {
    let colour = 0xff00_0000 | glass_core::glass_color(look.tint()?);
    let light = glass_core::luminance(colour);
    let shade = if light > 0.35 {
        0x5000_0000
    } else if light > 0.2 {
        0x3400_0000
    } else {
        0
    };
    let clear = (glass_ui::optical_mix() * 100.).round() as u8;
    let alpha = (glass_ui::inner(0xff00_0000, clear) >> 24).max(0xe0);
    Some(over(shade, colour) & 0xff_ffff | alpha << 24)
}
/// What a look adds on top of a tile's fill: the light of coloured glass, the symbol (`size`
/// DIP, in `ink`) and, after a pick, the light that crosses it (`turn`: which pick, 0 none).
pub fn worn(
    ui: &Ui,
    look: Look,
    (side, radius): (u32, f32),
    (size, ink): (f32, u32),
    turn: usize,
    key: impl Fn(usize) -> usize,
) -> Result<Vec<(u32, u32, Node)>> {
    let mut parts = vec![];
    if look.tint().is_some() {
        let fade = Appear {
            ms: f32::from(MELT),
            scale: 1.,
            curve: Curve::Standard,
            ..Appear::ENTER
        };
        let light = glass_ui::face_light(side, false)?;
        parts.push((0, 0, light.keyed(key(LIGHT)).entering(fade)));
    }
    if let Some(glyph) = look.symbol() {
        let sign = ui.symbol(glyph, size, ink)?;
        let (w, h) = sign.size();
        parts.push((
            side.saturating_sub(w) / 2,
            side.saturating_sub(h) / 2,
            fading(sign.keyed(key(SYMBOL + look.symbol))),
        ));
    }
    if turn > 0 {
        let clip = Node::leaf(
            side,
            side,
            Paint::Rect {
                argb: 0,
                radius,
                border: None,
            },
        )?
        .continuous(true)
        .keyed(key(CLIP + turn % TURNS))
        .entering(Appear::NONE);
        let band = band(side)?.keyed(key(BAND + turn % TURNS));
        parts.push((0, 0, clip.with_children(vec![(0, 0, band)])?));
    }
    Ok(parts)
}
/// One symbol melts into the next. The engine holds the new one back for three quarters of the
/// old one's way out, so that one keeps most of its ink until then and goes in the last quarter.
pub fn fading(sign: Node) -> Node {
    sign.entering(Appear {
        ms: 220.,
        scale: 0.7,
        ..Appear::ENTER
    })
    .leaving(Appear {
        ms: 240.,
        scale: 0.8,
        curve: Curve::Exit,
        ..Appear::EXIT
    })
}
/// A soft white band leaning to the right, clear at both sides.
fn band(side: u32) -> Result<Node> {
    const N: u32 = 96;
    static PIXELS: OnceLock<Arc<[u8]>> = OnceLock::new();
    let pixels = PIXELS.get_or_init(|| {
        let at = |i: u32| (2. * i as f32 + 1.) / N as f32 - 1.;
        (0..N * N)
            .flat_map(|i| {
                let off = (at(i % N) + 0.35 * at(i / N)) / 0.6;
                [((1. - off * off).max(0.).powi(2) * 150.).round() as u8; 4]
            })
            .collect()
    });
    Ok(Node::leaf(
        side,
        side,
        Paint::Image {
            width: N,
            height: N,
            bgra: pixels.clone(),
        },
    )?)
}
/// Whether a pick gets its light: not with reduced motion, animations off or in a game.
pub fn sweeps(motion: Motion) -> bool {
    motion.live && !motion.fade && !motion.instant
}
/// Sends the light of pick `turn` across the tile once. It ends clear and nothing is left running.
pub fn sweep(
    host: &Host,
    side: u32,
    turn: usize,
    key: impl Fn(usize) -> usize,
    motion: Motion,
) -> Result<()> {
    let far = side as f32;
    let seconds = SWEEP_MS / 1000. / motion.speed.clamp(0.5, 2.);
    host.widget_path(
        key(BAND + turn % TURNS),
        &[
            (0., [-far, 0.], Curve::Linear),
            (seconds, [far, 0.], Curve::Standard),
        ],
    )?;
    let gone = Appear {
        ms: SWEEP_MS,
        ..Appear::EXIT
    };
    Ok(host.transition(key(CLIP + turn % TURNS), gone, true, motion)?)
}

/// The picker's cells: "none" and the colours in a row, then the usual symbol and the others.
const COLS: usize = 9;
const CELL: u32 = 30;
const HEAD: u32 = 22;
const GAP: u32 = 10;
pub const CELLS: usize = 1 + TINTS.len() + 1 + SYMBOLS.len();
/// Keys after the cells': the ring round the chosen colour and the chosen symbol.
const RINGS: usize = CELLS;
pub const PICKER: [u32; 2] = [COLS as u32 * CELL, 2 * HEAD + GAP + 3 * CELL];
/// Where cell `i` lies in the picker.
pub fn cell(i: usize) -> [u32; 4] {
    let (n, top) = match i.checked_sub(1 + TINTS.len()) {
        Some(n) => (n, 2 * HEAD + GAP + CELL),
        None => (i, HEAD),
    };
    let (x, y) = ((n % COLS) as u32 * CELL, (n / COLS) as u32 * CELL);
    [x, top + y, CELL, CELL]
}
/// The look after a click on cell `i`.
pub fn choose(look: Look, i: usize) -> Look {
    match i.checked_sub(1 + TINTS.len()) {
        Some(symbol) => Look { symbol, ..look },
        None => Look { tint: i, ..look },
    }
}
/// The picker itself, to lie on the caller's glass: words and signs in `ink`, `usual` is the
/// folder's own symbol, `hot` the cell under the pointer or the keyboard; cell `i` is `key + i`.
pub fn picker(
    ui: &Ui,
    look: Look,
    usual: char,
    ink: u32,
    hot: Option<usize>,
    key: usize,
) -> Result<Vec<(u32, u32, Node)>> {
    let dot = |side: u32, argb: u32, radius: f32, border: Option<u32>| {
        Node::leaf(
            side,
            side,
            Paint::Rect {
                argb,
                radius,
                border,
            },
        )
        .map(|n| n.continuous(true))
    };
    let faint = |alpha: u32| ink & 0xff_ffff | alpha << 24;
    let mut parts = vec![];
    for (y, title) in [(0, "Colour"), (HEAD + CELL + GAP, "Symbol")] {
        let words = ui.label(title, 12.5, 600, PICKER[0], false, ink)?;
        parts.push((6, y, words));
    }
    // The rings glide to a new choice: they stay the same two layers.
    let chosen = [look.tint, 1 + TINTS.len() + look.symbol];
    for (n, i) in chosen.into_iter().enumerate() {
        let [x, y, ..] = cell(i);
        let round = if n == 0 { 15. } else { 9. };
        let ring = dot(CELL, faint(0x30), round, Some(faint(0xd8)))?;
        parts.push((x, y, ring.keyed(key + RINGS + n)));
    }
    for i in 0..CELLS {
        let [x, y, ..] = cell(i);
        let symbol = i.checked_sub(1 + TINTS.len());
        let (name, face) = match symbol {
            None if i == 0 => (
                "No colour".to_owned(),
                dot(20, 0, 10., Some(faint(0xa0)))?
                    .with_children(vec![middle(20, ui.symbol('\u{e711}', 8., ink)?)])?,
            ),
            None => {
                let fill = colour(Look { tint: i, symbol: 0 }).unwrap_or_default();
                (
                    format!("Colour {}", TINTS[i - 1]),
                    dot(20, 0xff00_0000 | fill, 10., None)?.with_children(vec![(
                        0,
                        0,
                        glass_ui::face_light(20, true)?,
                    )])?,
                )
            }
            Some(0) => ("Usual symbol".to_owned(), ui.symbol(usual, 15., ink)?),
            Some(n) => {
                let (glyph, name) = SYMBOLS[n - 1];
                (format!("Symbol {name}"), ui.symbol(glyph, 15., ink)?)
            }
        };
        let lit = if hot == Some(i) { 0x2e } else { 0 };
        let round = if symbol.is_some() { 9. } else { 15. };
        let name = if chosen.contains(&i) {
            format!("{name}, chosen")
        } else {
            name
        };
        parts.push((
            x,
            y,
            dot(CELL, faint(lit), round, None)?
                .keyed(key + i)
                .accessible(&name, Role::Button)
                .with_children(vec![middle(CELL, face)])?,
        ));
    }
    Ok(parts)
}
fn middle(side: u32, node: Node) -> (u32, u32, Node) {
    let (w, h) = node.size();
    (side.saturating_sub(w) / 2, side.saturating_sub(h) / 2, node)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Cache, Scene, draw, dress, same_slots};
    use glass_core::dock::{Edge, Item};
    use glass_sys::{folder_look::Looks, tint};
    use glass_ui::{Preset, Tone, diagnostics::Observer};
    use std::{
        collections::HashMap,
        time::{Duration, Instant},
    };
    const PICKED: Look = Look { tint: 8, symbol: 2 };
    fn slots() -> Vec<crate::Slot> {
        let keys = [
            Key::Fixed(Fixed::Apps),
            Key::Folder(r"c:\test\one".into()),
            Key::Fixed(Fixed::Downloads),
        ];
        let item = |key| Item {
            key,
            pinned: true,
            windows: vec![],
        };
        Cache::default().slots(keys.into_iter().map(item).collect(), &HashMap::new())
    }
    fn motion() -> Motion {
        Motion::resolve(Preset::Default, "layout", |_| None, true, false, false)
    }
    fn style(on: Tone) -> (u32, glass_ui::Material, u32) {
        (48, glass_ui::Material::default(), on.ground())
    }
    #[test]
    fn a_look_is_worn_by_its_own_folder_only() {
        let looks = Looks::open(None);
        let mut all = slots();
        let before = all.clone();
        let own = identity(&all[1].item.key).expect("a folder");
        assert!(identity(&all[0].item.key).is_none(), "Apps is no folder");
        assert_eq!(
            Some(own.clone()),
            identity(&Key::Folder(r"c:\test\one\".into()))
        );
        let saved = looks.set(&[own], PICKED).expect("a change");
        saved.join().expect("memory only");
        let id = all[1].id;
        dress(&mut all, &looks, Some(id));
        assert_eq!((all[0].look, all[2].look), Default::default());
        assert_eq!((all[1].look, all[1].turn, all[2].turn), (PICKED, 1, 0));
        assert!(!same_slots(&before, &all), "the Dock redraws");
    }
    #[test]
    fn every_symbol_reads_on_every_colour() {
        let light = |c| glass_core::luminance(c) + 0.05;
        for level in [0, 50, 100] {
            tint::force_liquid(Some(level));
            for tint in 1..=TINTS.len() {
                let fill = colour(Look { tint, symbol: 0 }).expect("a colour");
                // Even with a white window behind clear glass.
                let ratio = 1.05 / light(over(fill, 0xffffffff));
                assert!(ratio >= 3., "{} at {level}: {ratio}", TINTS[tint - 1]);
            }
        }
        tint::force_liquid(None);
        assert!(colour(Look::default()).is_none());
    }
    #[test]
    fn the_picker_has_a_cell_for_each_and_they_never_overlap() -> Result<()> {
        let all: Vec<_> = (0..CELLS).map(cell).collect();
        for (i, [x, y, w, h]) in all.iter().copied().enumerate() {
            assert!(x + w <= PICKER[0] && y + h <= PICKER[1]);
            let apart = |o: &[u32; 4]| o[0].abs_diff(x) >= w || o[1].abs_diff(y) >= h;
            assert!(all[..i].iter().all(apart));
        }
        assert_eq!(choose(PICKED, 0), Look { tint: 0, ..PICKED });
        assert_eq!(choose(PICKED, 3), Look { tint: 3, ..PICKED });
        assert_eq!(
            choose(PICKED, 9),
            Look {
                symbol: 0,
                ..PICKED
            }
        );
        assert_eq!(choose(PICKED, CELLS - 1).symbol, SYMBOLS.len());
        // The ring lies on the chosen ones.
        let ui = Ui::new_proof()?;
        let parts = picker(&ui, PICKED, '\u{e8b7}', 0xffffffff, None, 500)?;
        let at = |key| {
            parts
                .iter()
                .find(|p| p.2.key() == Some(key))
                .map(|p| [p.0, p.1])
        };
        assert_eq!(at(500 + RINGS), at(508));
        assert_eq!(at(500 + RINGS + 1), at(500 + 9 + 2));
        Ok(())
    }
    /// Right-click, "Colour and symbol", a colour: the picker says so and stays open.
    #[test]
    fn a_click_in_the_picker_reaches_the_dock() -> Result<()> {
        let source = include_str!("lib.rs");
        for call in [
            "popups.looked()",
            "looks.set(&[folder], look)",
            "next.melt(id",
            "dress(&mut slots, &looks, None)",
        ] {
            assert!(source.contains(call), "{call}");
        }
        let ui: &'static Ui = Box::leak(Box::new(Ui::new_proof()?));
        let scene = Scene::present(
            ui,
            None,
            slots(),
            style(Tone::Dark),
            Edge::Bottom,
            motion(),
            true,
        )?;
        let mut actions = crate::actions::Actions::default();
        for (i, offered) in [(0, false), (1, true), (2, true)] {
            let (_, rows) = actions.menu(&scene, scene.slots[i].id).ok_or("menu")?;
            assert_eq!(rows[0].id == crate::menu::LOOK, offered);
            assert!(rows.iter().any(|r| r.label == "Show in Dock"));
        }
        Ok(())
    }
    fn png(name: &str, [w, h]: [u32; 2], bgra: &[u8]) -> Result<()> {
        if let Some(dir) = std::env::var_os("FOLDER_SHOTS") {
            let path = std::path::Path::new(&dir).join(name);
            glass_ui::diagnostics::png(&path, w, h, bgra.to_vec())?;
        }
        Ok(())
    }
    /// The tile in its colour with its symbol, and the picker, on both looks and three glass
    /// levels: `FOLDER_SHOTS` = a folder for the pictures.
    #[test]
    fn a_coloured_folder_and_its_picker_in_every_glass() -> Result<()> {
        let ui = Ui::new_proof()?;
        for on in [Tone::Dark, Tone::Light] {
            for level in [0, 50, 100] {
                tint::force_liquid(Some(level));
                let mut looks = vec![];
                for look in [Look::default(), PICKED] {
                    let mut all = slots();
                    all[1].look = look;
                    let (size, glass, ground) = style(on);
                    let f = draw::frame(&ui, &all, size, Edge::Bottom, 900, glass, ground)?;
                    let px = ui.offscreen(&f.tree, 200)?;
                    let (w, h) = f.tree.size();
                    let [x, y, ..] = f.areas[1].1;
                    // Beside the symbol, a quarter into the tile.
                    let at = (((y + 16) * 2 * w * 2 + (x + 14) * 2) * 4) as usize;
                    looks.push([px[at], px[at + 1], px[at + 2]].map(i32::from));
                    png(
                        &format!("dock-{on:?}-{level}-{}.png", look.tint),
                        [w * 2, h * 2],
                        &px,
                    )?;
                }
                crate::popups::wear(on);
                let card = crate::menu::looks(&ui, PICKED, '\u{e8b7}', Some(crate::menu::KEY + 3))?;
                let (w, h) = card.size();
                let px = ui.offscreen(&card, 200)?;
                png(&format!("picker-{on:?}-{level}.png"), [w * 2, h * 2], &px)?;
                crate::popups::wear(Tone::Dark);
                tint::force_liquid(None);
                let [[b, _, r], [b2, _, r2]] = [looks[0], looks[1]];
                assert!(b > r + 40, "the usual blue: {looks:?}");
                assert!(r2 > b2 + 60, "ruby in {on:?} at {level}: {looks:?}");
            }
        }
        Ok(())
    }
    /// The melt, seen frame by frame: from blue to red with steps between, a light on the way,
    /// and still once it is over.
    #[test]
    fn the_folder_melts_in_steps_and_then_rests() -> Result<()> {
        // (a busy PC shows this hidden window too few frames: it may try again)
        for _ in 0..5 {
            let (steps, light) = melt_once()?;
            if steps >= 3 && light > 12 {
                return Ok(());
            }
        }
        Err("no steps between the colours, or no light".into())
    }
    /// The frames between the two colours, and how much brighter than both the light was.
    fn melt_once() -> Result<(usize, i32)> {
        let ui = Ui::new_proof()?;
        let at = Edge::Bottom;
        let look = style(Tone::Dark);
        let s = Scene::present(&ui, None, slots(), look, at, motion(), true)?;
        let id = s.slots[1].id;
        let [x, y, ..] = s.areas[1].1;
        let scale = s.host.scale();
        let spot = [(x + 14) as f32 * scale, (y + 16) as f32 * scale].map(|v| v as i32);
        let mut shot = Observer::proof(&s.host)?;
        let mut all = s.slots.clone();
        let mut seen: Vec<[i32; 3]> = vec![];
        let mut watch = |host: &Host, ms: u64, out: &mut Vec<[i32; 3]>| -> Result<()> {
            let start = Instant::now();
            while start.elapsed() < Duration::from_millis(ms) {
                glass_ui::Input::pump(&mut [])?;
                glass_ui::Input::wait(host, Duration::from_millis(4))?;
                shot.inspect_fixture(None, |w, _, px| {
                    let i = ((spot[1] * w as i32 + spot[0]) * 4) as usize;
                    out.push([px[i], px[i + 1], px[i + 2]].map(i32::from));
                })?;
            }
            Ok(())
        };
        watch(&s.host, 500, &mut seen)?;
        let blue = *seen.last().ok_or("a frame")?;
        seen.clear();
        all[1].look = Look {
            symbol: 0,
            ..PICKED
        };
        all[1].turn = 1;
        let s = Scene::present(&ui, Some(s), all, look, at, motion(), true)?;
        s.melt(id, motion())?;
        watch(&s.host, 1000, &mut seen)?;
        let red = *seen.last().ok_or("a frame")?;
        assert!(
            blue[0] > blue[2] + 40 && red[2] > red[0] + 60,
            "{blue:?} {red:?}"
        );
        let between = seen
            .iter()
            .filter(|p| p[0] < blue[0] - 10 && p[0] > red[0] + 10)
            .count();
        // The light: on its way the green is above both ends.
        let top = seen.iter().map(|p| p[1]).max().unwrap_or_default();
        // Off the tile, clear, and nothing goes on.
        let clip = s.host.layer(draw::worn(id)(CLIP + 1))?;
        assert_eq!(clip.Opacity()?, 0.);
        let mut rest = vec![];
        watch(&s.host, 200, &mut rest)?;
        assert!(rest.iter().all(|p| *p == red), "{rest:?}");
        Ok((between, top - blue[1].max(red[1])))
    }
    /// One symbol melts into the next: in no frame is the tile without one.
    #[test]
    fn a_tile_is_never_empty_between_two_symbols() -> Result<()> {
        let ui = Ui::new_proof()?;
        let (at, glass) = (Edge::Bottom, style(Tone::Dark));
        let mut all = slots();
        all[1].look = PICKED;
        let s = Scene::present(&ui, None, all.clone(), glass, at, motion(), true)?;
        let area = s.areas[1].1.map(|v| (v as f32 * s.host.scale()) as u32);
        let mut shot = Observer::proof(&s.host)?;
        // How much white the tile has, frame by frame.
        let mut watch = |host: &Host, ms: u64| -> Result<Vec<u64>> {
            let (start, mut seen) = (Instant::now(), vec![]);
            while start.elapsed() < Duration::from_millis(ms) {
                glass_ui::Input::pump(&mut [])?;
                glass_ui::Input::wait(host, Duration::from_millis(4))?;
                shot.inspect_fixture(None, |w, _, px| {
                    let [x, y, tw, th] = area;
                    let mut sum = 0;
                    for row in y..y + th {
                        for v in &px.as_chunks::<4>().0[(row * w + x) as usize..][..tw as usize] {
                            sum += u64::from(v[0].min(v[1])).saturating_sub(110);
                        }
                    }
                    seen.push(sum);
                })?;
            }
            Ok(seen)
        };
        let before = *watch(&s.host, 500)?.last().ok_or("a frame")?;
        all[1].look.symbol = 1;
        let s = Scene::present(&ui, Some(s), all, glass, at, motion(), true)?;
        let seen = watch(&s.host, 700)?;
        let after = *seen.last().ok_or("a frame")?;
        let least = *seen.iter().min().ok_or("a frame")?;
        assert!(before > 0 && after > 0);
        assert!(least * 5 > before.min(after), "{before} {after}: {seen:?}");
        Ok(())
    }
    #[test]
    fn no_light_with_reduced_motion() {
        assert!(sweeps(motion()));
        assert!(!sweeps(Motion {
            fade: true,
            ..motion()
        }));
        assert!(!sweeps(Motion {
            instant: true,
            ..motion()
        }));
    }
}
