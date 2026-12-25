use super::super::panel;
use super::super::tests::model;
use super::super::{Fans, View};
use super::*;
use crate::core::STANDARD;
use glass_ui::diagnostics::Observer;
use glass_ui::{Input, Kind, Ui};
use std::time::{Duration, Instant};

type R = std::result::Result<(), Box<dyn std::error::Error>>;

fn shown(view: View) -> Model {
    let mut m = model(true);
    m.view = view;
    // The test must not depend on this PC's own animation setting.
    m.more
        .settings
        .values
        .insert("anim_follow_windows".into(), "0".into());
    m.more.fans = Some(Fans {
        rpm: [Some(3400), Some(0)],
        ..Default::default()
    });
    m
}
fn set(m: &mut Model, key: &str, value: &str) {
    m.more.settings.values.insert(key.into(), value.into());
}
fn draw(ui: &Ui, m: &Model) -> std::result::Result<Frame, Box<dyn std::error::Error>> {
    panel::render(ui, Theme::new(false), m, None, 0)
}
fn count(n: &Node) -> usize {
    1 + n.children().iter().map(count).sum::<usize>()
}
fn find(n: &Node, key: usize) -> Option<&Node> {
    if n.key() == Some(key) {
        return Some(n);
    }
    n.children().iter().find_map(|c| find(c, key))
}
/// The latest captured frame after `ms`; a capture is what makes a hidden window compose.
fn capture(
    host: &Host,
    ms: u64,
) -> std::result::Result<(usize, Vec<u8>), Box<dyn std::error::Error>> {
    let mut obs = Observer::proof(host)?;
    let mut last = None;
    let end = Instant::now() + Duration::from_millis(ms);
    while Instant::now() < end || last.is_none() {
        Input::pump(&mut [])?;
        Input::wait(host, Duration::from_millis(8))?;
        obs.inspect_fixture(None, |w, _, px| last = Some((w as usize, px.to_vec())))?;
        if Instant::now() > end + Duration::from_secs(3) {
            return Err("nothing captured".into());
        }
    }
    last.ok_or_else(|| "nothing captured".into())
}
/// The host's pixels inside `r`.
fn cut((w, px): &(usize, Vec<u8>), r: [u32; 4]) -> Vec<u8> {
    let [x, y, rw, rh] = r.map(|v| v as usize);
    (y..y + rh)
        .flat_map(|row| px[(row * w + x) * 4..(row * w + x + rw) * 4].to_vec())
        .collect()
}
/// The same picture: the compositor rounds a resting layer one level up or down from frame to frame.
fn same(a: &[u8], b: &[u8]) -> bool {
    a.len() == b.len() && a.iter().zip(b).all(|(a, b)| a.abs_diff(*b) <= 1)
}
/// Where fan `i`'s well lies in the host's pixels at 100 %.
fn well(f: &Frame, i: usize) -> [u32; 4] {
    let up = |key| f.tree.rect_of(key).expect("in the tree");
    up(f.marks.fans[i].well)
}

#[test]
fn faster_fans_turn_faster_up_to_a_limit() {
    assert_eq!(turns(0), 0.);
    assert!(turns(1200) < turns(3400) && turns(3400) < turns(6000));
    assert_eq!(turns(6000), turns(12_000));
    // Seven blades at 120 Hz move well under half a blade per frame.
    assert!(turns(12_000) * 7. / 120. < 0.25);
}

