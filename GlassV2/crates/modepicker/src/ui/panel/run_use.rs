//! The battery log's card of a tapped run: one bar split between its biggest apps, by Windows'
//! own estimate. The names are only on the page: nothing here is stored or logged.
use super::*;
use glass_sys::battery_use::{APPS, Found, Part};
use glass_ui::{Appear, Curve, Node, Paint};

/// The card's own keys, so the rows under it keep theirs.
const KEYS: usize = 95_000;
/// Per run: another run's bar cross-fades with this one's.
const RUN_KEYS: usize = 50;
const RUNS: usize = 8;
const GAP_X: u32 = 2;
const BAR_H: u32 = 14;
const LINE_H: u32 = 22;
/// The lines of names the card has room for, whatever it shows: no answer moves a run under it.
const LINES: u32 = (APPS as u32 + 1).div_ceil(2);
const COLOURS: [u32; APPS] = [0xffbb91ff, 0xff82baff, 0xff64e5be, 0xffffce64];

/// What the open page knows of the runs tapped on it, by the run's start.
#[derive(Clone, Debug, PartialEq)]
pub enum RunUse {
    Reading,
    Found(Found),
}
/// What the card shows: the picked run and what is known of it.
fn shown(m: &Model) -> Option<(usize, Option<&RunUse>)> {
    let (i, r) = m.run()?;
    let at = started(r)?;
    let known = m.run_use.iter().find(|u| u.0 == at);
    Some((i, known.map(|u| &u.1)))
}
/// A run's start, in unix seconds: its name on the page.
pub fn started(r: &crate::stats::BatteryRun) -> Option<i64> {
    let at = r.points.first()?.when.duration_since(std::time::UNIX_EPOCH);
    Some(at.ok()?.as_secs() as i64)
}

/// Widths that fill `total` with gaps between; the rounding goes to the biggest, the first.
fn widths(shares: &[f32], total: u32) -> Vec<u32> {
    let room = total - GAP_X * (shares.len() as u32 - 1);
    let sum: f32 = shares.iter().sum();
    let mut w: Vec<u32> = shares
        .iter()
        .map(|s| ((s / sum * room as f32) as u32).max(4))
        .collect();
    let rest: u32 = w[1..].iter().sum();
    w[0] = room.saturating_sub(rest);
    w
}
/// Whole percents that add up to 100 with "Other", the last.
fn percents(parts: &[Part]) -> Vec<u32> {
    let mut p: Vec<u32> = parts
        .iter()
        .map(|p| (p.share * 100.).round() as u32)
        .collect();
    p.push(100u32.saturating_sub(p.iter().sum()));
    p
}

