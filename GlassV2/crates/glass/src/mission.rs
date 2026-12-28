//! Mission Control keeps one host per display. It never copies pixels from a user window.
mod desktops;
pub mod force;
mod glide;
mod layout;
mod looks;
mod screens;
use crate::Result;
use glass_sys::{
    desktop::{
        Fullscreen, WindowEvents,
        dock::{AppWindow, Command, Flight},
    },
    mission::{self as sys, Source},
    preview,
};
use glass_ui::{
    Appear, Curve, Event, Host, Input, Kind, MenuFocus, Motion, Preset, Ui, diagnostics,
};
use layout::{Frame, ROOT, key};
pub(crate) use looks::prepare;
use std::{
    collections::HashMap,
    path::Path,
    time::{Duration, Instant},
};

#[derive(Clone)]
struct Model {
    sources: Vec<Source>,
    query: String,
    page: usize,
    selected: Option<usize>,
    close_hint: Option<usize>,
    /// The desktop strip button under the pointer.
    hover: Option<usize>,
    size: [u32; 2],
    motion: Motion,
    fixture: bool,
    /// The windows are known: before the first list nothing says there are none.
    loaded: bool,
    ids: HashMap<(isize, u32), usize>,
    serial: usize,
    origin: [i32; 2],
    ribbon: desktops::Ribbon,
    /// Built tiles from the last frame: a hover rebuilds only the two tiles it changes.
    tiles: std::cell::RefCell<HashMap<layout::TileKey, glass_ui::Node>>,
}
impl Model {
    fn new(size: [u32; 2], fixture: bool, motion: Motion) -> Self {
        let mut model = Self {
            sources: vec![],
            query: String::new(),
            page: 0,
            selected: None,
            close_hint: None,
            hover: None,
            size,
            motion,
            fixture,
            loaded: false,
            ids: HashMap::new(),
            serial: 0,
            origin: [0, 0],
            ribbon: if fixture {
                desktops::Ribbon::fixture()
            } else {
                Default::default()
            },
            tiles: Default::default(),
        };
        if fixture {
            model.update(fixtures(8))
        }
        model
    }
    fn update(&mut self, items: Vec<Source>) {
        let previous = self.selected.map(|i| self.id(i));
        self.sources = items;
        self.loaded = true;
        self.ids
            .retain(|k, _| self.sources.iter().any(|s| *k == (s.app.id, s.app.pid)));
        for s in &self.sources {
            self.ids.entry((s.app.id, s.app.pid)).or_insert_with(|| {
                self.serial += 1;
                self.serial
            });
        }
        self.selected = previous.and_then(|v| self.index(v));
    }
    fn select(&mut self, id: usize) -> bool {
        let next = self.index(id);
        let hint = next
            .filter(|&i| id == self.id(i) + 1 && !self.sources[i].interactive)
            .map(|_| id);
        let hover = desktops::Ribbon::is_button(id).then_some(id);
        let changed = self.selected != next || self.close_hint != hint || self.hover != hover;
        self.hover = hover;
        self.selected = next;
        self.close_hint = hint;
        changed
    }
    fn id(&self, index: usize) -> usize {
        let app = &self.sources[index].app;
        key(self.ids[&(app.id, app.pid)])
    }
    /// Escape empties a typed filter first (V1); true when there was one.
    fn clear_filter(&mut self) -> bool {
        if self.query.is_empty() {
            return false;
        }
        self.query.clear();
        self.page = 0;
        self.selected = None;
        true
    }
    fn index(&self, id: usize) -> Option<usize> {
        (0..self.sources.len()).find(|&i| self.id(i) == id || self.id(i) + 1 == id)
    }
}
fn fixtures(count: usize) -> Vec<Source> {
    let names = [
        "Sketchbook",
        "Studio",
        "Harbor",
        "Gallery",
        "Studio Notes",
        "Library",
        "Clock",
        "Weather",
    ];
    (0..count)
        .map(|i| {
            let n = i % names.len();
            Source {
                interactive: true,
                app: AppWindow {
                    id: 100 + i as isize,
                    pid: 100 + i as u32,
                    path: String::new(),
                    aumid: None,
                    minimized: i + 2 >= count,
                    foreground: false,
                    tucked: false,
                },
                name: names[n].into(),
                title: format!("Window {}", i + 1),
                icon: None,
                hung: None,
                home: [
                    50 + 40 * n as i32,
                    40 + 30 * n as i32,
                    720 + 80 * (n % 3) as i32,
                    490,
                ],
                screen: [0, 0],
            }
        })
        .collect()
}
fn motion() -> Result<Motion> {
    let settings = glass_sys::settings_text();
    let get = |key: &str| glass_sys::quick::value(&settings, key);
    // Re-read on every open: settings, reduce motion, power and the game gate.
    Ok(Motion::current(Preset::Default, "mission", get))
}
struct Pane<'a> {
    glides: glide::Glides,
    focus: Option<MenuFocus>,
    /// The app in front when it opened: Escape gives it the front back.
    before: Option<isize>,
    host: Host<'a>,
    input: Input,
    frame: Frame,
    model: Model,
    /// The close fade's end (the compositor decides, not a timer).
    closing: Option<glass_ui::Done>,
    action: Option<(Source, [i32; 4])>,
    /// The desktop to switch to once this is hidden.
    desktop: Option<(sys::desktops::Strip, usize)>,
    open: bool,
    /// The tile whose hover parts are lit.
    lit: Option<usize>,
    /// The shelf tiles whose picture covers their big icon.
    covered: std::collections::HashSet<usize>,
    /// When the closing overview begins to fade: a picked minimised window takes off then.
    fades: Option<Instant>,
    /// Hidden, its tree not yet made ready for the next opening.
    stale: bool,
}
/// The close: the last part of the pictures' flight home, so no window is seen twice.
const LEAVE: Appear = Appear {
    ms: 100.,
    delay: 180.,
    offset: [0.; 2],
    scale: 1.,
    curve: Curve::Exit,
};
const DIM: f32 = 200.;
impl<'a> Pane<'a> {
    fn new(ui: &'a Ui, model: Model) -> Result<Self> {
        Self::build(ui, model, true)
    }
    /// `hidden`: production, built unseen. The frame proof needs it seen, as a click-through
    /// preview that never takes focus.
    fn build(ui: &'a Ui, model: Model, hidden: bool) -> Result<Self> {
        let frame = layout::frame(ui, &model, None)?;
        let mut host = ui.host(
            if model.origin == [0, 0] {
                Kind::Popup
            } else {
                Kind::Bar
            },
            &frame.tree,
            if hidden {
                0
            } else {
                preview::display().percent
            },
            !hidden,
        )?;
        host.place(model.origin, 0., 0)?;
        host.sync_dpi()?;
        let mut pane = Self {
            glides: Default::default(),
            focus: None,
            before: None,
            host,
            input: Input::default(),
            frame,
            model,
            closing: None,
            action: None,
            desktop: None,
            open: false,
            lit: None,
            covered: Default::default(),
            fades: None,
            stale: false,
        };
        pane.light(&|_| true)?;
        Ok(pane)
    }
    fn render(&mut self, ui: &Ui, opening: bool) -> Result<()> {
        let frame = layout::frame(ui, &self.model, None)?;
        let m = self.model.motion;
        // A hover changes no tree (the hover parts fade on their layers): this is a no-op then.
        self.host.animate_tree(frame.tree.clone(), m)?;
        self.animate(&frame, opening)?;
        self.glides
            .target(&self.host, &frame, &self.model, opening)?;
        let old = std::mem::replace(&mut self.frame, frame);
        self.cover(&|id| old.tree.rect_of(id + layout::STAND_IN).is_none())?;
        self.light(&|id| !old.keys.contains(&id))
    }
    /// A shelf cell's big icon stands in for a missing picture. Under one it is clear, or it
    /// shows as the picture moves or fades. `fresh`: the tile's icon is new to this update.
    fn cover(&mut self, fresh: &dyn Fn(usize) -> bool) -> Result<()> {
        let mut covered = std::collections::HashSet::new();
        for slot in self.frame.slots.iter().filter(|s| s.shelf) {
            let id = self.model.id(slot.index);
            let on = self.glides.covers(&self.model.sources[slot.index].app);
            if on != self.covered.contains(&id) {
                let icon = id + layout::STAND_IN;
                if on && fresh(id) {
                    // A new icon under a picture starts clear, not with the engine's entrance.
                    self.host.seed(icon, 1., 0.)?;
                } else {
                    let to = if on { 0. } else { 1. };
                    let m = self.model.motion;
                    self.host.ease(icon, "Opacity", to, 100., Curve::Out, m)?;
                }
            }
            if on {
                covered.insert(id);
            }
        }
        self.covered = covered;
        Ok(())
    }
    /// Fade the hover parts: in 100 ms on the hovered tile, out 200 ms on the one it
    /// left. Tiles `fresh` to this update start clear (or lit, if hovered).
    fn light(&mut self, fresh: &dyn Fn(usize) -> bool) -> Result<()> {
        let m = self.model.motion;
        let ribbon = &self.model.ribbon;
        // Never on the current desktop: it has its ring.
        let now = (self.model.selected.map(|i| self.model.id(i)))
            .or_else(|| self.model.hover.filter(|&id| !ribbon.is_current(id)))
            // Closing: the lit parts go at the click, not with the overview.
            .filter(|_| self.closing.is_none());
        let tiles =
            (self.frame.slots.iter()).map(|slot| (self.model.id(slot.index), &layout::LIT[..]));
        let strip = (self.frame.keys.iter().copied())
            .filter(|&id| desktops::Ribbon::is_button(id))
            .map(|id| (id, &[desktops::LIGHT][..]));
        for (id, parts) in tiles.chain(strip) {
            let (on, new) = (now == Some(id), fresh(id));
            if !new && on == (self.lit == Some(id)) {
                continue;
            }
            let (to, ms) = if on { (1., 100.) } else { (0., 200.) };
            for &part in parts {
                if new {
                    self.host.seed(id + part, 1., to)?
                } else {
                    self.host
                        .ease(id + part, "Opacity", to, ms, Curve::Out, m)?
                }
            }
        }
        self.lit = now;
        Ok(())
    }
    fn animate(&self, frame: &Frame, opening: bool) -> Result<()> {
        let m = self.model.motion;
        for slot in &frame.slots {
            let id = self.model.id(slot.index);
            if opening || !self.frame.keys.contains(&id) {
                // Live windows ride their DWM thumbnail from their place on the screen; a
                // minimised one has none, so its cell rises 14 px (its picture with it, see
                // glide.rs), like the fixtures do (36). A relative shift: `arrive` would
                // spring the tile's own offset to the top.
                if opening && (self.model.fixture || slot.shelf) {
                    let rise = Appear {
                        ms: 350.,
                        offset: [0., if slot.shelf { 14. } else { 36. }],
                        scale: 1.,
                        curve: Curve::Enter,
                        ..Appear::ENTER
                    };
                    self.host.transition(id, rise, false, m)?;
                } else {
                    self.host.stagger(id, 0, false, m)?;
                }
            }
        }

        Ok(())
    }
    /// The frame as it stands, with nothing moving: before a show and after a close.
    fn settle(&mut self, ui: &Ui) -> Result<()> {
        self.stale = false;
        self.frame = layout::frame(ui, &self.model, None)?;
        self.host.set_tree(self.frame.tree.clone())?;
        self.light(&|_| true)
    }
    fn show(&mut self, ui: &Ui) -> Result<()> {
        // An opening whose list did not come in time, right after a flight.
        if self.stale {
            self.settle(ui)?;
        }
        self.action = None;
        self.desktop = None;
        self.closing = None;
        self.fades = None;
        self.input = Input::default();
        self.input.search_keys();
        if self.open {
            // Reverse a close in progress against its current model.
            self.render(ui, true)?;
        } else {
            // Creation and hide both prepare the tree. Only the entrance
            // animations and thumbnail registration belong to this frame.
            self.animate(&self.frame, true)?;
            self.glides
                .target(&self.host, &self.frame, &self.model, true)?;
            self.cover(&|_| true)?;
        }
        self.glides.tick(self.model.motion);
        // Full screen: the pictures fly for 350 ms on `enter`; the dim is ahead of them, so no
        // window is seen twice. A reopen turns around mid-fade.
        if !self.open {
            self.host.seed(ROOT, 1., 0.)?;
        }
        let m = self.model.motion;
        self.host.ease(ROOT, "Opacity", 1., DIM, Curve::Enter, m)?;
        // A reopen after a picked window took the front takes it back.
        if !self.open || self.focus.as_ref().is_some_and(MenuFocus::lost) {
            if self.model.origin == [0, 0] {
                self.before = if self.model.fixture {
                    None
                } else {
                    sys::front_app()
                };
                // (the old loan goes first: its drop would cancel the new activation)
                self.focus = None;
                // Without the keyboard Escape and typing are lost: ask once more if need be.
                self.host.insist_front();
                self.focus = Some(self.host.show_menu()?);
            } else {
                self.host.show_inactive()?;
            }
        }
        self.open = true;
        Ok(())
    }
    fn close(&mut self) -> Result<()> {
        let m = self.model.motion;
        let picked = self.action.as_ref().map(|(s, _)| &s.app);
        self.glides.home(picked, m);
        self.closing = Some(self.host.batched(|h| h.transition(ROOT, LEAVE, true, m))?);
        // (scaled like `glass_ui::effects::time`)
        let wait = LEAVE.delay / m.speed.clamp(0.5, 2.);
        self.fades = Some(Instant::now() + Duration::from_secs_f32(wait / 1000.));
        self.light(&|_| false)
    }
    fn hide(&mut self, ui: &Ui) -> Result<()> {
        self.vanish();
        self.settle(ui)
    }
    /// Off the screen at once, with no tree work: a flight may be in the air. `settle` is owed.
    fn vanish(&mut self) {
        // Closed without a pick: the app that was in front gets it back, not whatever window
        // Windows would pick next (MenuFocus alone restored a Glass menu that opened it).
        if let Some(app) = self.before.take()
            && self.action.is_none()
            // A window of the desktop being left must not get the front as it is left.
            && self.desktop.is_none()
            && self.focus.is_some()
        {
            sys::refront(self.host.hwnd().0 as isize, app);
        }
        // A desktop was picked: Glass keeps the front until the keys are out. Given back to an
        // administrator's window, Windows would drop them.
        if self.desktop.is_some() {
            std::mem::forget(self.focus.take());
        }
        self.focus = None;
        self.host.park();
        self.glides = Default::default();
        if !self.model.fixture {
            self.model.update(vec![]);
            self.model.loaded = false;
            self.model.ribbon.sync(None);
        }
        self.model.selected = None;
        self.model.hover = None;
        self.model.query.clear();
        self.model.page = 0;
        self.open = false;
        self.closing = None;
        self.model.close_hint = None;
        self.fades = None;
        self.stale = true;
    }
    /// The picked minimised window and where its picture stands on the screen, once the
    /// overview begins to fade: its flight starts over it.
    fn take_off(&mut self) -> Option<(AppWindow, [i32; 4])> {
        self.fades.filter(|at| Instant::now() >= *at)?;
        let (s, [x, y, w, h]) = self.action.take_if(|(s, _)| s.app.minimized)?;
        self.before = None;
        let [left, top] = self.model.origin;
        Some((s.app, [x + left, y + top, w, h]))
    }
    /// The picked window, to bring forward as the close starts: the overview (topmost) fades
    /// over the new order. A minimised one that flies up from its picture waits for `take_off`.
    fn raise(&mut self) -> Option<Source> {
        let m = self.model.motion;
        let (s, _) = self
            .action
            .take_if(|(s, _)| !s.app.minimized || m.instant || m.fade)?;
        self.before = None;
        Some(s)
    }
    fn key_event(&mut self, key: u16) -> Option<Event> {
        match key {
            1 => {
                let text = glass_sys::search::composition(self.host.hwnd(), true);
                let count = 160usize.saturating_sub(self.model.query.chars().count());
                self.model
                    .query
                    .extend(text.chars().filter(|c| !c.is_control()).take(count));
                self.model.page = 0;
                Some(Event::Hover(None))
            }
            8 | 32 => Some(Event::Character(key)),
            _ => None,
        }
    }
    fn event(&mut self, ui: &Ui, event: Event) -> Result<()> {
        if self.closing.is_some() {
            return Ok(());
        }
        if event == Event::Close
            && matches!(self.input.command(), Some((27, ..)))
            && self.model.clear_filter()
        {
            return self.render(ui, false);
        }
        // A middle click closes the window, like its X.
        let event = match event {
            Event::Middle(id) => match self.model.index(id) {
                Some(i) => Event::Activate(self.model.id(i) + 1),
                None => return Ok(()),
            },
            e => e,
        };
        let model = &mut self.model;
        match event {
            Event::Close | Event::Activate(ROOT) => return self.close(),
            Event::Focus(id) | Event::Hover(Some(id)) => {
                if !model.select(id) {
                    return Ok(());
                }
            }
            Event::Hover(None) => {
                model.hover = None;
                model.selected = None;
                model.close_hint = None;
            }
            Event::Character(ch) => {
                if ch == 8 {
                    model.query.pop();
                } else if let Some(c) = char::from_u32(u32::from(ch))
                    && !c.is_control()
                    && model.query.len() < 160
                {
                    model.query.push(c);
                } else {
                    return Ok(());
                }
                model.page = 0;
                model.selected = None;
            }
            Event::Wheel(id, d) if desktops::Ribbon::is_button(id) => model.ribbon.scroll(d),
            Event::Activate(id) if desktops::Ribbon::is_button(id) => {
                if model.ribbon.choose(id, model.fixture) {
                    self.desktop = model.ribbon.picked(id);
                    return self.close();
                }
            }
            Event::Wheel(_, d) => {
                model.page = if d > 0 {
                    model.page.saturating_sub(1)
                } else {
                    let next = model.page + 1;
                    let candidates = layout::slots(&model.sources, &model.query, model.size, next);
                    if candidates.iter().map(|s| s.index).eq(self
                        .frame
                        .slots
                        .iter()
                        .map(|s| s.index))
                    {
                        return Ok(());
                    }
                    next
                };
                model.selected = None;
            }
            Event::Activate(id) => {
                let Some(index) = model.index(id) else {
                    return Ok(());
                };
                let source = &model.sources[index];
                if id == model.id(index) + 1 {
                    if !source.interactive {
                        return Ok(());
                    }
                    if model.fixture {
                        let mut items = model.sources.clone();
                        items.remove(index);
                        model.update(items);
                    } else {
                        let _ = source.app.perform(Command::Close);
                        return Ok(());
                    }
                } else {
                    if !model.fixture
                        && let Some(slot) = self.frame.slots.iter().find(|s| s.index == index)
                    {
                        // A minimised window flies up from its picture, not from the cell.
                        let at = (self.glides.place(&source.app))
                            .unwrap_or_else(|| glide::physical(slot.bounds, self.host.scale()));
                        self.action = Some((source.clone(), at));
                    }
                    return self.close();
                }
            }
            _ => return Ok(()),
        }
        self.render(ui, false)
    }
}