#[test]
fn fans_follow_their_switch_and_the_motion_settings() -> R {
    let ui = Ui::new()?;
    let mut m = shown(View::Fans);
    let live = |m: &Model| -> std::result::Result<Vec<(u32, bool)>, Box<dyn std::error::Error>> {
        let f = draw(&ui, m)?;
        Ok(f.marks
            .fans
            .iter()
            .map(|f| (f.rpm, f.motion.live))
            .collect())
    };
    assert_eq!(live(&m)?, [(3400, true), (0, true)]);
    m.status.game = true;
    assert_eq!(live(&m)?, [(3400, false), (0, false)], "a game");
    m.status.game = false;
    set(&mut m, "reduce_motion", "1");
    assert_eq!(live(&m)?, [(3400, false), (0, false)], "Reduce motion");
    set(&mut m, "reduce_motion", "0");
    // The cell's own switch does not follow the fans' one (checker B2).
    set(&mut m, "anim_fans", "0");
    let off = draw(&ui, &m)?;
    assert!(off.marks.fans.is_empty());
    m.view = View::Home;
    assert!(draw(&ui, &m)?.marks.cell.ok_or("cell")?.motion.live);
    // Off is the page as it was: the deck's nodes are gone and the rows move up.
    m.view = View::Fans;
    set(&mut m, "anim_fans", "1");
    let on = draw(&ui, &m)?;
    assert_eq!(on.card[3], off.card[3] + DECK[1] + 12);
    assert_eq!(count(&on.tree), count(&off.tree) + 8);
    // Before the first reading the deck is there, standing still.
    m.more.fans = None;
    assert_eq!(live(&m)?, [(0, true), (0, true)]);
    Ok(())
}

/// A steady fan's 2 s readings leave its turn alone (it ends by itself); a new speed turns it
/// again; what `art::loops` releases every time must not count as gone (checker B1).
#[test]
fn a_repeated_frame_does_not_restart_the_fans() -> R {
    let ui = Ui::new_proof()?;
    let mut m = shown(View::Fans);
    let f = draw(&ui, &m)?;
    let mut host = ui.host(Kind::Popup, &f.tree, 100, false)?;
    let spins = || {
        SHOWN.with_borrow(|s| {
            s.discs
                .iter()
                .map(|d| d.spin.map(|s| format!("{s:?}")))
                .collect::<Vec<_>>()
        })
    };
    super::super::art::loops(&host, &f, true);
    let first = spins();
    assert!(first[0].is_some() && first[1].is_none(), "{first:?}");
    for rpm in [3400, 3500, 3300] {
        m.more.fans = Some(Fans {
            rpm: [Some(rpm), Some(0)],
            ..Default::default()
        });
        let f = draw(&ui, &m)?;
        host.set_tree(f.tree.clone())?;
        super::super::art::loops(&host, &f, true);
        assert_eq!(spins(), first, "{rpm} rpm");
    }
    m.more.fans = Some(Fans {
        rpm: [Some(5200), Some(0)],
        ..Default::default()
    });
    let f = draw(&ui, &m)?;
    host.set_tree(f.tree.clone())?;
    super::super::art::loops(&host, &f, true);
    assert_ne!(spins(), first, "a new speed");
    // Another page: forgotten, so coming back turns them again.
    m.view = View::Sound;
    super::super::art::loops(&host, &draw(&ui, &m)?, true);
    assert!(spins().is_empty());
    stop(&host);
    assert!(PICTURES.with_borrow(Vec::is_empty), "bitmaps stay behind");
    Ok(())
}

