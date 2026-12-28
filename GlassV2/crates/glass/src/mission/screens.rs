//! One interactive primary host. Secondary hosts take mouse input but never
//! activate, so typing and Escape always address the complete overview.
use super::*;
use sys::desktops::{Display, displays};

fn split(items: Vec<Source>, displays: &[Display]) -> Vec<Vec<Source>> {
    let mut bins = vec![vec![]; displays.len()];
    for s in items {
        let i = displays
            .iter()
            .position(|d| d.origin == s.screen)
            .unwrap_or(0);
        bins[i].push(s);
    }
    bins
}
fn create<'a>(ui: &'a Ui, screens: &[Display], fixture: bool, m: Motion) -> Result<Vec<Pane<'a>>> {
    screens
        .iter()
        .enumerate()
        .map(|(i, d)| {
            let mut model = Model::new(d.size, fixture, m);
            model.origin = d.origin;
            if fixture && i != 0 {
                model.update(fixtures(5));
                for s in &mut model.sources {
                    s.screen = d.origin
                }
            }
            Pane::new(ui, model)
        })
        .collect()
}
fn route(panes: &mut [Pane<'_>], ui: &Ui, i: usize, e: Event) -> Result<Option<(usize, Event)>> {
    if e != Event::Cancel {
        return Ok(Some((i, e)));
    }
    let Some((mut key, _, shift)) = panes[i].input.command() else {
        return Ok(None);
    };
    key = as_enter(key, panes[i].model.query.is_empty());
    if key == 46 {
        return Ok(close_picked(panes));
    }
    if !matches!(key, 9 | 13 | 37..=40) {
        return Ok(panes[i].key_event(key).map(|e| (i, e)));
    }
    let mut cells = Vec::new();
    let mut shelf = Vec::new();
    for (j, p) in panes.iter().enumerate() {
        for slot in &p.frame.slots {
            let [x, y, w, h] = slot.bounds;
            cells.push((j, slot.index, x + w / 2, y + h / 2));
            shelf.push(slot.shelf);
        }
    }
    if cells.is_empty() {
        return Ok(None);
    }
    let selected = cells
        .iter()
        .position(|&(j, k, _, _)| panes[j].model.selected == Some(k));
    let backward = matches!(key, 37 | 38) || key == 9 && shift;
    let n = cells.len();
    let next = if key == 13 {
        match selected.or_else(|| only(&shelf)) {
            Some(n) => n,
            None => return Ok(None),
        }
    } else if let Some(at) = selected {
        let (pane, _, x, y) = cells[at];
        let linear = if backward {
            (at + n - 1) % n
        } else {
            (at + 1) % n
        };
        if matches!(key, 38 | 40) {
            cells
                .iter()
                .enumerate()
                .filter(|(_, c)| c.0 == pane && if backward { c.3 < y } else { c.3 > y })
                .min_by_key(|(_, c)| (c.3.abs_diff(y), c.2.abs_diff(x)))
                .map_or_else(
                    || {
                        (1..=n)
                            .map(|d| {
                                if backward {
                                    (at + n - d) % n
                                } else {
                                    (at + d) % n
                                }
                            })
                            .find(|&k| cells[k].0 != pane)
                            .unwrap_or(if backward { n - 1 } else { 0 })
                    },
                    |(k, _)| k,
                )
        } else {
            linear
        }
    } else if backward {
        n - 1
    } else {
        0
    };
    let (j, k, _, _) = cells[next];
    for (index, p) in panes.iter_mut().enumerate() {
        if index != j && p.model.selected.take().is_some() {
            p.render(ui, false)?;
        }
    }
    let id = panes[j].model.id(k);
    Ok(Some((
        j,
        if key == 13 {
            Event::Activate(id)
        } else {
            Event::Focus(id)
        },
    )))
}
/// What Enter opens with nothing picked (V1): the only window left, or with none the first
/// minimized one. `shelf` marks the minimized cells.
fn only(shelf: &[bool]) -> Option<usize> {
    let mut windows = (0..shelf.len()).filter(|&i| !shelf[i]);
    match (windows.next(), windows.next()) {
        (Some(one), None) => Some(one),
        (None, _) => (!shelf.is_empty()).then_some(0),
        _ => None,
    }
}
/// Space on an empty filter is Enter (V1).
fn as_enter(key: u16, empty: bool) -> u16 {
    if key == 32 && empty { 13 } else { key }
}
/// Delete closes the picked window, and nothing when none is picked.
fn close_picked(panes: &[Pane<'_>]) -> Option<(usize, Event)> {
    panes.iter().enumerate().find_map(|(j, p)| {
        let k = p.model.selected?;
        Some((j, Event::Activate(p.model.id(k) + 1)))
    })
}
#[test]
fn space_is_enter_only_on_an_empty_filter_and_delete_closes_the_pick() -> Result<()> {
    assert_eq!(
        (as_enter(32, true), as_enter(32, false), as_enter(9, true)),
        (13, 32, 9)
    );
    let ui = Ui::new_proof()?;
    let mut panes = [Pane::new(&ui, synthetic(4))?];
    let close = panes[0].model.id(1) + 1;
    assert_eq!(close_picked(&panes), Some((0, Event::Activate(close))));
    panes[0].model.selected = None;
    assert_eq!(close_picked(&panes), None);
    Ok(())
}
#[test]
fn enter_with_nothing_picked_never_guesses() {
    assert_eq!(only(&[false, false]), None);
    assert_eq!(only(&[true, false, true]), Some(1));
    assert_eq!(only(&[true, true]), Some(0));
    assert_eq!(only(&[]), None);
}
#[test]
fn escape_empties_the_filter_before_it_closes() {
    let mut model = synthetic(4);
    assert!(!model.clear_filter(), "nothing typed: Escape closes");
    model.query = "stu".into();
    assert!(model.clear_filter() && model.query.is_empty() && model.selected.is_none());
}
/// An opening shows with its windows, or without them once this is over. Shown before them, the
/// screen went dark, bright again as their pictures came, and dark.
const LIST: Duration = Duration::from_millis(400);
/// Put a list in: under a pane that is still to be shown, or in the open one.
fn fill(
    panes: &mut [Pane<'_>],
    ui: &Ui,
    screens: &[Display],
    (items, strip): (Vec<Source>, Option<sys::desktops::Strip>),
) -> Result<()> {
    for (p, items) in panes.iter_mut().zip(split(items, screens)) {
        p.model.ribbon.sync(strip.clone());
        p.model.update(items);
        if p.open {
            // Late pictures fade in at their place: the screen is dark already.
            p.render(ui, false)?;
        } else {
            p.settle(ui)?;
        }
    }
    Ok(())
}
#[test]
fn it_opens_with_its_windows_already_there() -> Result<()> {
    let ui = Ui::new_proof()?;
    let m = synthetic(1).motion;
    let screens = [Display {
        origin: [0, 0],
        size: [1280, 720],
    }];
    let mut panes = create(&ui, &screens, false, m)?;
    fill(&mut panes, &ui, &screens, (fixtures(4), None))?;
    let p = &panes[0];
    assert!(!p.open && p.model.loaded, "not shown yet");
    // What `show` starts from: every tile, at rest, in the tree the window already holds.
    assert_eq!(p.frame.slots.len(), 4);
    assert!((0..4).all(|i| p.frame.tree.rect_of(p.model.id(i)).is_some()));
    Ok(())
}
pub(super) fn run(watch: Option<std::sync::Arc<preview::Surface>>) -> Result<()> {
    let fixture = watch.is_none();
    let watch = match watch {
        Some(w) => w,
        None => {
            let Some(w) = preview::Surface::open("mission", true)? else {
                return Ok(());
            };
            std::sync::Arc::new(w)
        }
    };
    // The big shelf keeps one still picture behind its glass; the small field stays live.
    glass_sys::tint::draw_as(Some(glass_sys::tint::Surface::PANEL));
    let ui = Ui::new()?;
    let manual = if fixture {
        vec![]
    } else {
        bar::config::Profile::open(Default::default())?.games
    };
    let toggle = fixture.then(sys::Toggle::new).and_then(|v| v.ok());
    let events = WindowEvents::watch()?;
    let mut fullscreen = Fullscreen::default();
    if fullscreen.active(&manual)? || glass_sys::notifications::sharing() {
        return Ok(());
    }
    let worker = (!fixture).then(|| sys::Worker::new(preview::wake()));
    if let Some(w) = &worker {
        w.refresh();
    }
    let mut m = if fixture {
        Motion::resolve(
            Preset::Default,
            "mission",
            |_| None,
            glass_ui::windows_motion()?,
            false,
            false,
        )
    } else {
        motion()?
    };
    let mut screens = displays()?;
    if screens.first().is_none_or(|d| d.origin != [0, 0]) {
        return Err("mission extent".into());
    }
    let mut panes = create(&ui, &screens, fixture, m)?;
    // An opening that waits for its windows, and until when. The fixture has them.
    let ask = || Some(Instant::now() + if fixture { Duration::ZERO } else { LIST });
    let mut opening = ask();
    let mut generation = (events.generation(), events.movement());
    let mut hooks = Some(events);
    let mover = (!fixture).then(|| sys::moves::Mover::new(preview::wake()));
    let mut flight = None;
    let mut wait_looks = looks::Wait::default();
    let mut parked = None;
    while !watch.stopped() {
        if !panes[0].open {
            let idle = parked.get_or_insert_with(|| crate::Parked::now(2));
            // A restore glide owns the thumbnail and animation preference.
            if flight.is_none() && opening.is_none() && idle.remaining(fixture).is_zero() {
                panes.clear();
                if !parked.take().ok_or("park state")?.wait(&ui, &watch)? {
                    return Ok(());
                }
                screens = displays()?;
                if !fixture {
                    m = motion()?;
                }
                // (asked before the panes are built: the list is read meanwhile)
                if let Some(w) = &worker {
                    w.refresh();
                }
                panes = create(&ui, &screens, fixture, m)?;
                if panes.is_empty() {
                    return Err("mission extent".into());
                }
                hooks = Some(WindowEvents::watch()?);
                if let Some(m) = &mover {
                    m.reopen();
                }
                opening = ask();
                continue;
            }
            for p in &mut panes {
                p.host.sync_dpi()?;
            }
        } else {
            parked = None;
        }
        let event = if panes[0].open {
            let mut inputs = panes
                .iter_mut()
                .map(|p| (&mut p.input, &mut p.host, p.frame.keys.as_slice()))
                .collect::<Vec<_>>();
            Input::pump(&mut inputs)?
        } else {
            Input::pump(&mut [])?
        };
        let pressed = watch.requested() || toggle.as_ref().is_some_and(sys::Toggle::pressed);
        let now = hooks
            .as_ref()
            .map_or(generation, |e| (e.generation(), e.movement()));
        if panes[0].open && generation != now && displays()? != screens {
            for p in &mut panes {
                p.action = None;
                p.hide(&ui)?;
            }
            hooks = None;
            flight = None;
            continue;
        }
        if pressed || generation != now {
            generation = now;
            if fullscreen.active(&manual)? || glass_sys::notifications::sharing() {
                for p in &mut panes {
                    p.action = None;
                    p.hide(&ui)?;
                }
                flight = None;
                hooks = None;
                opening = None;
                continue;
            }
            if pressed && opening.take().is_none() {
                if panes[0].open && panes[0].closing.is_none() {
                    for p in &mut panes {
                        p.close()?;
                    }
                } else {
                    if let Some(w) = worker.as_ref().filter(|_| !panes[0].open) {
                        w.refresh();
                    }
                    if hooks.is_none() {
                        if let Some(m) = &mover {
                            m.reopen();
                        }
                        hooks = Some(WindowEvents::watch()?);
                    }
                    let current = displays()?;
                    if current.first().is_none_or(|d| d.origin != [0, 0]) {
                        break;
                    }
                    if !fixture && !panes[0].open {
                        m = motion()?;
                        for p in &mut panes {
                            p.model.motion = m;
                        }
                    }
                    if current != screens {
                        for p in &mut panes {
                            p.hide(&ui)?;
                        }
                        screens = current;
                        panes = create(&ui, &screens, fixture, m)?;
                    }
                    if panes[0].open {
                        // Closing: it turns around, unless a picked window already took off.
                        if flight.is_none() {
                            for p in &mut panes {
                                p.show(&ui)?;
                            }
                        }
                    } else {
                        opening = ask();
                    }
                }
            }
            if panes[0].open
                && panes[0].closing.is_none()
                && let Some(w) = &worker
            {
                w.refresh();
            }
        }
        if !panes[0].open && opening.is_none() {
            wait_looks = Default::default();
        }
        let now = Instant::now();
        let list = wait_looks.next(worker.as_ref().and_then(sys::Worker::take), now);
        let ready = opening.is_some_and(|at| list.is_some() || now >= at);
        if let Some(list) = list
            && (ready || panes[0].open && panes[0].closing.is_none())
        {
            fill(&mut panes, &ui, &screens, list)?;
        }
        if ready {
            opening = None;
            for p in &mut panes {
                p.show(&ui)?;
            }
        }
        let mut moving = false;
        if panes[0].open {
            if !pressed
                && let Some((i, e)) = event
                && let Some((i, e)) = route(&mut panes, &ui, i, e)?
            {
                let before = panes[i].model.query.clone();
                let p = &mut panes[i];
                if i == 0
                    && let Some(m) = mover.as_ref().filter(|m| m.available())
                    && p.closing.is_none()
                    && let Event::Drag(id, _, _) | Event::Release(id) = e
                    && let Some(k) = p.model.index(id)
                    && p.model.id(k) == id
                    && p.model.sources[k].interactive
                {
                    let [x, y] = p.input.position();
                    let app = &p.model.sources[k].app;
                    if matches!(e, Event::Release(_)) {
                        if let Some(target) = p.frame.tree.hit(x as i32, y as i32, &p.frame.keys)
                            && p.model.ribbon.drop_app(m, &p.host, app, target)
                            && let Some(button) = p.frame.tree.rect_of(target)
                        {
                            p.glides.drop_in(app, button, p.host.scale());
                        }
                        p.render(&ui, false)?;
                    } else {
                        p.glides.drag(app, [x, y], p.host.scale());
                    }
                } else {
                    p.event(&ui, e)?;
                }
                if before != panes[i].model.query {
                    let query = panes[i].model.query.clone();
                    for (j, p) in panes.iter_mut().enumerate() {
                        if i == j {
                            continue;
                        }
                        p.model.query.clone_from(&query);
                        p.model.selected = None;
                        p.model.page = 0;
                        p.render(&ui, false)?;
                    }
                }
            }
            // A dropped window Windows did not move: its picture flies back.
            if panes[0].closing.is_none()
                && mover.as_ref().is_some_and(sys::moves::Mover::take_refused)
            {
                panes[0].glides.release();
                panes[0].render(&ui, false)?;
            }
            let lost = panes[0].focus.as_ref().is_some_and(MenuFocus::lost);
            if lost || panes.iter().any(|p| p.closing.is_some()) {
                for p in &mut panes {
                    if lost {
                        p.action = None;
                        p.desktop = None;
                    }
                    if p.closing.is_none() {
                        p.close()?;
                    }
                }
            }
            if panes.iter().any(|p| p.action.is_some())
                && !fullscreen.active(&manual)?
                && !glass_sys::notifications::sharing()
            {
                for s in panes.iter_mut().filter_map(Pane::raise) {
                    let _ = s.app.perform(Command::Restore);
                }
                // A picked minimised window takes off as the overview begins to fade: the
                // flight starts exactly on its picture, so the picture never blinks out.
                if let Some((app, rect)) = panes.iter_mut().find_map(Pane::take_off) {
                    flight = Flight::start(&app, rect, true, None).ok();
                    if let Some(f) = &mut flight {
                        // On screen before the picture under it goes (a failed wait only blinks).
                        let _ = glass_ui::flush_frame();
                        for p in &mut panes {
                            p.glides.hand_over(&app);
                        }
                        f.begin();
                    } else {
                        let _ = app.perform(Command::Restore);
                    }
                }
            }
            for p in &mut panes {
                moving |= p.glides.tick(m);
            }
            if panes[0]
                .closing
                .as_ref()
                .is_some_and(glass_ui::Done::finished)
            {
                let (mut action, mut desktop) = (None, None);
                for p in &mut panes {
                    p.vanish();
                    if let Some(d) = p.desktop.take() {
                        desktop = Some(d);
                    }
                    if let Some((s, _)) = p.action.take() {
                        action = Some(s);
                    }
                }
                // The keys go out only now, with the overview hidden.
                if let Some((strip, index)) = desktop
                    && !fullscreen.active(&manual)?
                    && !glass_sys::notifications::sharing()
                {
                    switch(&strip, index);
                }
                if let Some(s) = action
                    && !fullscreen.active(&manual)?
                    && !glass_sys::notifications::sharing()
                {
                    let _ = s.app.perform(Command::Restore);
                }
            }
        }
        if let Some(f) = &mut flight {
            if f.update().unwrap_or(false) {
                moving = true
            } else {
                flight = None;
            }
        }
        // The hidden panes are made ready once nothing flies over them.
        if flight.is_none() {
            for p in panes.iter_mut().filter(|p| p.stale) {
                p.settle(&ui)?;
            }
        }
        if !panes[0].open && opening.is_none() {
            hooks = None;
        }
        if event.is_none() {
            let p = &panes[0];
            let wait = if moving {
                glass_ui::pacing::wait()?;
                Duration::ZERO
            } else {
                Duration::MAX
            };
            let wait = p.closing.as_ref().map_or(wait, |d| wait.min(d.left()));
            // Awake for a take-off. (A past time is a pick the guard refused: no spin.)
            let now = Instant::now();
            let wait = panes
                .iter()
                .filter(|p| p.action.is_some())
                .filter_map(|p| p.fades)
                .filter(|at| *at > now)
                .fold(wait, |wait, at| wait.min(at - now));
            let wait = wait_looks.left().map_or(wait, |left| wait.min(left));
            let wait = opening.map_or(wait, |at| {
                wait.min(at.saturating_duration_since(Instant::now()))
            });
            let wait = if p.open || moving || opening.is_some() {
                wait
            } else {
                parked_wait(
                    wait,
                    parked
                        .get_or_insert_with(|| crate::Parked::now(2))
                        .remaining(fixture),
                )
            };
            Input::wait_events(Some(&p.host), &watch.signals(), wait)?;
        }
    }
    Ok(())
}
/// A refused switch leaves a line in the error log; it never ends Mission Control.
fn switch(strip: &sys::desktops::Strip, index: usize) {
    use glass_sys::error_log::{self, Call};
    use std::io::Write;
    if let Err(e) = strip.choose(index).call("mission.desktop")
        && let Some(line) = error_log::line("mission", &e, "desktop switch refused")
        && let Ok(mut file) = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open("v2-errors.txt")
    {
        let _ = writeln!(file, "{} {line}", error_log::stamp());
    }
}
#[test]
fn a_picked_minimised_window_flies_before_the_overview_is_gone() {
    let source = include_str!("screens.rs");
    let at = |what: &str| source.find(what).expect("step of the close");
    let hand = at(concat!(".hand_", "over("));
    assert!(at(concat!("Flight::", "start(")) < hand, "the flight is up");
    assert!(hand < at(concat!(".beg", "in()")), "then its clock starts");
    let end = at(concat!("Done::", "finished"));
    assert!(hand < end, "while the overview still fades");
    assert!(end < at(concat!(".van", "ish()")), "no tree work in flight");
}
#[test]
fn a_picked_minimised_window_takes_off_as_the_overview_fades() -> Result<()> {
    let ui = Ui::new_proof()?;
    let m = synthetic(1).motion;
    // Of four fixtures the last two are minimised.
    for pick in [3, 0] {
        let mut p = Pane::new(&ui, Model::new([1280, 720], false, m))?;
        p.model.update(fixtures(4));
        p.settle(&ui)?;
        p.before = Some(1);
        let t0 = Instant::now();
        p.event(&ui, Event::Activate(p.model.id(pick)))?;
        let t1 = Instant::now();
        let delay = Duration::from_millis(180);
        assert!(
            p.fades
                .is_some_and(|at| t0 + delay <= at && at <= t1 + delay)
        );
        p.fades = Some(Instant::now() + Duration::from_secs(60));
        assert!(p.take_off().is_none() && p.action.is_some(), "not yet");
        p.fades = Some(Instant::now());
        let minimised = pick == 3;
        assert_eq!(p.take_off().is_some(), minimised, "window {pick}");
        assert_eq!(
            (p.action.is_none(), p.before.is_none()),
            (minimised, minimised)
        );
        assert!(p.closing.is_some(), "the close runs on");
    }
    Ok(())
}
#[test]
fn the_lit_parts_go_at_the_close_and_come_back_with_a_reopen() -> Result<()> {
    let ui = Ui::new_proof()?;
    let mut p = Pane::new(&ui, synthetic(4))?;
    let id = p.model.id(1);
    p.event(&ui, Event::Hover(Some(id)))?;
    assert_eq!(p.lit, Some(id));
    p.close()?;
    assert_eq!((p.lit, p.model.selected), (None, Some(1)));
    p.closing = None;
    p.render(&ui, true)?;
    assert_eq!(p.lit, Some(id));
    Ok(())
}
/// Retirement may shorten a closed pane's wait, never lengthen a closing
/// deadline or replace the zero wait of a running glide.
fn parked_wait(wait: Duration, retire: Duration) -> Duration {
    wait.min(retire)
}
#[test]
fn closed_pane_keeps_motion_and_deadlines() {
    let s = Duration::from_secs;
    assert_eq!(parked_wait(Duration::ZERO, s(30)), Duration::ZERO);
    assert_eq!(
        parked_wait(Duration::from_millis(80), s(30)),
        Duration::from_millis(80)
    );
    assert_eq!(parked_wait(Duration::MAX, s(30)), s(30));
    assert_eq!(parked_wait(Duration::MAX, Duration::ZERO), Duration::ZERO);
}
#[test]
fn groups_windows_by_monitor_even_at_negative_origins() {
    let monitors = [
        Display {
            origin: [0, 0],
            size: [1280, 720],
        },
        Display {
            origin: [-1920, -30],
            size: [1920, 1080],
        },
    ];
    let mut windows = fixtures(6);
    windows[2].screen = monitors[1].origin;
    windows[4].screen = monitors[1].origin;
    windows[5].screen = [65000, 0];
    let bins = split(windows, &monitors);
    assert_eq!(bins[0].len(), 4);
    assert_eq!(bins[1].len(), 2);
    assert!(bins[1].iter().all(|s| s.screen == monitors[1].origin))
}

// The source is the same test binary in a child process. No tracker,
// desktop capture, user window enumeration, focus transfer or input injection.
#[cfg(test)]
mod cross_process {
    use super::*;
    use std::{
        io::{BufRead, BufReader},
        process::{Command, Stdio},
    };

    #[test]
    #[ignore = "disposable source for the cross-process glide test only"]
    fn source() -> Result<()> {
        if std::env::var_os("GLASS_MISSION_CHILD").is_none() {
            return Ok(());
        }
        let ui = Ui::new()?;
        let tree = layout::rect(128, 84, 0xff306090, 10., None)?;
        let mut host = ui.host(Kind::Bar, &tree, 0, false)?;
        host.place([10, 120], 10., 0)?;
        host.show_inactive()?;
        println!("fixture-handle={}", host.hwnd().0 as isize);
        let start = Instant::now();
        if std::env::var_os("GLASS_MISSION_HANG").is_some() {
            std::thread::sleep(Duration::from_secs(10));
        }
        while start.elapsed() < Duration::from_secs(140) {
            crate::wait_fixture(40)?;
        }
        Ok(())
    }
    #[test]
    #[ignore = "one visible inactive disposable source, hidden overview"]
    fn fifty_cycles() -> Result<()> {
        let mut guard = Fullscreen::default();
        if guard.active(&[])? || glass_sys::notifications::sharing() {
            return Err("blocked".into());
        }
        let exe = std::env::current_exe()?;
        let mut child = Command::new(&exe)
            .args(["--ignored", "--nocapture", "cross_process::source"])
            .env("GLASS_MISSION_CHILD", "1")
            .stdout(Stdio::piped())
            .spawn()?;
        let result = (|| -> Result<()> {
            let mut reader = BufReader::new(child.stdout.take().ok_or("pipe")?);
            let mut line = String::new();
            let id = loop {
                line.clear();
                if reader.read_line(&mut line)? == 0 {
                    return Err("child".into());
                }
                if let Some((_, id)) = line.split_once("fixture-handle=") {
                    break id.trim().parse()?;
                }
            };
            let ui = Ui::new()?;
            let m = synthetic(1).motion;
            let screens = displays()?;
            let mut panes = create(&ui, &screens, false, m)?;
            let p = &mut panes[0];
            let mut source = fixtures(1).remove(0);
            source.app.id = id;
            source.app.pid = child.id();
            source.app.path = exe.to_string_lossy().into_owned();
            source.app.minimized = false;
            source.home = [10, 120, 128, 84];
            if std::env::var_os("GLASS_MISSION_HANG").is_some() {
                crate::wait_fixture(7600)?;
                let hung = sys::force::status(&source.app);
                crate::wait_fixture(3200)?;
                if hung != Some(true) || sys::force::status(&source.app) != Some(false) {
                    return Err("hung fixture".into());
                }
                println!("hung=true recovered=true");
                return Ok(());
            }
            let mut peak = 0;
            for i in 0..50 {
                if guard.active(&[])? || glass_sys::notifications::sharing() {
                    return Err("interrupted".into());
                }
                let hooks = WindowEvents::watch()?;
                // Every other opening has it on the shelf.
                source.app.minimized = i % 2 == 1;
                p.model.update(vec![source.clone()]);
                p.render(&ui, true)?;
                if !p.glides.has_source() {
                    return Err("cross process registration".into());
                }
                while p.glides.tick(m) {
                    glass_ui::flush_frame()?;
                    Input::pump(&mut [])?;
                }
                p.close()?;
                while p.glides.tick(m) {
                    glass_ui::flush_frame()?;
                    Input::pump(&mut [])?;
                }
                p.hide(&ui)?;
                drop(hooks);
                if !p.model.sources.is_empty() || p.glides.has_source() {
                    return Err("stale sources".into());
                }
                let ws = glass_sys::sample()?.private_working_set;
                peak = peak.max(ws);
                if i == 4 || i == 49 {
                    println!(
                        "cycle={} private={ws} peak={peak} handles={}",
                        i + 1,
                        glass_sys::handle_count()?
                    );
                }
            }
            Ok(())
        })();
        let _ = child.kill();
        let _ = child.wait();
        result
    }
}
#[test]
fn a_middle_click_closes_a_window_like_its_x() -> Result<()> {
    let ui = Ui::new_proof()?;
    let mut p = Pane::new(&ui, synthetic(4))?;
    let id = p.model.id(1);
    p.event(&ui, Event::Middle(id))?;
    assert_eq!(p.model.sources.len(), 3);
    assert_eq!(p.model.index(id), None);
    Ok(())
}
#[test]
fn a_click_on_another_desktop_or_new_closes_and_keeps_the_switch() -> Result<()> {
    let ui = Ui::new_proof()?;
    let m = synthetic(1).motion;
    // FIRST + 1 is desktop 2, ADD is New desktop.
    for (id, index) in [(101, 1), (300, 2)] {
        let mut p = Pane::new(&ui, Model::new([1280, 720], false, m))?;
        p.model.ribbon.sync(Some(sys::desktops::Strip {
            ids: vec![Default::default(); 2],
            current: 0,
            windows: vec![],
        }));
        p.settle(&ui)?;
        p.event(&ui, Event::Activate(id))?;
        assert!(p.closing.is_some(), "closes with its normal motion");
        assert_eq!(
            p.desktop.as_ref().map(|d| d.1),
            Some(index),
            "switch waits for the close"
        );
    }
    Ok(())
}
#[test]
fn a_picked_window_is_raised_as_the_close_starts() -> Result<()> {
    let ui = Ui::new_proof()?;
    let m = synthetic(1).motion;
    // Of four fixtures the last two are minimised.
    for (pick, early) in [(0, true), (3, false)] {
        let mut p = Pane::new(&ui, Model::new([1280, 720], false, m))?;
        p.model.update(fixtures(4));
        p.settle(&ui)?;
        assert!(p.raise().is_none(), "nothing is picked");
        p.before = Some(1);
        p.event(&ui, Event::Activate(p.model.id(pick)))?;
        assert!(p.closing.is_some(), "the close runs on");
        assert_eq!(p.raise().is_some(), early, "window {pick}");
        // Raised now: nothing is left to do, or to hand the front to, after the fade.
        assert_eq!((p.action.is_none(), p.before.is_none()), (early, early));
    }
    Ok(())
}
#[test]
fn the_overview_insists_on_the_keyboard() {
    let source = include_str!("../mission.rs");
    let show = &source[source.find("fn show(&mut self, ui").expect("show")..];
    let at = |what: &str| show.find(what).expect("step of the show");
    assert!(at("self.host.insist_front()") < at("self.host.show_menu()?"));
}
#[test]
fn a_hovered_desktop_lights_and_the_current_one_does_not() -> Result<()> {
    let ui = Ui::new_proof()?;
    let mut p = Pane::new(&ui, synthetic(4))?;
    p.event(&ui, Event::Hover(None))?;
    assert_eq!(p.lit, None);
    for id in [101, 300] {
        assert!(p.frame.tree.rect_of(id + desktops::LIGHT).is_some());
        p.event(&ui, Event::Hover(Some(id)))?;
        assert_eq!(p.lit, Some(id));
    }
    p.event(&ui, Event::Hover(Some(100)))?;
    assert_eq!(p.lit, None, "the current desktop has its ring");
    p.event(&ui, Event::Hover(Some(p.model.id(1))))?;
    assert_eq!(p.lit, Some(p.model.id(1)));
    Ok(())
}
