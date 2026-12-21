use super::*;
use glass_ui::{Appear, Curve};
const TOP: u32 = 68;
const ROWS: usize = 5;
const VIEW: usize = 6;
const W: u32 = 380;
const START: f32 = W as f32 - 14.;
const INNER: u32 = W - 32;
const PAGE: usize = 30;
fn stack_edge(w: u32, depth: u32) -> Result<Node> {
    let width = w * 2;
    let height = 12;
    let mut bgra = Vec::with_capacity((width * height * 4) as usize);
    let base = if light() { [125., 180.] } else { [48., 65.] }[depth as usize];
    let alpha = base + ([24., 42.][depth as usize] - base) * glass_ui::optical_mix();
    for y in 0..height {
        let dy = 12.5 + y as f32;
        let edge = 24. - (576. - dy * dy).sqrt();
        for x in 0..width {
            let a = (alpha * (x.min(width - 1 - x) as f32 + 1. - edge).clamp(0., 1.)) as u8;
            bgra.extend([a; 4]);
        }
    }
    Ok(Node::leaf(
        w,
        6,
        Paint::Image {
            width,
            height,
            bgra: bgra.into(),
        },
    )?)
}
#[derive(Clone)]
enum Action {
    Dnd,
    Clear,
    Permission,
    Settings,
    Next(usize),
    Back,
    Open(Card),
    Toggle(String),
    PickPause(Option<Id>),
    Pause(String, Option<u32>),
    Dismiss(Vec<Id>),
}
struct Frame {
    tree: Node,
    actions: BTreeMap<usize, Action>,
    order: Vec<usize>,
}
#[derive(Default)]
pub(super) struct Center<'a> {
    pub cards: Vec<Card>,
    pub held: HashSet<Id>,
    pub denied: bool,
    hidden: HashSet<Id>,
    expanded: HashSet<String>,
    choosing: Option<Id>,
    pause_failed: bool,
    offset: usize,
    previous: Vec<usize>,
    pub surface: Option<Surface<'a>>,
    actions: BTreeMap<usize, Action>,
    order: Vec<usize>,
    pub showing: bool,
    pub dirty: bool,
    busy: Option<Instant>,
    retire_at: Option<Instant>,
    saved_scroll: Option<f32>,
    hover: Option<usize>,
    timing_fixture: Option<u32>,
    retained: bool,
    /// Rows running their staggered exit (Show more / Previous / fold); the page
    /// re-renders when the compositor reports them gone.
    exiting: Option<glass_ui::Done>,
    /// Scroll back to the top once the exit has run (a new page).
    rescroll: bool,
    /// A card under the finger: (key, offset DIP, last sample, velocity DIP/ms).
    swipe: Option<(usize, f32, Instant, f32)>,
}
impl<'a> Center<'a> {
    pub(super) fn timing_fixture(scale: u32) -> Self {
        let mut c = Self {
            timing_fixture: Some(scale),
            ..Default::default()
        };
        c.sync(feed::fixtures(36, feed::now()), false);
        c
    }
    pub fn sync(&mut self, mut cards: Vec<Card>, denied: bool) {
        let ids: HashSet<_> = cards.iter().map(|x| x.id).collect();
        self.hidden.retain(|id| ids.contains(id));
        cards.retain(|x| !self.hidden.contains(&x.id));
        self.held
            .retain(|id| ids.contains(id) && !self.hidden.contains(id));
        self.expanded
            .retain(|app| cards.iter().any(|x| x.app == *app));
        if self.denied == denied && self.cards == cards {
            return;
        }
        self.denied = denied;
        self.cards = cards;
        while self.offset > 0 && self.offset >= self.cards.len() {
            self.offset = self.previous.pop().unwrap_or(0);
        }
        self.dirty = true;
    }
    fn frame(&self, ui: &Ui, o: &Options, height: u32) -> Result<Frame> {
        self.page(ui, o, height, PAGE)
    }
    fn page(&self, ui: &Ui, o: &Options, height: u32, limit: usize) -> Result<Frame> {
        let mut actions =
            BTreeMap::from([(2, Action::Dnd), (3, Action::Clear), (4, Action::Settings)]);
        let mut order = vec![];
        let mut parts: Parts = vec![];
        let mut y = 0;
        if self.denied {
            parts.push((
                0,
                6,
                text(ui, "Notification access is off", 16., INNER, WHITE)?.keyed(34),
            ));
            parts.push((0, 40, chip(ui, "Allow notifications", 160, 8, true)?));
            actions.insert(8, Action::Permission);
            y = 92;
        } else if self.cards.is_empty() {
            parts.push((
                0,
                24,
                text(ui, "No notifications", 16., INNER, WHITE)?.keyed(35),
            ));
            y = 90;
        }
        if self.pause_failed {
            parts.push((
                4,
                y,
                text(
                    ui,
                    "Could not save the banner setting",
                    12.,
                    INNER - 8,
                    WHITE,
                )?
                .keyed(36),
            ));
            y += 26;
        }
        let start = feed::today();
        let mut groups: Vec<(u8, &str, Vec<&Card>)> = Vec::new();
        for n in self.cards.iter().skip(self.offset).take(limit) {
            let section = if self.held.contains(&n.id) {
                2
            } else {
                u8::from(n.id.1 < start)
            };
            if let Some(group) = groups
                .iter_mut()
                .find(|(i, k, _)| *i == section && *k == n.app)
            {
                group.2.push(n)
            } else {
                groups.push((section, &n.app, vec![n]))
            }
        }
        groups.sort_by_key(|g| g.0);
        let mut last = None;
        for (section, app, group) in groups {
            if last != Some(section) {
                let label = ["Today", "Earlier", "Held during Focus"][section as usize];
                parts.push((
                    2,
                    y,
                    text(ui, label, 14., INNER - 4, WHITE)?.keyed(30 + section as usize),
                ));
                y += 28;
                last = Some(section);
            }
            let multiple = group.len() > 1;
            let expanded = self.expanded.contains(app);
            let first = group[0];
            let key = 100 + first.id.0 as usize * 16;
            if multiple && expanded {
                parts.push((
                    4,
                    y + 5,
                    text(ui, &first.name, 14., INNER - 148, WHITE)?.keyed(key + 2),
                ));
                parts.push((INNER - 132, y, chip(ui, "Show less", 90, key + 3, false)?));
                parts.push((INNER - 34, y, chip(ui, "×", 30, key + 4, false)?));
                actions.insert(key + 3, Action::Toggle(app.into()));
                actions.insert(
                    key + 4,
                    Action::Dismiss(
                        self.cards
                            .iter()
                            .filter(|n| {
                                n.app == app
                                    && section
                                        == if self.held.contains(&n.id) {
                                            2
                                        } else {
                                            u8::from(n.id.1 < start)
                                        }
                            })
                            .map(|x| x.id)
                            .collect(),
                    ),
                );
                y += 42;
            }
            for note in group.iter().take(if expanded { group.len() } else { 1 }) {
                let id = 100 + note.id.0 as usize * 16;
                let tile = message(ui, note, INNER, id, self.hover == Some(id) || self.retained)?;
                let h = tile.size().1;
                if y + h > 8000 {
                    if limit > 1 {
                        return self.page(ui, o, height, limit / 2);
                    }
                    break;
                }
                parts.push((0, y, tile));
                if multiple && !expanded {
                    parts.push((
                        INNER - 98 - text(ui, &ago(note.id.1), 11., 68, MUTED)?.size().0,
                        y + 8,
                        chip(ui, &format!("+{}", group.len() - 1), 42, id + 3, false)?,
                    ));
                    actions.insert(id + 3, Action::Toggle(app.into()));
                    // Only draw the exposed bottom arcs. Drawing a whole translucent
                    // rectangle behind the front card produces a second band inside it.
                    for i in 0..2u32.min(group.len() as u32 - 1) {
                        let inset = 8 * (i + 1);
                        let key = id + 6 + i as usize;
                        parts.push((
                            inset,
                            y + h + i * 6,
                            stack_edge(INNER - 2 * inset, i)?.keyed(key),
                        ));
                        actions.insert(key, Action::Toggle(app.into()));
                    }
                }
                order.push(id);
                actions.insert(
                    id,
                    if multiple && !expanded && !chat_card(note) {
                        Action::Toggle(app.into())
                    } else {
                        Action::Open((*note).clone())
                    },
                );
                if chat_card(note) {
                    actions.insert(id + 2, Action::Open((*note).clone()));
                }
                actions.insert(id + 1, Action::Dismiss(vec![note.id]));
                y += h + 10;
            }
            if multiple && !expanded {
                y += 14
            }
            if !app.is_empty() {
                if self.choosing == Some(first.id) {
                    let mut x = 0;
                    for (index, (label, w, minutes)) in [
                        ("30 min", 68, Some(30)),
                        ("1 hour", 68, Some(60)),
                        ("Until tomorrow", 118, Some(0)),
                        ("Cancel", 70, None),
                    ]
                    .into_iter()
                    .enumerate()
                    {
                        let k = key + 12 + index;
                        parts.push((x, y, chip(ui, label, w, k, false)?));
                        actions.insert(
                            k,
                            minutes.map_or(Action::PickPause(None), |m| {
                                Action::Pause(app.into(), Some(m))
                            }),
                        );
                        x += w + 8;
                    }
                } else if let Some(end) = o.paused(app, feed::now()).and_then(feed::pause_clock) {
                    parts.push((
                        12,
                        y + 5,
                        text(ui, &format!("Paused until {end}"), 12., INNER - 120, MUTED)?
                            .keyed(key + 13),
                    ));
                    parts.push((INNER - 90, y, chip(ui, "Resume", 90, key + 12, true)?));
                    actions.insert(key + 12, Action::Pause(app.into(), None));
                } else {
                    parts.push((
                        INNER - 128,
                        y,
                        chip(ui, "Pause banners…", 128, key + 12, false)?,
                    ));
                    actions.insert(key + 12, Action::PickPause(Some(first.id)));
                }
                y += 40;
            }
        }
        if self.offset > 0 {
            parts.push((0, y, chip(ui, "Previous", 100, 20, false)?));
            actions.insert(20, Action::Back);
        }
        if self.offset + limit < self.cards.len() {
            parts.push((INNER - 110, y, chip(ui, "Show more", 110, 21, true)?));
            actions.insert(21, Action::Next(limit));
        }
        if self.offset > 0 || self.offset + limit < self.cards.len() {
            y += 42
        }
        parts.push((0, y, chip(ui, "Notification Settings…", INNER, 4, false)?));
        y += 44;
        let rows = Node::leaf(INNER, y.max(height - TOP), Paint::Empty)?
            .keyed(ROWS)
            .with_children(parts)?
            .viewport(height - TOP)?
            .keyed(VIEW);
        let tree = glass(W, height, 1)?.with_children(vec![
            (16, 19, text(ui, "Notifications", 19., 150, WHITE)?),
            (
                176,
                18,
                chip(ui, if o.dnd { "DND on" } else { "Focus" }, 88, 2, o.dnd)?,
            ),
            (272, 18, chip(ui, "Clear all", 92, 3, false)?),
            (16, TOP, rows),
        ])?;
        Ok(Frame {
            tree,
            actions,
            order,
        })
    }
    pub fn frame_for_proof(&self, ui: &Ui, o: &Options) -> Result<Node> {
        Ok(self.frame(ui, o, 470)?.tree)
    }
    fn height() -> u32 {
        let d = preview::display();
        (preview::screen_height() * 100 / d.percent)
            .saturating_sub(220)
            .clamp(200, 660)
    }
    pub fn render(&mut self, ui: &'a Ui, o: &Options) -> Result<()> {
        self.retained = true;
        let frame = self.frame(ui, o, Self::height());
        self.retained = false;
        let frame = frame?;
        let motion = o.motion("nc_open");
        let keys = frame
            .actions
            .keys()
            .copied()
            .filter(|id| {
                !frame
                    .order
                    .iter()
                    .any(|k| *id == k + 1 && self.hover != Some(*k))
            })
            .collect();
        if let Some(s) = &mut self.surface {
            s.host.animate_tree(frame.tree, motion)?;
            s.keys = keys;
        } else {
            let mut host = ui.host(
                Kind::Bar,
                &frame.tree,
                self.timing_fixture.unwrap_or_default(),
                false,
            )?;
            if self.timing_fixture.is_none() {
                host.exclude_capture()?;
            }
            host.place(origin(W), 22., 0)?;
            self.surface = Some(Surface {
                host,
                keys,
                input: Input::default(),
            });
        }
        let s = self.surface.as_mut().ok_or("surface")?;
        s.input.viewport(&s.host, TOP, Some((VIEW, ROWS)))?;
        for (i, &key) in frame.order.iter().enumerate() {
            s.host
                .seed(key + 1, 1., if self.hover == Some(key) { 1. } else { 0. })?;
            if self.showing && !self.order.contains(&key) {
                s.host.transition(key, row_in(i), false, motion)?
            }
        }
        self.order = frame.order;
        self.actions = frame.actions;
        self.dirty = false;
        self.lock(motion);
        Ok(())
    }
    fn lock(&mut self, motion: Motion) {
        self.busy = (!motion.instant)
            .then(|| Instant::now() + Duration::from_millis((500. / motion.speed) as u64));
    }
    pub fn show(&mut self, ui: &'a Ui, o: &Options) -> Result<()> {
        if self.surface.is_none() || self.dirty {
            self.render(ui, o)?
        }
        let s = self.surface.as_mut().ok_or("surface")?;
        self.retire_at = None;
        if let Some(y) = self.saved_scroll.take()
            && let Some(scroll) = s.input.scroller()
        {
            scroll.drag_to(y)?;
        }
        // Re-read Windows animations, power and the game gate on each open.
        let motion = o.fresh("nc_open");
        s.host.arrive(1, [START, 0.], motion)?;
        // Submit the pre-positioned rim and root spring before constructing
        // the independent child fades. No DWM wait on the input path.
        s.host.panel_visible(
            true,
            if motion.instant || motion.fade {
                0.
            } else {
                START
            },
        )?;
        for (i, &id) in self.order.iter().enumerate() {
            s.host.transition(id, row_in(i), false, motion)?;
        }
        self.showing = true;
        self.lock(motion);
        Ok(())
    }
    pub fn hide(&mut self) {
        if self.showing {
            self.retire_at = Some(Instant::now() + Duration::from_secs(8));
        }
        self.dirty |= self.choosing.is_some() || self.pause_failed || self.swipe.is_some();
        self.choosing = None;
        self.pause_failed = false;
        self.swipe = None;
        if let Some(key) = self.hover.take()
            && let Some(s) = &mut self.surface
        {
            s.keys.retain(|&v| v != key + 1);
            let _ = s.host.seed(key + 1, 1., 0.);
        }
        if let Some(s) = &self.surface
            && s.host.panel_visible(false, START).is_err()
        {
            s.host.conceal()
        }
        self.showing = false;
    }
    pub fn event(
        &mut self,
        ev: Event,
        source: &feed::Source,
        o: &mut Options,
        live: bool,
    ) -> Result<()> {
        match ev {
            Event::Hover(hit) => {
                let next = hit.and_then(|k| {
                    self.order
                        .iter()
                        .find(|&&x| {
                            k == x
                                || k == x + 1
                                || k == x + 2
                                || k == x + 3
                                || k == x + 6
                                || k == x + 7
                        })
                        .copied()
                });
                if self.hover != next {
                    if let Some(s) = &mut self.surface {
                        if let Some(prev) = self.hover {
                            s.keys.retain(|&v| v != prev + 1);
                        }
                        if let Some(key) = next {
                            s.keys.push(key + 1);
                        }
                        for (id, alpha) in [(self.hover, 0.), (next, 1.)] {
                            if let Some(id) = id
                                && self.order.contains(&id)
                            {
                                s.host
                                    .anchored(id + 1, [0., 0.])?
                                    .opacity(alpha, o.motion("nc_open"))?
                            }
                        }
                    }
                    self.hover = next;
                }
            }
            Event::Close => self.hide(),
            Event::Drag(id, dx, dy) => self.drag(id, dx, dy)?,
            Event::Release(id) => self.release(id, source, o)?,
            Event::Cancel => self.release(usize::MAX, source, o)?,
            Event::Wheel(_, delta) => {
                if let Some(s) = &mut self.surface
                    && let Some(scroll) = s.input.scroller()
                {
                    scroll.wheel(
                        delta as i32,
                        delta % 120 != 0,
                        s.host.scale(),
                        o.motion("scroll"),
                    )?;
                    self.busy = Some(Instant::now() + Duration::from_millis(400));
                }
            }
            Event::Activate(id) => {
                if self
                    .order
                    .iter()
                    .any(|key| id == key + 1 && self.hover != Some(*key))
                {
                    return Ok(());
                }
                let Some(action) = self.actions.get(&id).cloned() else {
                    return Ok(());
                };
                match action {
                    Action::PickPause(group) => {
                        self.choosing = group;
                        self.pause_failed = false;
                        self.dirty = true;
                    }
                    Action::Pause(app, m) => {
                        self.pause_failed = !o.pause(&app, m, feed::now(), live);
                        self.choosing = None;
                        self.dirty = true;
                    }
                    Action::Dnd => {
                        o.dnd = !o.dnd;
                        self.dirty = true;
                    }
                    Action::Clear => {
                        self.remove(self.cards.iter().map(|n| n.id).collect(), source, o)?
                    }
                    Action::Dismiss(ids) => self.remove(ids, source, o)?,
                    Action::Settings => {
                        if live {
                            feed::settings()?
                        }
                    }
                    Action::Permission => {
                        if live {
                            let _ = source.request_access();
                        }
                    }
                    Action::Open(note) => {
                        self.hide();
                        open(&note, live);
                    }
                    Action::Toggle(app) => {
                        if self.expanded.remove(&app) {
                            // Folding: the deck's lower cards leave in turn, then it closes.
                            let first = self.cards.iter().find(|n| n.app == app).map(|n| n.id);
                            let keys: Vec<usize> = self
                                .order
                                .iter()
                                .copied()
                                .filter(|&k| {
                                    self.cards.iter().any(|n| {
                                        n.app == app && Some(n.id) != first && key_of(n) == k
                                    })
                                })
                                .collect();
                            self.leave(&keys, o)?;
                        } else {
                            self.expanded.insert(app);
                        }
                        self.dirty = true
                    }
                    Action::Back | Action::Next(_) => {
                        if let Action::Next(limit) = action {
                            if self.offset + limit < self.cards.len() {
                                self.previous.push(self.offset);
                                self.offset += limit;
                            }
                        } else {
                            self.offset = self.previous.pop().unwrap_or(0);
                        }
                        // The old page's rows leave in turn before the new page rises.
                        let keys = self.order.clone();
                        self.leave(&keys, o)?;
                        self.rescroll = true;
                        self.dirty = true
                    }
                }
            }
            _ => {}
        }
        Ok(())
    }
    /// Run the rows' staggered exit (fade + 8 DIP rise, 30 ms apart); `tick` renders
    /// the next state when the compositor reports the batch done.
    fn leave(&mut self, keys: &[usize], o: &Options) -> Result<()> {
        let motion = o.motion("nc_open");
        if let Some(s) = &mut self.surface
            && self.showing
            && !motion.instant
            && !keys.is_empty()
        {
            self.exiting = Some(s.host.batched(|h| {
                for (i, &key) in keys.iter().enumerate() {
                    if h.layer(key).is_ok() {
                        h.transition(key, row_leave(i), true, motion)?
                    }
                }
                Ok(())
            })?);
        }
        Ok(())
    }
    /// A card follows the finger to the right (1:1); its velocity is kept for the release.
    fn drag(&mut self, id: usize, dx: i32, dy: i32) -> Result<()> {
        let Some(s) = &self.surface else {
            return Ok(());
        };
        let card =
            self.order.contains(&id) && matches!(self.actions.get(&id), Some(Action::Open(_)));
        let start = self.swipe.is_none() && card && dx.abs() > dy.abs();
        let Some((key, x, at, v)) = self.swipe.or(start.then(|| (id, 0., Instant::now(), 0.)))
        else {
            return Ok(());
        };
        if key != id {
            return Ok(());
        }
        // A pull to the left resists (rubber band); the card leaves only to the right.
        let raw = dx as f32 / s.host.scale();
        let to = if raw < 0. { -swipe_band(-raw) } else { raw };
        let ms = at.elapsed().as_secs_f32() * 1000.;
        let v = if ms > 0.5 {
            0.6 * (to - x) / ms + 0.4 * v
        } else {
            v
        };
        // Under the finger: set at once (0 ms), never eased.
        let m = glass_ui::Motion {
            preset: glass_ui::Preset::Press,
            fade: false,
            live: true,
            instant: true,
            speed: 1.,
        };
        s.host
            .ease(key, "Offset.X", to * s.host.scale(), 0., Curve::Linear, m)?;
        self.swipe = Some((key, to, Instant::now(), v));
        Ok(())
    }
    /// Let go: far or fast enough and the card slides on with the finger's speed and is
    /// dismissed; otherwise it settles back.
    fn release(&mut self, id: usize, source: &feed::Source, o: &Options) -> Result<()> {
        let Some((key, x, at, v)) = self.swipe.take() else {
            return Ok(());
        };
        let Some(s) = &self.surface else {
            return Ok(());
        };
        let motion = o.motion("nc_clear");
        let scale = s.host.scale();
        // A pause before letting go means no flick.
        let v = if at.elapsed() > Duration::from_millis(80) {
            0.
        } else {
            v
        };
        let note = self.cards.iter().find(|n| key_of(n) == key).map(|n| n.id);
        if let (Some(note), true) = (note, id == key && swiped(x, v)) {
            let ms = fling_ms(v);
            s.host
                .ease(key, "Offset.X", (x + 80.) * scale, ms, Curve::Out, motion)?;
            s.host.ease(key, "Opacity", 0., ms, Curve::Out, motion)?;
            self.remove_with(vec![note], source, o, Some((key, ms)))?;
        } else {
            s.host.ease(key, "Offset.X", 0., 260., Curve::Out, motion)?;
        }
        Ok(())
    }
    fn remove(&mut self, ids: Vec<Id>, source: &feed::Source, o: &Options) -> Result<()> {
        self.remove_with(ids, source, o, None)
    }
    /// `swiped`: a card already sliding off under the finger (key, slide ms).
    fn remove_with(
        &mut self,
        ids: Vec<Id>,
        source: &feed::Source,
        o: &Options,
        swiped: Option<(usize, f32)>,
    ) -> Result<()> {
        let motion = o.motion("nc_clear");
        self.hidden.extend(ids.iter().copied());
        let mut reflow = swiped.map(|(_, ms)| reflow_at(0., ms, motion));
        if let Some(s) = &self.surface {
            for (i, key) in self
                .order
                .iter()
                .filter(|key| {
                    swiped.is_none_or(|w| w.0 != **key)
                        && self
                            .cards
                            .iter()
                            .any(|n| key_of(n) == **key && self.hidden.contains(&n.id))
                })
                .enumerate()
            {
                s.host.transition(*key, row_out(i), true, motion)?;
                reflow = Some(reflow_after(i, motion));
            }
        }
        self.cards.retain(|n| !self.hidden.contains(&n.id));
        source.dismiss(ids);
        self.dirty = true;
        // Siblings close the gap once the last card is ~60 % gone (spec).
        self.busy = reflow
            .filter(|_| !motion.instant)
            .map(|d| Instant::now() + d);
        Ok(())
    }
    // Drop only the parked visual tree under pressure. Preserve history, deck
    // expansion and scroll position, and never trim the shared UI during a swipe.
    fn retire(&mut self, now: Instant, resident: impl FnOnce() -> u64) -> Option<Duration> {
        let due = self.retire_at?;
        if self.showing || self.surface.is_none() {
            self.retire_at = None;
            return None;
        }
        if now < due {
            return Some(due - now);
        }
        // The shell may cross its budget after the first grace period.
        if resident() <= glass_sys::memory::WS_LIMIT {
            let retry = Duration::from_secs(15);
            self.retire_at = Some(now + retry);
            return Some(retry);
        }
        self.retire_at = None;
        self.saved_scroll = self
            .surface
            .as_mut()?
            .input
            .scroller()
            .and_then(|scroll| scroll.position().ok())
            .filter(|y| y.is_finite() && *y > 0.);
        self.surface = None;
        self.actions.clear();
        self.order.clear();
        self.exiting = None;
        self.busy = None;
        if std::mem::take(&mut self.rescroll) {
            self.saved_scroll = None;
        }
        None
    }