/// Hidden, on the compositor: the disc lies flat in the middle of its well, turns while our
/// thread only waits, and stands still once stopped.
#[test]
fn a_disc_lies_flat_turns_and_stops() -> R {
    let ui = Ui::new_proof()?;
    let m = shown(View::Fans);
    let f = draw(&ui, &m)?;
    let host = ui.host(Kind::Popup, &f.tree, 100, false)?;
    super::super::art::loops(&host, &f, true);
    let r = well(&f, 0);
    let rest = well(&f, 1);
    let v = host.layer(f.marks.fans[0].well)?;
    assert_eq!((v.Scale()?.X, v.Scale()?.Y), (1., TILT));
    assert_eq!(
        v.CenterPoint()?.Y,
        DISC as f32 / 2.,
        "squashed off its middle"
    );
    let a = capture(&host, 1200)?;
    let b = capture(&host, 150)?;
    assert!(!same(&cut(&a, r), &cut(&b, r)), "the fan does not turn");
    assert!(
        same(&cut(&a, rest), &cut(&b, rest)),
        "the stopped fan turns"
    );
    // Blades are light on the dark floor: the painted disc is as flat as the tilt says.
    let light = |shot: &(usize, Vec<u8>)| {
        let rows = cut(shot, rest);
        let line = |y: usize| &rows[y * DISC as usize * 4..(y + 1) * DISC as usize * 4];
        let bright = |p: &[u8]| p[0] > 70 && p[0].abs_diff(p[2]) < 40;
        let ys: Vec<_> = (0..DISC as usize)
            .filter(|&y| line(y).chunks(4).skip(28).take(20).any(bright))
            .collect();
        (ys[0], ys[ys.len() - 1])
    };
    let (top, bottom) = light(&b);
    assert!(
        (top + bottom).abs_diff(DISC as usize) < 12,
        "{top} {bottom}"
    );
    stop(&host);
    let c = capture(&host, 200)?;
    let d = capture(&host, 150)?;
    assert!(same(&cut(&c, r), &cut(&d, r)), "still turning after stop");
    Ok(())
}

/// Off the charger the discs may not turn on (battery-simple): they run down, not freeze.
#[test]
fn an_unplugged_fan_runs_down_and_reduce_motion_stops_it() -> R {
    let ui = Ui::new_proof()?;
    for (fade, runs_down) in [(false, true), (true, false)] {
        let mut f = draw(&ui, &shown(View::Fans))?;
        let host = ui.host(Kind::Popup, &f.tree, 100, false)?;
        apply(&host, &f);
        capture(&host, 1000)?;
        for fan in &mut f.marks.fans {
            (fan.motion.live, fan.motion.fade) = (false, fade);
        }
        apply(&host, &f);
        let r = well(&f, 0);
        let (a, b) = (capture(&host, 60)?, capture(&host, 200)?);
        assert_eq!(!same(&cut(&a, r), &cut(&b, r)), runs_down, "fade {fade}");
        let (a, b) = (capture(&host, 900)?, capture(&host, 150)?);
        assert!(same(&cut(&a, r), &cut(&b, r)), "at rest");
        stop(&host);
    }
    Ok(())
}

/// The chip rises on screen: some frame shows it on its way, not only low and high.
#[test]
fn a_woken_chip_rises_and_does_not_jump() -> R {
    let ui = Ui::new_proof()?;
    let board = |mode| {
        let mut m = shown(View::Gpu);
        m.more.board = Some(mode);
        draw(&ui, &m)
    };
    let (eco, ultimate) = (board(ECO)?, board(ULTIMATE)?);
    let mut host = ui.host(Kind::Popup, &eco.tree, 100, false)?;
    let key = (1000 * (View::Gpu as usize + 1)..)
        .take(60)
        .filter(|&k| {
            find(&ultimate.tree, k)
                .is_some_and(|n| n.size() == (CHIP[0], CHIP[1]) && n.children().len() == 3)
        })
        .last()
        .ok_or("the RTX")?;
    let [x, y, w, _] = ultimate.tree.rect_of(key).ok_or("rect")?;
    // The chip's top edge where it ends up, and just above where it stood.
    let rows = |shot: &(usize, Vec<u8>)| {
        [y + 2, y + RISE - 1].map(|row| cut(shot, [x + 20, row, w - 40, 1]))
    };
    let low = rows(&capture(&host, 300)?);
    let mut obs = Observer::proof(&host)?;
    let step = Motion::resolve(Preset::Default, "popups", |_| None, true, false, false);
    host.animate_tree(ultimate.tree.clone(), step)?;
    let (mut between, mut last) = (0, low.clone());
    let end = Instant::now() + Duration::from_millis(900);
    while Instant::now() < end {
        Input::pump(&mut [])?;
        Input::wait(&host, Duration::from_millis(4))?;
        obs.inspect_fixture(None, |w, _, px| {
            last = rows(&(w as usize, px.to_vec()));
            between += usize::from(last[0] == low[0] && last[1] != low[1]);
        })?;
    }
    assert!(last[0] != low[0], "it never rose");
    assert!(between > 0, "it jumped");
    Ok(())
}

