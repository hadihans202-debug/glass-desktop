//! The screen colour picker (Spotlight, "color"): a round glass loupe beside the pointer shows the
//! pixels under it. A click copies the middle one as "#RRGGBB" and drops it into the row of the
//! last colours; Esc or the right button leaves. It reads a small square of the screen, only when
//! the pointer moved, in memory only, and is itself left out of every screen read.
use crate::{
    Result,
    search::{CHIP, CHIP_STEP, colour_chip},
};
use games_window::ui::Theme;
use glass_sys::{desktop::Fullscreen, preview, search as shell};
use glass_ui::{Align, Appear, Event, Input, Kind, Material, Motion, Node, Paint, Preset, Ui};
use spotlight::cards;
use std::{
    sync::mpsc,
    time::{Duration, Instant},
};

const ROOT: usize = 1;
/// Follows the pointer; everything in it comes and goes on `LOOK`.
const GROUP: usize = 2;
const LOOK: usize = 3;
const LENS: usize = 4;
const PIXELS: usize = 5;
const TAG: usize = 6;
const HEX: usize = 7;
const TRAY: usize = 8;
const CHIPS: usize = 10;

/// So many pixels of the screen each way; odd, so that one is in the middle.
const SIDE: u32 = 15;
/// The magnified picture's side, and the glass round it.
const GLASS: u32 = 150;
const LENS_SIDE: u32 = GLASS + 18;
const TAG_W: u32 = 112;
const TAG_H: u32 = 34;
const GROUP_H: u32 = LENS_SIDE + 8 + TAG_H;
/// From the pointer to the loupe, and from both to the screen's edge.
const GAP: f32 = 24.;
const EDGE: f32 = 8.;
const TRAY_H: u32 = CHIP + 24;
/// The picked colour stands this long before the loupe leaves.
const HOLD: Duration = Duration::from_millis(900);
const COMES: Appear = Appear {
    ms: 180.,
    scale: 0.7,
    ..Appear::ENTER
};
const LEAVES: Appear = Appear {
    ms: 150.,
    scale: 0.8,
    ..Appear::EXIT
};