pub(super) fn run_use(c: &mut Canvas, m: &Model, y: u32) -> Result<u32> {
    let Some((run, state)) = shown(m) else {
        return Ok(y);
    };
    let t = c.t;
    let (x, w) = (PAD + 14, INNER - 28);
    let parts = match state {
        Some(RunUse::Found(Found::Apps(p))) => p.as_slice(),
        _ => &[],
    };
    let h = 58 + LINES * LINE_H + 6;
    let keep = c.keys_from(KEYS);
    let card = c.key();
    c.text_mid(x, y + 8, w / 4, 20, "What used it", MENU_BOLD, t.text)?;
    let (i, says) = match state {
        // (A tap reads nothing during a game.)
        None if m.status.game => (6, "Not while a game is running"),
        None => (5, "Tap a run to read it"),
        Some(RunUse::Reading) => (0, "Reading…"),
        Some(RunUse::Found(found)) => match found {
            Found::Apps(_) => (1, "Windows' estimate"),
            Found::TooLittle => (2, "Too little logged for this run"),
            Found::Refused => (3, "Windows did not share its log"),
            Found::NeedsHelper => (4, "Turn on the admin helper in ModePicker to see this"),
        },
    };
    let (by, radius) = (y + 38, BAR_H as f32 / 2.);
    // The empty track stays under every state: only what fills it changes.
    c.rect(x, by, w, BAR_H, alpha(t.text, 0x14), radius)?;
    // All that is this run's leaves as one, and another run's comes in as one.
    let own = KEYS + 100 + RUN_KEYS * (run % RUNS);
    c.keys_from(own);
    c.text_right(x + w, y + 8, w * 3 / 4, 20, says, FOOTER, t.muted)?;
    c.word(own + 40 + i);
    let glow = c.key();
    if matches!(state, Some(RunUse::Reading)) {
        // A soft light to and fro along the track (`moves` starts it).
        let part = w * 2 / 5;
        let light = alpha(t.text, 0x30);
        c.rect_keyed(
            glow,
            [x + (w - part) / 2, by, part, BAR_H],
            light,
            radius,
            None,
        )?;
        c.marks.reading = Some(glow);
    }
    if !parts.is_empty() {
        let shares = percents(parts);
        let other = shares.last().copied().unwrap_or(0);
        let count = parts.len() + usize::from(other > 0);
        let sizes: Vec<f32> = shares[..count].iter().map(|p| *p as f32).collect();
        let part = |i: usize| {
            parts
                .get(i)
                .map_or(("Other", None, alpha(t.text, 0x60)), |p| {
                    (p.name.as_str(), p.icon.as_ref(), t.hue(COLOURS[i]))
                })
        };
        let mut at = x;
        for (i, bw) in widths(&sizes, w).into_iter().enumerate() {
            let tint = part(i).2;
            let bar = c.key();
            let fill = Paint::Rect {
                argb: tint,
                radius: 4.,
                border: None,
            };
            let node = Node::leaf(bw, BAR_H, fill)?.filled(1.)?.entering(Appear {
                ms: 120.,
                delay: STEP * i as f32,
                offset: [0.; 2],
                scale: 1.,
                curve: Curve::Out,
            });
            c.put(bar, at, by, node);
            c.marks.grows.push(bar);
            at += bw + GAP_X;
        }
        // The names under the bar, two to a line; they come in as one.
        let names = c.key();
        for (i, share) in shares[..count].iter().enumerate() {
            let (name, icon, tint) = part(i);
            let half = (w - 20) / 2;
            let lx = x + (i as u32 % 2) * (half + 20);
            let ly = by + BAR_H + 8 + (i as u32 / 2) * LINE_H;
            c.rect(lx, ly + 7, 8, 8, tint, 4.)?;
            match icon {
                Some(i) => {
                    let ik = c.key();
                    c.put(ik, lx + 14, ly + 3, app_picture(i, 16, t.light)?);
                }
                None => c.glyph([lx + 14, ly + 3, 16, 16], APP, 13., t.muted)?,
            }
            let share = format!("{share} %");
            let sw = c.text_right(lx + half, ly, half, LINE_H, &share, FOOTER, t.muted)?;
            let nx = lx + 36;
            let room = lx + half - sw - 8 - nx;
            // An app's name can be any length: cut here, whole for screen readers.
            let mut short = name.to_owned();
            while c.measure(&short, FOOTER)?.0 > room && short.chars().count() > 2 {
                short = fit(&short, short.chars().count() - 1);
            }
            c.text_mid(nx, ly, room, LINE_H, &short, FOOTER, t.text)?;
        }
        c.group(names, [x, by + BAR_H, w, h - 38 - BAR_H])?;
    }
    c.group(own, [PAD, y, INNER, h])?;
    c.word(own);
    c.card(card, [PAD, y, INNER, h], t.card, 14., None)?;
    c.keys_from(keep);
    Ok(y + h + GAP)
}

/// Between one part of the bar and the next.
const STEP: f32 = 70.;

/// After the page was shown: a new bar grows from left to right, part after part, and the light
/// of a read runs until the read is over.
pub fn moves(
    host: &glass_ui::Host,
    old: &Frame,
    new: &Frame,
    motion: glass_ui::Motion,
) -> Result<()> {
    if motion.instant {
        return Ok(());
    }
    // Another run's pictures fade over this one's: nothing waits for the old line to go.
    let stay = |k: &&usize| !old.marks.fades.is_empty() && !old.marks.fades.contains(k);
    for &k in new.marks.fades.iter().filter(stay) {
        host.seed(k, 1., 0.)?;
        let fade = Appear {
            delay: -host.held(k),
            scale: 1.,
            ..Appear::ENTER
        };
        host.transition(k, fade, false, motion)?;
    }
    // (no loop with reduce motion or on battery-simple: the still light says it)
    let reading = new.marks.reading.filter(|_| motion.live);
    if let Some(k) = reading.filter(|k| old.marks.reading != Some(*k)) {
        host.cycle(k, glass_ui::Loop::Slide, 0., 2.4, 30, true)?;
    }
    for (i, k) in new.marks.grows.iter().enumerate() {
        if !old.marks.grows.contains(k) {
            host.fill_track(*k, 0.)?;
            host.fill_track_to(*k, 1., 380. + STEP * i as f32, Curve::Enter, motion)?;
        }
    }
    super::live_graph::slide(host, old, new, motion)?;
    for &(k, value) in &new.marks.glides {
        let was = old.marks.glides.iter().find(|g| g.0 == k).map(|g| g.1);
        if let Some(was) = was.filter(|w| *w != value) {
            // (The new tree put it at its end already.)
            host.fill_track(k, was)?;
            host.fill_track_to(k, value, 350., Curve::Out, motion)?;
        }
    }
    Ok(())
}
/// The panel closed on a read: its light stops.
pub fn stop(host: &glass_ui::Host, frame: &Frame) {
    if let Some(k) = frame.marks.reading {
        let _ = host.cycle(k, glass_ui::Loop::Slide, 0., 2.4, 30, false);
    }
}