#[test]
fn the_cell_fills_and_changes_colour_like_the_ring() -> R {
    let ui = Ui::new()?;
    let top = |percent: u8| {
        let px = Pic::Liquid(percent, 0xff22_8855).draw();
        px.chunks(4).position(|p| p[3] > 128).map(|i| i / 84)
    };
    let (low, high, full) = (top(20), top(80), top(100));
    assert!(low > high && high > full, "{low:?} {high:?} {full:?}");
    assert_eq!(top(0), None);
    // The wave never leaves the glass, and its first dip is the plan's.
    for percent in 1..=100 {
        let peak = slosh(percent)[1].0[1];
        let tall = (TALL * f32::from(percent) / 100. + DEPTH) * peak;
        assert!((1. ..=1.1).contains(&peak) && tall <= TALL + DEPTH + 0.01);
    }
    for light in [false, true] {
        let t = Theme::new(light);
        assert_ne!(liquid_colour(&t, 20), liquid_colour(&t, 21));
        for percent in [10, 80] {
            let fill = liquid_colour(&t, percent);
            assert!(contrast(fill, t.text) >= 4.5, "{light} {percent} {fill:x}");
        }
    }
    // Off is the ring, with every other key where it was.
    let mut m = shown(View::Home);
    let on = draw(&ui, &m)?;
    set(&mut m, "anim_cell", "0");
    let off = draw(&ui, &m)?;
    assert!(on.marks.cell.is_some() && off.marks.cell.is_none());
    assert_eq!(on.keys(), off.keys());
    assert_eq!(
        (on.pulse, on.marks.counts.clone()),
        (off.pulse, off.marks.counts.clone())
    );
    Ok(())
}

#[test]
fn the_liquid_rises_only_when_the_charger_arrives() -> R {
    let ui = Ui::new_proof()?;
    let home = |ac: bool| {
        let mut m = shown(View::Home);
        let b = m.stats.battery.as_mut().ok_or("battery")?;
        (b.value.ac, b.value.charging, b.value.percent) = (Some(ac), Some(false), Some(60));
        set(&mut m, "anim_battery_simple", "0");
        draw(&ui, &m)
    };
    let (battery, mains) = (home(false)?, home(true)?);
    let host = ui.host(Kind::Popup, &mains.tree, 100, false)?;
    let liquid = mains.marks.cell.ok_or("cell")?.liquid;
    let mut r = mains.tree.rect_of(liquid).ok_or("rect")?;
    r[2] = 30;
    let moves = |host: &Host| -> std::result::Result<bool, Box<dyn std::error::Error>> {
        let a = capture(host, 90)?;
        let b = capture(host, 700)?;
        Ok(cut(&a, r) != cut(&b, r))
    };
    capture(&host, 300)?;
    apply(&host, &mains);
    assert!(!moves(&host)?, "a fresh open");
    apply(&host, &mains);
    apply(&host, &battery);
    assert!(!moves(&host)?, "unplugged");
    apply(&host, &mains);
    assert!(moves(&host)?, "plugged in");
    apply(&host, &mains);
    assert!(!moves(&host)?, "still plugged in");
    stop(&host);
    Ok(())
}

