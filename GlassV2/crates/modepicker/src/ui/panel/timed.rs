//! The plan card's timed picks: a held or right-clicked plan icon turns the track into a row of
//! end times, and a ring round the icon of a plan with an end drains with its time.
use super::*;
use crate::core::{Timed, Until};
use crate::ui::dur;

/// The mode a timed pick would come back to.
fn back(m: &Model) -> Option<i32> {
    m.status.timed.map_or(m.status.mode(), |t| Some(t.back))
}
/// The plan can have an end: there is another mode to come back to.
pub fn can_end(m: &Model, plan: Plan) -> bool {
    let at = m.plans().into_iter().find(|p| p.0 == plan);
    at.is_some_and(|p| back(m).is_some_and(|b| b != p.1))
}
/// The row is open for this plan.
pub(super) fn picking(m: &Model, plans: &[(Plan, i32)]) -> Option<usize> {
    plans.iter().position(|p| Some(p.0) == m.timing)
}
/// The timed mode, while it is the one in force.
pub(super) fn on(m: &Model) -> Option<Timed> {
    m.status.timed.filter(|t| m.status.mode() == Some(t.mode))
}
/// "Ends in 42 min", "Until unplugged".
pub(super) fn words(t: &Timed, now_ms: u64, game: bool) -> String {
    match (t.until, t.left(now_ms)) {
        // A game keeps the mode until it closes.
        (_, Some(0)) if game => "Ends after the game".into(),
        (_, Some(0)) => "Ending…".into(),
        (_, Some(ms)) => format!("Ends in {}", dur((ms as f64 / 60_000.).ceil())),
        (Until::PluggedIn, _) => "Until plugged in".into(),
        _ => "Until unplugged".into(),
    }
}

/// Round the icon in `cell`: always takes its key, drawn only for the timed plan.
pub(super) fn ring(
    c: &mut Canvas,
    cell: [u32; 4],
    t: Option<(&Timed, u32)>,
    now: u64,
) -> Result<()> {
    const D: u32 = 30;
    let key = c.key();
    let Some((t, argb)) = t else { return Ok(()) };
    let [x, y, w, h] = cell;
    let node = glass_ui::Node::leaf(D, D, glass_ui::Paint::Empty)?;
    c.put(key, x + (w - D) / 2, y + (h - D) / 2, node);
    let ring = glass_ui::Ring {
        // A step only when it shows (a degree), not with every redraw.
        progress: (t.share(now) * 360.).ceil() / 360.,
        argb,
        width: 2.,
        ms: 450.,
        curve: glass_ui::Curve::Out,
    };
    c.marks.ring = Some((key, ring));
    Ok(())
}