    pub fn tick(&mut self, ui: &'a Ui, o: &Options) -> Result<Duration> {
        let mounted = self.surface.is_some();
        if let Some(wait) = self.retire(Instant::now(), || {
            glass_sys::sample().map_or(0, |s| glass_sys::memory::combined_resident(s.resident))
        }) {
            return Ok(wait);
        }
        if mounted && self.surface.is_none() {
            ui.trim_closed_panel();
            glass_sys::memory::MENU_RETIRED.store(true, std::sync::atomic::Ordering::Release);
        }
        if self.showing {
            // A card under the finger keeps its place: no re-layout until it is let go.
            if self.swipe.is_some() {
                return Ok(Duration::from_secs(60));
            }
            if let Some(at) = self.busy {
                if Instant::now() < at {
                    return Ok(at.saturating_duration_since(Instant::now()));
                }
                // The tracker wakes the loop on each move (H-B3-3): hold the re-render
                // until it has been still for 70 ms, without polling its position.
                if let Some(scroll) = self.surface.as_mut().and_then(|s| s.input.scroller())
                    && scroll.changed()
                {
                    self.busy = Some(Instant::now() + Duration::from_millis(70));
                    return Ok(Duration::from_millis(70));
                }
                self.busy = None;
            }
            if let Some(done) = &self.exiting {
                if !done.finished() {
                    return Ok(done.left());
                }
                self.exiting = None;
                if std::mem::take(&mut self.rescroll)
                    && let Some(scroll) = self.surface.as_mut().and_then(|s| s.input.scroller())
                {
                    scroll.drag_to(0.)?
                }
            }
            if self.dirty {
                self.render(ui, o)?;
                return Ok(Duration::from_millis(500));
            }
        }
        Ok(Duration::from_secs(60))
    }
}
/// Keep the last visible row within 120 ms of the first, even with a long history.
fn row_in(i: usize) -> Appear {
    Appear {
        ms: 260.,
        delay: i.min(4) as f32 * 30.,
        offset: [0., 14.],
        scale: 1.,
        curve: Curve::Out,
    }
}
/// A dismissed card slides 80 DIP right while it fades.
fn row_out(i: usize) -> Appear {
    Appear {
        ms: 180.,
        delay: i.min(8) as f32 * 30.,
        offset: [80., 0.],
        scale: 1.,
        curve: Curve::Leave,
    }
}
/// A row leaving for another page or a folding deck: fade + 8 DIP up, 30 ms apart.
fn row_leave(i: usize) -> Appear {
    Appear {
        ms: 120.,
        delay: i.min(8) as f32 * 30.,
        offset: [0., -8.],
        scale: 1.,
        curve: Curve::Leave,
    }
}
fn key_of(n: &Card) -> usize {
    100 + n.id.0 as usize * 16
}
/// When the reflow may start after dismissing `last + 1` cards: the last one is ~60 % gone.
fn reflow_after(last: usize, motion: Motion) -> Duration {
    let a = row_out(last);
    reflow_at(a.delay, a.ms, motion)
}
fn reflow_at(delay: f32, ms: f32, motion: Motion) -> Duration {
    let ms = if motion.fade {
        90.
    } else {
        (delay + 0.6 * ms) / motion.speed.max(0.1)
    };
    Duration::from_millis(ms.round() as u64)
}
/// Far enough (40 % of a card) or a flick to the right dismisses.
fn swiped(x: f32, v: f32) -> bool {
    x > INNER as f32 * 0.4 || (v > 0.5 && x > 16.)
}
/// The slide-off carries the release speed: an ease-out starts at ~3x its average
/// speed, so its length is 3 x 80 DIP / v, kept between 120 and 260 ms.
fn fling_ms(v: f32) -> f32 {
    if v > 0. {
        (240. / v).clamp(120., 260.)
    } else {
        260.
    }
}
/// Rubber band for a pull the wrong way (iOS: d = 120 DIP).
fn swipe_band(x: f32) -> f32 {
    (1. - 1. / (x * 0.55 / 120. + 1.)) * 120.
}
#[test]
fn repeated_snapshot_preserves_layout_but_updates_repaint() {
    let mut center = Center::default();
    let mut notes = feed::fixtures(2, feed::now());
    center.sync(notes.clone(), false);
    center.dirty = false;
    center.sync(notes.clone(), false);
    assert!(!center.dirty);
    std::sync::Arc::make_mut(&mut notes[0]).body.push('!');
    center.sync(notes.clone(), false);
    assert!(center.dirty);
    center.dirty = false;
    center.sync(notes, true);
    assert!(center.dirty);
}
#[test]
fn rows_rise_in_order_and_reflow_right_after_the_slide() {
    assert_eq!(row_in(0).delay, 0.);
    assert_eq!(row_in(2).delay - row_in(1).delay, 30.);
    assert_eq!(row_in(20).delay, 120.);
    assert_eq!(row_in(0).offset, [0., 14.]);
    assert_eq!(row_out(0).offset, [80., 0.]);
    let m = Motion {
        preset: glass_ui::Preset::Default,
        fade: false,
        live: true,
        instant: false,
        speed: 1.,
    };
    // One card: siblings move at 60 % of its 180 ms slide; speed scales it.
    assert_eq!(reflow_after(0, m), Duration::from_millis(108));
    assert_eq!(
        reflow_after(2, Motion { speed: 2., ..m }),
        Duration::from_millis(84)
    );
    assert_eq!(
        reflow_after(5, Motion { fade: true, ..m }),
        Duration::from_millis(90)
    );
    // Page / fold exits: 120 ms fade + 8 DIP rise, 30 ms apart, capped at 8 steps.
    assert_eq!((row_leave(0).ms, row_leave(0).offset), (120., [0., -8.]));
    assert_eq!(row_leave(20).delay, 240.);
}
#[test]
fn swipe_dismiss_follows_the_finger() {
    // A slow drag past 40 % dismisses; a short slow one settles back.
    assert!(swiped(INNER as f32 * 0.5, 0.));
    assert!(!swiped(40., 0.1));
    // A flick dismisses from a short pull; a faster flick slides off sooner.
    assert!(swiped(30., 1.2));
    assert!(fling_ms(2.) < fling_ms(1.) && fling_ms(0.1) == 260. && fling_ms(10.) == 120.);
    // Pulling left resists and never passes 120 DIP.
    assert!(swipe_band(40.) < 40. && swipe_band(10_000.) < 120.);
    assert!(swipe_band(1.) > 0.);
}
pub(super) fn pictures(ui: &Ui, o: &Options) -> Result<()> {
    let mut c = Center::default();
    let cards_epoch = feed::now();
    let notes = feed::fixtures(65, cards_epoch);
    c.sync(notes.clone(), false);
    let source = feed::Source::start(true, || {});
    let mut options = Options::default();
    for (name, key) in [
        ("folded", 0),
        ("open", 103),
        ("hover", 0),
        ("closed", 103),
        ("page", 21),
        ("back", 20),
        ("deny", 0),
    ] {
        if key != 0 {
            c.event(Event::Activate(key), &source, &mut options, false)?;
        }
        c.hover = (name == "hover").then_some(100);
        if name == "deny" {
            c.sync(vec![], true)
        }
        c.render(ui, o)?;
        let frame = c.frame(ui, o, 600)?;
        picture(ui, name, &frame.tree)?;
    }
    c.sync(notes.clone(), false);
    c.remove(vec![notes[0].id], &source, o)?;
    c.sync(notes, false);
    if c.cards.len() != 64 {
        return Err("dismiss race".into());
    }
    c.render(ui, o)?;
    c.event(Event::Activate(3), &source, &mut options, false)?;
    let mut race = feed::fixtures(65, cards_epoch);
    race.push(feed::fixtures(1, cards_epoch + feed::SECOND).remove(0));
    c.sync(race, false);
    if c.cards.len() != 1 || c.cards[0].id.1 != cards_epoch + feed::SECOND {
        return Err("clear race".into());
    }
    Ok(())
}
#[test]
fn parked_center_releases_only_after_grace_and_keeps_history() -> Result<()> {
    let ui = Ui::new_proof()?;
    let mut c = Center::timing_fixture(200);
    let o = Options::default();
    c.render(&ui, &o)?;
    c.showing = true;
    c.hide();
    let now = Instant::now();
    assert!(c.retire(now, || panic!("too early")).is_some());
    let count = c.cards.len();
    let due = now + Duration::from_secs(10);
    let retry = c
        .retire(due, || glass_sys::memory::WS_LIMIT)
        .expect("retry while parked");
    assert!(c.surface.is_some());
    assert!(c.retire(due + retry / 2, || panic!("too early")).is_some());
    c.retire(due + retry, || glass_sys::memory::WS_LIMIT + 1);
    assert!(c.surface.is_none() && c.actions.is_empty() && c.order.is_empty());
    assert_eq!(c.cards.len(), count);
    c.render(&ui, &o)?;
    assert!(c.surface.is_some() && !c.order.is_empty());
    Ok(())
}

