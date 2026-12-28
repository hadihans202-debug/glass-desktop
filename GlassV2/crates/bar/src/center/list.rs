use super::*;
use glass_sys::widget_data;
use glass_ui::{Appear, Curve};
const TOP: u32 = 68;
const ROWS: usize = 5;
const VIEW: usize = 6;
const W: u32 = 380;
const START: f32 = W as f32 - 14.;
/// Its way out: to the edge it came from, as fast as the bar's menus leave.
const OUT: Appear = Appear {
    ms: 200.,
    offset: [START, 0.],
    ..Appear::EXIT
};
const INNER: u32 = W - 32;
const PAGE: usize = 30;
/// What a card shows only while it is pointed at: its x and its "…".
/// shortcut: pointer only, reveal on focus too when the list gets keyboard cards.
/// A closed deck's two lines (`card` + 6 and + 7) slide out under its front card (`out` 1) and
/// back (0). Other cards have none.
fn peek(host: &glass_ui::Host, card: usize, out: f32) -> Result<()> {
    for (i, edge) in [card + 6, card + 7].into_iter().enumerate() {
        if host.layer(edge).is_ok() {
            let down = out * 3. * (i + 1) as f32;
            host.roll(edge, glass_ui::Axis::Y, down, 0.2, glass_ui::Curve::Out, 60)?;
        }
    }
    Ok(())
}
fn revealed(card: usize) -> [usize; 2] {
    [card + 1, DOTS + card]
}
/// How far a waiting card's edge reaches up beside the corner of the card in front, whose
/// radius is `r`: it is 8 DIP narrower on each side.
pub(super) fn tucked(r: u32) -> u32 {
    let r = r as f32;
    (r - (r * r - (r - 8.) * (r - 8.)).sqrt()).ceil() as u32
}
/// How the edge of a waiting card is painted: (grey, alpha) of its fill and its rim line, the
/// front card's shade on it, and the light it loses further back.
pub(super) struct Edge {
    fill: (f32, f32),
    rim: (f32, f32),
    /// How far in the line reaches, in half DIP.
    line: f32,
    shade: f32,
    dark: f32,
}
impl Edge {
    /// With no glass under it (a banner's): a card over white and over black. `back`: cards
    /// between it and the front one.
    pub(super) fn bare(back: u32) -> Self {
        let (fill, rim) = if light() {
            ((246., 0.72), (0., 0.3))
        } else {
            ((58., 0.72), (255., 0.42))
        };
        Self {
            fill,
            rim,
            line: 2.,
            shade: 0.22,
            dark: 0.25 * back as f32,
        }
    }
    /// On the list's own plate: the fill and rim of a card there, thinner further back.
    fn glass(back: u32) -> Self {
        let left = 1. - 0.3 * back as f32;
        let white = |argb: u32| (255., (argb >> 24) as f32 / 255. * left);
        Self {
            fill: white(card_fill()),
            rim: white(CARD_RIM),
            line: 1.,
            shade: 0.1 * left,
            dark: 0.,
        }
    }
}
/// The part of a card, `w` wide, that shows below the one in front of it. The lowest `peek` DIP
/// lie under the front card, `tucked` more beside its corners.
pub(super) fn stack_edge(w: u32, r: u32, peek: u32, edge: Edge) -> Result<Node> {
    let h = peek + tucked(r);
    let (width, height) = (w * 2, h * 2);
    let mut bgra = Vec::with_capacity((width * height * 4) as usize);
    let Edge { fill, rim, .. } = edge;
    // How deep a pixel lies in a card with round lower corners.
    let r = 2. * r as f32;
    let depth = |x: f32, y: f32| {
        if x < r && y < r {
            r - (r - x).hypot(r - y)
        } else {
            x.min(y)
        }
    };
    for j in 0..height {
        for i in 0..width {
            let x = (i.min(width - 1 - i)) as f32 + 0.5;
            let y = (height - 1 - j) as f32 + 0.5;
            let own = depth(x, y);
            let front = depth(x + 16., y - 2. * peek as f32);
            let shape = (own + 0.5).clamp(0., 1.) * (0.5 - front).clamp(0., 1.);
            // Painted one over the other: (grey, alpha), premultiplied.
            let shade = edge.shade * (1. + front / 12.).clamp(0., 1.);
            let line = rim.1 * (edge.line + 0.5 - own).clamp(0., 1.);
            let (mut grey, mut alpha) = (fill.0 * fill.1, fill.1);
            for (g, a) in [(0., shade), (rim.0, line), (0., edge.dark)] {
                (grey, alpha) = (g * a + grey * (1. - a), a + alpha * (1. - a));
            }
            let grey = (grey * shape) as u8;
            bgra.extend([grey, grey, grey, (alpha * 255. * shape).ceil() as u8]);
        }
    }
    Ok(Node::leaf(
        w,
        h,
        Paint::Image {
            width,
            height,
            bgra: bgra.into(),
        },
    )?)
}
#[test]
fn a_waiting_card_can_be_seen_over_white_and_black() -> Result<()> {
    let was = FINISH.get();
    for (tone, under) in [(Tone::Light, 255.), (Tone::Dark, 0.)] {
        wear(tone);
        let edge = stack_edge(340, 22, 8, Edge::bare(0))?;
        assert_eq!(edge.size(), (340, 8 + tucked(22)));
        let further = stack_edge(340, 22, 8, Edge::bare(1))?;
        let Paint::Image {
            width,
            height,
            bgra,
            ..
        } = edge.paint()
        else {
            return Err("picture".into());
        };
        let seen = |x: u32, y: u32| {
            let at = ((y * width + x) * 4) as usize;
            let (grey, a) = (f32::from(bgra[at]), f32::from(bgra[at + 3]));
            assert!(grey <= a, "premultiplied");
            grey + under * (1. - a / 255.)
        };
        let middle = width / 2;
        // Nothing of it under the glass of the front card, a clear line at its lower edge.
        assert_eq!(seen(middle, 0), under);
        assert!((seen(middle, height - 1) - under).abs() > 60., "{tone:?}");
        assert!((seen(middle, height - 8) - under).abs() > 8., "{tone:?}");
        assert_eq!(seen(0, height - 1), under, "round corners");
        // The one behind it is dimmer.
        let Paint::Image { bgra: dim, .. } = further.paint() else {
            return Err("picture".into());
        };
        let at = (((height - 4) * width + middle) * 4) as usize;
        assert!(
            dim[at] < bgra[at] && dim[at + 3] >= bgra[at + 3],
            "{tone:?}"
        );
    }
    FINISH.set(was);
    Ok(())
}
/// A closed group on its glass: the page shows through the edges of the cards behind as it does
/// through the cards, with no slab and no dark line. `GLASS_PICTURES=<dir>` keeps the pictures.
#[test]
fn the_cards_behind_a_group_are_glass_too() -> Result<()> {
    let ui = Ui::new_proof()?;
    let was = FINISH.get();
    let (c, keys) = group_of_four();
    for (name, tone) in [("light", Tone::Light), ("dark", Tone::Dark)] {
        for g in [0, 50, 100] {
            glass_sys::tint::force_liquid(Some(g));
            wear(tone);
            let tree = c.frame_for_proof(&ui, &Options::default())?;
            let [x, _, w, _] = tree.rect_of(keys[0]).ok_or("card")?;
            let edges = [6, 7].map(|k| tree.rect_of(keys[0] + k));
            let over = |page: u32| -> Result<Vec<u8>> {
                let (w, h) = tree.size();
                let stripes = (0..w).step_by(60).map(|x| {
                    let ink = rect(16.min(w - x), h, 0xffff6010, 0.)?;
                    Ok((x, 0, ink))
                });
                let mut all: Parts = vec![(0, 0, rect(w, h, page, 0.)?)];
                all.extend(stripes.collect::<Result<Parts>>()?);
                all.push((0, 0, tree.clone()));
                let scene = Node::leaf(w, h, Paint::Empty)?.with_children(all)?;
                let px = ui.offscreen(&scene, 200)?;
                if let Some(dir) = std::env::var_os("GLASS_PICTURES") {
                    let file = Path::new(&dir).join(format!("group-{name}-{g}-{page:x}.png"));
                    glass_ui::diagnostics::png(&file, w * 2, h * 2, px.clone())?;
                }
                Ok(px)
            };
            let row = tree.size().0 as usize * 2;
            let (white, black) = (over(0xffffffff)?, over(0xff000000)?);
            let green = |px: &[u8], x: u32, y: u32| {
                i32::from(px[(y as usize * 2 * row + x as usize * 2) * 4 + 1])
            };
            // Between two stripes, in the front card and in each edge's lower half.
            let at = (x + w / 2).next_multiple_of(60) + 40;
            let front = tree.rect_of(keys[0]).ok_or("card")?;
            let through = |y| green(&white, at, y) - green(&black, at, y);
            let card = through(front[1] + front[3] - 5);
            for edge in edges {
                let [_, y, _, h] = edge.ok_or("edge")?;
                for y in y + h - 5..y + h {
                    let seen = through(y);
                    assert!(seen * 10 >= card * 6, "{name} {g}: {seen} of {card}");
                    // Never darker than the plate it lies on by more than the soft shade.
                    let plate = green(&white, at, front[1] + front[3] + 13);
                    let own = green(&white, at, y);
                    assert!(own + 26 >= plate, "{name} {g}: {own} on {plate}");
                }
            }
        }
    }
    glass_sys::tint::force_liquid(None);
    FINISH.set(was);
    Ok(())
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
    /// Set (ticks) or remove this card's reminder.
    Remind(Id, Option<i64>),
    /// Close the reminder chips.
    RemindClose,
    /// Open them, from the "…" choices.
    Reminding(Id),
    /// The "Remind me 18:00" chip of this message.
    When(Card),
    Toggle(String),
    PickPause(Option<Id>),
    /// Unfold a long message, or fold it again.
    More(Id),
    /// The login code in this message.
    CopyCode(Card),
    Pause(String, Option<u32>),
    Dismiss(Vec<Id>),
}
struct Frame {
    tree: Node,
    actions: BTreeMap<usize, Action>,
    order: Vec<usize>,
    /// The cards of each group on its way out of its deck or back in (`Center::deep`), the front
    /// one first.
    places: Vec<Vec<usize>>,
}
/// Puts back the clip a card had.
type Untie = Box<dyn Fn() -> Result<()>>;
/// The keys of a message's reminder chips. They carry the place (under its row in "Later", or
/// under its card), so that no chip ever slides from one place to another.
const TIME: usize = 1 << 45;
const CHIPS: usize = 6;
fn time_keys(id: Id, on_row: bool) -> std::ops::Range<usize> {
    let from = TIME + 100 + id.0 as usize * 16 + if on_row { 8 } else { 0 };
    from..from + CHIPS
}
fn is_time(key: usize) -> bool {
    (TIME..TIME << 1).contains(&key)
}
/// "Remind me…" among the "…" choices.
const ASK: usize = 56;
/// The list's rows melt over this many DIP at its edges.
const SOFT: f32 = 16.;
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Pick {
    At(i64),
    AfterGame,
}
/// The times "Remind me" offers: words, width, time. `midnight`: local, today.
fn later_choices(now: i64, midnight: i64, h24: bool) -> Vec<(String, u32, Pick)> {
    let clock = |hour| widget_data::clock_text(hour, 0, h24);
    let hours = |n: i64| midnight + n * 3600 * feed::SECOND;
    let mut all = vec![
        ("In 10 min".into(), 84, Pick::At(now + 600 * feed::SECOND)),
        ("In 1 hour".into(), 84, Pick::At(now + 3600 * feed::SECOND)),
    ];
    if now < hours(17) {
        let words = format!("This evening {}", clock(18));
        all.push((words, 140, Pick::At(hours(18))));
    } else if now < hours(20) {
        all.push((format!("Tonight {}", clock(21)), 140, Pick::At(hours(21))));
    }
    let morning = format!("Tomorrow {}", clock(9));
    all.push((morning, 120, Pick::At(hours(24 + 9))));
    all.push(("After my game".into(), 112, Pick::AfterGame));
    all
}
/// What a row under "Later" says before the name.
fn row_time(due: i64, midnight: i64, now: i64, h24: bool) -> String {
    if due < 0 {
        "Ready".into()
    } else if due == AFTER_GAME {
        "After your game".into()
    } else {
        cue::due_text(due, midnight, now, &widget_data::local_clock(due, h24)).0
    }
}
/// The "Remind me" chips of the message `id` from `y` on, under its card or its row; returns
/// where the next thing goes. `set`: it has a reminder, so the last chip removes it.
fn times(
    ui: &Ui,
    (parts, actions): (&mut Parts, &mut BTreeMap<usize, Action>),
    mut y: u32,
    (id, on_row, set, midnight): (Id, bool, bool, i64),
) -> Result<u32> {
    let last = if set {
        ("Remove".into(), 80, Action::Remind(id, None))
    } else {
        ("Cancel".into(), 70, Action::RemindClose)
    };
    let times = later_choices(feed::now(), midnight, preview::clock_24h())
        .into_iter()
        .map(|(label, w, pick)| {
            let due = match pick {
                Pick::At(due) => due,
                Pick::AfterGame => AFTER_GAME,
            };
            (label, w, Action::Remind(id, Some(due)))
        });
    let mut x = 0;
    for (key, (label, w, action)) in time_keys(id, on_row).zip(times.chain([last])) {
        if x + w > INNER {
            (x, y) = (0, y + 36);
        }
        let chip = chip(ui, &label, w, key, false)?;
        parts.push((x, y, chip.leaving(CHIPS_OUT)));
        actions.insert(key, action);
        x += w + 8;
    }
    Ok(y + 40)
}
/// The delay of each chip that rises in: one starts 30 ms after the other, whatever each is
/// held for (`Host::held`, which `transition` adds).
fn in_turn(holds: &[f32]) -> Vec<f32> {
    let longest = holds.iter().copied().fold(0., f32::max);
    (holds.iter().enumerate())
        .map(|(i, hold)| longest + i as f32 * 30. - hold)
        .collect()
}
#[derive(Default)]
pub(super) struct Center<'a> {
    pub cards: Vec<Card>,
    pub held: HashSet<Id>,
    /// Arrived while a game held the screen (M12).
    pub played: HashSet<Id>,
    /// The Focus mode holding banners back ("" none).
    paused_by: &'static str,
    /// The card whose "Remind me" chips are open.
    reminding: Option<Id>,
    /// They are under its row in "Later", not under the card.
    on_row: bool,
    /// The messages with a reminder, so one that was dismissed still comes back.
    pub kept: Vec<Card>,
    /// There was no room for one more reminder.
    full: bool,
    /// The card whose "Remind me 18:00" chip has new words: `render` moves it.
    timed: Option<usize>,
    /// The fog on the plate, and whether this opening has fog. Both go before `surface`.
    fog: Option<glass_ui::fog::Fog>,
    foggy: bool,
    /// The soft edge of the list.
    fade: Option<glass_ui::fade::Fade>,
    pub denied: bool,
    hidden: HashSet<Id>,
    expanded: HashSet<String>,
    choosing: Option<Id>,
    /// Long messages shown in full.
    opened: HashSet<Id>,
    pause_failed: bool,
    offset: usize,
    previous: Vec<usize>,
    /// The keyboard while open, for Escape and Alt+Tab. Before `surface`: it must restore the
    /// prior window before this one goes.
    pub focus: Option<glass_ui::MenuFocus>,
    pub surface: Option<Surface<'a>>,
    actions: BTreeMap<usize, Action>,
    order: Vec<usize>,
    pub showing: bool,
    /// Its glass and ink, from what it opened over.
    pub tone: Option<Tone>,
    /// The motion it opened with, and its way out while that runs.
    motion: Option<Motion>,
    closing: Option<glass_ui::Done>,
    pub dirty: bool,
    busy: Option<Instant>,
    retire_at: Option<Instant>,
    /// When it closed, for the "Memory" setting's age.
    parked: Option<Instant>,
    saved_scroll: Option<f32>,
    hover: Option<usize>,
    timing_fixture: Option<u32>,
    retained: bool,
    /// Rows running their staggered exit (Show more / Previous / fold); the page
    /// re-renders when the compositor reports them gone.
    exiting: Option<glass_ui::Done>,
    /// The group whose cards are on that way out; only opening it again turns them round.
    shutting: Option<String>,
    /// Those rows.
    left: Vec<usize>,
    /// Chips and headings `make_room` faded: the next `render` drops them.
    sent: Vec<usize>,
    /// Scroll back to the top once the exit has run (a new page).
    rescroll: bool,
    /// A card under the finger, by key.
    swipe: Option<(usize, Pull)>,
    /// Groups whose cards fan out of their deck or gather in it: every card is there and drawn
    /// furthest first meanwhile, so the front card stays on top.
    deep: HashSet<String>,
    /// One of them was just turned round or set off: `tick` renders it at once.
    turned: bool,
    /// The card whose code chip has new words: `render` moves it.
    coded: Option<usize>,
    /// Until they have landed.
    landing: Option<glass_ui::Done>,
    /// The closed deck about to open: its cards are put in it first.
    opening: Option<String>,
    /// Those cards, not seen yet.
    unseen: Vec<usize>,
    /// Cards on their way into a closed deck.
    going: Vec<usize>,
    /// The clips that hide each moving card under the one in front of it.
    cuts: Vec<Untie>,
    /// Cards on their way to lean back, then to lie flat.
    leaning: Option<(glass_ui::Done, Vec<usize>)>,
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
        self.played.retain(|id| ids.contains(id));
        self.opened.retain(|id| ids.contains(id));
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
    pub fn focus_mode(&mut self, name: &'static str) {
        if self.paused_by != name {
            self.paused_by = name;
            self.dirty = true;
        }
    }
    /// Closed and still sliding out.
    pub fn leaving(&self) -> bool {
        self.closing.is_some()
    }
    /// Another window took the focus it opened with.
    pub fn lost(&self) -> bool {
        self.showing && self.focus.as_ref().is_some_and(glass_ui::MenuFocus::lost)
    }
    /// A capture picker is up: the panel stays, the keyboard goes back.
    pub fn give_back_keys(&self) {
        if let Some(focus) = &self.focus {
            focus.give_back();
        }
    }
    /// The heading a card sits under.
    fn section(&self, n: &Card, today: i64) -> u8 {
        if self.played.contains(&n.id) {
            0
        } else if self.held.contains(&n.id) {
            3
        } else {
            1 + u8::from(n.id.1 < today)
        }
    }
    fn frame(&self, ui: &Ui, o: &Options, height: u32) -> Result<Frame> {
        self.page(ui, o, height, PAGE)
    }
    fn page(&self, ui: &Ui, o: &Options, height: u32, limit: usize) -> Result<Frame> {
        let mut actions = BTreeMap::from([(2, Action::Dnd), (4, Action::Settings)]);
        if !self.cards.is_empty() {
            actions.insert(3, Action::Clear);
        }
        let (mut order, mut places) = (vec![], vec![]);
        let mut parts: Parts = vec![];
        let mut y = 0;
        if self.denied {
            empty(
                ui,
                &mut parts,
                '\u{e72e}',
                (34, "Notification access is off"),
                "Allow it and they show up here.",
            )?;
            let allow = chip(ui, "Allow notifications", 160, 8, true)?;
            parts.push(((INNER - 160) / 2, 146, allow));
            actions.insert(8, Action::Permission);
            y = 190;
        } else if self.cards.is_empty() {
            empty(
                ui,
                &mut parts,
                '\u{ea8f}',
                (35, "You're all caught up."),
                "New notifications show up here.",
            )?;
            y = 154;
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
                .keyed(36)
                .leaving(CHIPS_OUT),
            ));
            y += 26;
        }
        if self.full {
            let line = text(ui, "16 reminders at most", 12., INNER - 8, WHITE)?;
            parts.push((4, y, line.keyed(42).leaving(CHIPS_OUT)));
            y += 26;
        }
        if !self.paused_by.is_empty() {
            let line = format!("Banners paused: {}", self.paused_by);
            let line = text(ui, &line, 12., INNER - 8, MUTED)?.keyed(37);
            parts.push((4, y, line.leaving(CHIPS_OUT)));
            y += 26;
        }
        let start = feed::today();
        let later = o.later();
        let mut saved: Vec<_> = later
            .iter()
            .filter_map(|&(id, due)| {
                Some((
                    self.cards.iter().chain(&self.kept).find(|n| n.id == id)?,
                    due,
                ))
            })
            .collect();
        saved.sort_by_key(|(_, due)| due.saturating_abs());
        if !saved.is_empty() {
            let title = text(ui, "Later", 14., INNER - 4, WHITE)?.keyed(38);
            parts.push((2, y, title.leaving(CHIPS_OUT)));
            y += 28;
            let h24 = preview::clock_24h();
            for (note, due) in saved {
                let when = row_time(due, start, feed::now(), h24);
                let key = key_of(note) + 5;
                let row = format!("{when} · {}", note.name);
                let row = chip(ui, &row, INNER, key, false)?;
                parts.push((0, y, row.leaving(CHIPS_OUT)));
                actions.insert(key, Action::Open(note.clone()));
                y += 40;
                if self.on_row && self.reminding == Some(note.id) {
                    let what = (note.id, true, true, start);
                    y = times(ui, (&mut parts, &mut actions), y, what)?;
                }
            }
        }
        let mut groups: Vec<(u8, &str, Vec<&Card>)> = Vec::new();
        for n in self.cards.iter().skip(self.offset).take(limit) {
            let section = self.section(n, start);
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
                let label = [
                    "While you were playing",
                    "Today",
                    "Earlier",
                    "Held during Focus",
                ][section as usize];
                parts.push((
                    2,
                    y,
                    text(ui, label, 14., INNER - 4, WHITE)?
                        .keyed(30 + section as usize)
                        .leaving(CHIPS_OUT),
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
                    text(ui, &first.name, 14., INNER - 148, WHITE)?
                        .keyed(GROUP + key)
                        .leaving(HEADING_OUT),
                ));
                let less = chip(ui, "Show less", 90, LESS + key, false)?;
                parts.push((INNER - 132, y, less.leaving(HEADING_OUT)));
                let close = chip(ui, "×", 30, key + 4, false)?;
                parts.push((INNER - 34, y, close.leaving(HEADING_OUT)));
                actions.insert(LESS + key, Action::Toggle(app.into()));
                actions.insert(
                    key + 4,
                    Action::Dismiss(
                        self.cards
                            .iter()
                            .filter(|n| n.app == app && section == self.section(n, start))
                            .map(|x| x.id)
                            .collect(),
                    ),
                );
                y += 42;
            }
            let mut chosen = false;
            let deep = multiple && self.deep.contains(app);
            let (cards, mut bottom, mut place) = (parts.len(), 0, vec![]);
            let all = expanded || deep;
            for (at, note) in group
                .iter()
                .take(if all { group.len() } else { 1 })
                .enumerate()
            {
                let id = 100 + note.id.0 as usize * 16;
                let shown = self.hover == Some(id) || self.retained;
                let mut tile = message(ui, note, INNER, id, shown, self.opened.contains(&note.id))?;
                let h = tile.size().1;
                place.push(id);
                if at == 0 {
                    bottom = y + h
                } else if !expanded {
                    parts.push((0, tucked_in(at, h, bottom), tile.leaving(Appear::NONE)));
                    continue;
                }
                if y + h > 8000 {
                    if limit > 1 {
                        return self.page(ui, o, height, limit / 2);
                    }
                    break;
                }
                let long = tile.children().iter().any(|n| n.key() == Some(MORE + id));
                if long {
                    actions.insert(MORE + id, Action::More(note.id));
                }
                if (tile.children().iter()).any(|n| n.key() == Some(code_chip::CODE + id)) {
                    let copy = Action::CopyCode((*note).clone());
                    actions.insert(code_chip::CODE + id, copy);
                }
                let when = when_chip::WHEN + id;
                if (tile.children().iter()).any(|n| n.key() == Some(when)) {
                    actions.insert(when, Action::When((*note).clone()));
                }
                if !app.is_empty() {
                    actions.insert(DOTS + id, Action::PickPause(Some(note.id)));
                }
                if multiple && !expanded {
                    // In the card, so that it travels with it.
                    let mut inside: Parts = (tile.children().iter())
                        .map(|n| (n.origin().0, n.origin().1, n.clone()))
                        .collect();
                    inside.push((
                        INNER
                            - if app.is_empty() { 98 } else { 128 }
                            - text(ui, &ago(note.id.1), 11., 68, MUTED)?.size().0,
                        8,
                        chip(ui, &format!("+{}", group.len() - 1), 42, id + 3, false)?,
                    ));
                    tile = tile.with_children(inside)?;
                    actions.insert(id + 3, Action::Toggle(app.into()));
                    // Only draw the exposed bottom arcs. Drawing a whole translucent
                    // rectangle behind the front card produces a second band inside it.
                    for i in 0..2u32.min(group.len() as u32 - 1) {
                        let inset = 8 * (i + 1);
                        let key = id + 6 + i as usize;
                        let mut edge =
                            stack_edge(INNER - 2 * inset, 16, 6, Edge::glass(i))?.keyed(key);
                        if deep {
                            // The cards themselves come out from there.
                            edge = edge.leaving(Appear {
                                ms: 60.,
                                ..HEADING_OUT
                            });
                        }
                        parts.push((inset, y + h - tucked(16) + i * 6, edge));
                        actions.insert(key, Action::Toggle(app.into()));
                    }
                }
                parts.push((0, y, tile));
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
                if !self.on_row && self.reminding == Some(note.id) {
                    let set = later.iter().any(|r| r.0 == note.id);
                    let what = (note.id, false, set, start);
                    y = times(ui, (&mut parts, &mut actions), y, what)?;
                }
                if multiple && !expanded {
                    y += 14
                }
                // Right under the card whose "…" asked, even in a long open group.
                if !app.is_empty() && self.choosing == Some(note.id) {
                    chosen = true;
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
                        let k = id + 12 + index;
                        let mut choice = chip(ui, label, w, k, false)?;
                        if index == 0 {
                            // The first time chip comes where it stands.
                            choice = choice.leaving(CHIPS_OUT);
                        }
                        parts.push((x, y, choice));
                        actions.insert(
                            k,
                            minutes.map_or(Action::PickPause(None), |m| {
                                Action::Pause(app.into(), Some(m))
                            }),
                        );
                        x += w + 8;
                    }
                    y += 36;
                    let ask = chip(ui, "Remind me…", 100, ASK, false)?;
                    parts.push((0, y, ask.leaving(CHIPS_OUT)));
                    actions.insert(ASK, Action::Reminding(note.id));
                    y += 40;
                }
            }
            if deep {
                parts[cards..].reverse();
                places.push(place);
            }
            // The choices use the same keys: one or the other.
            if !app.is_empty()
                && !chosen
                && let Some(end) = o.paused(app, feed::now()).and_then(feed::pause_clock)
            {
                parts.push((
                    12,
                    y + 5,
                    text(ui, &format!("Paused until {end}"), 12., INNER - 120, MUTED)?
                        .keyed(key + 13)
                        .leaving(CHIPS_OUT),
                ));
                parts.push((INNER - 90, y, chip(ui, "Resume", 90, key + 12, true)?));
                actions.insert(key + 12, Action::Pause(app.into(), None));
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
        // As tall as what it holds, up to the screen (79).
        let height = (TOP + y + 8).min(height);
        // (A tall card in a deck reaches lower than the front one until it leans back.)
        let end = parts.iter().map(|(_, y, n)| y + n.size().1).max();
        let rows = Node::leaf(
            INNER,
            y.max(height - TOP).max(end.unwrap_or(0)),
            Paint::Empty,
        )?
        .keyed(ROWS)
        .with_children(parts)?
        .viewport(height - TOP)?
        .keyed(VIEW);
        let mut head = vec![
            (16, 19, text(ui, "Notifications", 19., 150, WHITE)?),
            (
                176,
                18,
                chip(ui, if o.dnd { "DND on" } else { "Focus" }, 88, 2, o.dnd)?,
            ),
        ];
        if !self.cards.is_empty() {
            head.push((272, 18, chip(ui, "Clear all", 92, 3, false)?));
        }
        head.push((16, TOP, rows));
        let tree = glass(W, height, 1)?.with_children(head)?;
        Ok(Frame {
            tree,
            actions,
            order,
            places,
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
        // Its cards are put in the closed deck first, unseen: they come out of it with the same
        // motion, from the same frame, as everything that makes room for them.
        if let Some(app) = self.opening.take()
            && self.surface.is_some()
            && self.expanded.remove(&app)
        {
            let shut = self.render(ui, o);
            self.expanded.insert(app);
            shut?;
        }
        if let Some(tone) = self.tone {
            wear(tone)
        }
        self.retained = true;
        let frame = self.frame(ui, o, Self::height());
        self.retained = false;
        let frame = frame?;
        let stack = o.fresh("nc_stack");
        let moving = self.showing && !frame.places.is_empty();
        let motion = if moving { stack } else { o.motion("nc_open") };
        let keys = frame
            .actions
            .keys()
            .copied()
            .filter(|id| {
                !frame
                    .order
                    .iter()
                    .any(|k| revealed(*k).contains(id) && self.hover != Some(*k))
            })
            .collect();
        let mut arrived = vec![];
        // Reminder chips that are not there yet: they rise in, one after the other.
        let mut chips = vec![];
        for untie in std::mem::take(&mut self.cuts) {
            untie()?
        }
        if let Some(s) = &mut self.surface {
            let shown = frame.order.iter().chain(frame.places.iter().flatten());
            arrived.extend(shown.filter(|&&k| s.host.layer(k).is_err()));
            let times = frame.actions.keys().copied().filter(|k| is_time(*k));
            chips.extend(times.filter(|k| s.host.layer(*k).is_err()));
            if moving {
                let done = s.host.batched(|h| h.animate_tree(frame.tree, motion))?;
                self.landing = Some(done);
            } else {
                s.host.animate_tree(frame.tree, motion)?;
            }
            // Asked for again before they were dropped: they come back from where they are.
            for key in std::mem::take(&mut self.sent) {
                if s.host.layer(key).is_ok() {
                    let back = Appear {
                        scale: 1.,
                        ..Appear::ENTER
                    };
                    s.host.transition(key, back, false, motion)?;
                }
            }
            s.keys = keys;
        } else {
            // A popup, not the bar kind: it takes the keyboard while open.
            let mut host = ui.host(
                Kind::Popup,
                &frame.tree,
                self.timing_fixture.unwrap_or_default(),
                false,
            )?;
            host.place(origin(W), 22., 0)?;
            self.surface = Some(Surface {
                host,
                keys,
                input: Input::default(),
            });
        }
        let (coded, timed) = (self.coded.take(), self.timed.take());
        let s = self.surface.as_mut().ok_or("surface")?;
        if let Some(key) = coded {
            code_chip::answer(&mut s.host, key, o.fresh("nc_open"))?;
        }
        if let Some(key) = timed {
            when_chip::answer(&mut s.host, key, o.fresh("nc_open"))?;
        }
        s.input.viewport(&s.host, TOP, Some((VIEW, ROWS)))?;
        if self.showing {
            let holds: Vec<f32> = chips.iter().map(|&k| s.host.held(k)).collect();
            for (&key, delay) in chips.iter().zip(in_turn(&holds)) {
                let rise = Appear {
                    ms: 150.,
                    delay,
                    offset: [0., 8.],
                    scale: 1.,
                    curve: Curve::Out,
                };
                s.host.seed(key, 1., 0.)?;
                s.host.transition(key, rise, false, motion)?;
            }
        }
        for (i, &key) in frame.order.iter().enumerate() {
            for part in revealed(key) {
                // A card with no app has no "…".
                if s.host.layer(part).is_ok() {
                    let alpha = if self.hover == Some(key) { 1. } else { 0. };
                    s.host.seed(part, 1., alpha)?;
                }
            }
            if self.showing && !self.order.contains(&key) {
                let behind = frame
                    .places
                    .iter()
                    .find_map(|p| p.iter().position(|k| *k == key));
                let (from, motion) = behind
                    .filter(|at| *at > 0)
                    .map_or((row_in(i), motion), |at| (fanned(at, Curve::Out), stack));
                // Its own way in, not the short fade every new layer starts by itself.
                if arrived.contains(&key) {
                    s.host.seed(key, 1., 0.)?;
                }
                s.host.transition(key, from, false, motion)?
            }
        }
        let unseen = std::mem::take(&mut self.unseen);
        let was_going = std::mem::take(&mut self.going);
        let mut fresh = vec![];
        for (at, &key) in (frame.places.iter()).flat_map(|p| p.iter().enumerate().skip(1)) {
            let leans = at <= LEANING;
            if frame.order.contains(&key) {
                if unseen.contains(&key) {
                    fresh.extend(leans.then_some(key));
                } else if was_going.contains(&key) {
                    s.host.tilt(key, 0., 0., stack)?;
                }
                continue;
            }
            self.going.push(key);
            if arrived.contains(&key) {
                s.host.seed(key, fanned(at, Curve::Out).scale, 0.)?;
                self.unseen.push(key);
            } else if !was_going.contains(&key) {
                s.host
                    .transition(key, fanned(at, Curve::Leave), true, stack)?;
                if leans {
                    s.host.tilt(key, LEAN, 0., stack)?;
                }
            }
        }
        if let Some((_, keys)) = &mut self.leaning {
            keys.retain(|k| !self.going.contains(k));
        }
        // Out of the deck they come leaning back and lie down on the way.
        if stack.live && !fresh.is_empty() {
            let at_once = Motion {
                speed: 50.,
                ..stack
            };
            let done = s
                .host
                .batched(|h| (fresh.iter()).try_for_each(|&key| h.tilt(key, LEAN, 0., at_once)))?;
            fresh.extend(self.leaning.take().into_iter().flat_map(|l| l.1));
            self.leaning = Some((done, fresh));
        }
        for pair in frame.places.iter().flat_map(|p| p.windows(2)) {
            self.cuts.push(hide_under(&s.host, pair[0], pair[1])?);
        }
        // A closed deck's lines stand where they will rest, while the front card is still on
        // its way there: they show only below its lower edge.
        for &front in frame.places.iter().filter_map(|p| p.first()) {
            for edge in [front + 6, front + 7] {
                if s.host.layer(edge).is_ok() {
                    self.cuts.push(hide_under(&s.host, front, edge)?);
                }
            }
        }
        // Before `fill_panel`, which puts back the clip it found.
        self.soften()?;
        if moving && let Some(s) = &self.surface {
            let inset = self.fade.as_ref().map_or(0., glass_ui::fade::Fade::inset);
            self.cuts.push(fill_panel(&s.host, inset)?);
        }
        self.order = frame.order;
        self.actions = frame.actions;
        self.dirty = false;
        if self.showing && self.fog.is_none() {
            self.air();
        }
        self.lock(motion);
        Ok(())
    }
    /// The list's rows melt at its edges, between two strips, also while a deck fans out or
    /// gathers: the panel's own edge cuts the lower strip until it is down there.
    fn soften(&mut self) -> Result<()> {
        let Some(s) = &self.surface else {
            self.fade = None;
            return Ok(());
        };
        let fade = match self.fade.take().filter(|f| f.fits(&s.host, VIEW, ROWS)) {
            Some(fade) => fade,
            None => glass_ui::fade::Fade::strips(&s.host, VIEW, ROWS, SOFT)?,
        };
        // (Layer 1 is the parent of VIEW, not a sibling, but lies at 0 up and down, so the
        // sum is the same.)
        fade.keep_inside(s.host.layer(1)?)?;
        // The clip is ours: the strips draw the rows it cuts off.
        let inset = fade.inset();
        self.fade = Some(fade);
        let frame = s.host.layer(VIEW)?;
        let clip = frame.Compositor()?.CreateInsetClip()?;
        clip.SetTopInset(inset)?;
        clip.SetBottomInset(inset)?;
        frame.SetClip(&clip)?;
        Ok(())
    }
    /// Fog on the plate when this opening has it. Never worth failing the panel over.
    fn air(&mut self) {
        self.fog = None;
        let Some(s) = &mut self.surface else {
            return;
        };
        if self.foggy
            && let Ok(plate) = s.host.layer(1)
            && let Ok(size) = plate.Size()
        {
            let size = [size.X / s.host.scale(), size.Y / s.host.scale()];
            self.fog = glass_ui::fog::Fog::attach(&s.host, 1, size).ok();
        }
        s.input.report_bare_moves(self.fog.is_some());
        s.input.report_moves(self.fog.is_some());
    }
    /// The pointer moved over the panel: a rub clears the fog there.
    pub fn wipe(&self) {
        if let (Some(fog), Some(s)) = (&self.fog, &self.surface) {
            let _ = fog.wipe(s.input.position());
        }
    }
    /// The theme, a switch or the power changed: the fog is judged and laid again.
    pub fn clear_air(&mut self, o: &Options) {
        self.fog = None;
        self.foggy = self.showing && weather_fogs(o);
    }
    /// A game or a screen capture took the screen: the window goes, the list stays.
    pub fn unmount(&mut self) {
        (self.fog, self.fade, self.surface) = (None, None, None);
    }
    /// Set, move or (None) remove this message's reminder, keeping the message while it has
    /// one. False: there was no room, nothing was saved.
    pub fn remind(
        &mut self,
        o: &mut Options,
        note: &Card,
        due: Option<i64>,
        at: i64,
        live: bool,
    ) -> bool {
        let saved = o.remind(note.id, due, at, live);
        self.full = !saved;
        let rows = o.later();
        self.kept
            .retain(|c| c.id != note.id && rows.iter().any(|r| r.0 == c.id));
        if saved && due.is_some() {
            self.kept.push(note.clone());
        }
        self.dirty = true;
        saved
    }
    fn lock(&mut self, motion: Motion) {
        self.busy = (!motion.instant)
            .then(|| Instant::now() + Duration::from_millis((500. / motion.speed) as u64));
    }
    pub fn show(&mut self, ui: &'a Ui, o: &Options) -> Result<()> {
        // Opened again on its way out: it turns round, in the tone it has.
        let back = self.closing.take().is_some();
        if !back {
            let seen = look(origin(W), (W, Self::height()));
            self.dirty |= self.tone.replace(seen) != Some(seen);
        }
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
        if back {
            s.host.transition(1, OUT, false, motion)?;
        } else {
            // The last way out left it faded and aside.
            s.host.transition(1, Appear::NONE, false, motion)?;
            s.host.arrive(1, [START, 0.], motion)?;
        }
        // Submit the pre-positioned root spring before constructing
        // the independent child fades. No DWM wait on the input path.
        if self.timing_fixture.is_some_and(|p| p != 0) {
            // A hidden proof host takes no focus.
            s.host.panel_visible(true, START)?;
        } else {
            // Over a game this shows nothing and reads as lost at once.
            self.focus = Some(s.host.show_menu()?);
        }
        for (i, &id) in self.order.iter().enumerate() {
            s.host.transition(id, row_in(i), false, motion)?;
        }
        self.showing = true;
        self.motion = Some(motion);
        // Judged at each open; turned round on the way out, the fog that is there stays.
        if !back {
            self.foggy = weather_fogs(o);
            self.air();
        }
        self.lock(motion);
        Ok(())
    }
    pub fn hide(&mut self) {
        let was_showing = self.showing;
        if was_showing {
            self.retire_at = Some(Instant::now() + Duration::from_secs(2));
            self.parked = Some(Instant::now());
        }
        self.dirty |= self.choosing.is_some()
            || self.reminding.is_some()
            || self.pause_failed
            || self.full
            || self.swipe.is_some();
        self.choosing = None;
        (self.reminding, self.on_row) = (None, false);
        self.pause_failed = false;
        self.full = false;
        self.swipe = None;
        self.dirty |= !self.deep.is_empty();
        self.deep.clear();
        (self.landing, self.opening, self.turned) = (None, None, false);
        if let Some((_, keys)) = self.leaning.take()
            && let Some(s) = &mut self.surface
        {
            for key in keys {
                let _ = s
                    .host
                    .tilt(key, 0., 0., self.motion.unwrap_or(UNDER_FINGER));
            }
        }
        if let Some(key) = self.hover.take()
            && let Some(s) = &mut self.surface
        {
            s.keys.retain(|v| !revealed(key).contains(v));
            for part in revealed(key) {
                let _ = s.host.seed(part, 1., 0.);
            }
        }
        // The focus goes back first, then it slides out the way it came, words before glass;
        // `tick` cloaks and keeps the window when that has landed.
        self.focus = None;
        if was_showing && let Some(s) = &mut self.surface {
            let motion = self.motion.filter(|m| !m.instant);
            self.closing = motion.and_then(|m| s.host.batched(|h| h.leave(1, OUT, m)).ok());
            if self.closing.is_none() {
                s.host.park();
                self.fog = None;
            }
        }
        self.showing = false;
    }
    /// This message's code was copied, or it is offered again.
    pub fn code(&mut self, id: Id) {
        if self.showing {
            self.coded = self.cards.iter().find(|n| n.id == id).map(key_of);
            // Its answer does not wait for a scroll to rest.
            (self.dirty, self.busy) = (true, None);
        }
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
                                || k == DOTS + x
                                || k == MORE + x
                                || k == code_chip::CODE + x
                                || k == when_chip::WHEN + x
                        })
                        .copied()
                });
                if self.hover != next {
                    if let Some(s) = &mut self.surface {
                        if let Some(prev) = self.hover {
                            s.keys.retain(|v| !revealed(prev).contains(v));
                        }
                        if let Some(key) = next {
                            let parts = revealed(key);
                            s.keys
                                .extend(parts.iter().filter(|k| self.actions.contains_key(k)));
                        }
                        for (id, alpha) in [(self.hover, 0.), (next, 1.)] {
                            if let Some(id) = id
                                && self.order.contains(&id)
                            {
                                // The cards under a closed deck peek out a little.
                                let stack = o.fresh("nc_stack");
                                if !stack.instant {
                                    peek(&s.host, id, alpha)?;
                                }
                                for part in revealed(id) {
                                    if s.host.layer(part).is_ok() {
                                        s.host
                                            .anchored(part, [0., 0.])?
                                            .opacity(alpha, o.motion("nc_open"))?
                                    }
                                }
                            }
                        }
                    }
                    self.hover = next;
                }
            }
            Event::Close => self.hide(),
            Event::Context(hit) => {
                // A right click on a row under "Later" (first: its key is one of its card's), on
                // a card, its x or its deck chip: "Remind me".
                let row = match self.actions.get(&hit) {
                    Some(Action::Open(n)) if hit == key_of(n) + 5 => Some(n.id),
                    _ => None,
                };
                let card = || {
                    self.order
                        .iter()
                        .find(|&&x| (x..x + 8).contains(&hit) || hit == DOTS + x || hit == MORE + x)
                        .and_then(|&x| self.cards.iter().find(|n| key_of(n) == x))
                        .map(|n| n.id)
                };
                if let Some(id) = row.or_else(card) {
                    let place = (Some(id), row.is_some());
                    if self.reminding.is_some() && (self.reminding, self.on_row) != place {
                        self.make_room(&[], o)?;
                    }
                    (self.reminding, self.on_row) = place;
                    self.choosing = None;
                    self.dirty = true;
                }
            }
            Event::Move(_) => self.wipe(),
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
                    .any(|key| revealed(*key).contains(&id) && self.hover != Some(*key))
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
                    Action::More(id) => {
                        if !self.opened.remove(&id) {
                            self.opened.insert(id);
                        }
                        self.dirty = true;
                    }
                    Action::CopyCode(note) => {
                        if code_chip::press(&note, |c| !live || glass_sys::login_code::copy(c)) {
                            self.code(note.id);
                        }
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
                    // Windows Settings must not open under the panel (75).
                    Action::Settings => {
                        self.hide();
                        if live {
                            feed::settings()?
                        }
                    }
                    Action::Permission => {
                        self.hide();
                        if live {
                            let _ = source.request_access();
                        }
                    }
                    Action::Remind(id, due) => {
                        let note = self.cards.iter().chain(&self.kept).find(|n| n.id == id);
                        if let Some(note) = note.cloned() {
                            self.remind(o, &note, due, feed::now(), live);
                            // Removed: its row goes too, and the last one takes "Later" along.
                            let mut more = vec![];
                            if due.is_none() {
                                more.push(key_of(&note) + 5);
                                let rows = self.actions.iter().filter(|(k, a)| is_row(**k, a));
                                if rows.count() == 1 {
                                    more.push(38);
                                }
                            }
                            self.make_room(&more, o)?;
                        }
                        (self.reminding, self.on_row) = (None, false);
                        self.dirty = true;
                    }
                    Action::Reminding(id) => {
                        (self.reminding, self.on_row, self.choosing) = (Some(id), false, None);
                        self.dirty = true;
                    }
                    Action::When(note) => {
                        if when_chip::press(self, o, &note, feed::now(), live) {
                            self.timed = Some(key_of(&note));
                            // Its answer does not wait for a scroll to rest.
                            self.busy = None;
                        }
                        self.dirty = true;
                    }
                    Action::RemindClose => {
                        self.make_room(&[], o)?;
                        (self.reminding, self.on_row) = (None, false);
                        self.dirty = true;
                    }
                    Action::Open(note) => {
                        self.hide();
                        open(&note, live);
                    }
                    Action::Toggle(app) => {
                        let fan = self.showing && !o.fresh("nc_stack").instant;
                        let back = self.shutting.as_ref() == Some(&app);
                        if fan {
                            // Turned round half way, its cards go on from where they are.
                            let rests = self.deep.insert(app.clone());
                            if !self.expanded.remove(&app) {
                                self.opening = rests.then(|| app.clone());
                                self.expanded.insert(app);
                            }
                            (self.turned, self.busy) = (true, None);
                        } else if self.expanded.remove(&app) {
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
                            self.shutting = Some(app);
                        } else {
                            // Opened again on its way back: from where the cards are now.
                            if back && !self.rescroll && self.exiting.take().is_some() {
                                self.order.retain(|k| !self.left.contains(k));
                                self.busy = None;
                            }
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
        self.shutting = None;
        let motion = o.motion("nc_open");
        if let Some(s) = &mut self.surface
            && self.showing
            && !motion.instant
            && !keys.is_empty()
        {
            self.left = keys.to_vec();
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
    /// The open time chips and `more` fade first; `tick` closes the gap once they cannot be read.
    fn make_room(&mut self, more: &[usize], o: &Options) -> Result<()> {
        let motion = o.motion("nc_open");
        let Some(s) = &self.surface else {
            return Ok(());
        };
        if !self.showing || motion.instant {
            return Ok(());
        }
        let chips = self.actions.keys().copied().filter(|k| is_time(*k));
        self.sent = chips
            .chain(more.iter().copied())
            .filter(|k| s.host.layer(*k).is_ok())
            .collect();
        for &key in &self.sent {
            s.host.transition(key, CHIPS_OUT, true, motion)?;
        }
        if !self.sent.is_empty() {
            self.busy = Some(Instant::now() + reflow_at(0., CHIPS_OUT.ms, motion));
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
        if start {
            self.swipe = Some((id, Pull::new()));
        }
        let Some((key, pull)) = self.swipe.as_mut().filter(|s| s.0 == id) else {
            return Ok(());
        };
        let to = pull.to(dx as f32 / s.host.scale());
        s.host.ease(
            *key,
            "Offset.X",
            to * s.host.scale(),
            0.,
            Curve::Linear,
            UNDER_FINGER,
        )?;
        Ok(())
    }
    /// Let go: far or fast enough and the card slides on with the finger's speed and is
    /// dismissed; otherwise it settles back.
    fn release(&mut self, id: usize, source: &feed::Source, o: &Options) -> Result<()> {
        let Some((key, pull)) = self.swipe.take() else {
            return Ok(());
        };
        let Some(s) = &self.surface else {
            return Ok(());
        };
        let motion = o.motion("nc_clear");
        let scale = s.host.scale();
        let note = self.cards.iter().find(|n| key_of(n) == key).map(|n| n.id);
        if let (Some(note), Some(ms)) = (note, pull.fling().filter(|_| id == key)) {
            s.host.ease(
                key,
                "Offset.X",
                (pull.x + 80.) * scale,
                ms,
                Curve::Out,
                motion,
            )?;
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
        // A reminder that was shown goes with its message; one that still waits keeps it.
        let later = o.later();
        self.kept
            .retain(|c| !(ids.contains(&c.id) && later.iter().any(|r| r.0 == c.id && r.1 < 0)));
        source.dismiss(ids);
        self.dirty = true;
        // Siblings close the gap once the last card is ~60 % gone (spec).
        self.busy = reflow
            .filter(|_| !motion.instant)
            .map(|d| Instant::now() + d);
        Ok(())
    }
    // Drop only the parked visual tree under pressure, or once it is older than the
    // "Memory" setting keeps it. Preserve history, deck expansion and scroll position, and
    // never trim the shared UI during a swipe.
    fn retire(
        &mut self,
        now: Instant,
        keep: Option<Duration>,
        resident: impl FnOnce() -> u64,
    ) -> Option<Duration> {
        let due = self.retire_at?;
        if self.showing || self.surface.is_none() {
            self.retire_at = None;
            return None;
        }
        if now < due {
            return Some(due - now);
        }
        // (`due` is 2 s after it parked, or a later retry: its age counts from `parked`.)
        let left = keep
            .zip(self.parked)
            .map(|(keep, at)| keep.saturating_sub(now.saturating_duration_since(at)));
        // The shell may cross its budget after the first grace period.
        if left != Some(Duration::ZERO) && resident() <= glass_sys::memory::WS_LIMIT {
            let retry = Duration::from_secs(15);
            let retry = left.map_or(retry, |left| retry.min(left));
            self.retire_at = Some(now + retry);
            return Some(retry);
        }
        self.retire_at = None;
        (self.fog, self.fade) = (None, None);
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
        self.leaning = None;
        self.cuts.clear();
        self.going.clear();
        self.sent.clear();
        self.busy = None;
        if std::mem::take(&mut self.rescroll) {
            self.saved_scroll = None;
        }
        None
    }

    pub fn tick(&mut self, ui: &'a Ui, o: &Options) -> Result<Duration> {
        let mounted = self.surface.is_some();
        if let Some(done) = self.closing.take()
            && mounted
        {
            if !done.finished() {
                let left = done.left();
                self.closing = Some(done);
                return Ok(left);
            }
            if let Some(s) = &self.surface {
                s.host.park();
            }
            self.fog = None;
            // Its grace starts once it is gone: a slow close must not use it up.
            if let Some(at) = &mut self.retire_at {
                *at = Instant::now() + Duration::from_secs(2);
                self.parked = Some(Instant::now());
            }
        }
        let keep = glass_sys::memory::keep(&format!("memory={}", o.get("memory")));
        if let Some(wait) = self.retire(Instant::now(), keep, || {
            glass_sys::sample().map_or(0, |s| glass_sys::memory::budget_resident(s.resident))
        }) {
            return Ok(wait);
        }
        if mounted && self.surface.is_none() {
            ui.trim_closed_panel();
            crate::draw::forget();
            let _ = glass_sys::memory::release_idle_heap();
            glass_sys::memory::MENU_RETIRED.store(true, std::sync::atomic::Ordering::Release);
        }
        if self.showing {
            // A card under the finger keeps its place: no re-layout until it is let go.
            if self.swipe.is_some() {
                return Ok(Duration::from_secs(60));
            }
            if let Some((done, keys)) = self.leaning.take() {
                if !done.finished() {
                    let left = done.left();
                    self.leaning = Some((done, keys));
                    return Ok(left);
                }
                let motion = o.fresh("nc_stack");
                let slow = Motion {
                    speed: motion.speed * 0.5,
                    ..motion
                };
                if let Some(s) = &mut self.surface {
                    for key in keys {
                        // (A card dismissed meanwhile has no layer.)
                        if s.host.layer(key).is_ok() {
                            s.host.tilt(key, 0., 0., slow)?
                        }
                    }
                }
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
            if !std::mem::take(&mut self.turned) && !self.deep.is_empty() {
                // Anything else waits until the cards have landed.
                if let Some(done) = self.landing.as_ref().filter(|d| !d.finished()) {
                    return Ok(done.left());
                }
                // Then back to the order they are read in, without those in a closed deck.
                self.landing = None;
                self.deep.clear();
                self.dirty = true;
            }
            if self.dirty {
                self.render(ui, o)?;
                return Ok(Duration::from_millis(500));
            }
        }
        Ok(Duration::from_secs(60))
    }
}
/// Fog for this opening. (Tests never read the owner's weather or power.)
fn weather_fogs(o: &Options) -> bool {
    !cfg!(test)
        && foggy(
            o.get("glass_fog"),
            widget_data::fog_now(),
            glass_sys::tint::solid(),
            glass_sys::status::power().is_ok_and(|p| p.saver),
            desktop::game_holds_screen(),
        )
}
/// An empty list: a picture, a title and one quiet line, centred.
fn empty(ui: &Ui, parts: &mut Parts, glyph: char, title: (usize, &str), line: &str) -> Result<()> {
    let icon = ui.symbol(glyph, 24., ink(WHITE))?;
    let (w, h) = icon.size();
    let fill = if light() {
        0x18152336
    } else {
        thin(0x25ffffff)
    };
    let disc = rect(56, 56, fill, 28.)?.keyed(39).with_children(vec![(
        56u32.saturating_sub(w) / 2,
        56u32.saturating_sub(h) / 2,
        icon.keyed(40),
    )])?;
    parts.push(((INNER - 56) / 2, 24, disc));
    for (y, node) in [
        (92, text(ui, title.1, 16., INNER, WHITE)?.keyed(title.0)),
        (118, text(ui, line, 13., INNER, MUTED)?.keyed(41)),
    ] {
        parts.push((INNER.saturating_sub(node.size().0) / 2, y, node));
    }
    Ok(())
}
/// Under the finger: set at once (0 ms), never eased.
pub(super) const UNDER_FINGER: Motion = Motion {
    preset: glass_ui::Preset::Press,
    fade: false,
    live: true,
    instant: true,
    speed: 1.,
};
/// A card pulled sideways: its offset (DIP) and the finger's speed (DIP/ms).
pub(super) struct Pull {
    pub x: f32,
    at: Instant,
    v: f32,
}
impl Pull {
    pub fn new() -> Self {
        Self {
            x: 0.,
            at: Instant::now(),
            v: 0.,
        }
    }
    /// The finger moved `raw` DIP from where it pressed. A pull to the left resists (rubber
    /// band): the card leaves only to the right.
    pub fn to(&mut self, raw: f32) -> f32 {
        let to = if raw < 0. { -swipe_band(-raw) } else { raw };
        let ms = self.at.elapsed().as_secs_f32() * 1000.;
        if ms > 0.5 {
            self.v = 0.6 * (to - self.x) / ms + 0.4 * self.v;
        }
        (self.x, self.at) = (to, Instant::now());
        to
    }
    /// Let go: how long it takes to fly off, or None to spring back.
    pub fn fling(&self) -> Option<f32> {
        // A pause before letting go means no flick.
        let v = if self.at.elapsed() > Duration::from_millis(80) {
            0.
        } else {
            self.v
        };
        swiped(self.x, v).then(|| fling_ms(v))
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
/// How far a card behind the front one leans back in its deck (radians), and how many of them
/// do: more are never seen at once.
const LEAN: f32 = 0.45;
const LEANING: usize = 8;
/// An open group's name and its two chips: gone before the front card has risen to them.
const HEADING_OUT: Appear = Appear {
    ms: 90.,
    curve: Curve::Out,
    ..Appear::EXIT
};
/// Chips and headings that make room: a full 120 ms, but below reading level early.
const CHIPS_OUT: Appear = Appear {
    curve: Curve::Out,
    ..Appear::EXIT
};
/// The `at`-th card of a group (1: right behind the front one) comes out of its deck, or goes
/// back: smaller the further back, no deeper than the two edges a closed deck shows. Layout moves
/// it, on the same spring as every other row.
fn fanned(at: usize, curve: Curve) -> Appear {
    Appear {
        ms: 260.,
        delay: 0.,
        offset: [0., 0.],
        scale: 1. - 0.05 * at.min(2) as f32,
        curve,
    }
}
/// Where that card, `h` tall, lies in the deck: small and leaning, its lower edge shows as far
/// below the front card (which ends at `bottom`) as the edge a closed deck draws for it.
fn tucked_in(at: usize, h: u32, bottom: u32) -> u32 {
    let tall = fanned(at, Curve::Out).scale * LEAN.cos();
    let low = (bottom + 6 * at.min(2) as u32) as f32;
    (low - h as f32 / 2. * (1. + tall)).round().max(0.) as u32
}
/// The list goes on to the panel's lower edge while that is on its way: the page has its new
/// height at once, and would leave the panel empty below it. `inset`: what the soft edges'
/// strips draw instead (`Fade::inset`); such a page is as tall as the panel gets.
fn fill_panel(host: &Host, inset: f32) -> Result<Untie> {
    let (p, v) = (host.layer(1)?, host.layer(VIEW)?);
    let c = v.Compositor()?;
    let clip = c.CreateRectangleClip()?;
    clip.SetRight(v.Size()?.X)?;
    clip.SetTop(inset)?;
    let to = if inset > 0. {
        "Min(p.Size.Y - v.Offset.Y, v.Size.Y - l)"
    } else {
        "p.Size.Y - v.Offset.Y"
    };
    let edge = c.CreateExpressionAnimationWithExpression(&to.into())?;
    edge.SetReferenceParameter(&"p".into(), p)?;
    edge.SetReferenceParameter(&"v".into(), v)?;
    edge.SetScalarParameter(&"l".into(), inset)?;
    clip.StartAnimation(&"Bottom".into(), &edge)?;
    let (layer, was) = (v.clone(), v.Clip().ok());
    v.SetClip(&clip)?;
    Ok(Box::new(move || Ok(layer.SetClip(was.as_ref())?)))
}
/// The glass of a card is clear, so the card `key` behind it is drawn only below the lower edge
/// that `front` shows. The compositor follows both cards: nothing runs per frame here.
fn hide_under(host: &Host, front: usize, key: usize) -> Result<Untie> {
    let (a, v) = (host.layer(front)?, host.layer(key)?);
    let c = v.Compositor()?;
    let clip = c.CreateRectangleClip()?;
    // (Room for its press and rim. Far away, a leaning clip would turn up behind the eye.)
    let size = v.Size()?;
    clip.SetLeft(-20.)?;
    clip.SetRight(size.X + 20.)?;
    clip.SetBottom(size.Y + 20.)?;
    // How tall a card looks about its middle: its scale, less by its lean (`Host::tilt`).
    let tall = |name: &str, id: usize| -> Result<String> {
        let mut angle = 0.;
        let known = (host.layer(id)?.Properties()?).TryGetScalar(&"RX".into(), &mut angle)?;
        Ok(if known.0 == 0 {
            format!("({name}.Scale.Y * Cos(p{name}.RX))")
        } else {
            format!("{name}.Scale.Y")
        })
    };
    let (front_tall, own_tall) = (tall("a", front)?, tall("v", key)?);
    let edge = c.CreateExpressionAnimationWithExpression(
        &format!(
            "(a.Offset.Y + a.Size.Y / 2 * (1 + {front_tall}) - v.Offset.Y - v.Size.Y / 2) \
             / {own_tall} + v.Size.Y / 2"
        )
        .into(),
    )?;
    for (name, layer) in [("a", a), ("v", v)] {
        edge.SetReferenceParameter(&name.into(), layer)?;
        edge.SetReferenceParameter(&format!("p{name}").into(), &layer.Properties()?)?;
    }
    clip.StartAnimation(&"Top".into(), &edge)?;
    let (layer, was) = (v.clone(), v.Clip().ok());
    v.SetClip(&clip)?;
    Ok(Box::new(move || Ok(layer.SetClip(was.as_ref())?)))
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
/// A row under "Later": it opens its message, too.
fn is_row(key: usize, action: &Action) -> bool {
    matches!(action, Action::Open(n) if key == key_of(n) + 5)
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
        ("closed", LESS + 100),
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
    assert!(c.retire(now, None, || panic!("too early")).is_some());
    let count = c.cards.len();
    let due = now + Duration::from_secs(3);
    let retry = c
        .retire(due, None, || glass_sys::memory::WS_LIMIT)
        .expect("retry while parked");
    assert!(c.surface.is_some());
    assert!(
        c.retire(due + retry / 2, None, || panic!("too early"))
            .is_some()
    );
    c.retire(due + retry, None, || glass_sys::memory::WS_LIMIT + 1);
    assert!(c.surface.is_none() && c.actions.is_empty() && c.order.is_empty());
    assert_eq!(c.cards.len(), count);
    c.render(&ui, &o)?;
    assert!(c.surface.is_some() && !c.order.is_empty());
    // "Memory: small": under the budget it still goes, at 30 s and not before; one wake
    // lands on that time.
    c.showing = true;
    c.hide();
    let keep = glass_sys::memory::keep("memory=small");
    let parked = c.parked.ok_or("parked")?;
    let under = || glass_sys::memory::WS_LIMIT;
    let at = |s| parked + Duration::from_secs(s);
    assert_eq!(c.retire(at(20), keep, under), Some(Duration::from_secs(10)));
    assert!(c.surface.is_some());
    assert_eq!(c.retire(at(30), keep, || panic!("old enough")), None);
    assert!(c.surface.is_none() && c.fade.is_none());
    assert_eq!(c.cards.len(), count);
    Ok(())
}
#[test]
fn reminder_chips_offer_the_day_and_fit() -> Result<()> {
    let ui = Ui::new_proof()?;
    let midnight = feed::today();
    let hour = 3600 * feed::SECOND;
    for (at, evening) in [
        (9 * hour, Some("This evening")),
        (17 * hour - feed::SECOND, Some("This evening")),
        (17 * hour, Some("Tonight")),
        (20 * hour, None),
        (24 * hour - feed::SECOND, None),
    ] {
        for h24 in [true, false] {
            let all = later_choices(midnight + at, midnight, h24);
            let words: Vec<_> = all.iter().map(|c| c.0.as_str()).collect();
            let found = words
                .iter()
                .find(|w| w.contains("evening") || w.starts_with("Tonight"));
            assert_eq!(found.is_some(), evening.is_some(), "{at}");
            assert!(evening.is_none_or(|e| found.is_some_and(|w| w.starts_with(e))));
            assert_eq!(all.len(), 4 + usize::from(evening.is_some()));
            // With "Remove" they still have a key each.
            assert!(all.len() < CHIPS);
            for (label, w, pick) in &all {
                assert!(*w <= INNER);
                let natural = ui.label(label, 12., 600, 1000, false, WHITE)?.size().0;
                assert!(natural <= w - 10, "{label}");
                assert!(*pick == Pick::AfterGame || matches!(pick, Pick::At(t) if *t > midnight));
            }
        }
    }
    Ok(())
}
#[test]
fn after_my_game_waits_for_the_game_to_be_gone() {
    let now = Instant::now();
    let after = |s| now + Duration::from_secs(s);
    let game = Some((7, 1));
    let mut g = AfterGame::default();
    // No game yet: it waits.
    assert!(!g.step(true, None, |_| panic!("nothing watched"), now));
    assert!(!g.step(true, game, |_| panic!("in front"), after(1)));
    // Alt+Tab away: the window is still there.
    assert!(!g.step(true, None, |_| true, after(60)));
    assert_eq!(g.wait(after(60)), None);
    assert!(!g.step(true, None, |_| false, after(61)));
    assert_eq!(g.wait(after(61)), Some(GAME_OVER));
    // It comes back within 20 s: forgotten.
    assert!(!g.step(true, Some((8, 1)), |_| false, after(70)));
    assert_eq!(g.wait(after(70)), None);
    assert!(!g.step(true, None, |_| false, after(80)));
    assert!(!g.step(true, None, |_| false, after(99)));
    assert!(g.step(true, None, |_| false, after(100)));
    assert!(!g.step(true, None, |_| false, after(200)), "once");
    // Full-screen video is no game.
    use glass_sys::desktop::FullscreenKind as Kind;
    for kind in [Kind::None, Kind::Video] {
        assert!(!is_game(false, true, || kind));
    }
    assert!(is_game(false, true, || Kind::Game));
    assert!(!is_game(false, false, || panic!("not asked")));
    assert!(is_game(true, false, || panic!("not asked")));
}
#[test]
fn a_reminder_outlives_its_message_and_asks_for_room() -> Result<()> {
    let ui = Ui::new_proof()?;
    let mut o = Options::default();
    let mut c = Center::default();
    let now = feed::now();
    c.sync(feed::fixtures(2, now), false);
    let note = c.cards[1].clone();
    let source = feed::Source::start(true, || {});
    assert!(c.remind(&mut o, &note, Some(AFTER_GAME), now, false));
    // Its message is dismissed: the Later row and the banner still have it.
    c.remove(vec![note.id], &source, &o)?;
    c.sync(vec![c.cards[0].clone()], false);
    let row = key_of(&note) + 5;
    assert!(c.frame(&ui, &o, 540)?.actions.contains_key(&row));
    assert_eq!(o.next_due(now), Duration::from_secs(60));
    assert!(o.take_due(&c.cards, &c.kept, now, true, true).is_empty());
    o.after_game(now, false);
    let due = o.take_due(&c.cards, &c.kept, now, true, true);
    assert_eq!(due.len(), 1);
    assert!(due[0].id == note.id);
    // Not shown yet: still due. After a restart there is no card, only the plain line, and
    // nothing before Windows' list has come.
    assert!(o.take_due(&[], &[], now, false, true).is_empty());
    let lost = o.take_due(&[], &[], now, true, true);
    assert!(lost.len() == 1 && lost[0].app.is_empty() && lost[0].title == "Reminder");
    o.shown(note.id, now, false);
    assert!(o.take_due(&c.cards, &c.kept, now, true, true).is_empty());
    // Full: a shown row makes room; with all sixteen waiting the panel says so.
    for i in 0..15 {
        assert!(o.remind(Id(1000 + i, now), Some(now + feed::SECOND), now, false));
    }
    assert!(o.remind(Id(2000, now), Some(now + feed::SECOND), now, false));
    assert!(o.later().iter().all(|r| r.0 != note.id));
    let note = c.cards[0].clone();
    assert!(!c.remind(&mut o, &note, Some(now + feed::SECOND), now, false));
    assert!(c.full && c.kept.is_empty());
    // "…" offers "Remind me…", which opens the times.
    c.choosing = Some(note.id);
    assert!(matches!(
        c.frame(&ui, &o, 540)?.actions.get(&ASK),
        Some(Action::Reminding(id)) if *id == note.id
    ));
    Ok(())
}
#[test]
fn a_ready_row_goes_with_its_message_or_can_be_removed() -> Result<()> {
    let ui = Ui::new_proof()?;
    let source = feed::Source::start(true, || {});
    let now = feed::now();
    let start = |o: &mut Options| {
        let mut c = Center::default();
        c.sync(feed::fixtures(2, now), false);
        let note = c.cards[1].clone();
        assert!(c.remind(o, &note, Some(now), now, false));
        (c, note)
    };
    // It was shown, then its message is dismissed: the row goes too.
    let mut o = Options::default();
    let (mut c, note) = start(&mut o);
    let row = key_of(&note) + 5;
    o.shown(note.id, now, false);
    assert!(c.frame(&ui, &o, 540)?.actions.contains_key(&row));
    c.remove(vec![note.id], &source, &o)?;
    assert!(!c.frame(&ui, &o, 540)?.actions.contains_key(&row));
    // Dismissed while it waits, the row stays, and once it was shown a right click has "Remove".
    let mut o = Options::default();
    let (mut c, note) = start(&mut o);
    c.remove(vec![note.id], &source, &o)?;
    o.shown(note.id, now, false);
    let f = c.frame(&ui, &o, 540)?;
    assert!(f.actions.contains_key(&row));
    (c.actions, c.order) = (f.actions, f.order);
    c.event(Event::Context(row), &source, &mut o, false)?;
    let f = c.frame(&ui, &o, 540)?;
    let removes = |f: &Frame| -> Vec<usize> {
        let of = |a: &Action| matches!(a, Action::Remind(id, None) if *id == note.id);
        let all = f.actions.iter().filter(|(_, a)| of(a));
        all.map(|(k, _)| *k).collect()
    };
    let [remove] = removes(&f)[..] else {
        return Err("one Remove".into());
    };
    assert!(is_time(remove));
    let below = |f: &Frame, on_row: bool, top: usize| -> Result<bool> {
        let y = |key| f.tree.rect_of(key).map(|r| r[1]);
        let first = time_keys(note.id, on_row).start;
        Ok(y(first).ok_or("chips")? > y(top).ok_or("above")?)
    };
    assert!(below(&f, true, row)?);
    c.actions = f.actions;
    c.event(Event::Activate(remove), &source, &mut o, false)?;
    assert!(o.later().is_empty() && c.reminding.is_none() && !c.on_row);
    assert!(!c.frame(&ui, &o, 540)?.actions.contains_key(&row));
    // With its card there too, the chips open once: under what was clicked.
    let mut o = Options::default();
    let (mut c, note) = start(&mut o);
    let card = key_of(&note);
    let f = c.frame(&ui, &o, 540)?;
    let first = key_of(&c.cards[0]);
    (c.actions, c.order) = (f.actions, f.order);
    for (hit, under_card) in [(row, false), (card, true), (row, false)] {
        c.event(Event::Context(hit), &source, &mut o, false)?;
        let f = c.frame(&ui, &o, 540)?;
        assert_eq!(removes(&f).len(), 1);
        assert!(below(&f, !under_card, row)?);
        assert_eq!(below(&f, !under_card, first)?, under_card);
        assert_eq!(below(&f, !under_card, card)?, under_card);
    }
    Ok(())
}
#[test]
fn a_later_row_says_the_time_as_windows_does() {
    let hours = |n: i64| feed::today() + n * 3600 * feed::SECOND;
    let now = hours(12);
    let says = |due, h24| row_time(due, feed::today(), now, h24);
    assert!(says(hours(21), false).ends_with("PM"));
    let long = says(hours(21), true);
    assert!(!long.is_empty() && !long.contains('M'), "{long}");
    assert_eq!(says(-hours(21), false), "Ready");
    assert_eq!(says(AFTER_GAME, false), "After your game");
    let source = include_str!("widgets/cards.rs");
    let due = concat!("local_clock(e.start, ", "glass_sys::preview::clock_24h())");
    assert!(source.contains(due), "the Reminders widget too");
}
#[test]
fn the_time_chips_come_from_left_to_right() -> Result<()> {
    let in_order = |holds: &[f32]| {
        let delays = in_turn(holds);
        assert!(delays.iter().all(|d| *d >= 0.), "{delays:?}");
        let starts: Vec<f32> = holds.iter().zip(&delays).map(|(h, d)| h + d).collect();
        let step = |w: &[f32]| (w[1] - w[0] - 30.).abs() < 0.01;
        assert!(starts.windows(2).all(step), "{starts:?}");
    };
    in_order(&[90., 90., 90., 90., 0., 0.]);
    in_order(&[0.; 6]);
    in_order(&[0., 90., 0.]);
    // From the "…" choices: some chips land on words that leave and wait for them.
    let ui = Ui::new_proof()?;
    let mut o = Options::default();
    let mut c = Center::timing_fixture(200);
    c.sync(feed::fixtures(2, feed::now()), false);
    c.show(&ui, &o)?;
    c.choosing = Some(c.cards[0].id);
    c.render(&ui, &o)?;
    // (What is not there yet holds nothing back.)
    let host = &c.surface.as_ref().ok_or("surface")?.host;
    let mut seen = glass_ui::diagnostics::Observer::proof(host)?;
    let id = c.cards[0].id;
    let place = c.frame(&ui, &o, Center::height())?.tree;
    let place = place.rect_of(key_of(&c.cards[0]) + 12).ok_or("30 min")?;
    // How much brighter the first chip's middle is than the plate just under it.
    let shows = |w: usize, px: &[u8]| -> f32 {
        let [x, y, across, _] = place.map(|v| v as usize * 2);
        let row = |y: usize| {
            let part = (px.chunks_exact(w * 4).nth(y).unwrap_or_default().iter())
                .skip((x + 28) * 4)
                .take((across - 56) * 4);
            part.map(|v| f32::from(*v)).sum::<f32>()
        };
        let plate = (y + 66..y + 70).map(row).sum::<f32>() / 4.;
        (4..52).map(|i| (row(y + i) - plate).max(0.)).sum()
    };
    let mut rest = 0.;
    live(&mut c, &ui, &o, &mut seen, 900, |_, w, px| {
        rest = shows(w, px)
    })?;
    let source = feed::Source::start(true, || {});
    c.event(Event::Activate(ASK), &source, &mut o, false)?;
    assert!(c.sent.is_empty(), "the hand-over waits, no more");
    c.render(&ui, &o)?;
    let host = &c.surface.as_ref().ok_or("surface")?.host;
    let chips = time_keys(id, false).filter(|k| c.actions.contains_key(k));
    let holds: Vec<f32> = chips.map(|k| host.held(k)).collect();
    assert!(holds.iter().any(|h| *h != holds[0]), "{holds:?}");
    in_order(&holds);
    // "30 min" is as good as gone when "In 10 min" comes to the same place.
    let mut frames = vec![];
    live(&mut c, &ui, &o, &mut seen, 400, |at, w, px| {
        frames.push((at, shows(w, px) / rest))
    })?;
    let low = frames.iter().map(|f| f.1).fold(1., f32::min);
    // (2 % for some 30 ms; a busy PC may miss the lowest frame. It was 29 % without its own exit.)
    assert!(rest > 0. && low < 0.2, "{low}: {frames:?}");
    let last = frames[frames.len() - 1].1;
    assert!(last > 0.5, "the new one is there: {frames:?}");
    assert!(1. - CHIPS_OUT.curve.at(0.75) < 0.05);
    Ok(())
}
#[test]
fn fog_and_the_soft_edge_lie_on_the_list() -> Result<()> {
    for (switch, on) in [("", true), ("1", true), ("0", false), ("off", false)] {
        assert_eq!(foggy(switch, true, false, false, false), on, "{switch}");
    }
    // No weather, solid glass, Energy Saver, a game: none.
    for (weather, solid, saver, game) in [
        (false, false, false, false),
        (true, true, false, false),
        (true, false, true, false),
        (true, false, false, true),
    ] {
        assert!(!foggy("1", weather, solid, saver, game));
    }
    let ui = Ui::new_proof()?;
    let o = Options::default();
    let mut c = Center::timing_fixture(200);
    c.show(&ui, &o)?;
    assert!(c.fog.is_none(), "tests read no weather");
    // 36 cards scroll: the edge is there, at 200 %.
    let inset = c.fade.as_ref().map(glass_ui::fade::Fade::inset);
    assert_eq!(inset, Some(SOFT * 2.));
    let children = |c: &Center| -> Result<i32> {
        Ok(c.surface
            .as_ref()
            .ok_or("surface")?
            .host
            .layer(1)?
            .Children()?
            .Count()?)
    };
    let was = children(&c)?;
    c.foggy = true;
    c.air();
    assert!(c.fog.is_some());
    assert_eq!(children(&c)?, was + 1);
    c.wipe();
    // A plain redraw keeps the same fog.
    c.dirty = true;
    c.render(&ui, &o)?;
    assert_eq!(children(&c)?, was + 1);
    c.unmount();
    assert!(c.fog.is_none() && c.fade.is_none() && c.surface.is_none());
    Ok(())
}
/// Pictures of the list's soft edge and of the reminder chips (`GLASS_PICTURES=<dir>`).
#[test]
fn soft_edge_and_chip_pictures() -> Result<()> {
    let Ok(dir) = std::env::var("GLASS_PICTURES") else {
        return Ok(());
    };
    let ui = Ui::new_proof()?;
    let mut o = Options::default();
    let mut c = Center::timing_fixture(200);
    let keep = |c: &Center, name: &str| -> Result<()> {
        let host = &c.surface.as_ref().ok_or("surface")?.host;
        crate::preview::proof_shot(host, &Path::new(&dir).join(name), 900)
    };
    c.show(&ui, &o)?;
    keep(&c, "list-top.png")?;
    let source = feed::Source::start(true, || {});
    let scroll = c.surface.as_mut().and_then(|s| s.input.scroller());
    scroll.ok_or("scroll")?.drag_to(150.)?;
    keep(&c, "list-scrolled.png")?;
    let scroll = c.surface.as_mut().and_then(|s| s.input.scroller());
    scroll.ok_or("scroll")?.drag_to(0.)?;
    let first = c.order[0];
    c.event(Event::Context(first), &source, &mut o, false)?;
    c.render(&ui, &o)?;
    keep(&c, "list-remind.png")?;
    c.foggy = true;
    c.air();
    keep(&c, "list-fog.png")?;
    Ok(())
}

#[test]
fn the_center_slides_out_before_it_parks() -> Result<()> {
    // It only shifts: the glass holds its picture to the screen under a shift, not a scale.
    assert_eq!(OUT.scale, 1.);
    let ui = Ui::new_proof()?;
    let mut c = Center::timing_fixture(200);
    let o = Options::default();
    c.show(&ui, &o)?;
    let host = &c.surface.as_ref().ok_or("surface")?.host;
    let mut seen = glass_ui::diagnostics::Observer::proof(host)?;
    // The words of the header: its title and its chips.
    let header = |w, px: &[u8]| light_in(px, w, [16, 10, 340, 40]);
    let mut before = 0;
    live(&mut c, &ui, &o, &mut seen, 900, |_, w, px| {
        before = header(w, px)
    })?;
    assert!(before > 200, "{before}");
    assert!(!fades(&c, VIEW)?);
    c.motion = Some(Motion {
        preset: Preset::Default,
        fade: false,
        live: true,
        instant: false,
        speed: 1.,
    });
    c.hide();
    assert!(fades(&c, VIEW)?, "the words go before the glass");
    assert!(!c.showing && c.leaving(), "still seen while it leaves");
    assert!(c.tick(&ui, &o)? <= Duration::from_secs(2));
    assert!(c.leaving() && c.surface.is_some(), "not dropped halfway");
    // Opened again meanwhile: the same window turns round.
    c.show(&ui, &o)?;
    assert!(c.showing && !c.leaving());
    let mut back = 0;
    live(&mut c, &ui, &o, &mut seen, 600, |_, w, px| {
        back = header(w, px)
    })?;
    assert!(back.abs_diff(before) < 20, "{before}, then {back}");
    c.hide();
    let end = Instant::now() + Duration::from_secs(3);
    while c.leaving() && Instant::now() < end {
        std::thread::sleep(Duration::from_millis(20));
        c.tick(&ui, &o)?;
    }
    assert!(!c.leaving() && c.surface.is_some(), "parked, and kept");
    assert!(!fades(&c, VIEW)?, "its words wait whole");
    // With animations off it goes at once.
    c.show(&ui, &o)?;
    c.motion = c.motion.map(|m| Motion { instant: true, ..m });
    c.hide();
    assert!(!c.leaving());
    Ok(())
}

#[test]
fn paging_and_decks() -> Result<()> {
    let ui = Ui::new_proof()?;
    let mut c = Center::default();
    // noon, so no card crosses midnight
    let items = feed::fixtures(65, feed::today() + 12 * 3600 * feed::SECOND);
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
    // Long messages are cut to a few lines (74), so a full page fits again.
    assert!(long.order.len() == 30 && long.actions.contains_key(&21));
    // Shown in full they do not: the page shortens before the surface limit.
    c.opened.extend(c.cards.iter().map(|n| n.id));
    let open = c.frame(&ui, &o, 540)?;
    assert!(open.order.len() < 30 && open.actions.contains_key(&21));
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
        .filter(|k| !f.order.iter().any(|c| revealed(*c).contains(k)))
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

#[cfg(test)]
fn node(n: &Node, key: usize) -> Option<&Node> {
    if n.key() == Some(key) {
        return Some(n);
    }
    n.children().iter().find_map(|c| node(c, key))
}
#[test]
fn a_long_message_unfolds_and_folds_again() -> Result<()> {
    let ui = Ui::new_proof()?;
    let mut o = Options::default();
    let mut c = Center::default();
    let mut notes = feed::fixtures(2, feed::now());
    std::sync::Arc::make_mut(&mut notes[0]).body = "Row\n".repeat(24);
    std::sync::Arc::make_mut(&mut notes[1]).body = "One line".into();
    let (long, short) = (key_of(&notes[0]), key_of(&notes[1]));
    c.sync(notes, false);
    let source = feed::Source::start(true, || {});
    let height = |c: &Center, key| -> Result<u32> {
        let f = c.frame(&ui, &Options::default(), 540)?;
        Ok(node(&f.tree, key).ok_or("card")?.size().1)
    };
    let folded = height(&c, long)?;
    assert!(folded < 200, "{folded}");
    let f = c.frame(&ui, &o, 540)?;
    assert!(f.actions.contains_key(&(MORE + long)) && !f.actions.contains_key(&(MORE + short)));
    c.actions = f.actions;
    c.event(Event::Activate(MORE + long), &source, &mut o, false)?;
    assert!(c.dirty && height(&c, long)? > folded + 200);
    // "less" stands where "more" did.
    c.actions = c.frame(&ui, &o, 540)?.actions;
    c.event(Event::Activate(MORE + long), &source, &mut o, false)?;
    assert_eq!(height(&c, long)?, folded);
    Ok(())
}
#[test]
fn the_pause_button_waits_for_the_pointer() -> Result<()> {
    let ui = Ui::new_proof()?;
    let mut o = Options::default();
    let mut c = Center::default();
    let now = feed::now();
    c.sync(feed::fixtures(2, now), false);
    let first = c.cards[0].clone();
    let key = key_of(&first);
    assert!(node(&c.frame(&ui, &o, 540)?.tree, DOTS + key).is_none());
    c.hover = Some(key);
    let f = c.frame(&ui, &o, 540)?;
    assert!(node(&f.tree, DOTS + key).is_some());
    c.actions = f.actions;
    c.order = f.order;
    let source = feed::Source::start(true, || {});
    // Out of sight it does nothing; pointed at, it opens the choices.
    c.hover = None;
    c.event(Event::Activate(DOTS + key), &source, &mut o, false)?;
    assert!(c.choosing.is_none());
    c.hover = Some(key);
    c.event(Event::Activate(DOTS + key), &source, &mut o, false)?;
    assert!(c.choosing == Some(first.id));
    // An app already paused: the choices take the place of "Resume" (same keys).
    assert!(o.pause(&first.app, Some(30), now, false));
    let f = c.frame(&ui, &o, 540)?;
    let pauses = |set: bool| {
        f.actions
            .values()
            .filter(|a| matches!(a, Action::Pause(_, m) if m.is_some() == set))
            .count()
    };
    assert_eq!((pauses(true), pauses(false)), (3, 0));
    Ok(())
}
#[test]
fn a_card_with_no_app_renders_and_hovers() -> Result<()> {
    let ui = Ui::new_proof()?;
    let mut o = Options::default();
    let mut c = Center::timing_fixture(200);
    let mut notes = feed::fixtures(2, feed::now());
    std::sync::Arc::make_mut(&mut notes[0]).app.clear();
    let key = key_of(&notes[0]);
    c.sync(notes, false);
    c.render(&ui, &o)?;
    let source = feed::Source::start(true, || {});
    c.event(Event::Hover(Some(key)), &source, &mut o, false)?;
    let keys = &c.surface.as_ref().ok_or("surface")?.keys;
    assert!(keys.contains(&(key + 1)) && !keys.contains(&(DOTS + key)));
    c.event(Event::Hover(None), &source, &mut o, false)?;
    Ok(())
}
#[test]
fn settings_and_permission_close_the_center() -> Result<()> {
    let source = feed::Source::start(true, || {});
    let mut o = Options::default();
    let mut c = Center {
        actions: BTreeMap::from([(4, Action::Settings), (8, Action::Permission)]),
        ..Default::default()
    };
    for key in [4, 8] {
        c.showing = true;
        c.event(Event::Activate(key), &source, &mut o, false)?;
        assert!(!c.showing, "{key}");
    }
    Ok(())
}
#[test]
fn an_empty_center_is_only_as_tall_as_its_content() -> Result<()> {
    let ui = Ui::new_proof()?;
    let c = Center::default();
    let f = c.frame(&ui, &Options::default(), 540)?;
    assert!(f.tree.size().1 < 300, "{}", f.tree.size().1);
    assert!(!f.actions.contains_key(&3), "nothing to clear");
    assert!(node(&f.tree, 39).is_some(), "a picture");
    let denied = Center {
        denied: true,
        ..Default::default()
    };
    let f = denied.frame(&ui, &Options::default(), 540)?;
    assert!(node(&f.tree, 39).is_some() && f.actions.contains_key(&8));
    Ok(())
}
#[test]
fn a_scheduled_card_is_listed_under_later() -> Result<()> {
    let ui = Ui::new_proof()?;
    let mut o = Options::default();
    let mut c = Center::default();
    let now = feed::now();
    c.sync(feed::fixtures(2, now), false);
    let id = c.cards[1].id;
    let row = key_of(&c.cards[1]) + 5;
    assert!(!c.frame(&ui, &o, 540)?.actions.contains_key(&row));
    o.remind(id, Some(now + 1800 * feed::SECOND), now, false);
    let f = c.frame(&ui, &o, 540)?;
    assert!(matches!(f.actions.get(&row), Some(Action::Open(n)) if n.id == id));
    Ok(())
}
/// A list with one group of four cards, on a window off the screen.
#[cfg(test)]
fn group_of_four<'a>() -> (Center<'a>, Vec<usize>) {
    let mut c = Center {
        timing_fixture: Some(200),
        ..Default::default()
    };
    // Noon, so no card crosses midnight.
    let mut notes = feed::fixtures(4, feed::today() + 12 * 3600 * feed::SECOND);
    for note in &mut notes {
        let note = std::sync::Arc::make_mut(note);
        (note.app, note.name) = ("Orchard".into(), "Orchard".into());
    }
    let keys = notes.iter().map(key_of).collect();
    c.sync(notes, false);
    (c, keys)
}
#[test]
fn a_card_in_a_deck_shows_its_lower_edge_under_the_front_one() {
    for (at, scale) in [(1, 0.95), (2, 0.9), (9, 0.9)] {
        assert_eq!(fanned(at, Curve::Out).scale, scale);
        for h in [74, 82, 240] {
            let shown = tucked_in(at, h, 400) as f32 + h as f32 / 2. * (1. + scale * LEAN.cos());
            // As low as the edge a closed deck draws there, however tall the card is.
            let edge = 400. + 6. * at.min(2) as f32;
            assert!((shown - edge).abs() <= 0.5, "{at}: {shown} for {edge}");
        }
    }
}
#[test]
fn the_front_card_is_drawn_last_only_while_the_group_moves() -> Result<()> {
    let ui = Ui::new_proof()?;
    let (mut c, keys) = group_of_four();
    c.expanded.insert("Orchard".into());
    let o = Options::default();
    let drawn = |c: &Center, read: &[usize]| -> Result<Vec<usize>> {
        let f = c.frame(&ui, &o, 660)?;
        assert_eq!(f.order, read, "read from the top either way");
        let rows = node(&f.tree, ROWS).ok_or("rows")?;
        let cards = rows.children().iter().filter_map(Node::key);
        Ok(cards.filter(|k| keys.contains(k)).collect())
    };
    assert_eq!(drawn(&c, &keys)?, keys);
    c.deep.insert("Orchard".into());
    let mut back = keys.clone();
    back.reverse();
    assert_eq!(drawn(&c, &keys)?, back);
    assert_eq!(c.frame(&ui, &o, 660)?.places.concat(), keys);
    // On its way back into the deck too, where only the front one is a target.
    c.expanded.clear();
    assert_eq!(drawn(&c, &keys[..1])?, back);
    assert!(!c.frame(&ui, &o, 660)?.actions.contains_key(&keys[1]));
    c.deep.clear();
    assert_eq!(drawn(&c, &keys[..1])?, keys[..1]);
    Ok(())
}
/// Run the list for `ms` as the shell does; its last picture.
#[cfg(test)]
fn run_for<'a>(
    c: &mut Center<'a>,
    ui: &'a Ui,
    seen: &mut glass_ui::diagnostics::Observer,
    (name, ms): (&str, u64),
) -> Result<Vec<u8>> {
    let dir = std::env::var_os("GLASS_PICTURES").map(std::path::PathBuf::from);
    let (start, mut last) = (Instant::now(), vec![]);
    while start.elapsed() < Duration::from_millis(ms) {
        Input::pump(&mut [])?;
        c.tick(ui, &Options::default())?;
        let host = &c.surface.as_ref().ok_or("surface")?.host;
        Input::wait(host, Duration::from_millis(4))?;
        let at = start.elapsed().as_millis();
        let file = dir.as_ref().map(|d| d.join(format!("{name}-{at:04}.png")));
        seen.inspect_fixture(file.as_deref(), |_, _, px| last = px.to_vec())?;
    }
    Ok(last)
}
/// Opened, closed, and opened again while it still closes: every card is back in full, and
/// nothing is left leaning. `GLASS_PICTURES=<dir>` keeps the frames.
#[test]
fn a_group_fans_out_and_gathers_again() -> Result<()> {
    let ui = Ui::new_proof()?;
    let (mut c, keys) = group_of_four();
    let mut o = Options::default();
    let source = feed::Source::start(true, || {});
    c.show(&ui, &o)?;
    // Open once first: the pictures are as tall as the window is when they begin.
    c.expanded.insert("Orchard".into());
    c.render(&ui, &o)?;
    let host = &c.surface.as_ref().ok_or("surface")?.host;
    let mut seen = glass_ui::diagnostics::Observer::proof(host)?;
    c.expanded.clear();
    c.dirty = true;
    let shut = run_for(&mut c, &ui, &mut seen, ("a-shut", 2000))?;
    c.event(Event::Activate(keys[0] + 3), &source, &mut o, false)?;
    assert!(c.deep.contains("Orchard"));
    let open = run_for(&mut c, &ui, &mut seen, ("b-open", 1800))?;
    assert!(c.deep.is_empty() && c.leaning.is_none() && c.cuts.is_empty() && !c.dirty);
    let apart = |a: &[u8], b: &[u8]| {
        a.iter()
            .zip(b)
            .filter(|(a, b)| a.abs_diff(**b) > 12)
            .count()
    };
    assert!(apart(&shut, &open) > 20_000, "it opened");
    c.event(Event::Activate(LESS + keys[0]), &source, &mut o, false)?;
    run_for(&mut c, &ui, &mut seen, ("c-shut", 90))?;
    assert!(c.going == keys[1..] && !c.expanded.contains("Orchard"));
    // Opened again half way.
    c.event(Event::Activate(keys[0] + 3), &source, &mut o, false)?;
    assert!(c.opening.is_none() && c.expanded.contains("Orchard"));
    let again = run_for(&mut c, &ui, &mut seen, ("d-again", 1800))?;
    assert_eq!(open.len(), again.len());
    assert!(apart(&open, &again) < 400, "{}", apart(&open, &again));
    // And shut for good.
    c.event(Event::Activate(LESS + keys[0]), &source, &mut o, false)?;
    let end = run_for(&mut c, &ui, &mut seen, ("e-shut", 2200))?;
    assert!(apart(&shut, &end) < 400, "{}", apart(&shut, &end));
    assert!(c.deep.is_empty() && c.going.is_empty() && !c.dirty);
    Ok(())
}
/// Scrolled a little, a group opens and closes with the soft edges on all the way.
/// `GLASS_PICTURES=<dir>` keeps the frames.
#[test]
fn the_soft_edge_stays_while_a_group_moves() -> Result<()> {
    let ui = Ui::new_proof()?;
    let mut o = Options::default();
    o.values.insert("anim_battery_simple".into(), "0".into());
    let mut c = Center::timing_fixture(200);
    // Noon, so no card crosses midnight.
    let mut notes = feed::fixtures(40, feed::today() + 12 * 3600 * feed::SECOND);
    for (i, note) in notes.iter_mut().enumerate() {
        let name = if i < 4 {
            "Orchard".into()
        } else {
            format!("App {i}")
        };
        let n = std::sync::Arc::make_mut(note);
        (n.app, n.name) = (name.clone(), name);
    }
    let key = key_of(&notes[0]);
    c.sync(notes, false);
    let source = feed::Source::start(true, || {});
    c.show(&ui, &o)?;
    let scroll = c.surface.as_mut().and_then(|s| s.input.scroller());
    scroll.ok_or("scroll")?.drag_to(80.)?;
    // The strips are there, and the rows end where they begin.
    let soft = |c: &Center, moving: bool| -> Result<()> {
        assert_eq!(!c.deep.is_empty(), moving);
        let inset = c.fade.as_ref().map(glass_ui::fade::Fade::inset);
        assert_eq!(inset, Some(SOFT * 2.));
        Ok(())
    };
    soft(&c, false)?;
    let host = &c.surface.as_ref().ok_or("surface")?.host;
    let mut seen = glass_ui::diagnostics::Observer::proof(host)?;
    let dir = std::env::var_os("GLASS_PICTURES").map(std::path::PathBuf::from);
    run_for(&mut c, &ui, &mut seen, ("soft-rest", 900))?;
    for (name, key) in [("soft-open", key + 3), ("soft-shut", LESS + key)] {
        c.event(Event::Activate(key), &source, &mut o, false)?;
        c.tick(&ui, &o)?;
        soft(&c, true)?;
        let (start, mut lines) = (Instant::now(), vec![]);
        while !c.deep.is_empty() && start.elapsed() < Duration::from_secs(5) {
            Input::pump(&mut [])?;
            c.tick(&ui, &o)?;
            let host = &c.surface.as_ref().ok_or("surface")?.host;
            Input::wait(host, Duration::from_millis(4))?;
            let file = format!("{name}-{:04}.png", start.elapsed().as_millis());
            let file = dir.as_ref().map(|d| d.join(file));
            seen.inspect_fixture(file.as_deref(), |w, _, px| {
                // How much a line of the panel differs along its middle.
                let spread = |y: usize| {
                    let row = &px[y * w as usize * 4..][60 * 4..700 * 4];
                    let green = || row.as_chunks::<4>().0.iter().map(|p| p[1]);
                    green().max().zip(green().min()).map_or(0, |(a, b)| a - b)
                };
                let top = 2 * TOP as usize;
                lines.push((spread(top), spread(top + 2 * SOFT as usize)));
            })?;
        }
        soft(&c, false)?;
        // Words and cards under the edge melt there in every frame, and none is cut.
        assert!(lines.iter().any(|l| l.1 > 60), "{name}: {lines:?}");
        assert!(lines.iter().all(|l| l.0 < 20), "{name}: {lines:?}");
    }
    Ok(())
}
/// Runs the list for `ms` as the shell does, with its own switches; `look` gets each new picture
/// (its time, its width in px and its BGRA pixels).
#[cfg(test)]
fn live<'a>(
    c: &mut Center<'a>,
    ui: &'a Ui,
    o: &Options,
    seen: &mut glass_ui::diagnostics::Observer,
    ms: u64,
    mut look: impl FnMut(u128, usize, &[u8]),
) -> Result<()> {
    let start = Instant::now();
    while start.elapsed() < Duration::from_millis(ms) {
        Input::pump(&mut [])?;
        c.tick(ui, o)?;
        let host = &c.surface.as_ref().ok_or("surface")?.host;
        Input::wait(host, Duration::from_millis(2))?;
        let at = start.elapsed().as_millis();
        seen.inspect_fixture(None, |w, _, px| look(at, w as usize, px))?;
    }
    Ok(())
}
/// How many light pixels stand in this part of a picture (DIP: left, top, width, height).
#[cfg(test)]
fn light_in(px: &[u8], w: usize, place: [u32; 4]) -> usize {
    let [x, y, across, down] = place.map(|v| v as usize * 2);
    (px.chunks_exact(w * 4).skip(y).take(down))
        .flat_map(|row| row.as_chunks::<4>().0.iter().skip(x).take(across))
        .filter(|p| p[..3].iter().all(|v| *v > 150))
        .count()
}
#[cfg(test)]
fn fades(c: &Center, key: usize) -> Result<bool> {
    let host = &c.surface.as_ref().ok_or("surface")?.host;
    let layer = host.layer(key)?;
    Ok(layer.TryGetAnimationController(&"Opacity".into()).is_ok())
}
/// Of the red, green, blue, magenta and yellow icon: how strong it is, and its first column and
/// row (px).
#[cfg(test)]
type Icons = [(u8, usize, usize); 5];
#[cfg(test)]
fn icons(w: usize, px: &[u8]) -> Icons {
    let mut out = [(0, usize::MAX, usize::MAX); 5];
    // (Every fourth pixel: reading them all takes longer than a frame.)
    for (y, row) in px.chunks_exact(w * 4).enumerate().step_by(4) {
        for (x, &[b, g, r, _]) in row.as_chunks::<4>().0.iter().enumerate().step_by(4) {
            // Grey: the plate and the words.
            if r.abs_diff(g) < 8 && g.abs_diff(b) < 8 {
                continue;
            }
            let over = |hi: u8, lo: u8| hi.saturating_sub(lo);
            let strong = [
                over(r, g.max(b)),
                over(g, r.max(b)),
                over(b, r.max(g)),
                over(r.min(b), g),
                over(r.min(g), b),
            ];
            for (icon, a) in out.iter_mut().zip(strong) {
                icon.0 = icon.0.max(a);
                if a > 40 {
                    (icon.1, icon.2) = (icon.1.min(x), icon.2.min(y));
                }
            }
        }
    }
    out
}
/// A dismissed card goes once: it never turns back or shows again, and in a deck the next one
/// does not come through it.
#[test]
fn a_dismissed_card_goes_once() -> Result<()> {
    let ui = Ui::new_proof()?;
    let source = feed::Source::start(true, || {});
    let all = ["Orchard", "Meadow", "Harbour", "Quarry", "Lantern"];
    let deck = ["Orchard"; 2];
    for (what, names) in [
        ("x", &all[..2]),
        ("swipe", &all[..2]),
        ("deck", &deck[..]),
        ("clear", &all[..]),
    ] {
        let mut o = Options::default();
        let (mut c, keys) = painted_as(names);
        c.show(&ui, &o)?;
        let host = &c.surface.as_ref().ok_or("surface")?.host;
        let mut seen = glass_ui::diagnostics::Observer::proof(host)?;
        c.event(Event::Hover(Some(keys[0])), &source, &mut o, false)?;
        let mut rest = [(0, 0, 0); 5];
        live(&mut c, &ui, &o, &mut seen, 1000, |_, w, px| {
            rest = icons(w, px)
        })?;
        assert!(rest[0].0 > 150, "{what}: {rest:?}");
        match what {
            "clear" => c.event(Event::Activate(3), &source, &mut o, false)?,
            "swipe" => {
                for dx in [20, 120, 300] {
                    c.event(Event::Drag(keys[0], dx, 0), &source, &mut o, false)?;
                }
                c.event(Event::Release(keys[0]), &source, &mut o, false)?;
            }
            _ => c.event(Event::Activate(keys[0] + 1), &source, &mut o, false)?,
        }
        let mut frames: Vec<(u128, Icons)> = vec![];
        live(&mut c, &ui, &o, &mut seen, 900, |at, w, px| {
            frames.push((at, icons(w, px)))
        })?;
        assert!(frames.len() > 10, "{what}: {} frames", frames.len());
        let leaving = if what == "clear" { 5 } else { 1 };
        for i in 0..leaving {
            let went: Vec<_> = frames.iter().map(|f| (f.0, f.1[i].0, f.1[i].1)).collect();
            let (mut low, mut far) = (255_u8, 0);
            for &(_, a, x) in &went {
                assert!(a <= low.saturating_add(12), "{what} {i} again: {went:?}");
                low = low.min(a);
                if x < usize::MAX {
                    assert!(x + 4 >= far, "{what} {i} turned back: {went:?}");
                    far = far.max(x);
                }
            }
            assert!(low < 12, "{what} {i} stayed: {went:?}");
        }
        if what != "clear" {
            // The next one ends in its place.
            let end = frames[frames.len() - 1].1[1];
            let there = end.0 > 150 && end.2.abs_diff(rest[0].2) <= 4;
            assert!(there, "{what}: {end:?} for {rest:?}");
        }
        if what == "deck" {
            let both = frames.iter().find(|f| f.1[0].0 > 12 && f.1[1].0 > 12);
            assert!(both.is_none(), "one through the other: {both:?}");
        }
    }
    Ok(())
}
/// An open list of two cards, the first `kept` of them with a reminder.
#[cfg(test)]
fn with_reminders<'a>(
    ui: &'a Ui,
    o: &mut Options,
    kept: usize,
) -> Result<(Center<'a>, Vec<Card>, glass_ui::diagnostics::Observer)> {
    let (mut c, _) = painted_as(&["Orchard", "Meadow"]);
    let (notes, now) = (c.cards.clone(), feed::now());
    for note in &notes[..kept] {
        assert!(c.remind(o, note, Some(now), now, false));
    }
    c.show(ui, o)?;
    let host = &c.surface.as_ref().ok_or("surface")?.host;
    let mut seen = glass_ui::diagnostics::Observer::proof(host)?;
    live(&mut c, ui, o, &mut seen, 700, |_, _, _| {})?;
    Ok((c, notes, seen))
}
/// The key of the chip that does this.
#[cfg(test)]
fn key_with(c: &Center, wanted: impl Fn(&Action) -> bool) -> Result<usize> {
    let found = c.actions.iter().find(|(_, a)| wanted(a));
    Ok(*found.ok_or("no such chip")?.0)
}
#[test]
fn a_later_row_leaves_before_the_list_closes_up() -> Result<()> {
    let ui = Ui::new_proof()?;
    let source = feed::Source::start(true, || {});
    // One row (it takes "Later" along) or two; the loop on time, or 200 ms late.
    for (rows, late) in [(1, false), (2, false), (1, true)] {
        let mut o = Options::default();
        let (mut c, notes, mut seen) = with_reminders(&ui, &mut o, rows)?;
        let id = notes[0].id;
        let row = key_of(&notes[0]) + 5;
        c.event(Event::Context(row), &source, &mut o, false)?;
        live(&mut c, &ui, &o, &mut seen, 900, |_, _, _| {})?;
        // The middle of the row, where its words stand and no title comes past.
        let tree = c.frame(&ui, &o, Center::height())?.tree;
        let [x, y, w, h] = tree.rect_of(row).ok_or("row")?;
        let words = [x + 90, y, w - 180, h];
        let remove = key_with(&c, |a| matches!(a, Action::Remind(n, None) if *n == id))?;
        assert!(!fades(&c, 38)? && !fades(&c, row)?);
        c.event(Event::Activate(remove), &source, &mut o, false)?;
        assert!(fades(&c, row)? && fades(&c, remove)?, "answered at once");
        assert_eq!(fades(&c, 38)?, rows == 1, "it stays for the other row");
        if late {
            std::thread::sleep(Duration::from_millis(200));
        } else {
            assert!(c.tick(&ui, &o)? <= Duration::from_millis(72));
            assert!(c.actions.contains_key(&remove), "the gap closes later");
        }
        let mut lit = vec![];
        live(&mut c, &ui, &o, &mut seen, 700, |at, w, px| {
            lit.push((at, light_in(px, w, words)))
        })?;
        if rows == 1 {
            // They fade once; what comes up from below is not there yet in the first 160 ms.
            let early: Vec<_> = lit.iter().filter(|l| l.0 < 160).collect();
            let falls = early.windows(2).all(|l| l[1].1 <= l[0].1 + 4);
            assert!(early.len() > 4 && falls, "late {late}: {lit:?}");
            assert_eq!(early[early.len() - 1].1, 0, "late {late}: {lit:?}");
        }
        let host = &c.surface.as_ref().ok_or("surface")?.host;
        assert!(host.layer(row).is_err() && host.layer(remove).is_err());
        assert_eq!(host.layer(38).is_ok(), rows == 2);
        assert!(c.sent.is_empty() && !c.dirty && o.later().len() == rows - 1);
    }
    Ok(())
}
#[test]
fn time_chips_never_slide_to_another_place() -> Result<()> {
    let ui = Ui::new_proof()?;
    let source = feed::Source::start(true, || {});
    let mut o = Options::default();
    let (mut c, notes, mut seen) = with_reminders(&ui, &mut o, 1)?;
    let (card, row) = (key_of(&notes[0]), key_of(&notes[0]) + 5);
    // The same message, under its card and under its row: no key in common.
    let chips = |c: &Center| -> Result<HashSet<usize>> {
        let of = |a: &Action| matches!(a, Action::Remind(..) | Action::RemindClose);
        let all = c.frame(&ui, &o, 660)?.actions;
        Ok(all.iter().filter(|e| of(e.1)).map(|e| *e.0).collect())
    };
    c.reminding = Some(notes[0].id);
    let under_card = chips(&c)?;
    c.on_row = true;
    let under_row = chips(&c)?;
    (c.reminding, c.on_row) = (None, false);
    assert!(under_card.len() > 4 && under_card.len() == under_row.len());
    assert!(under_card.is_disjoint(&under_row), "{under_card:?}");
    // Those under the card fade where they are, the others come under the row.
    for again in [false, true] {
        c.event(Event::Context(card), &source, &mut o, false)?;
        assert!(c.sent.is_empty(), "nothing to wait for (again: {again})");
        live(&mut c, &ui, &o, &mut seen, 900, |_, _, _| {})?;
    }
    c.event(Event::Context(row), &source, &mut o, false)?;
    let sent: HashSet<_> = c.sent.iter().copied().collect();
    assert_eq!(sent, under_card);
    live(&mut c, &ui, &o, &mut seen, 700, |_, _, _| {})?;
    let host = &c.surface.as_ref().ok_or("surface")?.host;
    assert!(under_card.iter().all(|k| host.layer(*k).is_err()));
    assert!(under_row.iter().all(|k| host.layer(*k).is_ok()));
    // Closed with "Cancel" and opened again while they still fade: they are back in full.
    let other = key_of(&notes[1]);
    c.event(Event::Context(other), &source, &mut o, false)?;
    let mut lit = vec![];
    for again in [false, true] {
        if again {
            let cancel = key_with(&c, |a| matches!(a, Action::RemindClose))?;
            c.event(Event::Activate(cancel), &source, &mut o, false)?;
            assert!(c.sent.contains(&cancel) && c.reminding.is_none());
            live(&mut c, &ui, &o, &mut seen, 30, |_, _, _| {})?;
            assert!(!c.sent.is_empty(), "still fading");
            c.event(Event::Context(other), &source, &mut o, false)?;
        }
        live(&mut c, &ui, &o, &mut seen, 900, |_, _, _| {})?;
        let first = time_keys(notes[1].id, false).start;
        let tree = c.frame(&ui, &o, Center::height())?.tree;
        let place = tree.rect_of(first).ok_or("chip")?;
        // (As tall as the list is now.)
        let host = &c.surface.as_ref().ok_or("surface")?.host;
        let mut now = glass_ui::diagnostics::Observer::proof(host)?;
        let mut light = 0;
        live(&mut c, &ui, &o, &mut now, 200, |_, w, px| {
            light = light_in(px, w, place)
        })?;
        lit.push(light);
    }
    assert!(lit[0] > 50 && lit[0].abs_diff(lit[1]) < 8, "{lit:?}");
    Ok(())
}
/// Two groups, the first of three cards, each card's icon a colour of its own.
#[cfg(test)]
fn painted<'a>() -> (Center<'a>, Vec<usize>) {
    painted_as(&["Orchard", "Orchard", "Orchard", "Meadow", "Meadow"])
}
/// A card of each of these apps, up to five: a red, green, blue, magenta and yellow icon.
#[cfg(test)]
fn painted_as<'a>(names: &[&str]) -> (Center<'a>, Vec<usize>) {
    let mut c = Center {
        timing_fixture: Some(200),
        ..Default::default()
    };
    let noon = feed::today() + 12 * 3600 * feed::SECOND;
    let mut notes = feed::fixtures(names.len() as u32, noon);
    let colours = [
        [0, 0, 255],
        [0, 255, 0],
        [255, 0, 0],
        [255, 0, 255],
        [0, 255, 255],
    ];
    for (i, note) in notes.iter_mut().enumerate() {
        let n = std::sync::Arc::make_mut(note);
        (n.app, n.name) = (names[i].into(), names[i].into());
        let [b, g, r] = colours[i];
        n.icon = Some(glass_sys::pilot_data::Image {
            width: 2,
            height: 2,
            pixels: [b, g, r, 255].repeat(4).into(),
        });
    }
    let keys = notes.iter().map(key_of).collect();
    c.sync(notes, false);
    (c, keys)
}
/// One frame: when, the rows (px) the red, green, blue and magenta icon were seen on, and how
/// many light pixels stood in the group's heading above its front card.
#[cfg(test)]
type Seen = (u128, [Option<(usize, usize)>; 4], usize);
#[cfg(test)]
fn watch<'a>(
    c: &mut Center<'a>,
    ui: &'a Ui,
    seen: &mut glass_ui::diagnostics::Observer,
    (name, ms): (&str, u64),
) -> Result<Vec<Seen>> {
    let dir = std::env::var_os("GLASS_PICTURES").map(std::path::PathBuf::from);
    let (start, mut out, mut kept) = (Instant::now(), vec![], vec![]);
    while start.elapsed() < Duration::from_millis(ms) {
        Input::pump(&mut [])?;
        c.tick(ui, &Options::default())?;
        let host = &c.surface.as_ref().ok_or("surface")?.host;
        Input::wait(host, Duration::from_millis(2))?;
        let at = start.elapsed().as_millis();
        seen.inspect_fixture(None, |w, h, px| {
            // (Written afterwards: that takes longer than a frame.)
            if dir.is_some() && at < 500 {
                kept.push((at, w, h, px.to_vec()));
            }
            let mut rows = [None::<(usize, usize)>; 4];
            let mut light = vec![];
            for (y, row) in px.chunks_exact(w as usize * 4).enumerate() {
                // The icons' column, then everything.
                let icons = row.as_chunks::<4>().0.iter().take(96).skip(64).step_by(4);
                for [b, g, r, _] in icons.copied() {
                    let on = |hi: &[u8], lo: &[u8]| {
                        let (hi, lo) = (hi.iter().min(), lo.iter().max());
                        hi.zip(lo)
                            .is_some_and(|(hi, lo)| *hi > lo.saturating_add(60))
                    };
                    let hit = [
                        on(&[r], &[g, b]),
                        on(&[g], &[r, b]),
                        on(&[b], &[r, g]),
                        on(&[r, b], &[g]),
                    ];
                    if let Some(i) = hit.iter().position(|h| *h) {
                        let from = rows[i].map_or(y, |v| v.0);
                        rows[i] = Some((from, y));
                    }
                }
                let bright = |p: &&[u8; 4]| p[..3].iter().all(|v| *v > 150);
                if y < 340 {
                    light.push(row.as_chunks::<4>().0.iter().filter(bright).count());
                }
            }
            // Under "Today", above the front card (its icon starts 12 DIP down in it).
            let from = 2 * (TOP as usize + 28);
            let card = rows[0].map_or(from, |r| r.0.saturating_sub(24));
            let above = light.get(from..card.max(from)).unwrap_or_default();
            out.push((at, rows, above.iter().sum()));
        })?;
    }
    for (at, w, h, px) in kept {
        let file = dir
            .as_ref()
            .ok_or("dir")?
            .join(format!("{name}-{at:04}.png"));
        glass_ui::diagnostics::png(&file, w, h, px)?;
    }
    Ok(out)
}
/// A group opens and closes in one movement, and no card is seen through the one in front of it.
/// `GLASS_PICTURES=<dir>` keeps the frames.
#[test]
fn a_moving_card_is_never_seen_through_the_one_in_front() -> Result<()> {
    let ui = Ui::new_proof()?;
    let (mut c, keys) = painted();
    let mut o = Options::default();
    let source = feed::Source::start(true, || {});
    c.show(&ui, &o)?;
    c.expanded.insert("Orchard".into());
    c.render(&ui, &o)?;
    let host = &c.surface.as_ref().ok_or("surface")?.host;
    let mut seen = glass_ui::diagnostics::Observer::proof(host)?;
    c.expanded.clear();
    c.dirty = true;
    let mut rest = watch(&mut c, &ui, &mut seen, ("p-rest", 1800))?;
    let height = c.frame(&ui, &o, 660)?.tree.rect_of(keys[0]).ok_or("card")?[3] as usize;
    for (name, key) in [("p-open", keys[0] + 3), ("p-shut", LESS + keys[0])] {
        c.event(Event::Activate(key), &source, &mut o, false)?;
        let frames = watch(&mut c, &ui, &mut seen, (name, 1500))?;
        assert!(frames.len() > 10, "{name}: {} frames", frames.len());
        let top = |f: &Seen, i: usize| f.1[i].map(|r| r.0 as f32);
        for f in &frames {
            let front = f.1[0].ok_or("front card")?;
            // Its lower edge; the next card's icon and words lie below it, the third's below
            // that one's words.
            let edge = front.0 + 2 * height - 24;
            if let Some(next) = f.1[1] {
                assert!(next.0 + 2 >= edge, "{name}: seen through at {f:?}");
                assert!(f.1[2].is_none_or(|r| r.0 > next.1 + 40), "{name}: {f:?}");
            }
        }
        // From the first moved frame everything is on its way at once, and it lands.
        let (first, last) = (&rest[rest.len() - 1], &frames[frames.len() - 1]);
        let share = |f: &Seen, i| -> Option<f32> {
            let (a, b) = (top(first, i)?, top(last, i)?);
            Some((top(f, i)? - a) / (b - a))
        };
        for f in &frames {
            let (Some(card), Some(below)) = (share(f, 0), share(f, 3)) else {
                return Err("a group left the picture".into());
            };
            assert!((card - below).abs() < 0.12, "{name}: {card} {below} {f:?}");
        }
        let half = frames.iter().find(|f| share(f, 3) > Some(0.5));
        assert!(half.is_some_and(|f| f.0 < 300), "{name}: {half:?}");
        if name == "p-shut" {
            // The name and its chips are gone before the card is up there, and the "+2" never
            // stands over its edge.
            let named = first.2;
            assert!(named > 100, "{named}");
            let near = |f: &&Seen| share(f, 0) > Some(0.45);
            let left: Vec<_> = frames.iter().filter(near).map(|f| f.2).collect();
            assert!(left.iter().all(|n| *n == 0), "{named}: {left:?}");
        }
        rest = frames;
    }
    Ok(())
}
#[test]
fn a_second_group_opens_while_the_first_closes() -> Result<()> {
    let ui = Ui::new_proof()?;
    let (mut c, keys) = painted();
    let mut o = Options::default();
    let source = feed::Source::start(true, || {});
    c.show(&ui, &o)?;
    c.expanded.insert("Orchard".into());
    c.render(&ui, &o)?;
    c.event(Event::Activate(LESS + keys[0]), &source, &mut o, false)?;
    c.tick(&ui, &o)?;
    assert_eq!(c.going, keys[1..3], "Orchard is on its way");
    c.event(Event::Activate(keys[3] + 3), &source, &mut o, false)?;
    c.tick(&ui, &o)?;
    assert_eq!(c.going, keys[1..3], "and goes on");
    assert!(c.expanded.contains("Meadow") && c.order.contains(&keys[4]));
    // Each card behind another, the two lines of the closing deck, and the page.
    assert_eq!(c.cuts.len(), 6);
    Ok(())
}
#[test]
fn a_close_half_way_leaves_nothing_behind_and_the_switch_turns_it_off() -> Result<()> {
    let ui = Ui::new_proof()?;
    let (mut c, keys) = group_of_four();
    let mut o = Options::default();
    // (Also with the charger out, where cards do not lean.)
    o.values.insert("anim_battery_simple".into(), "0".into());
    let source = feed::Source::start(true, || {});
    c.show(&ui, &o)?;
    c.event(Event::Activate(keys[0] + 3), &source, &mut o, false)?;
    c.busy = None;
    c.tick(&ui, &o)?;
    assert!(c.leaning.is_some(), "they come leaning back");
    // The whole list closes while the group gathers: it stays gathered.
    c.event(Event::Activate(LESS + keys[0]), &source, &mut o, false)?;
    c.hide();
    assert!(c.landing.is_none() && c.deep.is_empty() && c.leaning.is_none());
    assert!(!c.expanded.contains("Orchard") && c.dirty);
    // Switched off: the rows come and go as they did before.
    o.values.insert("anim_nc_stack".into(), "0".into());
    c.showing = true;
    for (open, key) in [(true, keys[0] + 3), (false, LESS + keys[0])] {
        c.actions = c.frame(&ui, &o, 660)?.actions;
        c.event(Event::Activate(key), &source, &mut o, false)?;
        assert_eq!(c.expanded.contains("Orchard"), open);
        assert!(c.deep.is_empty() && c.landing.is_none());
    }
    Ok(())
}