/// The picks' own keys: they lie on the track, so its moving end cuts them.
pub(super) const KEYS: usize = 97_000;
/// The end times beside the plan's icon, in the track at (x, y) that widened by `room`.
pub(super) fn choices(
    c: &mut Canvas,
    m: &Model,
    plan: Plan,
    [x, y, w]: [u32; 3],
    room: u32,
) -> Result<()> {
    c.marks.room = room;
    let t = c.t;
    let until = if m.ac() {
        (Until::Unplugged, "Until unplugged")
    } else {
        (Until::PluggedIn, "Until plugged in")
    };
    let times = [
        (Until::Minutes(30), "30 minutes"),
        (Until::Minutes(60), "1 hour"),
        until,
    ];
    let mut at = x + 52;
    for (until, name) in times {
        let r = [at, y + 6, c.measure(name, TILE_SUB)?.0 + 20, 28];
        let id = c.key();
        c.hover_rect(id, r, t.card, t.card_hover, 14.)?;
        c.text_center(r, name, TILE_SUB, t.text)?;
        let says = format!("{} · {name}", plan_title(plan));
        c.hit(id, r, Act::PlanFor(plan, until), &says, Role::Button)?;
        c.one_by_one(x + w - r[0] - r[2]);
        at += r[2] + 6;
    }
    let r = [x + w - 34, y + 6, 28, 28];
    debug_assert!(at <= r[0]);
    let id = c.key();
    c.hover_rect(id, r, 0, t.card_hover, 14.)?;
    c.glyph(r, '\u{e711}', 10., t.muted)?;
    c.hit(id, r, Act::Timing(None), "Not now (Esc)", Role::Button)?;
    c.one_by_one(6);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::{Fake, Picker, State};
    use crate::ui::app::{self, Wave};
    use crate::ui::tests::model;
    use glass_ui::{Input, Kind, Motion, Preset, diagnostics::Observer};
    use std::time::Instant;
    type R = std::result::Result<(), Box<dyn std::error::Error>>;
    const MIN: u64 = 60_000;

    /// Turbo for an hour, `gone` minutes ago, over the mode 3 ("Work"); on the charger.
    fn timed(until: Until, gone: u64) -> Model {
        let mut m = model(true);
        let then = m.now_ms - gone * MIN;
        let mut p = Picker::new(
            Fake::new(3, core::STANDARD),
            State::memory(),
            std::sync::Arc::default(),
            then,
        );
        p.choose_for(Plan::Turbo, None, until, then);
        while p.work(Duration::ZERO, then).is_some() {}
        m.status = Status::of(&mut p);
        m
    }
    fn motion() -> Motion {
        Motion::resolve(Preset::Default, "menus", |_| None, true, false, false)
    }
    fn wave() -> Wave<'static> {
        Wave {
            since: 9e9,
            going: &[],
            scrolled: 0.,
            lands: 0.,
            top: 0,
            bare: false,
        }
    }
    /// Every frame for `ms`: what `look` counts in the box `r` (DIP) of the hidden window.
    fn watch<T>(
        host: &glass_ui::Host,
        [x, y, w, h]: [u32; 4],
        ms: u64,
        picture: &str,
        look: impl Fn(&[[u8; 4]], usize) -> T,
    ) -> std::result::Result<Vec<T>, Box<dyn std::error::Error>> {
        let dir = std::env::var_os("MP_LIVE_PICTURES").map(std::path::PathBuf::from);
        let s = host.scale();
        let mut obs = Observer::proof(host)?;
        let (start, mut seen) = (Instant::now(), Vec::new());
        while start.elapsed() < Duration::from_millis(ms) {
            Input::pump(&mut [])?;
            Input::wait(host, Duration::from_millis(4))?;
            let at = start.elapsed().as_millis();
            let path = dir
                .as_ref()
                .map(|d| d.join(format!("{picture}-{at:04}.png")));
            obs.inspect_fixture(path.as_deref(), |full, _, px| {
                let [x, y, w, h] = [x, y, w, h].map(|v| (v as f32 * s) as usize);
                let px = px.as_chunks::<4>().0;
                let area: Vec<[u8; 4]> = (y..y + h)
                    .flat_map(|r| px[r * full as usize + x..][..w].iter().copied())
                    .collect();
                seen.push(look(&area, w));
            })?;
        }
        Ok(seen)
    }

    #[test]
    fn the_row_offers_the_right_ends_and_fits() -> R {
        let ui = Ui::new_proof()?;
        for light in [false, true] {
            for ac in [true, false] {
                let mut m = model(ac);
                let shut = render(&ui, Theme::new(light), &m, None, 0)?;
                let plans = m.plans();
                for (plan, _) in &plans {
                    if !can_end(&m, *plan) {
                        continue;
                    }
                    m.timing = Some(*plan);
                    let f = render(&ui, Theme::new(light), &m, None, 0)?;
                    assert!(f.cut.is_empty(), "{plan:?}: {:?}", f.cut);
                    assert!(f.outside.is_empty(), "{plan:?}");
                    let ends = |u| f.find(&Act::PlanFor(*plan, u)).is_some();
                    assert!(ends(Until::Minutes(30)) && ends(Until::Minutes(60)));
                    assert_eq!((ends(Until::Unplugged), ends(Until::PluggedIn)), (ac, !ac));
                    assert!(f.find(&Act::Timing(None)).is_some());
                    // Nothing else on the page changes its key, and the panel its height.
                    assert_eq!(f.card, shut.card);
                    for h in &shut.hits {
                        if let Some(now) = f.find(&h.act) {
                            assert_eq!(now.id, h.id, "{:?}", h.act);
                        }
                    }
                }
                let on = m.current(&plans).ok_or("a plan")?;
                assert!(!can_end(&m, plans[on].0), "nothing to go back to");
            }
        }
        // While one runs: its own plan may get a new end, the one it returns to may not.
        let m = timed(Until::Minutes(60), 10);
        assert!(can_end(&m, Plan::Turbo) && can_end(&m, Plan::Gaming));
        assert!(!can_end(&m, Plan::Work));
        Ok(())
    }

    #[test]
    fn the_card_says_how_long() -> R {
        let ui = Ui::new_proof()?;
        let says = |until, gone| {
            let m = timed(until, gone);
            on(&m).map(|t| words(&t, m.now_ms, gone == 60))
        };
        let hour = Until::Minutes(60);
        assert_eq!(says(hour, 18).as_deref(), Some("Ends in 42 min"));
        assert_eq!(says(hour, 60).as_deref(), Some("Ends after the game"));
        assert_eq!(
            says(Until::Unplugged, 600).as_deref(),
            Some("Until unplugged")
        );
        for until in [hour, Until::Unplugged, Until::PluggedIn] {
            for ac in [true, false] {
                let mut m = model(ac);
                m.status = timed(until, 0).status;
                let f = render(&ui, Theme::new(false), &m, None, 0)?;
                assert!(f.cut.is_empty(), "{:?}", f.cut);
            }
        }
        let share = |gone| -> Result<f32> {
            let f = render(&ui, Theme::new(false), &timed(hour, gone), None, 0)?;
            Ok(f.marks.ring.map_or(-1., |r| r.1.progress))
        };
        assert_eq!([share(0)?, share(30)?, share(60)?], [1., 0.5, 0.]);
        let plain = render(&ui, Theme::new(false), &model(true), None, 0)?;
        assert!(plain.marks.ring.is_none());
        Ok(())
    }

    /// Hidden frames: the ring sweeps in, stands for the time left, and fades when a pick
    /// cancels it; the plan's own cell stays.
    #[test]
    fn the_ring_sweeps_in_drains_and_fades() -> R {
        let ui = Ui::new_proof()?;
        let t = Theme::new(false);
        let hour = Until::Minutes(60);
        let see = |m: &Model| render(&ui, t, m, None, 0);
        // The same page without its time: what the ring adds is what differs from it.
        let mut bare = timed(hour, 0);
        bare.status.timed = None;
        let mut f = see(&bare)?;
        let mut host = ui.host(Kind::Popup, &f.tree, 200, false)?;
        f.install(&host)?;
        let cell = f.find(&Act::Plan(Plan::Turbo)).ok_or("turbo")?.r;
        let still = watch(&host, cell, 500, "ring-bare", |a, _| a.to_vec())?;
        let still = still.last().ok_or("a frame")?.clone();
        let count = |a: &[[u8; 4]], _: usize| {
            let far = |p: &[u8; 4], q: &[u8; 4]| (0..3).any(|i| p[i].abs_diff(q[i]) > 24);
            a.iter().zip(&still).filter(|(p, q)| far(p, q)).count()
        };
        let mut full = 0;
        for (step, (gone, live)) in [(0, true), (45, true), (45, false)].into_iter().enumerate() {
            let mut m = timed(hour, gone);
            if !live {
                m.status.timed = None;
            }
            let next = see(&m)?;
            let (shown, _) = app::animate_page(&mut host, &f, next, motion(), false, wave())?;
            app::plan_change(&mut host, &f, &shown, motion());
            let seen = watch(&host, cell, 900, &format!("ring-{step}"), count)?;
            let last = *seen.last().ok_or("a frame")?;
            match step {
                0 => {
                    full = last;
                    assert!(full > 150, "a ring: {seen:?}");
                    let part = seen.iter().filter(|n| **n > 10 && **n < full * 9 / 10);
                    assert!(part.count() > 0, "it sweeps in: {seen:?}");
                }
                1 => {
                    let quarter = last as f32 / full as f32;
                    assert!((0.15..0.40).contains(&quarter), "{quarter}: {seen:?}");
                    assert!(
                        seen.iter().any(|n| *n > last * 3 / 2),
                        "not at once: {seen:?}"
                    );
                }
                _ => {
                    assert!(last < 10, "gone: {seen:?}");
                    assert!(seen.iter().any(|n| *n > 20), "it fades: {seen:?}");
                }
            }
            f = shown;
        }
        Ok(())
    }

    /// Hidden frames: the track widens, the held icon goes to its head and the times come in
    /// beside it as the other icons leave.
    #[test]
    fn the_row_opens_in_place() -> R {
        let ui = Ui::new_proof()?;
        let t = Theme::new(false);
        let mut m = model(true);
        let f = render(&ui, t, &m, None, 0)?;
        let mut host = ui.host(Kind::Popup, &f.tree, 200, false)?;
        f.install(&host)?;
        m.timing = Some(Plan::Turbo);
        let next = render(&ui, t, &m, None, 0)?;
        let first = next.find(&Act::PlanFor(Plan::Turbo, Until::Minutes(30)));
        let last = next.find(&Act::PlanFor(Plan::Turbo, Until::Unplugged));
        let (a, b) = (first.ok_or("first")?.r, last.ok_or("last")?.r);
        let row = [a[0], a[1], b[0] + b[2] - a[0], a[3]];
        // White text in the first and the last time.
        let ink = |px: &[[u8; 4]], w: usize| {
            let (a, b) = (
                w * a[2] as usize / row[2] as usize,
                w * b[2] as usize / row[2] as usize,
            );
            let lit = |from: usize, to: usize| {
                let p = px.iter().enumerate();
                p.filter(|(i, p)| (from..to).contains(&(i % w)) && p[..3].iter().all(|v| *v > 190))
                    .count()
            };
            (lit(0, a), lit(w - b, w))
        };
        let (shown, _) = app::animate_page(&mut host, &f, next, motion(), false, wave())?;
        app::plan_change(&mut host, &f, &shown, motion());
        let seen = watch(&host, row, 1300, "row-open", ink)?;
        let end = *seen.last().ok_or("a frame")?;
        assert!(end.0 > 40 && end.1 > 40, "both are there: {seen:?}");
        let part = seen.iter().filter(|s| s.1 > 0 && s.1 < end.1);
        assert!(part.count() > 0, "it fades in: {seen:?}");
        // Closing puts every icon back.
        m.timing = None;
        let next = render(&ui, t, &m, None, 0)?;
        let (shut, _) = app::animate_page(&mut host, &shown, next, motion(), false, wave())?;
        watch(&host, row, 500, "row-shut", ink)?;
        assert_eq!(shut.keys(), f.keys());
        Ok(())
    }

    /// The picks come in first to last, each only once the strip's end is past it.
    #[test]
    fn the_picks_come_in_order_inside_the_strip() -> R {
        let ui = Ui::new_proof()?;
        let mut m = model(true);
        m.timing = Some(Plan::Turbo);
        let f = render(&ui, Theme::new(false), &m, None, 0)?;
        let due = crate::ui::look::picks_due(&f, motion());
        assert_eq!(due.len(), 4);
        assert!(due.windows(2).all(|d| d[0].1 + 30. <= d[1].1), "{due:?}");
        let ids = [
            f.find(&Act::PlanFor(Plan::Turbo, Until::Minutes(30))),
            f.find(&Act::Timing(None)),
        ];
        let ends = [due[0].0, due[3].0];
        assert_eq!(ids.map(|h| h.map(|h| h.id)), ends.map(Some));
        // The X, 6 DIP from the end: the strip has all but its last 6 behind it.
        let t = due[3].1 / 1000. * std::f32::consts::TAU / 0.35;
        assert!(f.marks.room as f32 * (1. + t) * (-t).exp() <= 6.5);
        assert!(due[3].1 < 400., "{due:?}");
        Ok(())
    }

    /// The time is over: the lit cell travels from Turbo back to Work, it never jumps.
    #[test]
    fn the_highlight_glides_back() -> R {
        let ui = Ui::new_proof()?;
        let t = Theme::new(false);
        let m = timed(Until::Minutes(60), 60);
        let f = render(&ui, t, &m, None, 0)?;
        let mut host = ui.host(Kind::Popup, &f.tree, 200, false)?;
        f.install(&host)?;
        let work = f.find(&Act::Plan(Plan::Work)).ok_or("work")?.r;
        let turbo = f.find(&Act::Plan(Plan::Turbo)).ok_or("turbo")?.r;
        let row = [work[0], work[1] + 1, turbo[0] + turbo[2] - work[0], 3];
        // A strip above the icons: only the lit cell's top is in it. Its brightest column's middle.
        let middle = |a: &[[u8; 4]], w: usize| {
            let sum = |x: usize| -> u32 {
                let rows = a.len() / w;
                (0..rows)
                    .map(|y| a[y * w + x][..3].iter().map(|v| u32::from(*v)).sum::<u32>())
                    .sum()
            };
            let cols: Vec<u32> = (0..w).map(sum).collect();
            let (lo, hi) = cols
                .iter()
                .fold((u32::MAX, 0), |(l, h), v| (l.min(*v), h.max(*v)));
            let lit = cols.iter().enumerate().filter(|c| *c.1 > (lo + hi) / 2);
            let (n, at) = lit.fold((0, 0), |(n, at), c| (n + 1, at + c.0));
            at as f32 / n.max(1) as f32 / w as f32
        };
        let before = *watch(&host, row, 400, "back-0", middle)?
            .last()
            .ok_or("a frame")?;
        let next = render(&ui, t, &model(true), None, 0)?;
        let (shown, _) = app::animate_page(&mut host, &f, next, motion(), false, wave())?;
        app::plan_change(&mut host, &f, &shown, motion());
        let seen = watch(&host, row, 900, "back-1", middle)?;
        let last = *seen.last().ok_or("a frame")?;
        assert!(before > 0.7 && last < 0.3, "{before} -> {last}");
        let between = seen
            .iter()
            .filter(|x| (last + 0.08..before - 0.08).contains(*x));
        assert!(between.count() > 0, "it glides: {seen:?}");
        Ok(())
    }
}