#[test]
fn paging_and_decks() -> Result<()> {
    let ui = Ui::new_proof()?;
    let mut c = Center::default();
    let items = feed::fixtures(65, feed::now());
    c.sync(items.clone(), false);
    let o = Options::default();
    let folded = c.frame(&ui, &o, 540)?;
    assert!(folded.order.len() < 30 && folded.actions.contains_key(&21));
    c.expanded.extend(items.iter().map(|x| x.app.clone()));
    let f = c.frame(&ui, &o, 540)?;
    let Some(Action::Dismiss(ids)) = f.actions.get(&104) else {
        panic!("expanded deck")
    };
    assert!(
        ids.iter()
            .all(|id| (id.1 < feed::today()) == (items[0].id.1 < feed::today()))
    );

    c.sync(items.clone(), false);
    assert_eq!(c.frame(&ui, &o, 540)?.order.len(), 30);
    c.offset = 60;
    assert_eq!(c.frame(&ui, &o, 540)?.order.len(), 5);
    c.hidden.insert(items[0].id);
    c.sync(items, false);
    assert_eq!(c.cards.len(), 64);
    c.offset = 0;
    for card in &mut c.cards {
        std::sync::Arc::make_mut(card).body = "Row\n".repeat(24);
    }
    let long = c.frame(&ui, &o, 540)?;
    assert!(long.order.len() < 30 && long.actions.contains_key(&21));
    Ok(())
}
/// Every Notification Center target presses on the engine's default: cards (buttons, 0.97),
/// chips and the x. What is left must be a region (none here).
#[test]
fn chat_opens_exact_card_and_closes_list() -> Result<()> {
    let ui = Ui::new_proof()?;
    let mut c = Center::default();
    let mut items = feed::fixtures(1, feed::now());
    std::sync::Arc::make_mut(&mut items[0]).app = "com.tinyspeck.slackmacgap".into();
    let id = key_of(&items[0]);
    c.sync(items, false);
    let mut o = Options::default();
    let f = c.frame(&ui, &o, 540)?;
    assert!(matches!(f.actions.get(&(id+2)),Some(Action::Open(note)) if key_of(note)==id));
    c.actions = f.actions;
    let source = feed::Source::start(true, || {});
    for key in [id, id + 2] {
        c.showing = true;
        c.event(Event::Activate(key), &source, &mut o, false)?;
        assert!(!c.showing);
    }
    Ok(())
}
#[test]
fn every_button_presses() -> Result<()> {
    let ui = Ui::new_proof()?;
    let mut c = Center::default();
    c.sync(feed::fixtures(6, feed::now()), false);
    let o = Options::default();
    let f = c.frame(&ui, &o, 540)?;
    // (as `render`: a card's x is a target only while it is hovered and drawn)
    let targets: Vec<_> = f
        .actions
        .keys()
        .copied()
        .filter(|k| !f.order.iter().any(|c| *k == c + 1))
        .collect();
    let gaps = glass_ui::diagnostics::press_gaps(&ui, &f.tree, &targets, &[])?;
    assert_eq!(gaps, Vec::<usize>::new(), "targets with no press");
    Ok(())
}

#[test]
fn pause_banners_keeps_the_inbox_and_resumes_early() -> Result<()> {
    let ui = Ui::new_proof()?;
    let mut o = Options::default();
    let mut c = Center::default();
    let now = feed::now();
    c.sync(feed::fixtures(2, now), false);
    let first = c.cards[0].clone();
    c.choosing = Some(first.id);
    let f = c.frame(&ui, &o, 540)?;
    assert_eq!(
        f.actions
            .values()
            .filter(|a| matches!(a, Action::Pause(_, Some(_))))
            .count(),
        3
    );
    assert!(o.pause(&first.app, Some(30), now, false));
    assert!(o.paused(&c.cards[1].app, now).is_none());
    assert!(o.paused(&first.app, now + 1800 * feed::SECOND).is_none());
    c.choosing = None;
    assert!(
        c.frame(&ui, &o, 540)?
            .actions
            .values()
            .any(|a| matches!(a, Action::Pause(_, None)))
    );
    assert!(o.pause(&first.app, None, now, false));
    assert!(o.paused(&first.app, now).is_none());
    assert_eq!(c.cards.len(), 2);
    Ok(())
}