/// Where the loupe stands for a pointer at `p` (DIP): below right of it, on the other side where
/// the screen ends, and never outside.
fn place(p: [f32; 2], screen: [u32; 2]) -> [f32; 2] {
    let axis = |p: f32, size: u32, room: u32| {
        let (size, room) = (size as f32, room as f32);
        let at = if p + GAP + size + EDGE <= room {
            p + GAP
        } else {
            p - GAP - size
        };
        at.min(room - EDGE - size).max(EDGE)
    };
    [
        axis(p[0], LENS_SIDE, screen[0]),
        axis(p[1], GROUP_H, screen[1]),
    ]
}
/// `place` on one screen of the window: `off` is where that screen starts in it.
fn place_on(p: [f32; 2], (off, screen): ([f32; 2], [u32; 2])) -> [f32; 2] {
    let at = place([p[0] - off[0], p[1] - off[1]], screen);
    [at[0] + off[0], at[1] + off[1]]
}
fn tray_width(chips: usize) -> u32 {
    24 + chips.max(1) as u32 * CHIP_STEP - (CHIP_STEP - CHIP)
}
/// The row of colours: under the loupe, or above it at the bottom of the screen.
fn tray_at([x, y]: [f32; 2], chips: usize, screen: [u32; 2]) -> [u32; 2] {
    let wide = tray_width(chips) as f32;
    let left = x + (LENS_SIDE as f32 - wide) / 2.;
    let left = left.min(screen[0] as f32 - EDGE - wide).max(EDGE);
    let under = y + GROUP_H as f32 + 10.;
    let top = if under + TRAY_H as f32 + EDGE <= screen[1] as f32 {
        under
    } else {
        y - 10. - TRAY_H as f32
    };
    [left as u32, top.max(0.) as u32]
}
/// The square of pixels as the lens shows it: each one a block, cut round, a ring round the
/// middle one. Empty glass while there is nothing to show.
fn magnified(seen: Option<&[u32]>) -> Paint {
    // Two pixels per DIP: whole blocks at this screen's 200 %.
    const WIDE: u32 = GLASS * 2;
    const BLOCK: u32 = WIDE / SIDE;
    let mut bgra = vec![0; (WIDE * WIDE * 4) as usize];
    let seen = seen.filter(|s| s.len() == (SIDE * SIDE) as usize);
    let (from, to) = (SIDE / 2 * BLOCK, (SIDE / 2 + 1) * BLOCK);
    let round = WIDE as f32 / 2.;
    for y in 0..WIDE {
        for x in 0..WIDE {
            let Some(seen) = seen else { break };
            // How far outside the middle block.
            let out = |v: u32| from.saturating_sub(v).max((v + 1).saturating_sub(to));
            let rgb = match out(x).max(out(y)) {
                1..=3 => 0xffffff,
                4..=5 => 0x202020,
                _ => seen[(y / BLOCK * SIDE + x / BLOCK) as usize],
            };
            let away = (x as f32 + 0.5 - round).hypot(y as f32 + 0.5 - round);
            let solid = (round - away).clamp(0., 1.);
            let part = |shift: u32| ((rgb >> shift & 0xff) as f32 * solid).round() as u8;
            let at = ((y * WIDE + x) * 4) as usize;
            bgra[at..at + 4].copy_from_slice(&[
                part(0),
                part(8),
                part(16),
                (255. * solid).round() as u8,
            ]);
        }
    }
    Paint::Image {
        width: WIDE,
        height: WIDE,
        bgra: bgra.into(),
    }
}
fn middle(seen: &[u32]) -> Option<u32> {
    seen.get((SIDE * SIDE / 2) as usize).copied()
}
fn pixels(seen: Option<&[u32]>) -> Result<Node> {
    Ok(Node::leaf(GLASS, GLASS, magnified(seen))?.keyed(PIXELS))
}
fn words(ui: &Ui, t: &Theme, text: &str) -> Result<Node> {
    let line = ui.label(text, 14., 600, TAG_W - 12, true, t.ink)?;
    Ok(line.fixed_width(TAG_W - 12, Align::Center)?.keyed(HEX))
}
fn glass(w: u32, h: u32, radius: f32, t: &Theme) -> Result<Node> {
    Ok(Node::leaf(
        w,
        h,
        Paint::Rect {
            argb: t.tint(),
            radius,
            border: None,
        },
    )?
    .material(Material {
        active: true,
        wash: t.wash,
        squircle: false,
        frosted: t.frosted,
    }))
}
/// What the loupe shows: the pixels, its words and, once one is picked, the row of colours.
#[derive(Default)]
struct Look {
    seen: Option<Vec<u32>>,
    words: String,
    tray: Option<([u32; 2], Vec<u32>)>,
}
fn draw(ui: &Ui, t: &Theme, [w, h]: [u32; 2], look: &Look) -> Result<Node> {
    let rim = Node::leaf(
        GLASS,
        GLASS,
        Paint::Rect {
            argb: 0,
            radius: GLASS as f32 / 2.,
            border: Some(0x8cffffff),
        },
    )?;
    let lens = glass(LENS_SIDE, LENS_SIDE, LENS_SIDE as f32 / 2., t)?
        .keyed(LENS)
        .with_children(vec![(9, 9, pixels(look.seen.as_deref())?), (9, 9, rim)])?;
    let text = words(ui, t, &look.words)?;
    let tag = glass(TAG_W, TAG_H, TAG_H as f32 / 2., t)?
        .keyed(TAG)
        .with_children(vec![(6, (TAG_H - text.size().1.min(TAG_H)) / 2, text)])?;
    let inner = Node::leaf(LENS_SIDE, GROUP_H, Paint::Empty)?
        .keyed(LOOK)
        .entering(Appear::NONE)
        .with_children(vec![
            (0, 0, lens),
            ((LENS_SIDE - TAG_W) / 2, LENS_SIDE + 8, tag),
        ])?;
    let group = Node::leaf(LENS_SIDE, GROUP_H, Paint::Empty)?
        .keyed(GROUP)
        .entering(Appear::NONE)
        .with_children(vec![(0, 0, inner)])?;
    let mut parts = vec![];
    if let Some(([x, y], colours)) = &look.tray {
        let mut chips = vec![];
        for (i, c) in colours.iter().enumerate() {
            let chip = colour_chip(*c)?.keyed(CHIPS + i).entering(Appear::NONE);
            chips.push((12 + i as u32 * CHIP_STEP, 12, chip));
        }
        let tray = glass(tray_width(colours.len()), TRAY_H, 20., t)?
            .keyed(TRAY)
            .with_children(chips)?;
        parts.push((*x, *y, tray));
    }
    // Over the row: the new chip comes out from under the lens.
    parts.push((0, 0, group));
    Ok(Node::leaf(w, h, Paint::Empty)?
        .keyed(ROOT)
        .transparent()
        .with_children(parts)?)
}
/// The new chip drops from the middle of the lens into its place; the others make room.
fn drop_chip(
    host: &glass_ui::Host,
    group: [f32; 2],
    tray: [u32; 2],
    chips: usize,
    m: Motion,
) -> Result<()> {
    let half = (LENS_SIDE - CHIP) as f32 / 2.;
    let from = [
        group[0] + half - (tray[0] + 12) as f32,
        group[1] + half - (tray[1] + 12) as f32,
    ];
    let soft = Motion {
        preset: Preset::Smooth,
        ..m
    };
    host.arrive(CHIPS, from, soft)?;
    for i in 1..chips {
        host.arrive(CHIPS + i, [-(CHIP_STEP as f32), 0.], soft)?;
    }
    Ok(())
}
/// A place on the screen, and what is there (None: may not be read now).
type Seen = ([i32; 2], Option<Vec<u32>>);
/// Reads on a thread of its own, since a read can wait for the next frame: always the newest
/// place, and nothing while none is asked.
fn reader<R: FnMut([i32; 2]) -> Option<Vec<u32>>>(
    make: impl FnOnce() -> R + Send + 'static,
    wake: impl Fn() + Send + 'static,
) -> (mpsc::Sender<[i32; 2]>, mpsc::Receiver<Seen>) {
    let (ask, asked) = mpsc::channel::<[i32; 2]>();
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        let mut read = make();
        while let Ok(at) = asked.recv() {
            let at = asked.try_iter().last().unwrap_or(at);
            if tx.send((at, read(at))).is_err() {
                return;
            }
            wake();
        }
    });
    (ask, rx)
}
/// Copies the colour and keeps it; the kept ones, newest first.
fn take(rgb: u32, copy: impl FnOnce(&str) -> bool, dir: &mut glass_core::Settings) -> Vec<u32> {
    let mut kept = cards::colours(dir.get("spotlight_colors").unwrap_or_default());
    if copy(&cards::hex(rgb)) {
        cards::keep(&mut kept, rgb);
        // (a failed save only loses the chip: the colour is on the clipboard)
        let _ = dir.set("spotlight_colors", &cards::saved(&kept));
    }
    kept
}
/// Until a colour is picked or the owner leaves. Runs on Spotlight's thread, once its glass is
/// parked; never over a game or a full-screen video.
pub fn run(ui: &Ui, watch: &preview::Surface) -> Result<()> {
    let mut full = Fullscreen::default();
    let mut shut = || -> Result<bool> {
        Ok(full.active(&glass_sys::desktop::owner_games())? || glass_sys::notifications::sharing())
    };
    if shut()? {
        return Ok(());
    }
    let Some((at, under)) = shell::pointer() else {
        return Ok(());
    };
    // One window over every screen: the loupe follows the pointer to any of them, and no click
    // goes to an app there.
    let screen = shell::all_screens();
    let prefs = glass_sys::settings_text();
    let read = |k: &str| glass_sys::quick::value(&prefs, k);
    let m = Motion::current(Preset::Press, "spotlight", read);
    let near = [at[0] - 200, at[1] - 200, 400, 400];
    let percent = preview::display().percent;
    let tone = glass_ui::tone_at(near, percent as f32 / 100.).ground();
    let t = Theme::new(
        tone,
        bar::config::color(read("glass_colour").unwrap_or_default()),
        read("glass_material") == Some("frosted"),
    );
    let room = |scale: f32| [screen[2], screen[3]].map(|v| (v as f32 / scale).ceil() as u32);
    let mut look = Look::default();
    let mut size = room(percent as f32 / 100.);
    let mut host = ui.host(Kind::Popup, &draw(ui, &t, size, &look)?, 0, false)?;
    host.place([screen[0], screen[1]], 0., 0)?;
    host.sync_dpi()?;
    // Another screen may have another scale.
    if room(host.scale()) != size {
        size = room(host.scale());
        host.set_tree(draw(ui, &t, size, &look)?)?;
    }
    // It must never see itself: without this it does not open.
    if !shell::keep_from_captures(host.hwnd(), true) {
        return Ok(());
    }
    // The whole screen is its target, so no click goes on to what lies under it.
    host.regions(&[(ROOT, [0, 0, size[0], size[1]])])?;
    let scale = host.scale();
    let spot = |p: [f32; 2]| {
        let mut px = [0; 2];
        for i in 0..2 {
            px[i] = screen[i] + (p[i] * scale).round() as i32;
        }
        px
    };
    let mut pointer = [0, 1].map(|i| (at[i] - screen[i]) as f32 / scale);
    // (The loupe itself stays on the screen the pointer is on.)
    let on = |under: [i32; 4]| {
        let off = [0, 1].map(|i| (under[i] - screen[i]) as f32 / scale);
        let wide = [under[2], under[3]].map(|v| (v as f32 / scale) as u32);
        (off, wide)
    };
    let mut here = on(under);
    let mut group = place_on(pointer, here);
    let mut follow = glass_ui::Transform::new(host.layer(GROUP)?)?;
    let still = Motion { instant: true, ..m };
    follow.target(group.map(|v| v * scale), [1.; 2], still)?;
    host.transition(LOOK, COMES, false, m)?;
    let mut input = Input::default();
    input.report_moves(true);
    let focus = host.show_menu()?;
    let (ask, seen) = reader(
        || {
            let mut eye = shell::Eye::default();
            move |at| eye.read(at, SIDE)
        },
        preview::wake(),
    );
    let _ = ask.send(at);
    // A press reads its place once more: what lies there may have changed under a resting pointer.
    let mut picking = false;
    let mut picked: Option<Instant> = None;
    loop {
        let event = input.poll(&mut host, &[ROOT])?;
        if watch.stopped() {
            return Ok(());
        }
        if watch.requested() {
            // Spotlight's own key: it opens again right after this.
            watch.again();
            break;
        }
        if focus.lost() || shut()? || picked.is_some_and(|at| at.elapsed() >= HOLD) {
            break;
        }
        match event {
            Some(Event::Close | Event::Context(_)) => break,
            Some(Event::Hover(Some(_)) | Event::Move(_)) if !picking && picked.is_none() => {
                pointer = input.position();
                if let Some((_, under)) = shell::pointer() {
                    here = on(under);
                }
                group = place_on(pointer, here);
                follow.target(group.map(|v| v * scale), [1.; 2], m)?;
                let _ = ask.send(spot(pointer));
                continue;
            }
            Some(Event::Press(_)) if !picking && picked.is_none() => {
                picking = true;
                pointer = input.position();
                host.press(LENS, true, 0.94, m)?;
                let _ = ask.send(spot(pointer));
                continue;
            }
            Some(_) => continue,
            None => {}
        }
        for (at, now) in seen.try_iter() {
            if picked.is_some() {
                break;
            }
            let colour = now.as_deref().and_then(middle);
            let words_now = colour.map_or("Not now".into(), cards::hex);
            if look.seen != now {
                look.seen = now;
                host.replace(PIXELS, pixels(look.seen.as_deref())?)?;
            }
            if look.words != words_now {
                look.words = words_now;
                host.replace(HEX, words(ui, &t, &look.words)?)?;
            }
            if !picking || at != spot(pointer) {
                continue;
            }
            host.press(LENS, false, 1., m)?;
            picking = false;
            let Some(rgb) = colour else { continue };
            let mut copied = false;
            let kept = glass_core::shared().map_or_else(
                |_| vec![rgb],
                |mut dir| {
                    let copy = |hex: &str| {
                        copied = glass_sys::app_actions::copy_text(hex);
                        copied
                    };
                    take(rgb, copy, &mut dir)
                },
            );
            look.words = if copied { "Copied" } else { "Not copied" }.into();
            if copied {
                let (off, wide) = here;
                let tray = tray_at([group[0] - off[0], group[1] - off[1]], kept.len(), wide);
                let tray = [tray[0] + off[0] as u32, tray[1] + off[1] as u32];
                look.tray = Some((tray, kept));
            }
            host.animate_tree(draw(ui, &t, size, &look)?, m)?;
            if let Some((tray, kept)) = &look.tray {
                drop_chip(&host, group, *tray, kept.len(), m)?;
            }
            picked = Some(Instant::now());
        }
        let wait = picked.map_or(Duration::MAX, |at| HOLD.saturating_sub(at.elapsed()));
        Input::wait_events(Some(&host), &watch.signals(), wait)?;
    }
    drop((focus, ask));
    let done = host.batched(|h| {
        h.transition(LOOK, LEAVES, true, m)?;
        match look.tray {
            Some(_) => h.transition(TRAY, LEAVES, true, m),
            None => Ok(()),
        }
    })?;
    crate::settle(&mut host, &mut input, done)
}

