//! Force Quit is a separate foreground command. Fixture rows can only be
//! removed from the in-memory fixture and can never construct a native target.
use super::*;
use glass_ui::{Material, Node, Role};
use layout::{badge, rect};

const W: u32 = 448;
const H: u32 = 532;
const CANCEL: usize = 2;
const ASK: usize = 3;
const CONFIRM: usize = 4;
const ROWS: usize = 8;

enum Target {
    Fixture,
    Live(sys::force::Pending),
}
#[derive(Default)]
struct State {
    rows: Vec<Source>,
    selected: Option<usize>,
    page: usize,
    pending: Option<Target>,
    failed: bool,
}
fn row(s: &Source) -> usize {
    100 + s.app.pid as usize
}
impl State {
    fn update(&mut self, mut sources: Vec<Source>) {
        sources.retain(|s| s.hung.is_some());
        sources.sort_by_key(|s| s.hung != Some(true));
        let mut seen = std::collections::HashSet::new();
        sources.retain(|s| seen.insert(s.app.pid));
        let previous = self.selected().map(|s| s.app.clone());
        self.rows = sources;
        self.page = self.page.min(self.rows.len().saturating_sub(1) / ROWS);
        if self.selected().map(|s| &s.app) != previous.as_ref() {
            self.selected = None;
        }
    }
    fn visible(&self) -> impl Iterator<Item = &Source> {
        self.rows.iter().skip(self.page * ROWS).take(ROWS)
    }
    fn selected(&self) -> Option<&Source> {
        self.visible().find(|s| Some(row(s)) == self.selected)
    }
    fn render(&self, ui: &Ui) -> Result<(Node, Vec<usize>)> {
        let confirm = self.pending.is_some();
        let mut keys = vec![];
        let mut parts = vec![(
            24,
            20,
            ui.label(
                "Force Quit Applications",
                20.,
                650,
                W - 48,
                false,
                0xffffffff,
            )?
            .keyed(6),
        )];
        let message = if self.failed {
            "The app could not be stopped."
        } else if confirm {
            "Unsaved changes will be lost."
        } else if self.rows.is_empty() {
            "No available applications"
        } else {
            "Choose an app to close."
        };
        parts.push((
            24,
            52,
            ui.label(
                message,
                13.,
                450,
                W - 48,
                false,
                if self.failed { 0xffffaba4 } else { 0xffdfe3ea },
            )?
            .keyed(7),
        ));
        if confirm {
            let s = self.selected().ok_or("selection")?;
            let name = ui
                .label(
                    &format!("Force quit {}?", s.name),
                    18.,
                    650,
                    W - 64,
                    false,
                    0xffffffff,
                )?
                .keyed(8);
            parts.push(((W - name.size().0) / 2, 281, name));
            parts.push(((W - 84) / 2, 177, badge(ui, s, 84, 0xff5a7198)?.keyed(9)));
        } else {
            for (i, s) in self.visible().enumerate() {
                let id = row(s);
                let on = Some(id) == self.selected;
                let mut children = vec![
                    (10, 7, badge(ui, s, 30, 0xff5a7198)?),
                    (52, 12, ui.label(&s.name, 14., 550, 195, false, 0xffffffff)?),
                ];
                if s.hung == Some(true) {
                    children.push((
                        266,
                        13,
                        ui.label("Not responding", 13., 600, 130, false, 0xffffaca8)?,
                    ));
                }
                let panel = rect(
                    W - 32,
                    44,
                    if on { 0xaa2761a4 } else { 0x201d293f },
                    12.,
                    on.then_some(0x96a4d4ff),
                )?
                .keyed(id)
                .accessible(&s.name, Role::Button)
                .with_children(children)?;
                parts.push((16, 83 + i as u32 * 47, panel));
                keys.push(id);
            }
            if self.rows.len() > ROWS {
                let pages = format!("{} / {}", self.page + 1, self.rows.len().div_ceil(ROWS));
                parts.push((
                    24,
                    482,
                    ui.label(&pages, 13., 450, 100, false, 0xffdfe3ea)?
                        .keyed(10),
                ));
            }
        }
        for (x, id, text, color) in [
            // A double-click on the original Force Quit must never confirm it.
            (
                if confirm { 110 } else { 198 },
                CANCEL,
                "Cancel",
                if confirm { 0xff1675e4 } else { 0x553d4f6a },
            ),
            (
                if confirm { 218 } else { 306 },
                if confirm { CONFIRM } else { ASK },
                "Force Quit",
                0xffbf343c,
            ),
        ] {
            let enabled = id == CANCEL || self.selected().is_some();
            let label = ui.label(
                text,
                14.,
                600,
                114,
                false,
                if enabled { 0xffffffff } else { 0x88ffffff },
            )?;
            let (w, h) = label.size();
            let width = if id == CANCEL { 98 } else { 120 };
            let button = rect(
                width,
                36,
                if enabled { color } else { 0x40ffffff },
                18.,
                Some(0x45ffffff),
            )?
            .keyed(id)
            .accessible(text, Role::Button)
            .with_children(vec![(
                (width - w) / 2,
                36u32.saturating_sub(h) / 2,
                label,
            )])?;
            parts.push((x, if confirm { 354 } else { 472 }, button));
            if enabled {
                keys.push(id)
            }
        }
        Ok((
            rect(W, H, 0xe5242e40, 24., Some(0x5bffffff))?
                .keyed(ROOT)
                .transparent()
                .material(Material::default())
                .with_children(parts)?,
            keys,
        ))
    }
}
fn sample() -> State {
    let mut s = State::default();
    let mut items = fixtures(7);
    for (i, item) in items.iter_mut().enumerate() {
        item.hung = Some(i == 2)
    }
    s.update(items);
    s.selected = s.rows.first().map(row);
    s
}
pub fn proof() -> Result<()> {
    let ui = Ui::new_proof()?;
    let mut s = sample();
    for (name, prompt) in [("force", false), ("force-confirm", true)] {
        s.pending = prompt.then_some(Target::Fixture);
        let (tree, _) = s.render(&ui)?;
        diagnostics::png(
            Path::new(&format!("{name}.png")),
            W,
            H,
            ui.offscreen(&tree, 100)?,
        )?;
    }
    Ok(())
}
/// The hidden Force Quit window; its close waits for the exit animation.
fn window<'a>(ui: &'a Ui, tree: &Node) -> Result<Host<'a>> {
    let host = ui.host(Kind::Popup, tree, 0, false)?;
    host.animate_close();
    Ok(host)
}
/// What keeps Force Quit shut, or closes it.
fn blocked(over_game: bool, full: bool, sharing: bool) -> bool {
    sharing || (full && !over_game)
}
#[test]
fn over_game_only_ignores_the_game() {
    assert!(!blocked(true, true, false), "the hotkey's launch");
    assert!(blocked(false, true, false), "every other launch");
    assert!(blocked(true, true, true), "presentation or capture");
    assert!(!blocked(false, false, false));
}
/// `over_game`: the owner's own shortcut asked, so a game on the screen does not stop it.
pub fn run(fixture: bool, over_game: bool) -> Result<()> {
    if over_game {
        // Before the window exists, on the thread that shows it.
        glass_ui::allow_over_game(true);
    }
    // Its own process (Reduce transparency, Colourful icons).
    if !fixture {
        glass_sys::tint::load();
    }
    glass_sys::tint::draw_as(Some(glass_sys::tint::Surface::Menus));
    let ui = Ui::new()?;
    // Production Force Quit is its own process beside the shell: its own claim, not the preview's.
    let watch = if fixture {
        preview::Watch::new()?
    } else {
        preview::Watch::named("ForceQuit")?
    };
    let Some(watch) = watch else {
        return Ok(());
    };
    let manual = if fixture {
        vec![]
    } else {
        bar::config::Profile::open(Default::default())?.games
    };
    let mut fullscreen = Fullscreen::default();
    let shut = |full| blocked(over_game, full, glass_sys::notifications::sharing());
    if shut(fullscreen.active(&manual)?) {
        return Ok(());
    }
    let worker = (!fixture).then(|| sys::Worker::force(preview::wake()));
    if let Some(w) = &worker {
        w.refresh();
    }
    let mut state = if fixture { sample() } else { State::default() };
    let m = if fixture {
        synthetic(1).motion
    } else {
        motion()?
    };
    let (tree, mut keys) = state.render(&ui)?;
    let mut host = window(&ui, &tree)?;
    let display = preview::display();
    host.place(
        [
            (display.pixels - (W as f32 * host.scale()) as i32) / 2,
            (preview::screen_height() as i32 - (H as f32 * host.scale()) as i32) / 2,
        ],
        24.,
        0,
    )?;
    let mut input = Input::default();
    // A window: in from 0.96 with a 160 ms fade, out to 0.96 in 150 ms on `leave`.
    const OPEN: glass_ui::Appear = glass_ui::Appear {
        ms: 160.,
        ..glass_ui::Appear::ENTER
    };
    const CLOSE: glass_ui::Appear = glass_ui::Appear {
        ms: 150.,
        scale: 0.96,
        ..glass_ui::Appear::EXIT
    };
    host.transition(ROOT, OPEN, false, m)?;
    let focus = host.show_menu()?;
    let mut refresh = Instant::now() + Duration::from_millis(1500);
    while !watch.stopped() {
        let confirming = state.pending.is_some();
        let mut event = input.poll(&mut host, &keys)?;
        if confirming
            && event == Some(Event::Cancel)
            && let Some((13, _, _)) = input.command()
        {
            event = Some(Event::Activate(CANCEL));
        }
        if focus.lost() || shut(fullscreen.active(&manual)?) {
            break;
        }
        let mut dirty = false;
        if let Some(w) = &worker {
            if Instant::now() >= refresh {
                if state.pending.is_none() {
                    w.refresh();
                }
                refresh = Instant::now() + Duration::from_millis(1500);
            }
            if let Some((items, _)) = w.take()
                && state.pending.is_none()
                && event.is_none()
            {
                state.update(items);
                dirty = true;
            }
        }
        if let Some(e) = event {
            dirty = true;
            match e {
                Event::Close | Event::Activate(CANCEL) => {
                    if state.pending.take().is_none() {
                        break;
                    }
                }
                Event::Activate(ASK) if focus.active() && state.pending.is_none() => {
                    state.failed = false;
                    if let Some(s) = state.selected() {
                        state.pending = if fixture {
                            Some(Target::Fixture)
                        } else {
                            sys::force::Pending::select(&s.app).ok().map(Target::Live)
                        };
                        state.failed = state.pending.is_none();
                    }
                }
                Event::Activate(CONFIRM) if focus.active() => {
                    match state.pending.take() {
                        Some(Target::Fixture) => {
                            state.rows.retain(|s| Some(row(s)) != state.selected);
                            state.page = state.page.min(state.rows.len().saturating_sub(1) / ROWS);
                        }
                        Some(Target::Live(p)) => {
                            state.failed = p.confirm(host.hwnd()).is_err();
                            if let Some(w) = &worker {
                                w.refresh();
                            }
                        }
                        None => continue,
                    }
                    state.selected = None;
                }
                Event::Focus(id) | Event::Activate(id)
                    if state.pending.is_none() && state.visible().any(|s| row(s) == id) =>
                {
                    state.selected = Some(id);
                    state.failed = false;
                }
                Event::Wheel(_, d) if state.pending.is_none() => {
                    state.page = if d > 0 {
                        state.page.saturating_sub(1)
                    } else {
                        (state.page + 1).min(state.rows.len().saturating_sub(1) / ROWS)
                    };
                    state.selected = None;
                }
                _ => continue,
            }
        }
        if confirming != state.pending.is_some() {
            input = Input::default();
            if !confirming {
                input.search_keys();
            }
        }
        if dirty {
            let (next, k) = state.render(&ui)?;
            keys = k;
            host.animate_tree(next, m)?;
        }
        if event.is_none() {
            let wait = if fixture {
                Duration::from_secs(86400)
            } else {
                refresh.saturating_duration_since(Instant::now())
            };
            Input::wait_events(Some(&host), &[watch.handle()], wait)?;
        }
    }
    drop(focus);
    if !watch.stopped() {
        let done = host.batched(|h| h.transition(ROOT, CLOSE, true, m))?;
        crate::settle(&mut host, &mut input, done)?;
    }
    Ok(())
}
#[test]
fn frozen_first_deduplicates_and_removes_unsafe_targets() {
    let mut s = sample();
    let mut rows = s.rows.clone();
    rows[1].hung = None;
    rows.push(rows[0].clone());
    s.update(rows);
    assert_eq!(s.rows.len(), 6);
    assert_eq!(s.rows[0].hung, Some(true));
    assert!(s.rows.iter().all(|r| r.hung.is_some()));
}

#[test]
fn reused_pid_does_not_inherit_a_selection() {
    let mut s = sample();
    let mut items = s.rows.clone();
    items[0].app.id += 200;
    s.update(items);
    assert_eq!(s.selected, None);
}

#[test]
fn force_quit_close_waits_for_the_animation() -> Result<()> {
    let ui = Ui::new_proof()?;
    let (tree, _) = sample().render(&ui)?;
    let mut host = window(&ui, &tree)?;
    host.request_close();
    let event = Input::default().poll(&mut host, &[])?;
    assert_eq!(event, Some(Event::Close));
    Ok(())
}

#[test]
fn seven_apps_fit_without_a_pager() {
    let s = sample();
    assert_eq!(s.visible().count(), 7);
}