pub fn run(watch: Option<std::sync::Arc<preview::Surface>>) -> Result<()> {
    screens::run(watch)
}
fn synthetic(count: usize) -> Model {
    let m = Motion::resolve(Preset::Default, "mission", |_| None, true, false, false);
    let mut model = Model::new([1280, 720], true, m);
    model.update(fixtures(count));
    model.selected = Some(1);
    model
}
pub fn memory_tree(ui: &Ui) -> Result<glass_ui::Node> {
    Ok(layout::frame(ui, &synthetic(20), None)?.tree)
}
/// `--motion-frames`: Mission Control (fixture tiles, not focused) opens, hovers six
/// tiles and closes on screen; WGC of its own window only.
pub fn frames(dir: &Path) -> Result<Vec<String>> {
    let ui = Ui::new()?;
    let m = Motion::resolve(Preset::Default, "mission", |_| None, true, false, false);
    let mut p = Pane::build(&ui, Model::new([1280, 720], true, m), false)?;
    // WGC needs a shown window: show it clear, then start capturing and open.
    p.host.seed(ROOT, 1., 0.)?;
    p.host.show_inactive()?;
    let mut rec = crate::frames::Rec::new(&p.host)?;
    rec.run(100)?;
    rec.report("")?;
    let mut out = vec![];
    let t = Instant::now();
    p.animate(&p.frame, true)?;
    p.glides.target(&p.host, &p.frame, &p.model, true)?;
    p.host.ease(ROOT, "Opacity", 1., 350., Curve::Enter, m)?;
    p.open = true;
    rec.handled(t);
    rec.run(600)?;
    out.push(rec.report("mission open")?);
    // Picture: open, the first tile lit (taken while its hover fade still moves).
    p.event(&ui, Event::Hover(Some(p.model.id(0))))?;
    rec.run(70)?;
    rec.shot(&p.host, ROOT, &dir.join("mission-open.png"))?;
    rec.run(200)?;
    rec.report("")?;
    for i in 1..7 {
        let t = Instant::now();
        p.event(&ui, Event::Hover(Some(p.model.id(i))))?;
        rec.handled(t);
        rec.run(160)?;
    }
    rec.run(250)?;
    out.push(rec.report("mission hover (6 tiles, 160 ms apart)")?);
    let t = Instant::now();
    p.close()?;
    rec.handled(t);
    if let Some(done) = &p.closing {
        rec.until(done)?;
    }
    out.push(rec.report("mission close")?);
    p.hide(&ui)?;
    Ok(out)
}
pub fn proof() -> Result<()> {
    let ui = Ui::new_proof()?;
    let mut model = synthetic(8);
    let [w, h] = model.size;
    for name in ["bright", "dark", "striped", "disabled"] {
        let wall = if name == "disabled" {
            model.sources[1].interactive = false;
            model.select(model.id(1) + 1);
            "bright"
        } else {
            name
        };
        let frame = layout::frame(&ui, &model, Some(wall))?;
        diagnostics::png(
            Path::new(&format!("mission-{name}.png")),
            w,
            h,
            ui.offscreen(&frame.tree, 100)?,
        )?;
    }
    Ok(())
}
/// Reuse a hidden destination and twenty hidden synthetic source windows.
/// Submission and DWM flush are probes, not claims of visible presentation.
pub fn budget() -> Result<()> {
    let mut guard = Fullscreen::default();
    if guard.active(&[])? {
        return Err("game or fullscreen".into());
    }
    use std::io::Write;
    let mut log = std::fs::File::create("mission-budget.txt")?;
    let ui = Ui::new_proof()?;
    let tiny = layout::rect(120, 80, 0xff374973, 8., None)?;
    let mut windows = vec![];
    for _ in 0..20 {
        windows.push(ui.host(Kind::Popup, &tiny, 100, false)?);
    }
    let mut model = synthetic(20);
    for s in &mut model.sources {
        s.app.minimized = false
    }

    let baseline = glass_sys::sample()?.private_working_set;
    let start = Instant::now();
    let frame = layout::frame(&ui, &model, None)?;
    let host = ui.host(Kind::Popup, &frame.tree, 100, false)?;
    let cold = start.elapsed().as_micros();
    let gpu = host.adapter()?;
    writeln!(
        log,
        "hidden mode={} cold_tree_host_us={cold} base_ws={baseline} slots={}",
        diagnostics::display_mode(&host)?.hz,
        frame.slots.len()
    )?;
    for i in 0..50 {
        let start = Instant::now();
        let mut regs = glide::Glides::default();
        regs.sample(&host, &windows, &model, &frame)?;
        host.panel_visible(true, 0.)?;
        let submit = start.elapsed().as_micros();
        glass_ui::flush_frame()?;
        let flushed = start.elapsed().as_micros();
        let open = glass_sys::sample()?.private_working_set;
        let peak = glass_sys::gpu_bytes(&gpu)?;
        if i == 0 {
            let dropped = diagnostics::timing()?.1;
            let start = Instant::now();
            let mut ticks = 0;
            let mut max = 0;
            loop {
                let step = Instant::now();
                let moving = regs.tick(model.motion);
                max = max.max(step.elapsed().as_micros());
                ticks += 1;
                if !moving {
                    break;
                }
                if guard.active(&[])? || start.elapsed() > Duration::from_secs(3) {
                    return Err("glide interrupted".into());
                }
                glass_ui::flush_frame()?;
                Input::pump(&mut [])?;
            }
            writeln!(
                log,
                "glide_ticks={ticks} elapsed_us={} max_step_us={max} global_drops={}",
                start.elapsed().as_micros(),
                diagnostics::timing()?.1.saturating_sub(dropped)
            )?;
        }
        glass_ui::flush_frame()?;
        drop(regs);
        host.panel_visible(false, 0.)?;
        glass_ui::flush_frame()?;
        Input::pump(&mut [])?;
        if guard.active(&[])? {
            return Err("interrupted".into());
        }
        let (local, shared) = glass_sys::gpu_bytes(&gpu)?;
        let sample = glass_sys::sample()?;
        writeln!(
            log,
            "cycle={i} submit_us={submit} flush_us={flushed} open_ws={open} open_gpu={peak:?} closed_ws={} local={local} shared={shared} handles={}",
            sample.private_working_set,
            glass_sys::handle_count()?
        )?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn hover_rebuilds_no_tile() -> Result<()> {
        let ui = Ui::new_proof()?;
        let mut model = synthetic(8);
        let slots = layout::frame(&ui, &model, None)?.slots.len();
        let before: Vec<_> = model.tiles.borrow().keys().cloned().collect();
        model.selected = Some(2);
        layout::frame(&ui, &model, None)?;
        let after = model.tiles.borrow();
        assert_eq!(after.len(), slots);
        let kept = before.iter().filter(|k| after.contains_key(*k)).count();
        assert_eq!(kept, slots, "hover fades layers; no tile is rebuilt");
        Ok(())
    }
    /// Every Mission Control button presses (owner: the close badges did not): the close
    /// badges, the desktop strip and New desktop get the engine's press; window
    /// thumbnails zoom on their own glide; only the backdrop is a region.
    #[test]
    fn every_button_presses() -> Result<()> {
        let ui = Ui::new_proof()?;
        let mut model = synthetic(4);
        model.select(model.id(1));
        let frame = layout::frame(&ui, &model, None)?;
        let tiles: Vec<_> = (0..4).map(|i| model.id(i)).collect();
        let gaps = glass_ui::diagnostics::press_gaps(&ui, &frame.tree, &frame.keys, &tiles)?;
        assert_eq!(gaps, [layout::ROOT], "targets with no press");
        Ok(())
    }
    /// The strongest fill as large as the screen.
    fn cover(frame: &Frame, [w, h]: [u32; 2]) -> u32 {
        let nodes = frame.tree.children().iter();
        nodes
            .filter(|n| n.size() == (w, h))
            .filter_map(|n| match n.paint() {
                glass_ui::Paint::Rect { argb, .. } => Some(argb >> 24),
                _ => None,
            })
            .max()
            .unwrap_or(0)
    }
    #[test]
    fn nothing_is_claimed_before_the_first_list() -> Result<()> {
        let ui = Ui::new_proof()?;
        let m = synthetic(1).motion;
        let mut model = Model::new([1280, 720], false, m);
        let frame = layout::frame(&ui, &model, None)?;
        assert!(frame.tree.rect_of(10).is_none(), "the list is still read");
        assert!(cover(&frame, model.size) < 0xa0, "the windows still show");
        model.update(vec![]);
        let frame = layout::frame(&ui, &model, None)?;
        assert!(
            frame.tree.rect_of(10).is_some(),
            "now it is known: no windows"
        );
        // With their tiles up, the real windows are covered: none shows twice.
        model.update(fixtures(4));
        let frame = layout::frame(&ui, &model, None)?;
        assert!(cover(&frame, model.size) >= 0xe6);
        // Closing, the real windows stay covered until their pictures are nearly home, and both
        // end together ("Full screen": 280 ms `exit`).
        assert_eq!(LEAVE.delay + LEAVE.ms, 280.);
        for ms in 0..=280 {
            let t = ms as f32;
            let flown = Curve::Exit.at(t / 280.);
            let shown = LEAVE.curve.at(((t - LEAVE.delay) / LEAVE.ms).clamp(0., 1.));
            assert!(flown > 0.5 || shown < 0.15, "{ms} ms: {shown} seen twice");
        }
        Ok(())
    }
    #[test]
    fn a_tile_takes_its_icon_when_it_arrives() -> Result<()> {
        let ui = Ui::new_proof()?;
        let mut model = synthetic(2);
        layout::frame(&ui, &model, None)?;
        let letters: Vec<_> = model.tiles.borrow().keys().cloned().collect();
        model.sources[0].icon = Some(glass_sys::pilot_data::Image {
            width: 1,
            height: 1,
            pixels: vec![255; 4].into(),
        });
        layout::frame(&ui, &model, None)?;
        let tiles = model.tiles.borrow();
        assert_eq!(letters.iter().filter(|k| tiles.contains_key(*k)).count(), 1);
        Ok(())
    }
    #[test]
    fn only_disabled_close_badges_show_a_hint() {
        let mut model = synthetic(3);
        let tile = model.id(1);
        let close = tile + 1;
        model.select(close);
        assert_eq!(model.close_hint, None);
        model.sources[1].interactive = false;
        assert!(model.select(close));
        assert_eq!(model.close_hint, Some(close));
        assert!(!model.select(close));
        assert!(model.select(tile));
        assert_eq!(model.close_hint, None);
    }
    #[test]
    fn stable_ids_survive_reorder_and_retire_on_removal() {
        let mut m = synthetic(8);
        let selected = m.id(1);
        let mut items = m.sources.clone();
        items.swap(1, 5);
        m.update(items.clone());
        assert_eq!(m.selected, Some(5));
        assert_eq!(m.index(selected + 1), Some(5));
        items.remove(5);
        m.update(items);
        assert_eq!(m.selected, None);
        assert_eq!(m.index(selected), None);
    }
}