/// Made-up apps for the preview and the pictures.
pub fn sample() -> Found {
    let part = |name: &str, share| Part {
        name: name.into(),
        share,
        icon: None,
    };
    Found::Apps(vec![
        part("Web Browser", 0.38),
        part("Video Player", 0.21),
        part("Notes and Lists for Everything", 0.12),
        part("Chat", 0.06),
    ])
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::app::{self, Wave};
    use crate::ui::tests::model;
    use glass_ui::{Input, Kind, Motion, Preset, diagnostics::Observer};
    use std::time::Instant;
    type R = std::result::Result<(), Box<dyn std::error::Error>>;

    fn page(state: Option<RunUse>) -> Model {
        let mut m = model(false);
        m.view = View::Session;
        let at = m.run().and_then(|r| started(r.1)).unwrap_or(0);
        m.run_use = state.map(|s| (at, s)).into_iter().collect();
        m
    }

    #[test]
    fn the_shares_fill_the_bar_and_add_up() {
        for shares in [&[96., 1., 1., 1., 1.][..], &[50., 50.], &[100.]] {
            let w = widths(shares, 364);
            assert_eq!(w.iter().sum::<u32>() + GAP_X * (w.len() as u32 - 1), 364);
            assert!(w.iter().all(|w| *w >= 4), "{w:?}");
        }
        let Found::Apps(p) = sample() else { return };
        assert_eq!(percents(&p), [38, 21, 12, 6, 23]);
    }

    #[test]
    fn no_answer_moves_a_run() -> R {
        let ui = Ui::new_proof()?;
        let Found::Apps(mut two) = sample() else {
            return Ok(());
        };
        two.truncate(2);
        let states = [
            None,
            Some(RunUse::Reading),
            Some(RunUse::Found(sample())),
            Some(RunUse::Found(Found::Apps(two))),
            Some(RunUse::Found(Found::TooLittle)),
            Some(RunUse::Found(Found::Refused)),
            Some(RunUse::Found(Found::NeedsHelper)),
        ];
        for light in [false, true] {
            let mut first: Option<Vec<usize>> = None;
            let mut place = None;
            for s in &states {
                let f = render(&ui, Theme::new(light), &page(s.clone()), None, 0)?;
                assert!(f.cut.is_empty(), "{s:?}: {:?}", f.cut);
                assert!(f.outside.is_empty(), "{s:?}: {:?}", f.outside);
                let keys = f.keys();
                assert_eq!(first.get_or_insert_with(|| keys.clone()), &keys, "{s:?}");
                let row = f.find(&Act::PickRun(0)).map(|h| (h.id, h.r));
                assert!(row.is_some());
                let at = (row, f.card);
                assert_eq!(*place.get_or_insert(at), at, "{s:?}");
            }
        }
        // In a game it does not ask for a tap, and the card stays the same size.
        let mut m = page(None);
        let idle = render(&ui, Theme::new(false), &m, None, 0)?;
        m.status.game = true;
        let game = render(&ui, Theme::new(false), &m, None, 0)?;
        assert!(game.cut.is_empty() && game.card == idle.card);
        let word = KEYS + 100 + RUN_KEYS * (m.run().map_or(0, |r| r.0) % RUNS) + 40;
        assert!(idle.tree.rect_of(word + 5).is_some() && game.tree.rect_of(word + 6).is_some());
        // Another run shows nothing of this one's.
        let mut m = page(Some(RunUse::Found(sample())));
        m.run_use[0].0 += 1;
        let f = render(&ui, Theme::new(false), &m, None, 0)?;
        assert!(f.marks.grows.is_empty());
        Ok(())
    }

    /// An app without an icon gets the neutral one: every name begins at the same place.
    #[test]
    fn names_line_up_with_or_without_an_icon() -> R {
        fn all(n: &Node, at: (u32, u32), out: &mut Vec<(u32, u32, u32, u32)>) {
            let at = (at.0 + n.origin().0, at.1 + n.origin().1);
            out.push((at.0, at.1, n.size().0, n.size().1));
            n.children().iter().for_each(|c| all(c, at, out));
        }
        let ui = Ui::new_proof()?;
        let see = |icon: Option<glass_sys::pilot_data::Image>| -> Result<Vec<_>> {
            let Found::Apps(mut p) = sample() else {
                return Ok(Vec::new());
            };
            p.iter_mut().for_each(|p| p.icon.clone_from(&icon));
            let state = RunUse::Found(Found::Apps(p));
            let f = render(&ui, Theme::new(false), &page(Some(state)), None, 0)?;
            let mut out = Vec::new();
            all(&f.tree, (0, 0), &mut out);
            out.retain(|r| r.2 > 24); // the words
            Ok(out)
        };
        let icon = glass_sys::pilot_data::Image {
            width: 1,
            height: 1,
            pixels: vec![255; 4].into(),
        };
        assert_eq!(see(None)?, see(Some(icon))?);
        Ok(())
    }

    /// Hidden frames: the light runs while it reads, then the bar grows from the left, and at
    /// rest nothing moves.
    #[test]
    fn the_bar_grows_from_the_left() -> R {
        let ui = Ui::new_proof()?;
        let t = Theme::new(false);
        let motion = Motion::resolve(Preset::Default, "menus", |_| None, true, false, false);
        let dir = std::env::var_os("MP_LIVE_PICTURES").map(std::path::PathBuf::from);
        let f = render(&ui, t, &page(None), None, 0)?;
        let mut host = ui.host(Kind::Popup, &f.tree, 200, false)?;
        f.install(&host)?;
        let s = host.scale();
        let mut turn = |f: &Frame, state, name: &str, motion: Motion| {
            let next = render(&ui, t, &page(Some(state)), None, 0)?;
            let wave = Wave {
                since: 9e9,
                going: &[],
                scrolled: 0.,
                lands: 0.,
                top: 0,
                bare: false,
            };
            let (shown, _) = app::animate_page(&mut host, f, next, motion, false, wave)?;
            moves(&host, f, &shown, motion)?;
            // The middle line of the bar: how much of it is coloured, and what it looks like.
            let [x, y, w] = [
                shown.card[0] + PAD + 14,
                shown.card[1] + HEAD + FADE + 176 + GAP + 38 + BAR_H / 2,
                INNER - 28,
            ]
            .map(|v| (v as f32 * s) as usize);
            let mut obs = Observer::proof(&host)?;
            let (start, mut seen) = (Instant::now(), Vec::new());
            while start.elapsed() < Duration::from_millis(1100) {
                Input::pump(&mut [])?;
                Input::wait(&host, Duration::from_millis(4))?;
                let ms = start.elapsed().as_millis();
                let path = dir.as_ref().map(|d| d.join(format!("{name}-{ms:04}.png")));
                obs.inspect_fixture(path.as_deref(), |full, _, px| {
                    let row = &px.as_chunks::<4>().0[y * full as usize + x..][..w];
                    let vivid = |p: &[u8; 4]| {
                        let (lo, hi) = (p[0].min(p[1]).min(p[2]), p[0].max(p[1]).max(p[2]));
                        hi - lo > 60
                    };
                    let left = row[..w / 2].iter().filter(|p| vivid(p)).count();
                    let right = row[w / 2..].iter().filter(|p| vivid(p)).count();
                    seen.push((ms, left, right, row.to_vec()));
                })?;
            }
            Ok::<_, Box<dyn std::error::Error>>((shown, seen))
        };
        let (reading, seen) = turn(&f, RunUse::Reading, "use-0", motion)?;
        let late: Vec<_> = seen.iter().filter(|s| s.0 > 600).collect();
        assert!(
            late.windows(2).any(|w| w[0].3 != w[1].3),
            "the light runs: {} frames",
            late.len()
        );
        let (found, seen) = turn(&reading, RunUse::Found(sample()), "use-1", motion)?;
        let said: Vec<_> = seen.iter().map(|s| (s.0, s.1, s.2)).collect();
        let last = said.last().ok_or("a frame")?;
        assert!(last.1 > w_of(s) / 3 && last.2 > 40, "{said:?}");
        let part = said
            .iter()
            .filter(|s| s.1 > 0 && s.1 + s.2 < last.1 + last.2);
        assert!(part.count() > 0, "it grows: {said:?}");
        // (the narrow reading light may still be fading on the right)
        assert!(
            said.iter().all(|s| s.2 < last.2 / 3 || s.1 > 0),
            "from the left: {said:?}"
        );
        // Reduce motion: the reading light stands still.
        let still = Motion {
            fade: true,
            live: false,
            ..motion
        };
        let (_, seen) = turn(&found, RunUse::Reading, "use-2", still)?;
        let late: Vec<_> = seen.iter().filter(|s| s.0 > 600).collect();
        assert!(late.windows(2).all(|w| w[0].3 == w[1].3), "it stands still");
        Ok(())
    }
    fn w_of(scale: f32) -> usize {
        ((INNER - 28) as f32 * scale) as usize
    }
}
