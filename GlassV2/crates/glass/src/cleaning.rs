//! Cleaning mode (Spotlight, "clean"): every screen goes black and the keyboard rests, so both can
//! be wiped. Esc held for a second and a half fills a ring and unlocks; so do a click on Unlock
//! and two minutes. `glass_sys::key_block` holds the keys and gives them back by itself.
use crate::Result;
use glass_sys::{desktop::Fullscreen, key_block as keys, mission::desktops, preview};
use glass_ui::{
    Align, Appear, Curve, Event, Input, Kind, Motion, Node, Paint, Preset, Ring, Role, Ui,
};
use std::time::{Duration, Instant};

const ROOT: usize = 1;
const BLACK: usize = 2;
/// The glass disc with its ring, and the words under it.
const DISC: usize = 3;
const RING: usize = 4;
const WORDS: usize = 5;
const UNLOCK: usize = 6;

const SIDE: u32 = 148;
/// Free space round the disc in its layer, so nothing of its outline lies on the layer's edge.
const ROOM: u32 = 4;
const WIDE: u32 = 520;
const UNLOCK_W: u32 = 116;
const UNLOCK_H: u32 = 38;
/// What no program can switch off, said on the screen.
const STILL_ON: &str =
    "The power button, Ctrl + Alt + Del, Win + L and touchpad gestures still work";

const COMES: Appear = Appear {
    ms: 320.,
    delay: 90.,
    offset: [0., 0.],
    scale: 0.86,
    curve: Curve::Enter,
};
const WORDS_COME: Appear = Appear {
    delay: 150.,
    offset: [0., 10.],
    scale: 1.,
    ..COMES
};
/// The full ring opens over the desktop while the black goes.
const BURSTS: Appear = Appear {
    ms: 380.,
    scale: 2.,
    curve: Curve::Out,
    ..Appear::EXIT
};
const GOES: Appear = Appear {
    ms: 380.,
    curve: Curve::Standard,
    ..Appear::EXIT
};

/// Why the mode must not start now, in words for its row.
pub fn refused() -> Option<&'static str> {
    let games = glass_sys::desktop::owner_games();
    let game = glass_sys::desktop::game_foreground_with(&games)
        || Fullscreen::default().active(&games).unwrap_or(true);
    refusal(
        game,
        || {
            glass_sys::presenter::active()
                || glass_sys::notifications::sharing()
                || glass_sys::pilot_data::capture_in_use()
        },
        keys::in_call,
    )
}
fn refusal(
    game: bool,
    shared: impl FnOnce() -> bool,
    call: impl FnOnce() -> bool,
) -> Option<&'static str> {
    if game {
        Some("Not while a game or a full-screen app is open")
    } else if shared() {
        Some("Not while the camera is on or the screen is shared")
    } else if call() {
        Some("Not during a call")
    } else {
        None
    }
}