#[cfg(test)]
mod tests {
    use super::*;
    const SCREEN: [u32; 2] = [1440, 900];

    #[test]
    fn the_loupe_stands_beside_the_pointer_and_inside_the_screen() {
        assert_eq!(place([500., 300.], SCREEN), [524., 324.]);
        // At the right and the bottom it changes sides.
        let [x, y] = place([1400., 880.], SCREEN);
        assert_eq!(x, 1400. - 24. - LENS_SIDE as f32);
        assert_eq!(y, 880. - 24. - GROUP_H as f32);
        for x in (0..=1440).step_by(20) {
            for y in (0..=900).step_by(20) {
                let p = [x as f32, y as f32];
                let [l, t] = place(p, SCREEN);
                let (r, b) = (l + LENS_SIDE as f32, t + GROUP_H as f32);
                assert!(l >= EDGE && t >= EDGE && r <= 1440. - EDGE && b <= 900. - EDGE);
                // Never over the pixel it shows.
                let over = (l..r).contains(&p[0]) && (t..b).contains(&p[1]);
                assert!(!over, "{p:?}");
            }
        }
    }
    #[test]
    fn on_a_second_screen_the_loupe_stays_on_that_screen() {
        // A screen to the right of a 1440 x 900 one, in the window's own DIPs.
        let second = ([1440., 0.], [1920, 1080]);
        let [x, y] = place_on([1450., 500.], second);
        assert!((1440. ..1440. + 1920.).contains(&x) && y >= 0., "{x} {y}");
        let [x, _] = place_on([3355., 500.], second);
        assert!(x + LENS_SIDE as f32 <= 3360., "{x}");
    }
    #[test]
    fn the_row_of_colours_is_on_screen_and_beside_the_loupe() {
        for p in [
            [0., 0.],
            [1440., 0.],
            [0., 900.],
            [1440., 900.],
            [700., 640.],
        ] {
            let group = place(p, SCREEN);
            for n in [1, cards::KEPT] {
                let [x, y] = tray_at(group, n, SCREEN);
                assert!(x + tray_width(n) + 8 <= 1440 && x >= 8, "{p:?} {n}");
                assert!(y + TRAY_H + 8 <= 900, "{p:?} {n}");
                let apart =
                    (y + TRAY_H) as f32 <= group[1] || y as f32 >= group[1] + GROUP_H as f32;
                assert!(apart, "{p:?} {n}");
            }
        }
    }
    fn square(mid: u32) -> Vec<u32> {
        let mut px = vec![0x204080; (SIDE * SIDE) as usize];
        px[(SIDE * SIDE / 2) as usize] = mid;
        px
    }
    #[test]
    fn the_lens_is_round_and_rings_the_middle_pixel() {
        let px = square(0xff8000);
        assert_eq!(middle(&px), Some(0xff8000));
        assert_eq!(middle(&[]), None);
        let Paint::Image { width, bgra, .. } = magnified(Some(&px)) else {
            panic!("a picture")
        };
        let at = |x: u32, y: u32| &bgra[((y * width + x) * 4) as usize..][..4];
        assert_eq!(at(150, 150), [0, 0x80, 0xff, 255]);
        assert_eq!(at(141, 141), [0, 0x80, 0xff, 255], "its whole block");
        assert_eq!(at(138, 150), [255; 4], "the ring");
        assert_eq!(at(100, 150), [0x80, 0x40, 0x20, 255], "a neighbour");
        assert_eq!(at(2, 2), [0; 4], "round");
        let Paint::Image { bgra, .. } = magnified(None) else {
            panic!("a picture")
        };
        assert!(bgra.iter().all(|b| *b == 0));
    }
    #[test]
    fn a_pick_is_copied_and_kept_and_a_failed_copy_is_not() {
        let dir = std::env::temp_dir().join(format!("glass-loupe-{}", std::process::id()));
        let mut s = glass_core::Settings::open(&dir, None).expect("settings");
        let mut text = String::new();
        let copy = |hex: &str| {
            text = hex.into();
            true
        };
        assert_eq!(take(0x0a0b0c, copy, &mut s), [0x0a0b0c]);
        assert_eq!(text, "#0A0B0C");
        assert_eq!(take(0xffffff, |_| true, &mut s), [0xffffff, 0x0a0b0c]);
        assert_eq!(take(0x123456, |_| false, &mut s), [0xffffff, 0x0a0b0c]);
        assert_eq!(s.get("spotlight_colors"), Some("FFFFFF;0A0B0C"));
        let _ = std::fs::remove_dir_all(dir);
    }
    #[test]
    fn only_the_newest_place_is_read_and_nothing_at_rest() {
        let (go, gate) = mpsc::channel::<()>();
        let (log, reads) = mpsc::channel();
        let (ask, seen) = reader(
            move || {
                move |at: [i32; 2]| {
                    let _ = (log.send(at), gate.recv());
                    Some(vec![at[0] as u32])
                }
            },
            || {},
        );
        ask.send([1, 0]).expect("reader");
        assert_eq!(reads.recv(), Ok([1, 0]));
        // The pointer runs on while the first read is still out.
        for x in 2..=5 {
            ask.send([x, 0]).expect("reader");
        }
        go.send(()).expect("reader");
        go.send(()).expect("reader");
        assert_eq!(seen.recv(), Ok(([1, 0], Some(vec![1]))));
        assert_eq!(seen.recv(), Ok(([5, 0], Some(vec![5]))));
        assert_eq!(reads.try_iter().collect::<Vec<_>>(), [[5, 0]]);
        let rest = reads.recv_timeout(Duration::from_millis(60));
        assert_eq!(rest, Err(mpsc::RecvTimeoutError::Timeout));
    }
    /// Hidden window: the lens glides to the pointer's new place, stays there when a colour is
    /// picked, and the new chip lands in the row.
    #[test]
    fn the_loupe_follows_and_the_chip_lands() -> Result<()> {
        let ui = Ui::new_proof()?;
        let t = Theme::new(0x182233, 0, false);
        let m = Motion::resolve(Preset::Press, "spotlight", |_| None, true, false, false);
        let size = [640, 420];
        let mut look = Look {
            seen: Some(square(0xffffff)),
            words: "#FFFFFF".into(),
            tray: None,
        };
        let mut host = ui.host(Kind::Popup, &draw(&ui, &t, size, &look)?, 100, false)?;
        let mut o = glass_ui::diagnostics::Observer::proof(&host)?;
        let mut follow = glass_ui::Transform::new(host.layer(GROUP)?)?;
        let first = place([20., 20.], size);
        follow.target(first, [1.; 2], Motion { instant: true, ..m })?;
        let mut film = |ms: u64, name: &str| -> Result<Vec<Vec<u8>>> {
            let (start, mut out) = (Instant::now(), vec![]);
            while start.elapsed() < Duration::from_millis(ms) {
                Input::pump(&mut [])?;
                glass_ui::flush_frame()?;
                o.inspect_fixture(None, |_, _, px| out.push(px.to_vec()))?;
            }
            if let (Some(dir), Some(last)) = (std::env::var_os("GLASS_SHOTS"), out.last()) {
                let path = std::path::Path::new(&dir).join(format!("{name}.png"));
                glass_ui::diagnostics::png(&path, size[0], size[1], last.clone())?;
            }
            Ok(out)
        };
        // Where the white middle block is: the mean of the pure white pixels' x in its row band.
        let at = |px: &[u8]| -> Option<f32> {
            let mut sum = (0., 0.);
            for (i, p) in px.chunks(4).enumerate() {
                let (x, y) = (i as u32 % size[0], i as u32 / size[0]);
                let mid = first[1] as u32 + LENS_SIDE / 2;
                if (mid - 3..mid + 3).contains(&y) && p == [255; 4] {
                    sum = (sum.0 + x as f32, sum.1 + 1.);
                }
            }
            (sum.1 > 0.).then_some(sum.0 / sum.1)
        };
        let rest = film(300, "loupe")?;
        let start = at(rest.last().expect("a frame")).expect("the lens");
        assert!(
            (start - (first[0] + LENS_SIDE as f32 / 2.)).abs() < 2.,
            "{start}"
        );
        let next = place([240., 20.], size);
        // At half speed, so a busy machine still sees frames on the way.
        follow.target(next, [1.; 2], Motion { speed: 0.5, ..m })?;
        let run = film(900, "loupe-moved")?;
        let way: Vec<f32> = run.iter().filter_map(|px| at(px)).collect();
        let end = next[0] + LENS_SIDE as f32 / 2.;
        let between = way.iter().filter(|x| **x > start + 5. && **x < end - 5.);
        assert!(between.count() >= 2, "it glides: {way:?}");
        assert!((way.last().expect("a frame") - end).abs() < 2., "{way:?}");
        // Picked.
        let kept = vec![0xff3060, 0x30c060, 0x3060ff];
        let tray = tray_at(next, kept.len(), size);
        look.words = "Copied".into();
        look.tray = Some((tray, kept));
        host.animate_tree(draw(&ui, &t, size, &look)?, m)?;
        drop_chip(&host, next, tray, 3, m)?;
        let run = film(900, "loupe-picked")?;
        assert!(
            run.iter()
                .filter_map(|px| at(px))
                .all(|x| (x - end).abs() < 2.)
        );
        let chip = |px: &[u8]| {
            let (x, y) = (tray[0] + 12 + CHIP / 2, tray[1] + 12 + CHIP / 2);
            px[((y * size[0] + x) * 4) as usize..][..3] == [0x60, 0x30, 0xff]
        };
        assert!(!chip(&run[0]), "it is still on its way");
        assert!(chip(run.last().expect("a frame")), "it landed");
        Ok(())
    }
}
