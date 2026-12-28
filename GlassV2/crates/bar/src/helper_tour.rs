//! An AI helper on the island, played on a bar off the screen: it works, needs the owner and is
//! done, alone and beside the music. `GLASS_PICTURES=<dir>` keeps the pictures.
use super::*;
use crate::activities::Kind;

fn say(bar: &mut Bar, line: &str) -> Result<()> {
    let said = glass_sys::ai_door::Say::parse(line);
    assert!(bar.h.activities.ai(said, 0), "{line}");
    bar.redraw()
}
/// Pixels of about this colour (0xRRGGBB) in the last frame.
fn count(frames: &[(u128, Vec<u8>)], rgb: u32) -> usize {
    let far = |p: &[u8], shift: usize| p[2 - shift].abs_diff((rgb >> (16 - 8 * shift)) as u8);
    let near = |p: &&[u8]| (0..3).all(|i| far(p, i) < 30);
    let last = frames.last().map_or(&[][..], |f| &f.1);
    last.as_chunks::<4>()
        .0
        .iter()
        .filter(|p| near(&&p[..]))
        .count()
}
/// (A busy PC drops frames: it gets three tries. A ring that stands still moves in none.)
fn turns(bar: &mut Bar, at: [u32; 2], way: &str) -> Result<()> {
    let mut most = 0;
    for _ in 0..3 {
        most = most.max(Bar::moves(&bar.frames(500, at, "")?));
        if most >= 20 {
            return Ok(());
        }
    }
    panic!("{way}: the ring turned in {most} frames of half a second");
}
#[test]
fn a_helper_spins_turns_amber_and_ends_in_a_tick() -> Result<()> {
    const AMBER: u32 = 0xffd089;
    const GREEN: u32 = 0x9be8ae;
    let ui = Ui::new_proof()?;
    for beside in [false, true] {
        let mut bar = Bar::new(&ui, settings(&[]))?;
        if beside {
            (bar.d.title, bar.d.playing) = ("One".into(), true);
            bar.redraw()?;
        }
        let way = if beside { "beside" } else { "front" };
        // The mark: the pill's head, or the whole bubble.
        let mark = |bar: &Bar| -> Result<[u32; 2]> {
            let at = bar.p.items.iter().position(|i| i.kind == Kind::Ai);
            assert_eq!(at, Some(usize::from(beside)), "{way}");
            Ok(if beside {
                let b = bar.p.bubbles[0];
                [b.x, b.end()]
            } else {
                bar.ring()
            })
        };
        say(&mut bar, "working glass")?;
        let at = mark(&bar)?;
        bar.frames(900, at, &format!("ai-{way}-1-works"))?;
        turns(&mut bar, at, way)?;
        for (step, line, color) in [
            ("2-asks", "needs_you glass", AMBER),
            ("3-done", "done glass", GREEN),
        ] {
            say(&mut bar, line)?;
            let at = mark(&bar)?;
            let change = bar.frames(1200, at, &format!("ai-{way}-{step}"))?;
            let moved = Bar::moves(&change);
            assert!(moved >= 4, "{way} {step}: it morphs, not in {moved} frames");
            let lit = count(&change, color);
            assert!(lit > 40, "{way} {step}: {lit} pixels of its colour");
            let rest = bar.frames(400, at, "")?;
            assert_eq!(Bar::moves(&rest), 0, "{way} {step}: at rest");
        }
        // Asked again: the ring turns once more, from the closed one.
        say(&mut bar, "working glass")?;
        let at = mark(&bar)?;
        bar.frames(600, at, "")?;
        turns(&mut bar, at, way)?;
        say(&mut bar, "gone")?;
        assert!(bar.p.items.iter().all(|i| i.kind != Kind::Ai));
        if !beside {
            bar.frames(800, [0, 1440], "")?;
            assert!(bar.frames(400, [0, 1440], "")?.is_empty(), "nothing runs");
        }
    }
    Ok(())
}
#[test]
fn reduce_motion_keeps_the_arc_still() -> Result<()> {
    let ui = Ui::new_proof()?;
    let mut s = settings(&[]);
    s.reduce = true;
    let mut bar = Bar::new(&ui, s)?;
    for line in ["working glass", "needs_you glass", "done glass"] {
        say(&mut bar, line)?;
        bar.frames(700, [0, 40], "")?;
        assert!(bar.frames(300, bar.island(), "")?.is_empty(), "{line}");
    }
    Ok(())
}
/// How far the brightest glow at the pill's middle lies from its left and right edge, in pixels:
/// 0 to 2 on the edge, more with a dark crescent between them. None: no glow to see.
fn crescent(px: &[u8], y: usize) -> [Option<usize>; 2] {
    const WIDTH: usize = 2880;
    let alpha = |x: usize| px[(y * WIDTH + x) * 4 + 3];
    let solid = |x: usize| alpha(x) > 140;
    // The pill lies over the middle of the bar; a side bubble 10 pixels past its right end.
    let left = (WIDTH / 2 - 400..WIDTH / 2).find(|&x| solid(x));
    let right = left.and_then(|l| (l + 60..WIDTH).find(|&x| (x..x + 6).all(|x| !solid(x))));
    [left.map(|x| (x, false)), right.map(|x| (x - 1, true))].map(|edge| {
        let (edge, right) = edge?;
        let out = (1..9).map(|i| alpha(if right { edge + i } else { edge - i }));
        let (far, most) = out.enumerate().max_by_key(|(i, a)| (*a, 9 - i))?;
        (most > 24).then_some(far)
    })
}
/// The live test of 26 December (14, 15): the glow is on the pill's edge in every frame while
/// the pill grows, shrinks and leaves, and is lit through a change of its colour.
#[test]
fn the_glow_stays_on_the_edge_of_a_moving_pill() -> Result<()> {
    let ui = Ui::new_proof()?;
    for song in [false, true] {
        let mut bar = Bar::new(&ui, settings(&[]))?;
        if song {
            (bar.d.title, bar.d.playing) = ("One".into(), true);
        }
        bar.redraw()?;
        for line in ["working glass", "needs_you glass", "done glass", "gone"] {
            say(&mut bar, line)?;
            if song && line == "working glass" {
                bar.h.activities.pick(Kind::Ai);
                bar.redraw()?;
            }
            let name = format!("glow-{song}-{}", line.split(' ').next().unwrap_or_default());
            let frames = bar.frames(700, [0, 1440], &name)?;
            let y = bar.p.height as usize;
            let seen: Vec<_> = (frames.iter())
                .map(|(at, px)| (*at, crescent(px, y)))
                .collect();
            // (A bubble that comes or goes passes over the right edge.)
            let sides = if song && ["working glass", "gone"].contains(&line) {
                1
            } else {
                2
            };
            let off = |far: &Option<usize>| far.is_some_and(|n| n > 2);
            // (The last pill goes as a whole: nothing changes its size.)
            if !song && line == "gone" {
                break;
            }
            assert!(
                !seen.iter().any(|(_, s)| s[..sides].iter().any(off)),
                "{line}: {seen:?}"
            );
            let lit = seen.iter().filter(|(_, s)| s[0].is_some()).count();
            if ["needs_you glass", "done glass"].contains(&line) {
                assert_eq!(lit, seen.len(), "{line}: {seen:?}");
            }
        }
    }
    Ok(())
}
/// The live test of 26 December (14): when the bubble leaves, the neck that parted it from the
/// pill does not flash up again.
#[test]
fn the_join_does_not_flash_when_the_bubble_leaves() -> Result<()> {
    let ui = Ui::new_proof()?;
    // (No glow in the gap.)
    let mut bar = Bar::new(&ui, settings(&[("live_style", "plain")]))?;
    (bar.d.title, bar.d.playing) = ("One".into(), true);
    bar.redraw()?;
    say(&mut bar, "working glass")?;
    bar.h.activities.pick(Kind::Ai);
    bar.redraw()?;
    // The middle of the gap, 1 DIP wide.
    let x = bar.p.music.end() + 2;
    let rest = bar.frames(900, [x, x + 1], "")?;
    let most = rest
        .last()
        .map(|f| f.1.iter().skip(3).step_by(4).max().copied());
    assert_eq!(most, Some(Some(0)), "at rest");
    say(&mut bar, "gone")?;
    assert!(bar.p.bubbles.is_empty());
    // A layer that leaves fades from full strength, though its own fade had hidden it. This one
    // stays, empty (`the_join_is_a_neck_of_the_pills_colour`).
    bar.host.layer(draw::JOIN)?;
    Ok(())
}