fn unlock_at([w, h]: [u32; 2]) -> [u32; 4] {
    let y = (h / 2 + 206).min(h.saturating_sub(UNLOCK_H + 24));
    [(w.saturating_sub(UNLOCK_W)) / 2, y, UNLOCK_W, UNLOCK_H]
}
/// The reasons the black screen ends by itself or by a click (the block holds Esc and its own).
fn over(event: Option<&Event>, block_ended: bool, up: Duration, front_lost: bool) -> bool {
    matches!(event, Some(Event::Activate(UNLOCK) | Event::Close))
        || block_ended
        || up >= keys::LIMIT
        || front_lost
}
#[test]
fn every_way_out_of_cleaning_mode() {
    let short = Duration::from_secs(1);
    assert!(!over(None, false, short, false));
    assert!(!over(Some(&Event::Activate(ROOT)), false, short, false));
    assert!(over(Some(&Event::Activate(UNLOCK)), false, short, false));
    assert!(over(Some(&Event::Close), false, short, false));
    assert!(over(None, true, short, false));
    assert!(over(None, false, keys::LIMIT, false));
    assert!(
        over(None, false, short, true),
        "another window took the keys"
    );
}
/// The disc's body and thin rim as one picture, drawn for 200 %. The engine rounds a `Rect` by
/// 128 px at most: this one, wider than that, came out as a square with round corners.
fn body() -> Result<Node> {
    let (side, radius) = (2 * (SIDE + 2 * ROOM), SIDE as f32);
    let mut bgra = Vec::with_capacity((side * side * 4) as usize);
    let off = |v: u32| v as f32 + 0.5 - side as f32 / 2.;
    for y in 0..side {
        for x in 0..side {
            let deep = radius - off(x).hypot(off(y)) + 0.5;
            let rim = 48. * (2. - deep).clamp(0., 1.);
            // Premultiplied white.
            bgra.extend([((28. + rim) * deep.clamp(0., 1.)).round() as u8; 4]);
        }
    }
    let picture = Paint::Image {
        width: side,
        height: side,
        bgra: bgra.into(),
    };
    Ok(Node::leaf(side / 2, side / 2, picture)?)
}
fn draw(ui: &Ui, [w, h]: [u32; 2]) -> Result<Node> {
    let wide = WIDE.min(w);
    let black = Paint::Rect {
        argb: 0xff000000,
        radius: 0.,
        border: None,
    };
    // Lit glass, but none that shows the desktop: dust is looked for on this black.
    let esc = ui.label("Esc", 30., 600, SIDE, true, 0xf2ffffff)?;
    let (ew, eh) = esc.size();
    let layer = SIDE + 2 * ROOM;
    let disc = Node::leaf(layer, layer, Paint::Empty)?
        .keyed(DISC)
        .entering(Appear::NONE)
        .with_children(vec![
            (0, 0, body()?),
            (ROOM, ROOM, glass_ui::face_light(SIDE, true)?),
            (
                ROOM,
                ROOM,
                Node::leaf(SIDE, SIDE, Paint::Empty)?.keyed(RING),
            ),
            (
                (layer - ew.min(layer)) / 2,
                (layer - eh.min(layer)) / 2,
                esc,
            ),
        ])?;
    let mut lines = vec![];
    for (y, text, size, weight, argb) in [
        (0, "Hold Esc to unlock", 26., 600, 0xe6ffffff),
        (
            42,
            "It unlocks by itself after 2 minutes",
            14.,
            400,
            0x99ffffff,
        ),
        (64, STILL_ON, 12., 400, 0x73ffffff),
    ] {
        let line = ui.label(text, size, weight, wide, true, argb)?;
        lines.push((0, y, line.fixed_width(wide, Align::Center)?));
    }
    let words = Node::leaf(wide, 90, Paint::Empty)?
        .keyed(WORDS)
        .entering(Appear::NONE)
        .with_children(lines)?;
    let text = ui.label("Unlock", 15., 600, UNLOCK_W, false, 0xe6ffffff)?;
    let (tw, th) = text.size();
    let [ux, uy, ..] = unlock_at([w, h]);
    let unlock = Node::leaf(
        UNLOCK_W,
        UNLOCK_H,
        Paint::Rect {
            argb: 0x24ffffff,
            radius: UNLOCK_H as f32 / 2.,
            border: Some(0x33ffffff),
        },
    )?
    .keyed(UNLOCK)
    .entering(Appear::NONE)
    .accessible("Unlock", Role::Button)
    .with_children(vec![(
        (UNLOCK_W - tw.min(UNLOCK_W)) / 2,
        (UNLOCK_H - th.min(UNLOCK_H)) / 2,
        text,
    )])?;
    Ok(Node::leaf(w, h, Paint::Empty)?
        .keyed(ROOT)
        .transparent()
        .with_children(vec![
            (
                0,
                0,
                Node::leaf(w, h, black)?.keyed(BLACK).entering(Appear::NONE),
            ),
            (
                (w - layer.min(w)) / 2,
                (h / 2).saturating_sub(150 + ROOM),
                disc,
            ),
            ((w - wide) / 2, h / 2 + 40, words),
            (ux, uy, unlock),
        ])?)
}
/// The ring fills while Esc is down, in the time the hold takes, and runs back when it is let go.
fn ring(host: &glass_ui::Host, on: bool, m: Motion) -> Result<()> {
    let (progress, ms, curve) = match on {
        true => (1., keys::HOLD.as_millis() as f32, Curve::Linear),
        false => (0., 260., Curve::Out),
    };
    Ok(host.ring(
        RING,
        Ring {
            progress,
            argb: 0xffffffff,
            width: 5.,
            ms,
            curve,
        },
        m,
    )?)
}
fn come(host: &glass_ui::Host, m: Motion) -> Result<()> {
    for id in [BLACK, DISC, WORDS, UNLOCK] {
        host.seed(id, 1., 0.)?;
    }
    host.ease(BLACK, "Opacity", 1., 260., Curve::Out, m)?;
    host.transition(DISC, COMES, false, m)?;
    host.transition(WORDS, WORDS_COME, false, m)?;
    Ok(host.transition(UNLOCK, WORDS_COME, false, m)?)
}
fn go(host: &mut glass_ui::Host, m: Motion) -> Result<glass_ui::Done> {
    Ok(host.batched(|h| {
        h.transition(DISC, BURSTS, true, m)?;
        h.transition(WORDS, Appear::EXIT, true, m)?;
        h.transition(UNLOCK, Appear::EXIT, true, m)?;
        h.transition(BLACK, GOES, true, m)
    })?)
}

