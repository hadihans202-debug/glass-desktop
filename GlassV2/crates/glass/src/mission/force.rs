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
    /// One app; several processes when the Dock's pick has windows in more than one.
    Live(Vec<sys::force::Pending>),
}
use sys::force::Failure;
#[derive(Default)]
struct State {
    rows: Vec<Source>,
    selected: Option<usize>,
    page: usize,
    pending: Option<Target>,
    /// Why the last app is still there, until another one is picked.
    failed: Option<Failure>,
    /// The process ids the Dock asked about, until the first list comes.
    wanted: Vec<u32>,
    ending: bool,
    /// The question is the Dock's, about one app: the window goes when that app does.
    one: bool,
    /// How many lists came in. The second is the last one a wait can bring: it has the icons.
    lists: u32,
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
    /// The Dock's pick: selected, paged to, and returned so the caller can ask about it.
    /// Empty when the list does not hold it (Windows protects it, or it has no window).
    fn pick(&mut self) -> Option<Vec<glass_sys::desktop::dock::AppWindow>> {
        let wanted = std::mem::take(&mut self.wanted);
        if wanted.is_empty() {
            return None;
        }
        let at = |s: &Source| wanted.contains(&s.app.pid);
        if let Some(i) = self.rows.iter().position(at) {
            self.page = i / ROWS;
            self.selected = Some(row(&self.rows[i]));
        }
        Some(
            self.rows
                .iter()
                .filter(|s| at(s))
                .map(|s| s.app.clone())
                .collect(),
        )
    }
    /// The question is up; the Dock's stays up while its app closes.
    fn asking(&self) -> bool {
        self.pending.is_some() || (self.ending && self.one)
    }
    /// A list from the worker; true when there is something new to draw. `ask` makes the
    /// question about the Dock's pick.
    fn take(&mut self, items: Vec<Source>, ask: impl Fn(&[AppWindow]) -> Option<Target>) -> bool {
        self.lists += 1;
        if self.asking() {
            return self.dress(&items);
        }
        self.update(items);
        if let Some(apps) = self.pick() {
            self.pending = ask(&apps);
            self.one = self.pending.is_some();
            self.failed = self.pending.is_none().then_some(Failure::Protected);
        }
        true
    }
    /// All that the window opens with is here: the list, and the icon the question shows.
    fn ready(&self) -> bool {
        let bare = self.pending.is_some() && self.selected().is_some_and(|s| s.icon.is_none());
        self.lists > 1 || (self.lists == 1 && !bare)
    }
    /// The app is gone, or why it is not. True: the window has nothing more to do.
    fn answered(&mut self, result: std::result::Result<(), Failure>) -> bool {
        self.ending = false;
        self.failed = result.err();
        let one = std::mem::take(&mut self.one);
        if one && self.failed.is_some() {
            self.selected = None;
        }
        one && self.failed.is_none()
    }
    /// Names and icons arrive after the first list: the open question takes them too.
    fn dress(&mut self, sources: &[Source]) -> bool {
        let mut changed = false;
        for r in &mut self.rows {
            if let Some(s) = sources.iter().find(|s| s.app.pid == r.app.pid)
                && (r.name != s.name || r.icon.is_some() != s.icon.is_some())
            {
                r.name.clone_from(&s.name);
                r.icon.clone_from(&s.icon);
                changed = true;
            }
        }
        changed
    }
    fn visible(&self) -> impl Iterator<Item = &Source> {
        self.rows.iter().skip(self.page * ROWS).take(ROWS)
    }
    fn selected(&self) -> Option<&Source> {
        self.visible().find(|s| Some(row(s)) == self.selected)
    }
    fn render(&self, ui: &Ui) -> Result<(Node, Vec<usize>)> {
        let confirm = self.asking();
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
        let message = if let Some(why) = self.failed {
            why.text()
        } else if self.ending {
            "Closing the app..."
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
                if self.failed.is_some() {
                    0xffffaba4
                } else {
                    0xffdfe3ea
                },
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
            // An icon that comes late fades in over the letter.
            let key = if s.icon.is_some() { 9 } else { 11 };
            parts.push(((W - 84) / 2, 177, badge(ui, s, 84, 0xff5a7198)?.keyed(key)));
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
    if !fixture {
        state.wanted = std::env::var(sys::force::END_PIDS)
            .unwrap_or_default()
            .split(',')
            .filter_map(|p| p.parse().ok())
            .collect();
    }
    let ask = |apps: &[AppWindow]| {
        let asked: Vec<_> = apps
            .iter()
            .filter_map(|a| sys::force::Pending::select(a).ok())
            .collect();
        (!asked.is_empty()).then_some(Target::Live(asked))
    };
    if let Some(w) = &worker {
        // The window opens with its list or its question, not empty: 300 ms at most.
        let until = Instant::now() + Duration::from_millis(300);
        while !state.ready()
            && let Some(items) = w.next(until.saturating_duration_since(Instant::now()))
        {
            state.take(items, ask);
        }
    }
    let (done, results) = std::sync::mpsc::channel();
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
    if state.asking() {
        input.search_keys();
    }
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
        let confirming = state.asking();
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
                if !state.asking() {
                    w.refresh();
                }
                refresh = Instant::now() + Duration::from_millis(1500);
            }
            if let Some((items, _)) = w.take()
                && (state.asking() || event.is_none())
            {
                dirty |= state.take(items, ask);
            }
        }
        if let Ok(result) = results.try_recv() {
            if state.answered(result) {
                break;
            }
            if let Some(w) = &worker {
                w.refresh();
            }
            dirty = true;
        }
        if let Some(e) = event {
            dirty = true;
            match e {
                Event::Close | Event::Activate(CANCEL) => {
                    if state.pending.take().is_none() {
                        break;
                    }
                    state.one = false;
                }
                Event::Activate(ASK) if focus.active() && !state.asking() => {
                    state.failed = None;
                    if let Some(s) = state.selected() {
                        state.pending = if fixture {
                            Some(Target::Fixture)
                        } else {
                            sys::force::Pending::select(&s.app)
                                .ok()
                                .map(|p| Target::Live(vec![p]))
                        };
                        state.failed = state.pending.is_none().then_some(Failure::Protected);
                    }
                }
                Event::Activate(CONFIRM) if focus.active() => {
                    match state.pending.take() {
                        Some(Target::Fixture) => {
                            state.rows.retain(|s| Some(row(s)) != state.selected);
                            state.page = state.page.min(state.rows.len().saturating_sub(1) / ROWS);
                        }
                        Some(Target::Live(asked)) => {
                            // Off this thread: it waits for the app (and the helper) while the
                            // window keeps moving.
                            state.ending = true;
                            let (done, wake) = (done.clone(), preview::wake());
                            let owner = host.hwnd().0 as isize;
                            std::thread::spawn(move || {
                                let mut result = Ok(());
                                for p in asked {
                                    result = result.and(p.confirm(owner));
                                }
                                let _ = done.send(result);
                                wake();
                            });
                        }
                        None => continue,
                    }
                    // (the Dock's question stays up until its app is gone)
                    if !state.one {
                        state.selected = None;
                    }
                }
                Event::Focus(id) | Event::Activate(id)
                    if !state.asking() && state.visible().any(|s| row(s) == id) =>
                {
                    state.selected = Some(id);
                    state.failed = None;
                }
                Event::Wheel(_, d) if !state.asking() => {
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
        if confirming != state.asking() {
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
fn the_docks_pick_is_selected_on_its_page() {
    let mut s = State::default();
    assert!(s.pick().is_none());
    let mut items = fixtures(12);
    items.iter_mut().for_each(|i| i.hung = Some(false));
    s.update(items);
    let last = s.rows[11].app.clone();
    s.wanted = vec![last.pid];
    let pids = |s: &mut State| {
        s.pick()
            .map(|v| v.iter().map(|a| a.pid).collect::<Vec<_>>())
    };
    assert_eq!(pids(&mut s), Some(vec![last.pid]));
    assert_eq!(
        (s.page, s.selected().map(|r| r.app.pid)),
        (1, Some(last.pid))
    );
    assert!(s.pick().is_none(), "asked once");
    s.wanted = vec![u32::MAX];
    assert_eq!(pids(&mut s), Some(vec![]), "not listed: the window says so");
}

/// Three apps that answer, the first one selected.
#[cfg(test)]
fn three() -> State {
    let mut s = State::default();
    let mut items = fixtures(3);
    items.iter_mut().for_each(|i| i.hung = Some(false));
    s.update(items);
    s.selected = s.rows.first().map(row);
    s
}
/// `run` in this file, without the tests.
#[cfg(test)]
fn run_source() -> &'static str {
    let source = include_str!("force.rs");
    let body = &source[source.find("\npub fn run(").expect("run")..];
    &body[..body.find("\n}\n").expect("its end")]
}
#[test]
fn end_task_on_one_app_closes_the_window() -> Result<()> {
    let ui = Ui::new_proof()?;
    let closing = |one| State {
        one,
        ending: true,
        ..three()
    };
    let mut s = closing(true);
    assert!(s.asking());
    assert_eq!(s.render(&ui)?.1, [CANCEL, CONFIRM], "the question stays");
    assert!(s.answered(Ok(())), "gone: the window closes");
    let mut s = closing(false);
    assert!(!s.asking() && !s.answered(Ok(())), "the list stays");
    let mut s = closing(true);
    assert!(!s.answered(Err(Failure::StillRunning)));
    assert_eq!(s.failed, Some(Failure::StillRunning));
    assert!(!s.asking() && s.selected.is_none(), "the list says why");
    s.render(&ui)?;
    let run = run_source();
    assert!(run.contains("if state.answered(result) {"));
    // Only taking the question reads it alone: a wheel tick while the app closes must not
    // unselect the app the window shows.
    assert!(!run.contains("state.pending.is_none() =>"));
    assert!(!run.contains("if state.pending.is_none() &&"));
    Ok(())
}
#[test]
fn the_docks_question_is_ready_before_the_window_opens() -> Result<()> {
    let ask = |apps: &[AppWindow]| (!apps.is_empty()).then_some(Target::Fixture);
    let mut bare = three().rows;
    bare.iter_mut().for_each(|r| r.icon = None);
    let pid = bare[1].app.pid;
    let docks = || State {
        wanted: vec![pid],
        ..State::default()
    };
    let mut s = docks();
    assert!(!s.ready(), "no list yet");
    assert!(s.take(bare.clone(), ask));
    assert!(s.pending.is_some() && s.one && !s.ready(), "no icon yet");
    let mut full = bare.clone();
    full[1].icon = Some(glass_sys::pilot_data::Image {
        width: 1,
        height: 1,
        pixels: vec![255; 4].into(),
    });
    assert!(s.take(full, ask) && s.ready());
    let (_, keys) = s.render(&Ui::new_proof()?)?;
    assert_eq!(keys, [CANCEL, CONFIRM], "no list and no row");
    // An app without an icon: the second list is the last one.
    let mut s = docks();
    s.take(bare.clone(), ask);
    s.take(bare.clone(), ask);
    assert!(s.ready());
    // The plain list needs no icon.
    let mut s = State::default();
    s.take(bare, ask);
    assert!(s.ready() && s.pending.is_none() && !s.one);
    let run = run_source();
    let at = |s| run.find(s).expect("a step");
    assert!(at("state.ready()") < at("state.render(&ui)"));
    // The first question has the keys of every other: Enter cancels it.
    assert!(at("input.search_keys();") < at("host.show_menu()"));
    Ok(())
}

#[test]
fn seven_apps_fit_without_a_pager() {
    let s = sample();
    assert_eq!(s.visible().count(), 7);
}