#[test]
fn the_board_shows_the_mode_and_never_a_sleeping_chip_as_awake() -> R {
    let of = |mode| [chip_state(mode, false), chip_state(mode, true)];
    assert_eq!(of(UNKNOWN), [(false, false); 2]);
    assert_eq!(of(ECO), [(true, true), (false, false)]);
    assert_eq!(of(STANDARD), [(true, true), (true, false)]);
    assert_eq!(of(ULTIMATE), [(true, false), (true, true)]);
    let ui = Ui::new()?;
    let mut m = shown(View::Gpu);
    m.more.board = Some(ECO);
    let eco = draw(&ui, &m)?;
    m.more.board = Some(ULTIMATE);
    let ultimate = draw(&ui, &m)?;
    m.more.board = None;
    let current = draw(&ui, &m)?;
    assert_eq!(m.status.gpu(), STANDARD);
    // The RTX holder is the board's key + 7: its own key is fixed whatever the mode shows.
    let rtx = 1000 * (View::Gpu as usize + 1);
    let holders = |f: &Frame| -> Vec<(usize, u32, usize)> {
        (rtx..rtx + 60)
            .filter_map(|k| find(&f.tree, k))
            .filter(|n| n.size() == (CHIP[0], CHIP[1]) && !n.children().is_empty())
            .map(|n| (n.key().unwrap_or(0), n.origin().1, n.children().len()))
            .collect()
    };
    let (e, s, u) = (holders(&eco), holders(&current), holders(&ultimate));
    assert_eq!([&e, &s, &u].map(|h| h[1].2), [1, 2, 3], "dark, dim, lit");
    assert_eq!(e[1].1, s[1].1 + RISE);
    assert_eq!((e[1].0, s[1].1), (u[1].0, u[1].1));
    set(&mut m, "anim_chip", "0");
    let off = draw(&ui, &m)?;
    assert_eq!(current.card[3], off.card[3] + BOARD[1] + 16 + 12);
    Ok(())
}

/// The strip in front of the chips is solid there: a sunk chip's foot is hidden, without a seam.
#[test]
fn the_lip_is_the_board_itself() {
    for light in [false, true] {
        let (board, lip) = (Pic::Board(light).draw(), Pic::Lip(light).draw());
        let ([bw, _], [w, h]) = (Pic::Board(light).pixels(), Pic::Lip(light).pixels());
        for y in 0..h {
            for x in 0..w {
                let a = ((y * w + x) * 4) as usize;
                let b = (((y + 2 * LIP[1]) * bw + x + 2 * LIP[0]) * 4) as usize;
                assert_eq!(lip[a..a + 4], board[b..b + 4]);
                assert_eq!(lip[a + 3], 255, "{x} {y}");
            }
        }
    }
}

/// Pictures of all three for the eye, light and dark (hidden, no window).
#[test]
fn pictures_of_the_pictures() -> R {
    let dir =
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/modepicker-pictures");
    std::fs::create_dir_all(&dir)?;
    let ui = Ui::new_proof()?;
    let step = Motion::resolve(Preset::Default, "popups", |_| None, true, false, false);
    for (view, mode, name) in [
        (View::Fans, STANDARD, "fans"),
        (View::Home, STANDARD, "cell"),
        (View::Gpu, ECO, "chips-eco"),
        (View::Gpu, STANDARD, "chips-standard"),
        (View::Gpu, ULTIMATE, "chips-ultimate"),
    ] {
        for light in [false, true] {
            let mut m = shown(view);
            m.more.board = Some(mode);
            let f = panel::render(&ui, Theme::new(light), &m, None, 0)?;
            let mut host = ui.host(Kind::Popup, &f.tree, 200, false)?;
            super::super::art::loops(&host, &f, false);
            host.animate_tree(f.tree.clone(), step)?;
            let (w, px) = capture(&host, 500)?;
            let look = if light { "light" } else { "dark" };
            let h = px.len() / 4 / w;
            glass_ui::diagnostics::png(
                &dir.join(format!("3d-{name}-{look}.png")),
                w as u32,
                h as u32,
                px,
            )?;
            stop(&host);
        }
    }
    super::super::art::release();
    Ok(())
}