/// The black, on its way in or up, and the keyboard block that goes with it.
pub struct Black<'a> {
    screens: Vec<(Input, glass_ui::Host<'a>)>,
    // (the keys come back before the focus)
    block: keys::KeyBlock,
    focus: Option<glass_ui::MenuFocus>,
    since: Instant,
    m: Motion,
}
/// The black starts to come in. Call it as Spotlight begins to close, once that gave the focus
/// back: the two cross, and the desktop never stands bare between them. Then `Black::hold`.
/// The caller has just asked [`refused`]. None: there is no screen.
pub fn start(ui: &Ui) -> Result<Option<Black<'_>>> {
    let prefs = glass_sys::settings_text();
    let m = Motion::current(Preset::Smooth, "spotlight", |k| {
        glass_sys::quick::value(&prefs, k)
    });
    let mut screens = vec![];
    for d in desktops::displays()? {
        // (its size is rounded down to whole DIPs)
        let size = d.size.map(|v| v + 1);
        // One window has the front, the others only cover their screen.
        let kind = if screens.is_empty() {
            Kind::Popup
        } else {
            Kind::Bar
        };
        let mut host = ui.host(kind, &draw(ui, size)?, 0, false)?;
        host.place(d.origin, 0., 0)?;
        host.sync_dpi()?;
        // All of it takes the clicks, so none goes to what lies below.
        host.regions(&[(UNLOCK, unlock_at(size)), (ROOT, [0, 0, size[0], size[1]])])?;
        come(&host, m)?;
        ring(&host, false, m)?;
        screens.push((Input::default(), host));
    }
    let mut focus = None;
    for (_, host) in &screens {
        if focus.is_none() {
            focus = Some(host.show_menu()?);
        } else {
            host.show_inactive()?;
        }
    }
    let Some((_, first)) = screens.first() else {
        return Ok(None);
    };
    let block = keys::KeyBlock::start(first.hwnd().0 as isize, preview::wake());
    Ok(Some(Black {
        screens,
        block,
        focus,
        since: Instant::now(),
        m,
    }))
}
impl Black<'_> {
    /// Until it is unlocked.
    pub fn hold(self, watch: &preview::Surface) -> Result<()> {
        let Self {
            mut screens,
            block,
            focus,
            since,
            m,
        } = self;
        let (mut full, mut held) = (Fullscreen::default(), false);
        loop {
            let event = {
                let mut all: Vec<_> = (screens.iter_mut())
                    .map(|(input, host)| (input, host, &[UNLOCK, ROOT][..]))
                    .collect();
                Input::pump(&mut all)?
            };
            if watch.stopped() {
                return Ok(());
            }
            if watch.requested() {
                // Spotlight's own key: it opens again right after this.
                watch.again();
                break;
            }
            // (the block counts the two minutes itself; this is the window's own count)
            if over(
                event.as_ref().map(|e| &e.1),
                block.ended().is_some(),
                since.elapsed(),
                // (keys of a window in front of the black may never reach the block)
                focus.as_ref().is_some_and(glass_ui::MenuFocus::lost),
            ) || full.active(&glass_sys::desktop::owner_games())?
            {
                break;
            }
            // Unlock lights and presses like every button.
            let scale = match event {
                Some((_, Event::Press(UNLOCK))) => Some(0.94),
                Some((_, Event::Hover(Some(UNLOCK)))) => Some(1.04),
                Some((_, Event::Hover(_) | Event::Release(UNLOCK))) => Some(1.),
                _ => None,
            };
            if let Some(scale) = scale {
                for (_, host) in &mut screens {
                    host.press(UNLOCK, scale != 1., scale, m)?;
                }
            }
            if held != block.holding() {
                held = !held;
                for (_, host) in &screens {
                    ring(host, held, m)?;
                }
            }
            if event.is_none() {
                let left = keys::LIMIT.saturating_sub(since.elapsed());
                Input::wait_events(screens.first().map(|s| &s.1), &watch.signals(), left)?;
            }
        }
        // The keys first: they never wait for the picture.
        drop((block, focus));
        let mut done = vec![];
        for (_, host) in &mut screens {
            done.push(go(host, m)?);
        }
        for ((input, host), done) in screens.iter_mut().zip(done) {
            crate::settle(host, input, done)?;
            host.park();
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use glass_ui::diagnostics::Observer;
    use std::time::Duration;

    #[test]
    fn it_never_starts_in_a_game_a_call_or_a_shared_screen() {
        assert_eq!(refusal(false, || false, || false), None);
        let game = refusal(true, || unreachable!(), || unreachable!());
        assert!(game.is_some_and(|w| w.contains("game")));
        let shared = refusal(false, || true, || unreachable!());
        assert!(shared.is_some_and(|w| w.contains("shared")));
        assert!(refusal(false, || false, || true).is_some_and(|w| w.contains("call")));
    }
    #[test]
    fn unlock_can_be_clicked_on_every_screen_and_the_rest_is_the_black() -> Result<()> {
        let ui = Ui::new_proof()?;
        for size in [[1441, 901], [1921, 1081], [501, 481]] {
            let tree = draw(&ui, size)?;
            let [x, y, w, h] = unlock_at(size);
            assert!(x + w <= size[0] && y + h <= size[1], "{size:?}");
            assert_eq!(tree.rect_of(UNLOCK), Some([x, y, w, h]));
            let at = |x: u32, y: u32| tree.hit(x as i32, y as i32, &[UNLOCK, ROOT]);
            assert_eq!(at(x + w / 2, y + h / 2), Some(UNLOCK));
            assert_eq!((at(2, 2), at(size[0] / 2, 2)), (Some(ROOT), Some(ROOT)));
        }
        Ok(())
    }
    /// Hidden window: it fades to black, the ring fills in the time of the hold and runs back,
    /// and at the end nothing is left over the desktop.
    #[test]
    fn the_black_comes_the_ring_fills_and_it_all_goes() -> Result<()> {
        let ui = Ui::new_proof()?;
        let m = Motion::resolve(Preset::Smooth, "spotlight", |_| None, true, false, false);
        let size = [720, 560];
        let mut host = ui.host(Kind::Popup, &draw(&ui, size)?, 100, false)?;
        let mut o = Observer::proof(&host)?;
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
        // (the proof rounds the corners: the middle of the top edge)
        let alpha = |px: &[u8]| px[size[0] as usize / 2 * 4 + 3];
        // White pixels on the ring's own circle.
        let filled = |px: &[u8]| {
            let r = SIDE as f32 / 2. - 2.5;
            (0..360)
                .filter(|a| {
                    let (s, c) = (*a as f32).to_radians().sin_cos();
                    let x = (size[0] as f32 / 2. + r * c) as u32;
                    let y = (size[1] / 2 - 150 + SIDE / 2) as f32 + r * s;
                    let p = &px[((y as u32 * size[0] + x) * 4) as usize..][..3];
                    p.iter().all(|v| *v > 200)
                })
                .count()
        };
        come(&host, m)?;
        ring(&host, false, m)?;
        let run = film(800, "cleaning")?;
        let last = run.last().ok_or("frames")?;
        assert_eq!(
            (last[size[0] as usize / 2 * 4], alpha(last)),
            (0, 255),
            "black"
        );
        assert!(filled(last) < 20);
        ring(&host, true, m)?;
        let run = film(700, "cleaning-held")?;
        let half = filled(run.last().ok_or("frames")?);
        assert!((60..300).contains(&half), "{half}");
        // Let go too early: it runs back.
        ring(&host, false, m)?;
        let run = film(500, "cleaning-let-go")?;
        assert!(filled(run.last().ok_or("frames")?) < 20);
        ring(&host, true, m)?;
        let run = film(1800, "cleaning-full")?;
        let full = filled(run.last().ok_or("frames")?);
        assert!(full > 340, "{full}");
        let done = go(&mut host, m)?;
        let run = film(800, "cleaning-gone")?;
        assert!(done.finished());
        // (the observer shows no frame without an opaque bright pixel, so the end is not seen)
        let fade: Vec<_> = run.iter().map(|px| alpha(px)).collect();
        assert!(fade.is_sorted_by(|a, b| a >= b), "{fade:?}");
        assert!(fade.last().is_some_and(|a| *a < 235), "{fade:?}");
        Ok(())
    }
    /// The disc and the full ring at the owner's 200 %, from the middle out in every direction:
    /// the outline is as far away everywhere, so no side is cut flat.
    #[test]
    fn the_esc_disc_is_a_full_circle() -> Result<()> {
        let ui = Ui::new_proof()?;
        let m = Motion::resolve(Preset::Smooth, "spotlight", |_| None, true, false, false);
        let size = [540, 500];
        let host = ui.host(Kind::Popup, &draw(&ui, size)?, 200, false)?;
        let mut o = Observer::proof(&host)?;
        for (full, name) in [(false, "disc"), (true, "disc-ring")] {
            let progress = if full { 1. } else { 0. };
            host.ring(
                RING,
                Ring {
                    progress,
                    argb: 0xffffffff,
                    width: 5.,
                    ms: 0.,
                    curve: Curve::Linear,
                },
                m,
            )?;
            let (start, mut last) = (Instant::now(), vec![]);
            while start.elapsed() < Duration::from_millis(500) {
                Input::pump(&mut [])?;
                glass_ui::flush_frame()?;
                o.inspect_fixture(None, |_, _, px| last = px.to_vec())?;
            }
            let [w, h] = size.map(|v| v * 2);
            if let Some(dir) = std::env::var_os("GLASS_SHOTS") {
                let path = std::path::Path::new(&dir).join(format!("{name}.png"));
                glass_ui::diagnostics::png(&path, w, h, last.clone())?;
            }
            let middle = [w / 2, h / 2 - 300 + SIDE].map(|v| v as f32);
            for angle in (0..360).step_by(5) {
                let (s, c) = (angle as f32).to_radians().sin_cos();
                let lit = |r: &u32| {
                    let at = [middle[0] + *r as f32 * c, middle[1] + *r as f32 * s];
                    let [x, y] = at.map(|v| v as u32);
                    last[((y * w + x) * 4) as usize] > 8
                };
                let out = (100..180).rev().find(lit).ok_or("no disc")?;
                assert!(out.abs_diff(SIDE) <= 2, "{name}: {out} px out at {angle}");
            }
        }
        Ok(())
    }
}
