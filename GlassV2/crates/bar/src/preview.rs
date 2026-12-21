//! Attended side-by-side preview. No appbar, shell replacement or system actions.
use crate::{
    animations::{Effects, resolve},
    draw::{Panel, panel, render},
    live::{Sources, clock},
    *,
};
use glass_sys::preview::{self, Display};
use glass_ui::{Event, Host, Input, Kind, Node, Preset, Transform, Ui, windows_motion};
use std::time::{Duration, Instant};
#[derive(Default)]
struct ModeFeedback {
    shuffle: Option<u64>,
    repeat: Option<u64>,
    check: Option<u64>,
    shuffle_changed: bool,
    repeat_changed: bool,
}
impl ModeFeedback {
    fn press(&mut self, p: &mut draw::Player, id: usize, now: u64) {
        p.action(id);
        let until = Some(now + 1600);
        if id == 860 {
            self.shuffle = until;
            self.shuffle_changed = false;
        } else {
            self.repeat = until;
            self.repeat_changed = false;
        }
        self.check = Some(now + 35);
    }
    fn sync(&mut self, p: &mut draw::Player, d: &Data, now: u64) -> bool {
        let before = (p.shuffle, p.repeat, p.notice);
        // A rapid cycle can return to the old cached state. Do not mistake
        // that for a confirmation before seeing the intermediate change.
        self.shuffle_changed |= p.shuffle != d.shuffle;
        self.repeat_changed |= p.repeat != d.repeat;
        if self
            .shuffle
            .is_none_or(|t| now >= t || (self.shuffle_changed && p.shuffle == d.shuffle))
        {
            self.shuffle = None;
            p.shuffle = d.shuffle;
            if p.notice.starts_with("Shuffle") {
                p.notice = "";
            }
        }
        if self
            .repeat
            .is_none_or(|t| now >= t || (self.repeat_changed && p.repeat == d.repeat))
        {
            self.repeat = None;
            p.repeat = d.repeat;
            if p.notice.starts_with("Repeat") {
                p.notice = "";
            }
        }
        if self.shuffle.is_none() && self.repeat.is_none() {
            self.check = None;
        }
        before != (p.shuffle, p.repeat, p.notice)
    }
}
#[test]
fn mode_feedback_reconciles_rapid_clicks_and_refusal() {
    use glass_sys::controls::RepeatMode;
    let mut d = Data::fixture(true);
    d.shuffle = false;
    d.repeat = RepeatMode::Off;
    let mut p = draw::Player::default();
    let mut f = ModeFeedback::default();
    f.press(&mut p, 864, 0);
    f.press(&mut p, 864, 10);
    f.press(&mut p, 860, 20);
    d.repeat = RepeatMode::All;
    f.sync(&mut p, &d, 100);
    assert_eq!(p.repeat, RepeatMode::One);
    assert!(p.shuffle);
    d.repeat = RepeatMode::One;
    f.sync(&mut p, &d, 120);
    assert!(f.repeat.is_none());
    assert!(f.sync(&mut p, &d, 1700));
    assert!(!p.shuffle);
    assert!(f.check.is_none());
}
#[test]
fn cached_state_does_not_ack_a_cycle() {
    use glass_sys::controls::RepeatMode;
    let mut d = Data::fixture(true);
    d.shuffle = false;
    d.repeat = RepeatMode::Off;
    let mut p = draw::Player::default();
    let mut f = ModeFeedback::default();
    for id in [860, 860, 864, 864, 864] {
        f.press(&mut p, id, 10);
    }
    f.sync(&mut p, &d, 11);
    assert!(f.check.is_some());
    d.shuffle = true;
    d.repeat = RepeatMode::All;
    f.sync(&mut p, &d, 80);
    assert!(!p.shuffle);
    assert_eq!(p.repeat, RepeatMode::Off);
    d.shuffle = false;
    d.repeat = RepeatMode::Off;
    f.sync(&mut p, &d, 160);
    assert!(f.check.is_none());
}
const SKIP_DELAYS: [u64; 5] = [60, 120, 240, 480, 600];
fn sync_today(cc: &mut control_center::state::State, today: control_center::calendar::Date) {
    if cc.today != today && cc.calendar.selected == cc.today && !cc.back() {
        cc.calendar.selected = today
    }
    cc.today = today;
}
fn call_mute_target(
    shown: Option<(Instant, bool)>,
    active: Option<&glass_sys::live::Call>,
) -> Option<bool> {
    let (since, muted) = shown?;
    active
        .filter(|c| c.since == since && c.muted == muted)
        .map(|_| !muted)
}
fn call_front(layout: &Placement) -> bool {
    layout.music.w > 0
        && layout
            .alternate()
            .is_some_and(|i| i.kind == activities::Kind::Call)
}
fn call_card(h: &mut Interaction, layout: &Placement, now: u64) -> Option<(Panel, Rect)> {
    if !call_front(layout) || h.card.is_some() || h.hover == Some(Route::Privacy) {
        h.call_peek = CallPeek::Closed;
    }
    h.call_peek
        .visible(now)
        .then_some((Panel::Call(h.call_peek == CallPeek::Pinned), layout.music))
}
fn current(h: &Interaction, d: &Data, now: u64) -> Option<Panel> {
    if let Some(r) = h.card {
        return Some(Panel::Menu(r));
    }
    if h.hover == Some(Route::Privacy) {
        return Some(Panel::Tip(Route::Privacy));
    }
    if h.song_card(now) && !d.title.is_empty() {
        return Some(if h.pinned { Panel::Player } else { Panel::Song });
    }
    h.hover
        .filter(|r| r.status() && now >= h.entered + 420)
        .map(Panel::Tip)
}
fn place(display: Display, y: i32, anchor: Rect, height: u32, width: u32) -> ([i32; 2], f32) {
    let px = |d: u32| ((d * display.percent + 50) / 100) as i32;
    let mid = px(anchor.x + anchor.w / 2);
    let x = (mid - px(width / 2)).clamp(0, (display.pixels - px(width)).max(0));
    (
        [x, y + px(height) - px(4)],
        ((mid - x) as f32 / px(width) as f32).clamp(0., 1.),
    )
}
/// FRIDAY's card: centred on her island like the other cards. The 1st pick
/// grows from the island (the plate's top on the island's top); the 2nd
/// drops below the bar.
pub(crate) fn friday_xy(
    display: Display,
    y: i32,
    anchor: Rect,
    height: u32,
    width: u32,
    grow: bool,
) -> ([i32; 2], f32) {
    let (mut xy, pivot) = place(display, y, anchor, height, width);
    if grow {
        let px = |d: u32| ((d * display.percent + 50) / 100) as i32;
        xy[1] = y + px(anchor.y) - px(10);
    }
    (xy, pivot)
}
/// Menus and the answer card borrow focus, so a click elsewhere closes them.
fn focused(kind: Panel) -> bool {
    matches!(
        kind,
        Panel::Menu(_) | Panel::Player | Panel::Friday(_, false) | Panel::Shelf | Panel::Call(true)
    )
}
// The hover host is WS_EX_NOACTIVATE. Promote via current() so Popup::open
// takes the focus loan only on the interactive host, after an explicit click.
fn drawer_focus(h: &mut Interaction, kind: Panel, event: Event) {
    if kind == Panel::Song
        && matches!(event, Event::Activate(_))
        && h.player.listening.page != crate::listening::Page::Player
    {
        h.pinned = true;
    }
}
#[test]
fn spotify_hover_drawer_promotes_only_on_activation() {
    use crate::listening::Page as Drawer;
    let mut h = Interaction {
        over_card: true,
        ..Default::default()
    };
    let mut session = crate::listening::Session::default();
    let mut v = Data::default();
    v.title.push('x');
    let event = Event::Activate(883);
    assert!(session.event(&mut h.player.listening, event, 0.));
    for page in [
        Drawer::Tools,
        Drawer::Queue,
        Drawer::Devices,
        Drawer::History,
        Drawer::Snapshot,
        Drawer::Account,
    ] {
        h.pinned = false;
        h.player.listening.page = page;
        drawer_focus(&mut h, Panel::Song, Event::Drag(880, 0, -50));
        assert!(matches!(current(&h, &v, 1), Some(Panel::Song)));
        drawer_focus(&mut h, Panel::Song, event);
        assert!(matches!(current(&h, &v, 2), Some(Panel::Player)));
        assert!(focused(Panel::Player) && !focused(Panel::Song));
    }
    dismissed(&mut h);
    assert!(!h.song_card(3));
}
use control_center::ui::{Action, Frame, Page};
const CARD: usize = 800;
const CARD_KEYS: [usize; 15] = [
    CARD, 853, 860, 861, 862, 863, 864, 866, 867, 870, 871, 872, 873, 874, 875,
];
struct Popup<'a> {
    call_target: Option<(Instant, bool)>,
    focus: Option<glass_ui::MenuFocus>,
    kind: Panel,
    host: Host<'a>,
    input: Input,
    body: Transform,
    /// The close's springs, from the compositor: the card goes when they land.
    closing: Option<glass_ui::Done>,
    eq: Option<u32>,
    /// Start of the lyric line on show; a new line rolls in.
    lyric: Option<u64>,
    /// Play state the card's icon last showed (cross-fade on change).
    shown_playing: Option<bool>,
    xy: [i32; 2],
    panel: Option<Frame>,
    effects: control_center::motion::Effects,
    keys: Vec<usize>,
    /// Window height (DIP) a Control Center page sits in; 0 for other cards.
    room: u32,
}
/// Control Center pages sit in one window of fixed height (H-B2-2): a page change FLIPs
/// the glass inside it instead of resizing the window (a 33-50 ms hitch on screen). The
/// room below the glass is a target that closes the menu, as a click outside does.
const ROOM: usize = 799;
const OUTSIDE: usize = 798;
fn room(page: Node, height: u32) -> Result<Node> {
    let (w, h) = page.size();
    Ok(Node::leaf(w, h.max(height), glass_ui::Paint::Empty)?
        .keyed(ROOM)
        .transparent()
        .with_children(vec![(0, 0, page)])?)
}
fn menu_trim_due(now: u64, previous: Option<u64>, closed: bool, parked: bool) -> Option<u64> {
    if closed {
        Some(now + 4_000)
    } else {
        previous.or_else(|| parked.then_some(now + 4_000))
    }
}

#[test]
fn dropped_menu_gets_one_pressure_check_even_after_hover() {
    assert_eq!(menu_trim_due(0, None, false, false), None);
    let pending = menu_trim_due(100, None, true, false);
    assert_eq!(pending, Some(4100));
    assert_eq!(menu_trim_due(3000, pending, false, false), pending);
    assert_eq!(menu_trim_due(3500, pending, true, false), Some(7500));
    assert_eq!(menu_trim_due(100, None, false, true), pending);
}

/// Keep one closed Control Center host cloaked for the next menu; drop the rest.
fn park<'a>(parked: &mut Option<Popup<'a>>, p: Option<Popup<'a>>) {
    if let Some(p) = p.filter(|p| p.room > 0 && parked.is_none()) {
        p.host.park();
        *parked = Some(p);
    }
}
impl<'a> Popup<'a> {
    fn new(
        ui: &'a Ui,
        kind: Panel,
        node: Node,
        xy: [i32; 2],
        pivot: f32,
        fixture_percent: u32,
    ) -> Result<Self> {
        let role = if focused(kind) {
            Kind::Popup
        } else {
            Kind::Bar
        };
        let host = ui.host(role, &node, fixture_percent, false)?;
        let body = host.anchored(CARD, [pivot, 0.])?;
        let mut p = Self {
            kind,
            focus: None,
            host,
            input: Input::default(),
            body,
            closing: None,
            eq: None,
            lyric: None,
            shown_playing: None,
            xy,
            panel: None,
            effects: Default::default(),
            keys: CARD_KEYS.to_vec(),
            call_target: None,
            room: 0,
        };
        p.prepare(kind, &node, xy)?;
        Ok(p)
    }
    /// Reuse a parked Control Center host for the next menu (H-B2-4): its window and
    /// compositor tree already exist, so the open starts without a first-frame hitch.
    fn reuse(&mut self, kind: Panel, node: Node, xy: [i32; 2], pivot: f32) -> Result<()> {
        self.host.set_tree(node.clone())?;
        self.body = self.host.anchored(CARD, [pivot, 0.])?;
        self.kind = kind;
        self.focus = None;
        self.input = Input::default();
        self.closing = None;
        self.eq = None;
        self.lyric = None;
        self.shown_playing = None;
        self.panel = None;
        self.effects = Default::default();
        self.keys = CARD_KEYS.to_vec();
        self.call_target = None;
        self.prepare(kind, &node, xy)
    }
    fn prepare(&mut self, kind: Panel, node: &Node, xy: [i32; 2]) -> Result<()> {
        let host = &mut self.host;
        self.xy = xy;
        host.place(xy, 0., 0)?;
        let (w, h) = node.size();
        let mut regions = Vec::new();
        if matches!(kind, Panel::Player | Panel::Song) {
            for (id, x, _) in draw::ACTIONS {
                regions.push((id, [x, 148, 44, 44]))
            }
            regions.push((866, [30, 100, 280, 24]));
            regions.push((853, [108, 70, 202, 24]));
            regions.push((867, [24, h - 54, 84, 32]));
            if h > 270 {
                for (id, x, w, _) in draw::LYRIC_BUTTONS {
                    regions.push((id, [x, 208, w, 44]));
                }
            }
        }
        regions.push((CARD, [10, 10, w - 20, h - 20]));
        host.regions(&regions)?;
        // Menus scale in from 0.92 at their anchor (spec).
        host.seed(CARD, 0.92, 0.)?;
        Ok(())
    }
    fn install(&mut self, f: &Frame) -> Result<()> {
        use control_center::render::{ROWS, TOP, VIEWPORT};
        self.keys = f.install(&self.host)?;
        self.keys.truncate(f.hits.len());
        let (w, h) = f.tree.size();
        if self.room > h {
            // install's targets plus the spare room below the glass.
            let mut regions: Vec<_> = f
                .hits
                .iter()
                .filter(|hit| f.max_scroll == 0 || hit.r.y < TOP)
                .map(|hit| (hit.id, [hit.r.x, hit.r.y, hit.r.w, hit.r.h]))
                .collect();
            regions.push((control_center::ui::SHELL, [10, 10, w - 20, h - 20]));
            regions.push((OUTSIDE, [0, h, w, self.room - h]));
            self.host.regions(&regions)?;
            self.keys.push(OUTSIDE);
        }
        self.input.viewport(
            &self.host,
            TOP,
            (f.max_scroll > 0).then_some((VIEWPORT, ROWS)),
        )?;
        Ok(())
    }
    fn open(&mut self, motion: glass_ui::Motion, hidden: bool) -> Result<()> {
        self.closing = None;
        self.body.press(1., motion)?;
        self.body.opacity(1., motion)?;
        if !hidden {
            if focused(self.kind) {
                if self.focus.is_none() {
                    self.focus = Some(self.host.show_menu()?);
                }
            } else if !self.host.visible() {
                self.host.show_inactive()?
            }
        }
        Ok(())
    }
    /// Scale to 0.96 and fade; `closed` turns true when the compositor reports both landed.
    fn close(&mut self, motion: glass_ui::Motion) -> Result<()> {
        if self.closing.is_none() {
            self.focus = None;
            let body = &mut self.body;
            self.closing = Some(self.host.batched(|_| {
                body.press(0.96, motion)?;
                body.opacity(0., motion)
            })?);
        }
        Ok(())
    }
    fn closing(&self) -> bool {
        self.closing.is_some()
    }
    fn closed(&self) -> bool {
        self.closing.as_ref().is_some_and(glass_ui::Done::finished)
    }
}
struct Window<'a> {
    /// Files dropped on the bar go on the shelf (released before the window).
    drops: Option<glass_sys::desktop::dock::Drops>,
    host: Host<'a>,
    input: Input,
    layout: Placement,
    keys: Vec<usize>,
    fx: Effects,
    display: Display,
    y: i32,
}
impl<'a> Window<'a> {
    fn new(
        ui: &'a Ui,
        display: Display,
        y: i32,
        layout: Placement,
        node: Node,
        hidden: bool,
    ) -> Result<Self> {
        let mut host = ui.host(
            Kind::Bar,
            &node,
            if hidden { display.percent } else { 0 },
            false,
        )?;
        host.place([0, y], 0., 0)?;
        let mut ret = Self {
            drops: None,
            host,
            input: Input::default(),
            layout,
            keys: Vec::new(),
            fx: Effects::default(),
            display,
            y,
        };
        ret.regions()?;
        Ok(ret)
    }
    fn regions(&mut self) -> Result<()> {
        self.keys = self.layout.hit.iter().map(|(r, _)| r.key()).collect();
        // Send / Keep local are buttons inside FRIDAY's island while she asks.
        if let Some((id, item, false)) = draw::friday_at(&self.layout)
            && item.friday == Some(crate::friday::Phase::Ask)
        {
            self.keys.extend([id + 15, id + 18])
        }
        let tray = (0..self.layout.tray.len()).map(|i| crate::TRAY_ID + i);
        self.keys.extend(tray);
        let areas = self
            .layout
            .regions()
            .map(|(r, b)| (r.key(), [b.x, b.y, b.w, b.h]))
            .chain(
                self.layout
                    .tray
                    .iter()
                    .enumerate()
                    .map(|(i, b)| (crate::TRAY_ID + i, [b.x, b.y, b.w, b.h])),
            )
            .collect::<Vec<_>>();
        self.host.regions(&areas)?;
        Ok(())
    }
    fn pump(&mut self, popup: &mut Option<Popup<'a>>) -> Result<Option<(usize, Event)>> {
        let bar = (&mut self.input, &mut self.host, &self.keys[..]);
        Ok(if let Some(p) = popup {
            Input::pump(&mut [bar, (&mut p.input, &mut p.host, &p.keys)])?
        } else {
            Input::pump(&mut [bar])?
        })
    }
    fn event(&self, event: (usize, Event), s: &Settings, h: &mut Interaction, now: u64) -> bool {
        let route = |id| {
            self.layout
                .hit
                .iter()
                .find_map(|(r, _)| (r.key() == id).then_some(*r))
        };
        match event {
            (0, Event::Hover(id)) => {
                let was = h.over_right();
                h.tray_hover = id
                    .and_then(|id| id.checked_sub(crate::TRAY_ID))
                    .filter(|&i| i < self.layout.tray.len());
                let mut r = id.and_then(route);
                let over_call = r == Some(Route::Song) && call_front(&self.layout);
                h.call_peek.hover(over_call, now);
                if over_call {
                    r = None;
                }
                h.fan = r.is_some_and(|r| Route::SIDE.contains(&r)) && self.layout.items.len() > 2;
                h.enter(r, now);
                // "On hover": the icons stay 600 ms after the pointer leaves (V1 trayHide).
                if was && !h.over_right() {
                    h.tray_until = now + 600
                }
            }
            (0, Event::Wheel(id, delta))
                if id == Route::Song.key() || (130..=136).contains(&id) =>
            {
                h.activities.rotate(&self.layout.items, delta);
                h.fan = false;
            }
            (0, Event::Press(id)) => h.pressed = route(id),
            // An inline tray icon dragged away goes behind the chevron (unpinned).
            (0, Event::Drag(id, dx, dy))
                if (crate::TRAY_ID..crate::TRAY_ID + self.layout.tray.len()).contains(&id) =>
            {
                h.tray_drag = Some((id, dx, dy))
            }
            (0, Event::Release(id))
                if (crate::TRAY_ID..crate::TRAY_ID + self.layout.tray.len()).contains(&id) =>
            {
                h.pressed = None;
                if let Some((_, dx, dy)) = h.tray_drag.take().filter(|t| t.0 == id)
                    && crate::tray_dropped(dx, dy)
                {
                    h.tray_unpin = Some(id - crate::TRAY_ID);
                }
            }
            (0, Event::Activate(id) | Event::Context(id))
                if (crate::TRAY_ID..crate::TRAY_ID + self.layout.tray.len()).contains(&id) =>
            {
                h.pressed = None;
                // Clicks go to the app's own icon, as the More icons page does.
                h.tray_out = Some((id - crate::TRAY_ID, matches!(event.1, Event::Context(_))));
            }
            (0, Event::Activate(id) | Event::Context(id)) => {
                h.pressed = None;
                let ask = draw::friday_at(&self.layout).map(|f| f.0);
                if ask.is_some_and(|base| id == base + 15 || id == base + 18) {
                    h.friday_out = h.activities.friday_choice(if ask == Some(id - 15) {
                        crate::friday::Command::Send
                    } else {
                        crate::friday::Command::Local
                    });
                } else if (130..=136).contains(&id)
                    && let Some(item) = self.layout.items.get(id - 129)
                {
                    h.activities.pick(item.kind);
                    h.call_peek = if item.kind == activities::Kind::Call {
                        CallPeek::Pinned
                    } else {
                        CallPeek::Closed
                    };
                    h.fan = false;
                    h.enter(None, now);
                    h.card = None;
                } else if id == Route::Song.key()
                    && let Some(item) = self.layout.alternate()
                {
                    if item.kind == activities::Kind::Timer && h.activities.windows_timer(now) {
                        if panels::live(s)
                            && !s.options.contains_key("live_fixture")
                            && !glass_sys::desktop::game_holds_screen()
                            && !glass_sys::desktop::game_foreground()
                        {
                            glass_sys::widget_data::WidgetLink::Clock.open();
                        }
                    } else if matches!(event.1, Event::Context(_)) {
                        h.activities.context(item.kind, now);
                    } else if item.kind == activities::Kind::Call {
                        h.card = None;
                        h.enter(None, now);
                        h.call_peek.toggle();
                    } else if item.kind == activities::Kind::Download {
                        if panels::live(s)
                            && !s.options.contains_key("live_fixture")
                            && let Some(path) = h.activities.completed_download(&item.label)
                        {
                            // Select the finished file in Explorer. Never invoke its default verb.
                            glass_sys::search::reveal(path);
                        }
                    } else if item.kind == activities::Kind::Undo {
                        let desktop = h.activities.desktop_confirmation();
                        if let Some(action) = h.activities.take_paste(now) {
                            if panels::live(s) && !s.options.contains_key("live_fixture") {
                                action.run();
                            }
                        } else if let Some((paths, since)) = h.activities.undo() {
                            glass_sys::live::restore(paths, since)
                        } else if desktop {
                            glass_sys::widget_data::WidgetLink::Desktop.open();
                        }
                    } else if item.kind == activities::Kind::Friday {
                        h.friday_out = h.activities.friday_tap();
                    } else if item.kind == activities::Kind::Shelf {
                        // V1: the shelf pill opens its card (a second click closes it).
                        h.shelf = !h.shelf;
                        h.card = None;
                    } else {
                        h.activities.tap(item.kind, now);
                    }
                } else if id == Route::Privacy.key() {
                    h.card = None;
                    h.shelf = false;
                    h.call_peek = CallPeek::Closed;
                    h.enter(Some(Route::Privacy), now);
                } else if let Some(r) = route(id) {
                    if r == Route::Notifications
                        || (r == Route::Clock && matches!(event.1, Event::Context(_)))
                    {
                        if preview::in_shell() && panels::live(s) {
                            let _ = preview::ask("center");
                        }
                        h.card = None;
                        h.pinned = false;
                        h.enter(None, now);
                    } else if power_user(r, event.1, preview::in_shell() && panels::live(s)) {
                        h.card = None;
                        h.pinned = false;
                        h.enter(None, now);
                        glass_ui::open_power_user();
                    } else {
                        h.click(s, r)
                    }
                }
            }
            (0, Event::Close) if h.call_peek.visible(now) => h.call_peek = CallPeek::Closed,
            (0, Event::Close) => return true,
            (1, Event::Hover(id)) if h.call_peek.visible(now) => {
                h.call_peek.hover(id.is_some(), now)
            }
            (1, Event::Close | Event::Activate(_)) if h.call_peek.visible(now) => {
                h.call_peek = CallPeek::Closed
            }
            // The shelf card: x takes a row off, Clear all; a row dragged 5 px goes out (V1).
            (1, Event::Press(id)) if h.card.is_none() && h.shelf => {
                h.shelf_press = (draw::SHELF_ROW..draw::SHELF_ROW + draw::SHELF_ROWS).contains(&id)
            }
            (1, Event::Drag(id, dx, dy))
                if h.card.is_none() && h.shelf && h.shelf_press && dx.abs().max(dy.abs()) >= 5 =>
            {
                h.shelf_press = false;
                h.shelf_drag = Some(id - draw::SHELF_ROW);
            }
            (1, Event::Activate(id)) if h.card.is_none() && h.shelf => {
                h.shelf_press = false;
                if id == draw::SHELF_CLEAR {
                    h.shelf = h.activities.unshelve(None, now);
                } else if let Some(i) = id
                    .checked_sub(draw::SHELF_X)
                    .filter(|&i| i < draw::SHELF_ROWS)
                {
                    h.shelf = h.activities.unshelve(Some(i), now);
                }
            }
            (1, Event::Close) if h.card.is_none() && h.shelf => h.shelf = false,
            // FRIDAY's card: a result row opens it, the Ask buttons answer her.
            (1, Event::Activate(id))
                if h.card.is_none()
                    && draw::friday_panel(&self.layout, &h.activities, &s.live.friday)
                        .is_some() =>
            {
                use crate::friday::Command;
                let answers: [fn(u64) -> Command; 3] =
                    [Command::Send, Command::Local, Command::Edit];
                if let Some(i) = id.checked_sub(draw::ROW).filter(|i| *i < 8) {
                    h.friday_out = h.activities.friday_open(i as u8)
                } else if id == draw::BUTTON + 7 {
                    if h.activities
                        .friday_now()
                        .is_some_and(|f| f.phase == crate::friday::Phase::Answer)
                        && panels::live(s)
                        && !glass_sys::desktop::game_holds_screen()
                        && let Some(exe) = glass_sys::friday_link::installed_companion()
                        && std::process::Command::new(exe)
                            .args(["--manage", "chat"])
                            .spawn()
                            .is_ok()
                    {
                        h.activities.collapse_answer();
                    }
                } else if id == draw::BUTTON + 3 {
                    h.activities.toggle_remember();
                } else if let Some(&answer) =
                    id.checked_sub(draw::BUTTON).and_then(|i| answers.get(i))
                {
                    h.friday_out = h.activities.friday_choice(answer)
                }
            }
            // Esc on her answer card closes it like a click outside.
            (1, Event::Close) if h.card.is_none() && friday_card_open(h) => {
                h.friday_out = h.activities.friday_tap()
            }
            (1, Event::Hover(id)) if h.card.is_none() && h.song_card(now) => {
                h.over_card = id.is_some();
                if id.is_none() {
                    h.leave_until = now + 360
                }
            }
            (1, Event::Activate(id @ 860..=864)) if h.song_card(now) => h.player.action(id),
            (1, Event::Context(870..=874)) if h.song_card(now) => {
                h.player.lyric_menu = !h.player.lyric_menu
            }
            (1, Event::Activate(867)) if h.song_card(now) => {
                let p = &mut h.player;
                p.sleep_minutes = match p.sleep_minutes {
                    0 => 15,
                    15 => 30,
                    30 => 60,
                    _ => 0,
                };
                p.sleep_until = (p.sleep_minutes != 0).then_some(now + p.sleep_minutes * 60000);
            }
            (1, Event::Activate(853 | 866)) => {}
            (1, Event::Activate(_)) if h.card.is_none() && h.song_card(now) => h.toggle_hint(now),
            (1, Event::Close | Event::Activate(_)) => {
                h.card = None;
                h.over_card = false;
                h.pinned = false;
            }
            (_, Event::Cancel | Event::Release(_)) => h.pressed = None,
            _ => {}
        }
        false
    }
}
/// Reveal the bright copy of the lyric line (key 876) up to the sung words and glide
/// the clip linearly to the next word's edge by the time it is sung (H-B1-4), so the
/// card re-renders once per word instead of every 100 ms.
fn karaoke(
    ui: &Ui,
    host: &Host,
    d: &Data,
    ms: u64,
    playing: bool,
    new_line: bool,
    m: glass_ui::Motion,
) -> Result<()> {
    if host.layer(876).is_err() {
        return Ok(());
    }
    let measure = |t: &str| {
        ui.label(t, 15., 600, 512, false, 0)
            .map_or(0, |n| n.size().0)
    };
    let Some((text, lit)) = lyrics::fit(d, ms, measure) else {
        return Ok(());
    };
    if lyrics::rtl(&text) {
        return Ok(());
    }
    let full = measure(&text).max(1) as f32;
    let now = (measure(&lit) as f32 / full).clamp(0., 1.);
    if new_line || !playing {
        host.clip_to(876, now, 0., glass_ui::Curve::Linear, m)?;
    }
    let raw = d.lyrics.highlight(ms).map(|(a, b)| a.len() + b.len());
    let wait = d.lyrics.next_change(ms, 2000);
    // Only a line shown whole can glide to its next word (a long line scrolls instead).
    let next = d
        .lyrics
        .highlight(ms + wait)
        .filter(|(a, b)| playing && raw == Some(text.len()) && a.len() + b.len() == text.len())
        .map(|(a, _)| (measure(a) as f32 / full).clamp(now, 1.));
    if let Some(next) = next {
        host.clip_to(876, now, 0., glass_ui::Curve::Linear, m)?;
        host.clip_to(876, next, wait as f32, glass_ui::Curve::Linear, m)?;
    } else if !new_line {
        host.clip_to(876, now, 0., glass_ui::Curve::Linear, m)?;
    }
    Ok(())
}
/// Settings > Keep awake (V1 Toggles.Awake): `off` | `hour` | `plugged` | `always`.
#[derive(Default)]
struct KeepAwake {
    value: String,
    /// Local monotonic deadline reconstructed from a persisted wall clock expiry.
    until: u64,
    retry_after: u64,
    /// What this part last asked of the switch.
    held: bool,
}
const AWAKE_MODES: [&str; 4] = ["off", "hour", "plugged", "always"];
const AWAKE_HOUR: u64 = 3_600_000;
impl KeepAwake {
    fn read(&mut self, text: &str, now: u64, wall: u64) {
        let get = |key: &str| {
            text.lines()
                .filter_map(|l| l.split_once('='))
                .find(|(k, _)| k.trim().eq_ignore_ascii_case(key))
                .map(|(_, v)| v.trim())
        };
        let value = get("keep_awake").unwrap_or("off");
        if let Some(stamp) = get("keep_awake_until") {
            let left = stamp
                .parse::<u64>()
                .unwrap_or_default()
                .saturating_sub(wall);
            self.until = now.saturating_add(left.min(AWAKE_HOUR));
        } else if value != self.value {
            self.until = now.saturating_add(AWAKE_HOUR);
        }
        if self.value != value {
            self.retry_after = 0;
            value.clone_into(&mut self.value);
        }
    }
    /// Hold the PC awake now? And has the setting run out (then it reads Off, as in V1)?
    fn want(&self, now: u64, ac: bool) -> (bool, bool) {
        match self.value.as_str() {
            "always" => (true, false),
            "hour" => {
                let on = now < self.until;
                (on, !on)
            }
            "plugged" => (ac, !ac),
            _ => (false, false),
        }
    }
    /// When the hour ends, to wake for it.
    fn end(&self) -> Option<u64> {
        (self.value == "hour").then_some(self.until)
    }
    /// Settings shows the same value (the shared file).
    fn save(&mut self, value: &str, now: u64) {
        if let Ok(mut shared) = glass_core::shared()
            && shared.set("keep_awake", value).is_ok()
        {
            value.clone_into(&mut self.value);
            self.until = now.saturating_add(AWAKE_HOUR);
        }
    }
}
#[test]
fn restart_at_minute_59_keeps_only_one_minute() {
    let mut k = KeepAwake::default();
    let text = "keep_awake=hour\nkeep_awake_until=3600000";
    k.read(text, 10, 3_540_000);
    assert_eq!(k.end(), Some(60_010));
    k.read(text, 60_010, 3_600_000);
    assert_eq!(k.want(60_010, true), (false, true));
}
#[test]
fn keep_awake_follows_settings_and_runs_out_like_v1() {
    let mut k = KeepAwake::default();
    k.read("dock_size=48", 5, 0);
    assert_eq!((k.want(5, true), k.end()), ((false, false), None));
    k.read("keep_awake=hour", 10, 0);
    assert_eq!(k.want(10 + AWAKE_HOUR - 1, false), (true, false));
    assert_eq!(k.want(10 + AWAKE_HOUR, false), (false, true));
    assert_eq!(k.end(), Some(10 + AWAKE_HOUR));
    // Re-reading the same value keeps the hour's start.
    k.read("keep_awake=hour\nfocus=work", 99, 0);
    assert_eq!(k.end(), Some(10 + AWAKE_HOUR));
    k.read("keep_awake=plugged", 20, 0);
    assert_eq!(
        (k.want(20, true), k.want(20, false)),
        ((true, false), (false, true))
    );
    k.read(" keep_awake = always ", 30, 0);
    assert_eq!(
        (k.want(u64::MAX / 2, false), k.end()),
        ((true, false), None)
    );
}
fn friday_card_open(h: &Interaction) -> bool {
    h.activities.friday_now().is_some_and(|f| f.open)
}
/// A click outside the bar's cards closes them. FRIDAY's open answer card closes too and
/// tells her to stop, even when a menu covered it: otherwise it would come back by itself.
fn dismissed(h: &mut Interaction) {
    h.call_peek = CallPeek::Closed;
    if friday_card_open(h) {
        h.friday_out = h.activities.friday_tap();
    }
    h.shelf = false;
    h.card = None;
    h.pinned = false;
    h.over_card = false;
    h.hover = None;
    h.leave_until = 0;
}
fn changed_screen(a: Display, b: Display) -> bool {
    (a.width, a.percent, a.pixels) != (b.width, b.percent, b.pixels)
}
pub fn quit() -> Result<()> {
    Ok(preview::Watch::quit()?)
}
#[derive(Default)]
struct SleepTimer {
    until: Option<u64>,
    minutes: u64,
    source: Option<String>,
}
impl SleepTimer {
    fn select(&mut self, until: Option<u64>, minutes: u64, live: bool, id: &str) {
        self.until = until;
        self.minutes = minutes;
        self.source = (until.is_some() && live && !id.is_empty()).then(|| id.to_owned());
    }
    fn follows(&self, source: &str) -> bool {
        self.source.as_deref() == Some(source)
    }
    fn update(&mut self, live: bool, source: &str) {
        // Never promote a preview timer to a live action. A new source
        // cannot inherit a timer, even when its title is identical.
        if self.until.is_some()
            && (live != self.source.is_some()
                || live && !source.is_empty() && !self.follows(source))
        {
            *self = Self::default();
        }
    }
}
#[test]
fn sleep_stays_with_the_selected_source() {
    let mut t = SleepTimer::default();
    t.select(Some(900000), 15, true, "one");
    t.update(true, "");
    assert!(!t.follows(""));
    t.update(true, "one");
    assert!(t.follows("one") && t.until == Some(900000));
    t.update(true, "two");
    assert!(t.until.is_none() && !t.follows("two"));
    t.select(Some(900000), 15, false, "one");
    t.update(true, "one");
    assert!(t.until.is_none() && !t.follows("one"));
    t.select(Some(900000), 15, true, "one");
    t.update(false, "one");
    assert!(t.until.is_none());
}
/// Calendar meetings (not reminders) on the deck's clock: `at` is 100 ns UTC ticks.
fn meetings(items: &[glass_sys::agenda::Event], now: u64, at: i64) -> Vec<(u64, String)> {
    items
        .iter()
        .filter(|e| !e.reminder && e.start > 0 && e.end > at)
        .map(|e| {
            let ms = (e.start - at) / 10_000;
            (now.saturating_add_signed(ms), e.title.clone())
        })
        .collect()
}
#[test]
fn meetings_move_onto_the_deck_clock() {
    let e = |start: i64, reminder| glass_sys::agenda::Event {
        id: 1,
        title: "Standup".into(),
        start,
        end: start + 600_000_000,
        join: None,
        reminder,
    };
    let at = 1_000_000_000_000;
    let m = meetings(&[e(at + 9_000_000_000, false), e(at, true)], 5000, at);
    assert_eq!(m, vec![(905_000, "Standup".to_string())]);
    let mut deck = activities::Deck::default();
    deck.meetings(m);
    let o = activities::Options::default();
    let label = |t| {
        deck.ordered(&o, &Data::default(), t)
            .first()
            .map(|i| i.label.clone())
    };
    assert_eq!(label(0), None);
    assert_eq!(label(305_000).as_deref(), Some("Standup · in 10 min"));
    assert_eq!(label(905_000).as_deref(), Some("Standup · Now"));
    assert_eq!(label(909_000), None);
    assert_eq!(deck.next(0), Some(305_000));
}
/// The Glass slider moved since seen (a generation from glass_sys::tint).
/// The bar's own plates draw at the bar's glass level; returns the menus surface to go back to.
fn bar_glass() -> Option<glass_sys::tint::Surface> {
    glass_sys::tint::draw_as(Some(glass_sys::tint::Surface::Bar))
}
fn tinted(seen: u32) -> bool {
    glass_sys::tint::generation() != seen
}
/// V1 EdgeWatch: reveal only at the primary screen's top two physical pixels.
/// Hold for menus and a short crossing outside the bar. No polling during games.
#[derive(Default)]
struct VideoEdge(Option<u64>);
impl VideoEdge {
    fn shown(
        &mut self,
        now: u64,
        pointer: Option<[i32; 2]>,
        width: i32,
        bottom: i32,
        busy: bool,
    ) -> bool {
        if let Some([x, y]) = pointer
            && (0..width).contains(&x)
            && y >= 0
            && (y <= 1 || self.0.is_some() && y <= bottom)
        {
            self.0 = Some(now);
        }
        if self.0.is_some() && busy {
            self.0 = Some(now);
        }
        if self.0.is_some_and(|last| now.saturating_sub(last) > 600) {
            self.0 = None;
        }
        self.0.is_some()
    }
}
#[test]
fn video_edge_at_double_scale() {
    let mut edge = VideoEdge::default();
    let mut show = |t, x, y, busy| edge.shown(t, Some([x, y]), 2880, (32 + 6) * 2, busy);
    assert!(!show(0, 2880, 0, false));
    assert!(!show(1, 1200, 2, false));
    assert!(show(2, 2879, 1, false));
    assert!(show(603, 2200, 76, false));
    assert!(show(1200, 100, 200, true));
    assert!(show(1800, 100, 200, false));
    assert!(!show(1801, 100, 200, false));
}
pub fn run(profile: config::Profile) -> Result<()> {
    let mut s = profile.initial.clone();
    let manual = profile.games.clone();
    let ui = Ui::new()?;
    // This thread's dropdowns and pages are menus glass; the bar's own tree switches to the
    // bar's level while it is drawn and mounted (bar_glass below).
    glass_sys::tint::draw_as(Some(glass_sys::tint::Surface::Menus));
    let Some(mut sources) = Sources::new()? else {
        return Ok(());
    };
    let mut window: Option<Window> = None;
    let mut popup: Option<Popup> = None;
    // A replaced menu keeps running its close while the next one opens.
    let mut leaving: Option<Popup> = None;
    // One Control Center host made up front and kept parked between opens (H-B2-4).
    let mut parked: Option<Popup> = None;
    let mut pressure_check: Option<u64> = None;
    let mut cc = panels::initial(&s, clock(false).0);
    let worker = glass_sys::controls::Worker::new(cc.live, preview::wake())?;
    // The tray host (a later wave) publishes icons; the chevron shows while there are any.
    glass_sys::controls::tray::set_wake(preview::wake());
    let mut tray_seen = (u64::MAX, false);
    let mut tray_list: Vec<glass_sys::controls::tray::Icon> = Vec::new();
    let mut d = Data::default();
    let mut consent_mic = false;
    let mut recording = false;
    let mut h = Interaction::default();
    let mut listening = crate::listening::Session::default();
    if let Some(names) = s.options.get("live_fixture") {
        h.activities = activities::Deck::preview(names, 0);
    }
    let mut blocked = false;
    let mut picker = crate::center::Capture::default();
    let mut preload_controls = cc.live;
    // Fullscreen video holds the screen (not a game): the clock pill may show over it.
    let mut video = false;
    let mut video_edge = VideoEdge::default();
    let mut pill_due = 0u64;
    let mut pill: Option<Host> = None;
    let mut menu_index = None;
    let mut loader = lyrics::Loader::default();
    let mut script_choice = lyrics::ScriptChoice::default();
    let mut paste = lyrics::Paste::default();
    let mut playback_clock = PlaybackClock::default();
    use glass_sys::controls::Media;
    let mut sleep = SleepTimer::default();
    let mut blank: Option<(u64, Data)> = None;
    let mut skip_checks = None;
    let mut feedback = ModeFeedback::default();
    let start = Instant::now();
    let mut deadline = start;
    let mut reduce = s.reduce;
    let mut epoch = glass_ui::preferences_epoch();
    // The Glass slider (glass_sys::tint): a change redraws the bar and its open card.
    let mut tint = glass_sys::tint::generation();
    let mut sound = crate::animations::Sound::default();
    let mut voice = crate::animations::Sound::default();
    let mut accent = preview::glass_tone();
    // The Dock's Control Center tile asks for it (a toggle, like the bar's own icon).
    let control = glass_sys::preview::listen("control")?;
    // Spotlight's "Ask FRIDAY" row rings here: this part holds her link.
    let asked = glass_sys::preview::listen("friday")?;
    let focus_change = if preview::in_shell() {
        preview::listen("focus-change")?
    } else {
        None
    };
    let signals: Vec<_> = std::iter::once(sources.watch.handle())
        .chain(control.as_ref().map(|c| c.signals()[0]))
        .chain(asked.as_ref().map(|c| c.signals()[0]))
        .chain(focus_change.as_ref().map(|c| c.signals()[0]))
        .collect();
    // FRIDAY runs as her own private program next to Glass, when installed.
    let friday_exe = glass_sys::friday_link::installed_companion();
    let mut friday: Option<glass_sys::friday_link::Link> = None;
    // Real island sources (calls, copies, downloads, VPN, hotspot, earbuds) and meetings.
    let live_sources = !s.options.contains_key("live_fixture");
    if live_sources
        && preview::in_shell()
        && let Some(dir) = glass_core::settings_dir()
    {
        h.activities.resume_timer(
            dir.join("countdown.state"),
            start.elapsed().as_millis() as u64,
        );
    }
    let live = live_sources
        .then(|| glass_sys::live::start(preview::wake()).ok())
        .flatten();
    let agenda = live_sources.then(|| glass_sys::agenda::start(preview::wake()));
    // Files dropped on the bar window, for the shelf (the drop arrives while pumping).
    let dropped = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
    // Settings > Keep awake lives in the shared file; this part holds the switch (CC's tile).
    let mut awake = KeepAwake::default();
    let awake_seen = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(true));
    let _awake_watch = live_sources
        .then(glass_core::settings_dir)
        .flatten()
        .filter(|d| std::fs::create_dir_all(d).is_ok())
        .and_then(|d| {
            let seen = awake_seen.clone();
            let wake = preview::wake();
            preview::Changes::new(&d, move || {
                seen.store(true, std::sync::atomic::Ordering::Release);
                wake()
            })
            .ok()
        });
    let mut wake_key: Option<glass_sys::mission::Toggle> = None;
    let mut lens_key: Option<glass_sys::mission::Toggle> = None;
    let mut keys_want = false;
    // The game in front when the bar hid for it, and since when (V1 GameSession).
    let mut game: Option<(String, Instant)> = None;
    loop {
        let mut event = if let Some(w) = &mut window {
            w.pump(&mut popup)?
        } else {
            Input::pump(&mut [])?
        };
        if sources.watch.stopped() {
            return Ok(());
        }
        let now = start.elapsed().as_millis() as u64;
        playback_clock.tick(now, h.player.playing(d.playing));
        let (mut snapshot, held, foreground) = sources.read(&manual, picker.wait().is_zero())?;
        use glass_sys::desktop::FullscreenKind;
        if let Some(k) = held {
            video = k == FullscreenKind::Video;
        }
        // ShareX can show a nonactivating overlay without changing foreground.
        // Check window events, and recheck while it is up in case its destroy
        // event is missed. Capture is not a game or a power-mode change.
        let was_capturing = picker.active;
        picker.update(held.is_some(), glass_sys::desktop::capture_overlay);
        let capturing = picker.active;
        deadline = deadline.min(Instant::now() + picker.wait());
        // Do not tear down the bar or start game tracking for a picker. An
        // ordinary window move also must not invalidate the entire bar.
        let fullscreen = held
            .filter(|_| !capturing)
            .map(|k| k != FullscreenKind::None)
            .filter(|&full| full != blocked);
        // A tray icon's own menu or flyout taking the front is not a click elsewhere.
        let tray_held = h.tray_held(now, glass_sys::controls::tray::menu_up);
        if foreground && !tray_held {
            // The pinned player survives an app switch. Explicit outside presses dismiss it.
            h.card = None;
            h.call_peek = CallPeek::Closed;
            h.over_card = false;
            h.leave_until = 0;
        }
        if let Some(names) = s.options.get("live_fixture")
            && snapshot.is_some()
        {
            let mut fixture = Data::fixture(names.split('.').any(|n| n == "music"));
            fixture.charging = false;
            snapshot = Some(fixture);
        }
        if let Some(new) = snapshot.as_mut() {
            if blocked {
                new.toast = None;
            }
            if new.timeline_only
                && new.duration == d.duration
                && new.playing == d.playing
                && new.shuffle == d.shuffle
                && new.repeat == d.repeat
                && new.media_id == d.media_id
                && new.title == d.title
                && new.artist == d.artist
                && new.album == d.album
                && !h.song_card(now)
                && blank.is_none()
            {
                if new.position_ms != d.position_ms {
                    playback_clock.elapsed = new.age_ms;
                }
                d.position_ms = new.position_ms;
                d.duration = new.duration;
                snapshot = None;
            } else if new.title.is_empty() && !d.title.is_empty() {
                let until = blank.as_ref().map_or(now + 1000, |v| v.0);
                blank = Some((
                    until,
                    Data {
                        toast: None,
                        ..new.clone()
                    },
                ));
                new.media_id.clone_from(&d.media_id);
                new.title = d.title.clone();
                new.album = d.album.clone();
                new.artist = d.artist.clone();
                new.artwork = d.artwork.clone();
                new.accent = d.accent;
                new.playing = d.playing;
                new.duration = d.duration;
                new.position_ms = d.position_ms;
                new.age_ms = d.age_ms;
            } else {
                blank = None
            }
        }
        if blank.as_ref().is_some_and(|b| now >= b.0) {
            snapshot = blank.take().map(|b| b.1)
        }
        if let Some((until, _)) = &blank {
            deadline = deadline.min(start + Duration::from_millis(*until))
        }

        if let Some(value) = fullscreen {
            if value && !blocked {
                game = glass_sys::live::game_now().map(|name| (name, Instant::now()));
            } else if !value
                && blocked
                && let Some((name, since)) = game.take()
            {
                let played = since.elapsed().as_millis() as u64;
                h.activities.game_ended(name, played, now);
            }
            blocked = value;
            if let Some(feed) = &live {
                feed.hold_clock(value);
            }
            crate::animations::set_game(value);
        }
        let mut changed = snapshot.is_some();
        changed |= cc.expire_focus();
        changed |= h.activities.expire_confirmation(now);
        if focus_change.as_ref().is_some_and(|c| c.requested())
            && let Some(name) = crate::center::take_focus_change()
            && !blocked
            && !capturing
            && live_sources
        {
            h.activities.focus_changed(name, now);
            changed = true;
        }
        // Some apps signal the skip before publishing the track and never
        // signal a second time. Only poll after a transport command, off-thread.
        if let Some((at, index)) = skip_checks
            && now >= at
        {
            if !blocked && index < SKIP_DELAYS.len() {
                sources.status.check_track();
                skip_checks = Some((now + SKIP_DELAYS[index], index + 1));
            } else {
                skip_checks = None;
                // The command can be accepted by the queue but refused by
                // the player. Never leave a predicted icon inverted forever.
                h.player.toggle = false;
                h.player.notice = "";
                changed = true;
            }
        }
        if control.as_ref().is_some_and(|c| c.requested()) && !blocked {
            h.click(&s, Route::Center);
            changed = true;
        }
        if let Some(next) = live.as_ref().and_then(glass_sys::live::Feed::take) {
            recording = next.mic_active;
            d.mic_apps.clone_from(&next.mic_apps);
            d.mic = (consent_mic && !next.call_app_muted) || recording;
            h.activities.live(next, now);
            changed = true;
        }
        for r in live
            .as_ref()
            .map(glass_sys::live::Feed::requests)
            .unwrap_or_default()
        {
            h.activities.request(r, now);
            changed = true;
        }
        // V1 Countdown: the chime at once (also in a game), and a banner, which the
        // Notification Center holds until no game holds the screen.
        if h.activities.timer_rang(now) {
            glass_sys::live::chime();
            let _ = glass_sys::preview::ask("timer-done");
            changed = true;
        }
        if let Some(Ok(items)) = agenda.as_ref().map(glass_sys::agenda::Feed::try_recv) {
            h.activities
                .meetings(meetings(&items, now, glass_sys::notifications::now()));
            cc.set_calendar_events(items, glass_sys::notifications::now());
            changed = true;
        }
        // An existing companion handles its own game unload policy. Do not
        // start a fresh worker while the game owns the screen.
        let want = friday_exe.is_some()
            && s.live.enabled(activities::Kind::Friday)
            && (friday.is_some() || !blocked || video);
        if want != friday.is_some() {
            friday = match (&friday_exe, want) {
                // A link that can't start leaves FRIDAY off; the bar carries on.
                (Some(exe), true) => glass_sys::friday_link::name("")
                    .and_then(|n| {
                        glass_sys::friday_link::Link::start(n, exe.clone(), preview::wake())
                    })
                    .ok(),
                _ => None,
            };
            if friday.is_none() {
                changed |= h.activities.friday(crate::friday::Event::Gone, now);
            }
        }
        if let Some(link) = &friday {
            while let Some(e) = link.try_recv() {
                changed |= h.activities.friday(e, now)
            }
        }
        // F13 wakes FRIDAY and Shift+F13 opens her lens while her link runs,
        // unless a game holds the screen.
        let want = friday.is_some()
            && !blocked
            && !matches!(
                s.options.get("key_friday").map(String::as_str),
                Some("0" | "false" | "off")
            );
        // Registered once per change: a key another app already holds (V1 Glass) leaves the
        // island click only, instead of being retried every pass.
        if want != keys_want {
            keys_want = want;
            wake_key = want
                .then(|| glass_sys::mission::Toggle::key(0, 0x7c).ok())
                .flatten();
            // (4: MOD_SHIFT)
            lens_key = want
                .then(|| glass_sys::mission::Toggle::key(4, 0x7c).ok())
                .flatten();
        }
        if wake_key.as_ref().is_some_and(|k| k.pressed()) {
            h.friday_out = Some(h.activities.friday_key());
            changed = true;
        }
        if lens_key.as_ref().is_some_and(|k| k.pressed()) {
            h.friday_out = Some(crate::friday::Command::Lens);
        }
        if asked.as_ref().is_some_and(|a| a.requested())
            && let Some(text) = glass_sys::search::take_friday_question()
            && !blocked
        {
            h.friday_out = Some(crate::friday::Command::Ask(text));
            changed = true;
        }
        if let Some(mut new) = snapshot {
            let track = new.media_id != d.media_id
                || new.title != d.title
                || new.album != d.album
                || new.artist != d.artist
                || new.duration != d.duration;
            if track || d.position_ms != new.position_ms || d.playing != new.playing {
                playback_clock.elapsed = new.age_ms;
            }
            if track {
                // Metadata often arrives before Playing when skipping while
                // paused. Keep the bounded playback reads through that gap.
                paste.cancel();
                if !s.options.contains_key("live_fixture") {
                    loader.request(&s.lyrics, &new);
                }
                let drawer = std::mem::take(&mut h.player.listening);
                h.player = Default::default();
                if d.media_id == new.media_id && crate::listening::spotify(&d.media_id) {
                    h.player.listening = drawer;
                }
                listening.track_changed(&mut h.player.listening, d.media_id == new.media_id);
                feedback = ModeFeedback::default();
                if !blocked && (h.song_card(now) || sleep.follows(&new.media_id)) {
                    panels::refresh(&worker, &mut cc, false, &s);
                }
            } else {
                new.lyrics = std::mem::take(&mut d.lyrics);
            }
            consent_mic = new.mic;
            new.mic_apps = std::mem::take(&mut d.mic_apps);
            new.mic = (new.mic && !h.activities.app_muted()) || recording;
            h.activities.update(&d, &new, now);
            h.playback(&d, &new, now);
            // G-Helper finished a mode switch late (or someone switched it): the open
            // Control Center reads its modes again instead of keeping the old one.
            if new.mode != d.mode && h.card.is_some() && matches!(cc.page, Page::Center) {
                panels::refresh(&worker, &mut cc, false, &s)
            }
            d = new;
            d.menu_labels = panels::menu_labels(&cc.menus);
        }
        let metering = d.playing
            && !blocked
            && !capturing
            && (window
                .as_ref()
                .is_some_and(|w| w.layout.music.w > 0 && w.layout.alternate().is_none())
                || popup
                    .as_ref()
                    .is_some_and(|p| matches!(p.kind, Panel::Song | Panel::Player)))
            && resolve(&s, &d, Preset::Default, "now_bars").live
            && s.options.get("music_bars_sound").is_none_or(|v| v != "0");
        changed |= sound.poll(metering, Instant::now(), s.fps);
        d.quiet = sound.quiet;
        if foreground {
            cc.menus.clear();
            d.menu_labels.clear();
            if !blocked && s.menus {
                worker.request_menus();
            }
        }
        if let Some(new) = profile.take() {
            cc.live = panels::live(&new);
            worker.set_live(cc.live && !blocked);
            if !panels::same_style(&s, &new) {
                cc = panels::initial(&new, clock(false).0);
                popup = None;
                parked = None;
                window = None;
                h = Interaction {
                    activities: std::mem::take(&mut h.activities),
                    ..Default::default()
                };
                if !blocked && new.menus {
                    worker.request_menus();
                }
            }
            if new.lyrics.enabled != s.lyrics.enabled {
                popup = None;
            }
            if new.lyrics != s.lyrics && !new.options.contains_key("live_fixture") {
                loader.request(&new.lyrics, &d);
            }
            reduce = new.reduce;
            // An app pinned or unpinned (here or in Settings): the tray list is sorted again.
            if new.options.get("tray_hidden") != s.options.get("tray_hidden") {
                tray_seen.0 = u64::MAX;
                d.tray_rev = u64::MAX;
            }
            s = new;
            changed = true;
        }
        if capturing || blocked {
            // Both paths can skip the normal meter tick and sleep until the desktop returns.
            voice.poll_call(false, Instant::now(), s.fps);
            h.call_peek = CallPeek::Closed;
        }
        if capturing && !blocked {
            if !was_capturing {
                if let Some(w) = &window {
                    w.host.park();
                }
                popup = None;
                leaving = None;
                h.card = None;
                h.enter(None, now);
                worker.watch(None);
            }
            pill = None;
            Input::wait_events(None, &signals, picker.wait())?;
            continue;
        }
        if was_capturing && !blocked {
            if let Some(w) = &window {
                w.host.show_inactive()?;
            }
            changed = true;
        }
        let video_watch = blocked
            && video
            && !capturing
            && s.options.get("bar_fullscreen").is_none_or(|v| v != "hide");
        let revealed = if video_watch {
            let screen = preview::display();
            video_edge.shown(
                now,
                glass_sys::widget_data::pointer(),
                screen.pixels,
                ((s.height(false) + 6) * screen.percent / 100) as i32,
                popup.is_some() || h.card.is_some(),
            )
        } else {
            video_edge = VideoEdge::default();
            false
        };
        if blocked && !revealed {
            if window.is_some() || fullscreen.is_some() || capturing {
                h.activities.quiet();
                worker.set_live(false);
                worker.watch(None);
                cc.pressed = None;
                popup = None;
                parked = None;
                window = None;
                h = Interaction {
                    activities: std::mem::take(&mut h.activities),
                    ..Default::default()
                };
            }
            // Woken for the timer's alert too (the island itself stays hidden).
            let mut wait = h
                .activities
                .timer_end(now)
                .map_or(3_600_000, |t| t.saturating_sub(now).max(1));
            // Settings > Menu Bar "Full-screen video and games" = Clock pill (V1): over
            // fullscreen video the time alone, top centre; games (or "Hide") get nothing.
            if capturing {
                wait = wait.min(100);
            }
            if video_watch {
                wait = wait.min(100);
                if pill.is_none() || now >= pill_due || changed || foreground {
                    let (time, due) = clock(false);
                    let was = bar_glass();
                    let node = crate::draw::clock_pill(&ui, &s, time)?;
                    let display = preview::display();
                    let px = |dip: u32| (dip * display.percent / 100) as i32;
                    let at = [(display.pixels - px(node.size().0)) / 2, px(6)];
                    match &mut pill {
                        Some(p) => p.set_tree_at(node, at)?,
                        None => {
                            let mut p = ui.host(Kind::Bar, &node, 0, false)?;
                            p.place(at, 0., 0)?;
                            pill = Some(p);
                        }
                    }
                    glass_sys::tint::draw_as(was);
                    if let Some(p) = &pill {
                        glass_sys::desktop::show_over_video(p.hwnd());
                    }
                    pill_due = now + due.as_millis() as u64 + 1;
                }
                wait = wait.min(pill_due.saturating_sub(now).max(1));
            } else {
                pill = None;
            }
            Input::wait_events(
                None,
                &signals,
                Duration::from_millis(wait).min(picker.wait()),
            )?;
            continue;
        }
        pill = None;
        if fullscreen == Some(false) || (revealed && window.is_none()) {
            worker.set_live(cc.live)
        }
        if live_sources {
            if awake_seen.swap(false, std::sync::atomic::Ordering::AcqRel) {
                awake.read(&glass_sys::settings_text(), now, glass_core::unix_ms());
            }
            let ac = glass_sys::status::power().ok().and_then(|p| p.ac);
            let (hold, ended) = awake.want(now, ac != Some(false));
            if ended && now >= awake.retry_after {
                // A temporarily locked settings file must not spin the bar at expiry.
                awake.retry_after = now.saturating_add(2_000);
                awake.save("off", now);
            }
            cc.system.awake_mode = AWAKE_MODES
                .iter()
                .position(|m| *m == awake.value)
                .unwrap_or(0);
            if hold != awake.held {
                awake.held = hold;
                use glass_sys::controls::{Command, Toggle};
                worker.submit(Command::Toggle(Toggle::Awake, hold));
            }
            if ended && awake.value != "off" {
                deadline = deadline.min(start + Duration::from_millis(awake.retry_after));
            } else if let Some(end) = awake.end() {
                deadline = deadline.min(start + Duration::from_millis(end));
            }
        }
        if preload_controls && !glass_sys::desktop::game_holds_screen() {
            preload_controls = false;
            panels::refresh(&worker, &mut cc, false, &s);
        }
        if cc.quick_busy() {
            changed |= cc.poll_quick(Instant::now());
            deadline = deadline.min(Instant::now() + Duration::from_millis(100));
        }
        if panels::sync(&worker, &mut cc, &mut d, &s) {
            changed = true
        }
        let revision = glass_sys::controls::tray::revision();
        let fresh = tray_seen.0 != revision;
        if fresh {
            let icons = crate::tray_sorted(&s, glass_sys::controls::tray::icons());
            tray_seen = (revision, !icons.is_empty());
            tray_list = icons;
            changed = true;
        }
        // The chevron's page lists exactly the icons the bar doesn't draw inline right now
        // (its count, order and filter: the same list), never one twice.
        if cc.page == Page::Tray {
            let drawn = window.as_ref().map_or(0, |w| w.layout.tray.len());
            let rest = tray_list.get(drawn..).unwrap_or_default();
            if fresh || cc.tray.len() != rest.len() {
                cc.tray = rest.to_vec();
                changed = true;
            }
        }
        // (A new status snapshot replaces `d`: the icons are put back.)
        if d.tray_rev != revision {
            d.tray = tray_list.clone();
            d.tray_rev = revision;
            changed = true;
        }
        if let Some(i) = h.tray_unpin.take()
            && let Some(icon) = d.tray.get(i)
        {
            h.tray_pin = Some((icon.exe.clone(), false));
        }
        // A tray icon dragged between the bar and More icons: saved as V1 did, shown at once.
        if let Some((exe, on)) = h.tray_pin.take() {
            let saved = crate::tray_pin(&s, &exe, on);
            s.options.insert("tray_pins".into(), saved.0.clone());
            s.options.insert("tray_hidden".into(), saved.1.clone());
            profile.save_tray(saved);
            tray_list = crate::tray_sorted(&s, std::mem::take(&mut tray_list));
            d.tray = tray_list.clone();
            cc.tray.clear();
            if cc.page == Page::Tray {
                let kept = crate::tray_kept(&s, &tray_list);
                cc.tray = panels::overflow(&s, tray_list.clone(), kept);
            }
            changed = true;
        }
        if let Some((i, right)) = h.tray_out.take()
            && let Some(icon) = d.tray.get(i)
        {
            worker.submit(glass_sys::controls::Command::Tray(icon.key.clone(), right));
            h.tray_menu = Some((icon.key.clone(), now));
        }
        if d.overflow != tray_seen.1 {
            d.overflow = tray_seen.1;
            changed = true;
        }
        let live_player = cc.live && !d.fixture && !s.options.contains_key("live_fixture");
        sleep.update(live_player, &d.media_id);
        if live_player {
            changed |= feedback.sync(&mut h.player, &d, now);
            if feedback.check.is_some_and(|t| now >= t) {
                if !blocked {
                    sources.status.check_track();
                }
                feedback.check = Some(now + 200);
            }
        }
        h.player.sleep_until = sleep.until;
        h.player.sleep_minutes = sleep
            .until
            .map_or(0, |until| until.saturating_sub(now).div_ceil(60000));
        if h.player.sleep_until.is_some_and(|t| now >= t) {
            let pause = sleep.follows(&d.media_id);
            sleep = SleepTimer::default();
            h.player.sleep_until = None;
            h.player.sleep_minutes = 0;
            if live_player && pause {
                worker.submit_player(Media::Pause, &d.media_id, &d.title);
            } else if !live_player {
                h.player.toggle = d.playing;
            }
            changed = true;
        }
        let display = preview::display();
        // A bar menu or Glass panel in front keeps the look of the app under it (no full-bar /
        // islands flip, the "colour shift", on every click).
        if display.maximized != d.maximized && !glass_sys::mission::glass_in_front() {
            d.maximized = display.maximized;
        }
        if let Some(w) = &window
            && changed_screen(w.display, display)
        {
            popup = None;
            parked = None;
            window = None;
            h = Interaction {
                activities: std::mem::take(&mut h.activities),
                ..Default::default()
            };
        }
        let dismiss = !tray_held
            && popup.as_ref().is_some_and(|p| {
                !p.closing() && p.focus.as_ref().is_some_and(glass_ui::MenuFocus::lost)
            });
        if dismiss {
            dismissed(&mut h);
        }
        let interaction = event.is_some() || dismiss;
        changed |= listening.poll(&mut h.player.listening);
        if live_player
            && !blocked
            && !dismiss
            && h.song_card(now)
            && crate::listening::spotify(&d.media_id)
        {
            if let Some(p) = &mut popup
                && matches!(p.kind, Panel::Song | Panel::Player)
                && !p.closing()
            {
                if let Some((1, e)) = event
                    && listening.event(&mut h.player.listening, e, p.input.position()[1])
                {
                    if h.player.listening.editing {
                        p.input.set_navigation_focus(None);
                    }
                    drawer_focus(&mut h, p.kind, e);
                    changed = true;
                    event = None;
                }
                listening.refresh(&mut h.player.listening, &d.title);
            }
        } else if h.player.listening.page != crate::listening::Page::Player {
            listening.close(&mut h.player.listening);
        }

        if !blocked
            && !d.fixture
            && !s.options.contains_key("live_fixture")
            && matches!(event,Some((0,Event::Activate(id))) if id==Route::Search.key())
        {
            h.pressed = None;
            h.card = None;
            h.pinned = false;
            h.enter(None, now);
            popup = None;
            event = None;
            // A failed launch costs this click only; the bar keeps running.
            let _ = glass_sys::preview::launch_surface("spotlight");
        }
        let mut action = None;
        if let (Some((0, Event::Activate(id))), Some(w)) = (&event, &window)
            && *id == Route::App.key()
        {
            let x = w.input.position()[0] as u32;
            let index = w
                .layout
                .menu_bounds
                .iter()
                .position(|b| x >= b.x && x < b.end());
            if h.card == Some(Route::App) && menu_index != index {
                h.card = None;
                if let Some(mut old) = popup.take() {
                    old.close(resolve(&s, &d, Preset::Snappy, "menus"))?;
                    leaving = Some(old);
                }
            }
            menu_index = index;
        }
        if let (Some((1, input)), Some(p)) = (&event, &mut popup)
            && !p.closing()
            && !dismiss
            && let Some(scroll) = p.input.scroller()
        {
            if p.panel.is_some() && matches!(input, Event::Activate(_) | Event::Press(_)) {
                cc.scroll = (scroll.position()? / p.host.scale()).round().max(0.) as u32;
            }
            match input {
                Event::Wheel(_, delta) => {
                    let m = resolve(&s, &d, Preset::Snappy, "scroll");
                    scroll.wheel(i32::from(*delta), delta % 120 != 0, p.host.scale(), m)?;
                    event = None;
                    if !changed && fullscreen.is_none() {
                        continue;
                    }
                }
                Event::Focus(id) => {
                    if let Some(hit) = p.panel.as_ref().and_then(|f| f.find(*id))
                        && hit.r.y >= control_center::render::TOP
                    {
                        let y = (hit.r.y - control_center::render::TOP) as f32 * p.host.scale();
                        let room = p.host.layer(control_center::render::VIEWPORT)?.Size()?.Y;
                        let desired = (y + hit.r.h as f32 * p.host.scale() - room).min(y);
                        scroll.drag_to(scroll.position()?.clamp(desired, y))?;
                    }
                }
                _ => {}
            }
        }
        // Control Center's Keep awake tile, mirrored to Settings (on = Always, V1's chips).
        let mut tile_awake = None;
        if let (Some((1, input)), Some(p)) = (&event, &mut popup)
            && let Some(frame) = &p.panel
        {
            // A More icons tile dragged far enough goes into the bar (pinned).
            let tile = match *input {
                Event::Drag(id, ..) | Event::Release(id) => frame.find(id).map(|t| t.action),
                _ => None,
            };
            if let Some(Action::TrayIcon(i, _)) = tile {
                match *input {
                    Event::Drag(id, dx, dy) => h.tray_drag = Some((id, dx, dy)),
                    Event::Release(id) => {
                        if let Some((_, dx, dy)) = h.tray_drag.take().filter(|t| t.0 == id)
                            && crate::tray_dropped(dx, dy)
                            && let Some(icon) = cc.tray.get(i)
                        {
                            h.tray_pin = Some((icon.exe.clone(), true));
                        }
                    }
                    _ => {}
                }
            }
            if matches!(input, Event::Press(OUTSIDE) | Event::Activate(OUTSIDE)) {
                // The room under a short page: closes like a click outside (macOS).
                h.card = None;
            } else if !dismiss && !p.closing() && h.card.is_some() {
                match panels::input(
                    frame,
                    &p.host,
                    p.input.position()[0],
                    input,
                    &mut cc,
                    resolve(&s, &d, Preset::Snappy, "menus"),
                    |command| {
                        use glass_sys::controls::{Command, Toggle};
                        if let Command::Toggle(Toggle::Awake, on) = command {
                            tile_awake = Some(on);
                        }
                        worker.submit(command)
                    },
                )? {
                    panels::Change::Close => h.card = None,
                    panels::Change::Menu(command) => {
                        h.card = None;
                        // Restore only the original foreground app before revalidation.
                        p.focus = None;
                        let _ = std::thread::Builder::new()
                            .name("glass-menu-click".into())
                            .spawn(move || {
                                if let Ok(_worker) = glass_sys::status::Worker::new() {
                                    command.invoke();
                                }
                            });
                    }
                    panels::Change::Drag => {
                        // (a Glass slider drag re-tints the CC's own plate as it moves)
                        if !changed && fullscreen.is_none() && !tinted(tint) {
                            continue;
                        }
                    }
                    panels::Change::Act(a) => {
                        match a {
                            Action::Open(Page::Studio) if cc.page == Page::Studio => {
                                cc.busy = worker.request_studio();
                            }
                            Action::Scan => {
                                worker.rescan();
                                panels::refresh(&worker, &mut cc, false, &s)
                            }
                            Action::Change(..) => profile.save_layout(cc.grid.text()),
                            Action::KeepAwake(i) if cc.live => {
                                awake.save(AWAKE_MODES[i.min(3)], now)
                            }
                            Action::Essentials if cc.live => profile.save_essentials(cc.essentials),
                            Action::Week => profile.save_week(cc.calendar.week),
                            Action::FocusMode(_) if cc.live => {
                                crate::center::save_focus(&cc.focus_mode)
                            }
                            // Sent: the menu steps aside as the app, sheet or Windows answers.
                            Action::Power(_) | Action::Launch(_) if cc.live && !cc.queue_busy() => {
                                h.card = None
                            }
                            // The page stays while the icon's own menu or flyout is up.
                            Action::TrayIcon(i, _) if cc.live => {
                                h.tray_menu = cc.tray.get(i).map(|icon| (icon.key.clone(), now))
                            }
                            _ => {}
                        }
                        action = Some(a);
                    }
                    panels::Change::None => {}
                }
            }
            event = None;
        }
        if loader.pending() && loader.take(&mut d) {
            changed = true;
        }
        if let Some((1, Event::Activate(id @ 870..=875))) = event
            && h.song_card(now)
            && s.lyrics.enabled
            && matches!(
                popup.as_ref().map(|p| p.kind),
                Some(Panel::Song | Panel::Player)
            )
        {
            if !h.player.lyric_menu || id == 875 {
                h.player.lyric_menu = true;
            } else if id == 874 {
                script_choice.latin = !script_choice.latin;
                h.player.lyric_menu = false;
            } else if id <= 871 {
                d.lyrics.nudge(if id == 870 { -250 } else { 250 });
            } else if id == 872 {
                h.player.lyric_menu = false;
                paste.cancel();
                loader.request(&s.lyrics, &d);
            } else {
                loader.cancel();
                h.player.lyric_menu = false;
                paste.start();
            }
            changed = true;
            event = None;
        }
        if let Some(text) = paste.take() {
            h.player.notice = if text.is_some_and(|text| d.lyrics.add(&text, d.duration)) {
                if d.lyrics.guessed() {
                    "Estimated timing"
                } else {
                    "Lyrics added"
                }
            } else {
                "No usable text"
            };
            changed = true;
        }
        changed |= script_choice.sync(&mut d, &s.lyrics);
        h.player.latin = script_choice.latin;
        h.player.searching = paste.pending() || loader.pending();
        let syncing = window
            .as_ref()
            .is_some_and(|w| w.layout.music.w > 0 && w.layout.alternate().is_none())
            && h.card.is_none()
            && h.song_card(now)
            && h.player.playing(d.playing)
            && h.player.seek.is_none();
        h.player.elapsed_ms = playback_clock.elapsed;
        if h.song_card(now)
            && d.duration > 0
            && matches!(
                event,
                Some((
                    1,
                    Event::Press(866)
                        | Event::Drag(866, ..)
                        | Event::Release(866)
                        | Event::Activate(866)
                ))
            )
            && let Some(p) = &popup
            && matches!(p.kind, Panel::Player | Panel::Song)
        {
            let f = ((p.input.position()[0] - 30.) / 280.).clamp(0., 1.);
            h.player.seek_fraction(f, d.duration);
            if live_player
                && matches!(event, Some((1, Event::Release(866) | Event::Activate(866))))
                && let Some(seconds) = h.player.seek.take()
            {
                worker.submit_player(Media::Seek(seconds), &d.media_id, &d.title);
            }
            h.player.notice = "Seek";
            p.host.fill_track(857, f)?;
            if matches!(event, Some((1, Event::Drag(..))))
                && !changed
                && fullscreen.is_none()
                && Instant::now() < deadline
            {
                continue;
            }
        }
        // Press feel on the player buttons: down while held, the press spring back up.
        if h.song_card(now)
            && let (Some((1, input)), Some(p)) = (&event, &mut popup)
            && matches!(p.kind, Panel::Player | Panel::Song)
        {
            let press = resolve(&s, &d, Preset::Press, "press");
            match *input {
                Event::Press(id @ 860..=864) => p.host.press(id, true, 0.85, press)?,
                Event::Activate(id @ 860..=864) | Event::Release(id @ 860..=864) => {
                    p.host.press(id, false, 0.85, press)?
                }
                Event::Cancel if p.host.layer(860).is_ok() => {
                    for id in 860..=864 {
                        p.host.press(id, false, 0.85, press)?
                    }
                }
                _ => {}
            }
        }
        if live_player
            && h.song_card(now)
            && let Some((1, Event::Activate(id @ (853 | 860..=864)))) = event
        {
            let action = match id {
                853 => Media::Show,
                860 => Media::Shuffle(!h.player.shuffle),
                861 => Media::Previous,
                862 => Media::Toggle,
                863 => Media::Next,
                _ => Media::Repeat(h.player.repeat.next()),
            };
            // PlaybackInfoChanged confirms shuffle and repeat. A queued command can be refused.
            // An accepted play/pause flips the icon at once (`toggle`, reset when Windows
            // confirms). Predict mode changes only until confirmed or timed out.
            let sent = worker.submit_player(action, &d.media_id, &d.title);
            if sent && matches!(id, 860 | 864) {
                feedback.press(&mut h.player, id, now);
                changed = true;
            }
            if sent && matches!(id, 861..=863) {
                if id != 862 {
                    // Skip supersedes any predicted play state of the old track.
                    h.player.toggle = false;
                    h.player.action(id);
                }
                skip_checks = Some((now + 25, 0));
                changed = true;
            }
            // Only an accepted toggle reaches event(), where it flips once.
            // A rejected command never changed playback and needs no undo.
            if !(sent && id == 862) {
                event = None;
            }
        }
        if let (Some((1, input)), Some(p)) = (&event, &mut popup)
            && matches!(p.kind, Panel::Call(_))
            && p.host.layer(draw::CALL_BUTTON).is_ok()
        {
            let motion = resolve(&s, &d, Preset::Press, "press");
            match *input {
                Event::Press(draw::CALL_BUTTON) => {
                    p.host.press(draw::CALL_BUTTON, true, 0.95, motion)?
                }
                Event::Release(draw::CALL_BUTTON)
                | Event::Activate(draw::CALL_BUTTON)
                | Event::Cancel => p.host.press(draw::CALL_BUTTON, false, 0.95, motion)?,
                _ => {}
            }
        }
        if matches!(event, Some((1, Event::Activate(draw::CALL_BUTTON))))
            && popup
                .as_ref()
                .is_some_and(|p| matches!(p.kind, Panel::Call(_)))
        {
            event = None;
            if !blocked
                && !capturing
                && panels::live(&s)
                && !s.options.contains_key("live_fixture")
                && let Some(p) = popup
                    .as_ref()
                    .filter(|p| matches!(p.kind, Panel::Call(_)) && !p.closing())
                && (!h.activities.app_muted()
                    || h.activities.active_call().is_some_and(|c| c.muted))
                && let Some(target) = call_mute_target(p.call_target, h.activities.active_call())
            {
                worker.submit(glass_sys::controls::Command::MicMute(target));
            }
        }
        let sleep_click = matches!(event, Some((1, Event::Activate(867))));
        if sleep_click {
            h.player.sleep_minutes = sleep.minutes;
        }
        if let (Some(w), Some(event)) = (&window, event)
            && w.event(event, &s, &mut h, now)
        {
            return Ok(());
        }
        let files = std::mem::take(&mut *dropped.borrow_mut());
        if !files.is_empty() && s.live.enabled(activities::Kind::Shelf) {
            h.activities.shelve(files, now);
            changed = true;
        }
        // A shelf row dragged out: copied wherever it lands, then off the shelf (V1 DragOut).
        if let Some(i) = h.shelf_drag.take()
            && let Some(p) = popup.as_ref().filter(|p| p.kind == Panel::Shelf)
        {
            let file = h.activities.shelf(now).get(i).map(|f| f.to_path_buf());
            if file.is_some_and(|f| glass_sys::live::drag_out(p.host.hwnd(), &f)) {
                h.shelf = h.activities.unshelve(Some(i), now);
            }
            changed = true;
        }
        if let Some(on) = tile_awake
            && live_sources
        {
            awake.held = on;
            awake.save(if on { "always" } else { "off" }, now);
        }
        if let Some(c) = h.friday_out.take()
            && !friday.as_ref().is_some_and(|l| l.send(&c))
        {
            // Nobody heard the press: say so instead of waiting forever.
            changed |= h.activities.friday_unheard(c, now);
        }
        if sleep_click {
            sleep.select(
                h.player.sleep_until,
                h.player.sleep_minutes,
                live_player,
                &d.media_id,
            );
        }
        let closed = popup.as_ref().is_some_and(Popup::closed);
        let left = leaving.as_ref().is_some_and(|p| !p.closing() || p.closed());
        if closed {
            park(&mut parked, popup.take());
        }
        if left {
            park(&mut parked, leaving.take());
        }
        // Even a dropped host leaves labels and D2D scratch in the shared UI.
        // Recheck parked hosts, but only sample once for a dropped menu.
        if live_sources && popup.is_none() && leaving.is_none() {
            pressure_check = menu_trim_due(now, pressure_check, closed || left, parked.is_some());
            if pressure_check.is_some_and(|due| now >= due) {
                if interaction {
                    pressure_check = Some(now + 250);
                } else {
                    if glass_sys::sample().is_ok_and(|s| {
                        glass_sys::memory::combined_resident(s.resident)
                            > glass_sys::memory::WS_LIMIT
                    }) {
                        parked = None;
                        ui.trim_closed_panel();
                        glass_sys::memory::MENU_RETIRED
                            .store(true, std::sync::atomic::Ordering::Release);
                    }
                    pressure_check = parked.is_some().then_some(now + 10_000);
                }
            }
        } else {
            pressure_check = None;
        }
        let redraw = window.is_none()
            || interaction
            || changed
            || fullscreen.is_some()
            || epoch != glass_ui::preferences_epoch()
            || tinted(tint)
            || Instant::now() >= deadline;
        if redraw {
            tint = glass_sys::tint::generation();
            if epoch != glass_ui::preferences_epoch() {
                accent = preview::glass_tone();
                s.palette(&d, accent)
            }
            epoch = glass_ui::preferences_epoch();
            if changed
                || s.options
                    .get("bar_colour")
                    .is_some_and(|v| v == "wallpaper")
                || window.is_none()
                || s.options
                    .get("glass_colour")
                    .is_some_and(|s| s == "wallpaper")
            {
                s.palette(&d, accent)
            }
            s.reduce = reduce
                || (s
                    .options
                    .get("anim_follow_windows")
                    .is_none_or(|v| v != "0")
                    && !windows_motion().unwrap_or(false));
            let boundary = Instant::now();
            let (time, due) = clock(s.clock.seconds);
            let was = bar_glass();
            let (layout, node) = render(&ui, display.width, &s, &d, time, &h, now)?;
            let hidden: Vec<Page> = layout
                .hidden(&s)
                .into_iter()
                .filter_map(panels::page)
                .collect();
            if cc.hidden != hidden {
                cc.hidden = hidden;
            }
            let motion = resolve(&s, &d, Preset::Default, "layout");
            if let Some(w) = &mut window {
                w.host.animate_tree(node, motion)?;
                w.fx.apply(&mut w.host, Some(&w.layout), &layout, &s, &d, &h)?;
                glass_sys::tint::draw_as(was);
                w.layout = layout;
                w.regions()?;
            } else {
                let mut w = Window::new(
                    &ui,
                    display,
                    display.preview_y(s.height(false)),
                    layout,
                    node,
                    false,
                )?;
                w.fx.apply(&mut w.host, None, &w.layout, &s, &d, &h)?;
                w.host.show_inactive()?;
                if revealed {
                    glass_sys::desktop::show_over_video(w.host.hwnd());
                }
                glass_sys::tint::draw_as(was);
                if parked.is_none()
                    && (!live_sources
                        || glass_sys::sample().is_ok_and(|s| {
                            glass_sys::memory::combined_resident(s.resident)
                                < glass_sys::memory::WS_LIMIT
                        }))
                {
                    let room_h = (preview::screen_height().saturating_sub(w.y.max(0) as u32) * 100
                        / display.percent)
                        .saturating_sub(w.layout.height + 4);
                    let theme = panels::panel_theme(&s, Route::Center, &cc);
                    let page = control_center::render::render(&ui, &cc, theme, room_h)?;
                    let tree = room(page.tree, room_h)?;
                    let height = tree.size().1;
                    let mut p = Popup::new(&ui, Panel::Menu(Route::Center), tree, [0, 0], 0.5, 0)?;
                    p.room = height;
                    parked = Some(p);
                }
                if live_sources {
                    let inbox = dropped.clone();
                    w.drops =
                        glass_sys::desktop::dock::Drops::accept(w.host.hwnd(), move |_, f| {
                            inbox.borrow_mut().extend(f)
                        })
                        .ok();
                }
                window = Some(w);
            }
            let w = window.as_ref().ok_or("host")?;
            // An open menu card goes first; FRIDAY's card comes back after it.
            let desired = h
                .card
                .is_none()
                .then(|| draw::friday_panel(&w.layout, &h.activities, &s.live.friday))
                .flatten()
                .or_else(|| {
                    h.shelf = h.shelf && draw::shelf_panel(&w.layout, true).is_some();
                    h.card
                        .is_none()
                        .then(|| draw::shelf_panel(&w.layout, h.shelf))
                        .flatten()
                })
                .or_else(|| call_card(&mut h, &w.layout, now))
                .or_else(|| {
                    current(&h, &d, now)
                        .filter(|kind| {
                            kind.route() != Route::Song || w.layout.alternate().is_none()
                        })
                        .and_then(|kind| w.layout.rect(kind.route()).map(|anchor| (kind, anchor)))
                });
            let pop = resolve(
                &s,
                &d,
                Preset::Snappy,
                if h.card.is_some() || popup.as_ref().is_some_and(|p| p.panel.is_some()) {
                    "menus"
                } else {
                    "popup"
                },
            );
            if let Some((kind, anchor)) = desired {
                let mut cc_height = 0;
                let frame = if let Panel::Menu(route) = kind
                    && let Some(page) = panels::page(route)
                {
                    let today = panels::day(time);
                    sync_today(&mut cc, today);
                    if popup.as_ref().is_none_or(|p| p.kind != kind || p.closing()) {
                        cc.open(page);
                        if page == Page::Calendar {
                            cc.calendar.selected = today;
                        } else if page == Page::Apps {
                            if let Some(index) = menu_index {
                                cc.dispatch(Action::AppMenu(index), 0, |_| false)
                            }
                            panels::refresh(&worker, &mut cc, true, &s)
                        } else {
                            // Keep the last good snapshot while the worker refreshes.
                            // Clearing here showed an empty page on every reopen.
                            panels::refresh(&worker, &mut cc, false, &s)
                        }
                    }
                    cc.charge = d.battery;
                    cc.charging = d.charging;
                    cc.ac = d.ac;
                    cc.cover = if d.title.is_empty() {
                        None
                    } else {
                        Some(draw::image(d.artwork.as_ref(), 32, true, false)?)
                    };
                    cc.accent = d.accent;
                    cc.eq_running = d.playing && resolve(&s, &d, Preset::Default, "now_bars").live;
                    cc.song.clone_from(&d.title);
                    cc.playing = d.playing;
                    let height = preview::screen_height().saturating_sub(w.y.max(0) as u32) * 100
                        / display.percent;
                    cc_height = height.saturating_sub(w.layout.height + 4);
                    let frame = control_center::render::render(
                        &ui,
                        &cc,
                        panels::panel_theme(&s, route, &cc),
                        cc_height,
                    )?;
                    cc.scroll = cc.scroll.min(frame.max_scroll);
                    cc.max_scroll = frame.max_scroll;
                    Some(frame)
                } else {
                    None
                };
                let mut hits = None;
                let content = if let Some(f) = &frame {
                    room(f.tree.clone(), cc_height)?
                } else if let Panel::Friday(_, ask) = kind
                    && let Some(f) = h.activities.friday_now()
                {
                    let (node, list) = draw::friday_card(&ui, &s, f, ask)?;
                    hits = Some(list);
                    node
                } else if matches!(kind, Panel::Call(_)) {
                    let status = h.activities.call_elapsed(now);
                    let live = h
                        .activities
                        .active_call()
                        .filter(|_| panels::live(&s) && !s.options.contains_key("live_fixture"));
                    let app_muted = h.activities.app_muted() && live.is_some_and(|c| !c.muted);
                    if live.is_some() && !app_muted {
                        if popup.as_ref().is_none_or(|p| p.kind != kind) {
                            worker.request();
                        }
                        hits = Some(vec![(draw::CALL_BUTTON, draw::CALL_RECT)]);
                    }
                    draw::panel_content(
                        &ui,
                        kind,
                        &s,
                        &d,
                        &h.player,
                        Some((
                            h.activities.call_heading(),
                            &status,
                            live.map(|c| c.muted),
                            app_muted,
                        )),
                    )?
                } else if kind == Panel::Shelf {
                    let (node, list) = draw::shelf_card(&ui, &s, &h.activities.shelf(now))?;
                    hits = Some(list);
                    node
                } else {
                    if matches!(kind, Panel::Song | Panel::Player) {
                        hits = Some(h.player.listening.hits(
                            if s.lyrics.enabled { 296 } else { 236 },
                            crate::listening::spotify(&d.media_id),
                        ));
                        if popup.as_ref().is_none_or(|p| p.kind != kind) {
                            panels::refresh(&worker, &mut cc, false, &s);
                        }
                        if let Some(output) = cc.data.outputs.iter().find(|v| v.connected) {
                            d.output.clone_from(&output.name);
                        }
                    }
                    panel(&ui, kind, &s, &d, &h.player)?
                };
                let size = content.size();
                let grow = matches!(kind, Panel::Friday(_, false)) && !s.live.friday.answer_below;
                let (xy, pivot) = friday_xy(display, w.y, anchor, w.layout.height, size.0, grow);
                if let Some(p) = &mut popup
                    && p.kind == kind
                    && p.xy == xy
                {
                    let movement =
                        action.map_or(pop, |a| resolve(&s, &d, Preset::Default, a.motion()));
                    p.host.animate_tree(content, movement)?;
                    if p.closing() {
                        p.open(pop, false)?
                    }
                } else {
                    // Return the previous loan before the replacement borrows focus;
                    // the old card fades out while the new one scales in.
                    if let Some(mut old) = popup.take() {
                        old.close(pop)?;
                        leaving = Some(old);
                    }
                    let mut p = match parked.take() {
                        Some(mut p) if frame.is_some() => {
                            p.reuse(kind, content, xy, pivot)?;
                            p
                        }
                        other => {
                            parked = other;
                            Popup::new(&ui, kind, content, xy, pivot, 0)?
                        }
                    };
                    p.room = if frame.is_some() { size.1 } else { 0 };
                    if grow {
                        // Start at the island's width, so the island seems to grow into it.
                        let from = anchor.w as f32 / size.0.saturating_sub(20).max(1) as f32;
                        p.host.seed(CARD, from.clamp(0.4, 0.92), 0.)?;
                    }
                    p.open(pop, false)?;
                    popup = Some(p);
                }
                if let Some(p) = popup.as_mut().filter(|p| matches!(p.kind, Panel::Call(_))) {
                    p.call_target = h.activities.active_call().map(|c| (c.since, c.muted));
                }
                if let (Some(p), Some(list)) = (&mut popup, hits) {
                    p.keys = list.iter().map(|h| h.0).chain([CARD]).collect();
                    let card = (CARD, [10, 10, size.0 - 20, size.1 - 20]);
                    p.host
                        .regions(&list.into_iter().chain([card]).collect::<Vec<_>>())?;
                }
                if let (Some(p), Some(f)) = (&mut popup, frame) {
                    p.install(&f)?;
                    if matches!(action, Some(Action::Open(_) | Action::Back))
                        && let Some(scroll) = p.input.scroller()
                    {
                        cc.scroll = f.reveal.min(f.max_scroll);
                        scroll.reveal_to(
                            cc.scroll as f32 * p.host.scale(),
                            resolve(&s, &d, Preset::Default, "menus"),
                        )?;
                    }
                    p.effects
                        .apply(&p.host, &f, &cc, action, s.fps, |preset, name| {
                            resolve(&s, &d, preset, name)
                        })?;
                    p.panel = Some(f);
                }
                if let Some(p) = &mut popup
                    && matches!(kind, Panel::Song | Panel::Player)
                {
                    if std::mem::take(&mut listening.transition) {
                        let slide = resolve(&s, &d, Preset::Default, "menus");
                        for &id in &p.keys {
                            if (880..=903).contains(&id) && p.host.layer(id).is_ok() {
                                p.host.reveal(id, false, slide)?
                            }
                        }
                    }
                    let eq = h.player.playing(d.playing)
                        && resolve(&s, &d, Preset::Default, "now_bars").live;
                    let rate = eq.then_some(s.fps);
                    if p.eq != rate {
                        for i in 0..crate::animations::BAR_PERIODS.len() {
                            crate::animations::bar(&p.host, draw::EQ + i, i, s.fps, eq)?
                        }
                        p.eq = rate;
                    }
                    let line = d
                        .lyrics
                        .line_at(h.player.position_ms(&d), 0)
                        .map(|(_, at)| at);
                    let lyric_motion = resolve(&s, &d, Preset::Default, "lyrics");
                    if p.lyric.is_some() && p.lyric != line && p.host.layer(875).is_ok() {
                        p.host.reveal(875, true, lyric_motion)?;
                    }
                    let playing = h.player.playing(d.playing);
                    if p.shown_playing.is_some_and(|was| was != playing)
                        && p.host.layer(962).is_ok()
                    {
                        // The play/pause glyph swaps: fade the new one in (150 ms).
                        p.host
                            .transition(962, glass_ui::Appear::ENTER, false, lyric_motion)?;
                    }
                    p.shown_playing = Some(playing);
                    karaoke(
                        &ui,
                        &p.host,
                        &d,
                        h.player.position_ms(&d),
                        playing,
                        p.lyric != line,
                        lyric_motion,
                    )?;
                    p.lyric = line;
                    // The seek bar runs on the compositor between samples (H-B1-3).
                    if d.duration > 0 && h.player.seek.is_none() && p.host.layer(857).is_ok() {
                        let at = h.player.position_ms(&d) as f32 / (d.duration as f32 * 1000.);
                        let rate = if playing { 1. / d.duration as f32 } else { 0. };
                        p.host
                            .fill_seek(857, at.clamp(0., 1.), rate, lyric_motion)?;
                    }
                }
            } else if let Some(p) = &mut popup {
                cc.pressed = None;
                cc.hover = None;
                p.close(pop)?;
            }
            deadline = boundary + due;
            // A closing card wakes the loop when the compositor reports its end (or
            // at the 2 s fallback): no timer decides it.
            for p in [&popup, &leaving].into_iter().flatten() {
                if let Some(done) = &p.closing {
                    deadline = deadline.min(Instant::now() + done.left());
                }
            }
            for timer in [
                h.next(now),
                h.activities.next(now),
                h.player.sleep_until,
                (paste.pending() || loader.pending() || script_choice.pending())
                    .then_some(now + 60),
                (syncing && desired.is_some_and(|(p, _)| p.route() == Route::Song)).then_some(
                    // Lyrics: wake at the next word (its clip glides meanwhile), else each second.
                    now + if s.lyrics.enabled && d.lyrics.is_loaded() {
                        d.lyrics.next_change(h.player.position_ms(&d), 1000).max(16)
                    } else {
                        1000
                    },
                ),
                blank.as_ref().map(|v| v.0),
            ]
            .into_iter()
            .flatten()
            {
                deadline = deadline.min(start + Duration::from_millis(timer));
            }
        }
        if let Some(at) = pressure_check {
            deadline = deadline.min(start + Duration::from_millis(at));
        }
        // Use the final painted item, never the music endpoint or a decorative loop.
        let listen = recording
            && !h.activities.app_muted()
            && !blocked
            && !capturing
            && panels::live(&s)
            && !s.options.contains_key("live_fixture")
            && (popup.as_ref().is_some_and(|p| {
                matches!(p.kind, Panel::Call(_))
                    && !p.closing()
                    && call_mute_target(p.call_target, h.activities.active_call()) == Some(true)
            }) || window.as_ref().is_some_and(|w| {
                w.layout.music.w >= 54
                    && w.layout
                        .alternate()
                        .is_some_and(activities::Item::call_meter)
            }))
            && resolve(&s, &d, Preset::Default, "now_bars").live;
        voice.poll_call(listen, Instant::now(), s.fps);
        if (redraw || voice.dirty)
            && let Some(w) = &window
            && w.layout
                .alternate()
                .is_some_and(activities::Item::call_meter)
        {
            voice.apply_call(&w.host)?;
        }
        if (redraw || voice.dirty)
            && let Some(p) = popup
                .as_ref()
                .filter(|p| matches!(p.kind, Panel::Call(_)) && !p.closing())
        {
            voice.apply_call_strip(&p.host)?;
        }
        if sound.dirty || (redraw && metering) {
            if let Some(w) = &window {
                sound.apply_level(&w.host)?;
            }
            if let Some(p) = popup
                .as_ref()
                .filter(|p| matches!(p.kind, Panel::Song | Panel::Player))
            {
                sound.apply_level(&p.host)?;
            }
        }
        if cc.pressed.is_none() {
            let (due, next) = cc.level_refresh(Instant::now());
            if due {
                worker.request();
            }
            if let Some(at) = next {
                deadline = deadline.min(at);
            }
        }
        // Live Wi-Fi/Bluetooth lists only while their page is open.
        worker.watch(
            popup
                .as_ref()
                .filter(|p| p.panel.is_some() && !p.closing())
                .and_then(|_| panels::watching(&cc)),
        );
        if !interaction {
            Input::wait_events(
                window.as_ref().map(|w| &w.host),
                &signals,
                // (a sound-meter read wakes the loop without redrawing the bar)
                deadline
                    .min(skip_checks.map_or(deadline, |(at, _)| start + Duration::from_millis(at)))
                    .min(
                        feedback
                            .check
                            .map_or(deadline, |at| start + Duration::from_millis(at)),
                    )
                    .min(if revealed {
                        Instant::now() + Duration::from_millis(100)
                    } else {
                        deadline
                    })
                    .min(sound.due().unwrap_or(deadline))
                    .min(voice.due().unwrap_or(deadline))
                    .saturating_duration_since(Instant::now()),
            )?;
        }
    }
}
#[test]
fn hidden_preview() -> Result<()> {
    let ui = Ui::new()?;
    let display = Display {
        width: 1280,
        percent: 100,
        pixels: 1280,
        maximized: false,
    };
    assert!(!changed_screen(
        display,
        Display {
            maximized: true,
            ..display
        }
    ));
    assert!(changed_screen(
        display,
        Display {
            percent: 125,
            ..display
        }
    ));
    let data = Data::fixture(true);
    let mut h = Interaction::default();
    let s = Settings::default();
    let (p, node) = render(&ui, 1280, &s, &data, Time::SAMPLE, &h, 0)?;
    let w = Window::new(&ui, display, 38, p, node, true)?;
    assert!(!w.host.visible());
    for (route, target) in [
        (Route::Wifi, Route::Center),
        (Route::Clock, Route::Clock),
        (Route::App, Route::App),
    ] {
        assert!(!w.event((0, Event::Press(route.key())), &s, &mut h, 0));
        assert_eq!(h.pressed, Some(route));
        w.event((0, Event::Activate(route.key())), &s, &mut h, 0);
        assert_eq!(h.card, Some(target));
        let kind = Panel::Menu(target);
        let content = panel(&ui, kind, &s, &data, &h.player)?;
        let (xy, origin) = place(
            display,
            w.y,
            w.layout.rect(target).ok_or("anchor")?,
            w.layout.height,
            content.size().0,
        );
        assert!(xy[0] >= 0 && xy[0] + content.size().0 as i32 <= 1280);
        let mut popup = Popup::new(&ui, kind, content, xy, origin, display.percent)?;
        let m = resolve(&s, &data, Preset::Snappy, "popup");
        popup.open(m, true)?;
        popup.close(m)?;
        popup.open(m, true)?;
        assert!(!popup.host.visible() && !popup.closing());
        w.event((1, Event::Activate(CARD)), &s, &mut h, 130);
        assert!(h.card.is_none());
    }
    w.event((0, Event::Hover(Some(Route::Song.key()))), &s, &mut h, 210);
    assert!(current(&h, &data, 629).is_none());
    assert!(matches!(current(&h, &data, 630), Some(Panel::Song)));
    w.event((0, Event::Hover(None)), &s, &mut h, 640);
    w.event((1, Event::Hover(Some(CARD))), &s, &mut h, 645);
    assert!(h.song_card(1400));
    for minutes in [15, 30, 60, 0] {
        w.event((1, Event::Activate(867)), &s, &mut h, 1400);
        assert_eq!(h.player.sleep_minutes, minutes);
        assert_eq!(
            h.player.sleep_until,
            (minutes > 0).then_some(1400 + minutes * 60000)
        );
    }
    for open in [true, false] {
        w.event((1, Event::Context(870)), &s, &mut h, 1400);
        assert_eq!(h.player.lyric_menu, open);
        let tree = panel(&ui, Panel::Song, &s, &data, &h.player)?;
        let player = ui.host(Kind::Bar, &tree, 150, false)?;
        assert_eq!(player.layer(870).is_ok(), open);
    }
    assert_eq!(data.lyrics.next_line(72000), Some("Into the blue"));
    w.event((1, Event::Hover(None)), &s, &mut h, 1500);
    assert!(!h.song_card(1860));
    Ok(())
}

/// Control Center: one window size for every page (FLIP inside), the spare room closes
/// the menu, the close ends on the compositor's report and the host is parked and reused.
#[test]
fn cc_room_close_on_done_and_parked_reuse() -> Result<()> {
    use control_center::fixtures::sample;
    let ui = Ui::new()?;
    let s = Settings::default();
    let d = Data::fixture(true);
    let m = resolve(&s, &d, Preset::Snappy, "menus");
    let theme = panels::theme(&s, Route::Center);
    let mut cc = sample();
    cc.open(Page::Center);
    let page =
        |cc: &control_center::state::State| control_center::render::render(&ui, cc, theme, 640);
    let f = page(&cc)?;
    let kind = Panel::Menu(Route::Center);
    let mut p = Popup::new(&ui, kind, room(f.tree.clone(), 640)?, [0, 0], 0.5, 100)?;
    p.room = 640.max(f.tree.size().1);
    p.install(&f)?;
    let extent = p.host.window_extent()?;
    let mut spare = false;
    for next in [Page::Wifi, Page::Calendar, Page::Sound, Page::Center] {
        cc.open(next);
        let f = page(&cc)?;
        p.host.animate_tree(room(f.tree.clone(), 640)?, m)?;
        p.install(&f)?;
        // No page change resizes the window (H-B2-2).
        assert_eq!(p.host.window_extent()?, extent);
        spare |= p.keys.contains(&OUTSIDE);
        assert_eq!(p.keys.contains(&OUTSIDE), p.room > f.tree.size().1);
    }
    assert!(spare, "a short page leaves room that closes the menu");
    p.open(m, true)?;
    p.close(m)?;
    assert!(p.closing() && !p.closed());
    let start = Instant::now();
    while !p.closed() && start.elapsed() < Duration::from_secs(3) {
        Input::pump(&mut [])?;
        if let Some(done) = &p.closing {
            Input::wait(&p.host, done.left().min(Duration::from_millis(20)))?;
        }
    }
    assert!(p.closed() && start.elapsed() < Duration::from_millis(1900));
    let mut parked = None;
    park(&mut parked, Some(p));
    let mut p = parked.take().ok_or("parked")?;
    p.reuse(kind, room(f.tree.clone(), 640)?, [8, 8], 0.3)?;
    assert!(!p.closing() && p.panel.is_none() && p.xy == [8, 8]);
    // Other cards are never parked.
    p.room = 0;
    park(&mut parked, Some(p));
    assert!(parked.is_none());
    Ok(())
}
/// Keep the newest frame of `host`'s proof root at `path` until `ms` have passed
/// (a frame taken mid-animation when `ms` is short). Hidden: nothing shows on screen.
#[cfg(test)]
pub(crate) fn proof_shot(host: &Host, path: &std::path::Path, ms: u64) -> Result<()> {
    let mut observer = glass_ui::diagnostics::Observer::proof(host)?;
    let start = Instant::now();
    let mut saved = false;
    while start.elapsed() < Duration::from_millis(ms) || !saved {
        if start.elapsed() > Duration::from_millis(ms + 2000) {
            return Err("no frame".into());
        }
        Input::pump(&mut [])?;
        Input::wait(host, Duration::from_millis(2))?;
        saved |= observer.save_fixture(path)?;
    }
    Ok(())
}
/// PNGs of key bar states for the owner (C2 motion round). Hidden proof compositor:
/// `C2_SHOTS=<folder> cargo test -p bar -- --ignored c2_shots`.
#[test]
#[ignore = "writes pictures to the C2_SHOTS folder"]
fn c2_shots() -> Result<()> {
    let Ok(dir) = std::env::var("C2_SHOTS") else {
        return Ok(());
    };
    let dir = std::path::Path::new(&dir);
    std::fs::create_dir_all(dir)?;
    let ui = Ui::new_proof()?;
    let s = Settings::default();
    let d = Data::fixture(true);
    let display = Display {
        width: 1280,
        percent: 200,
        pixels: 2560,
        maximized: false,
    };
    // Island activities: rings stroked on the compositor (timer, calendar, download).
    for (name, deck) in [
        ("island-timer", "timer"),
        ("island-calendar", "calendar"),
        ("island-download", "download"),
        ("island-fan", "timer.download.calendar.vpn"),
    ] {
        let mut h = Interaction {
            activities: activities::Deck::preview(deck, 0),
            ..Default::default()
        };
        h.fan = deck.contains('.');
        let (layout, node) = render(&ui, 1280, &s, &d, Time::SAMPLE, &h, 0)?;
        let mut w = Window::new(&ui, display, 0, layout, node, true)?;
        w.fx.apply(&mut w.host, None, &w.layout, &s, &d, &h)?;
        proof_shot(&w.host, &dir.join(format!("{name}.png")), 500)?;
    }
    // Control Center: mid-open (scale 0.92 -> 1 from the anchor) and settled, two pages.
    let m = resolve(&s, &d, Preset::Snappy, "menus");
    let theme = panels::theme(&s, Route::Center);
    let mut cc = control_center::fixtures::sample();
    for (name, page, at) in [
        ("cc-open-mid", Page::Center, 40),
        ("cc-center", Page::Center, 500),
        ("cc-wifi", Page::Wifi, 500),
        ("cc-sound", Page::Sound, 500),
    ] {
        cc.open(page);
        let f = control_center::render::render(&ui, &cc, theme, 640)?;
        let kind = Panel::Menu(Route::Center);
        let mut p = Popup::new(&ui, kind, room(f.tree.clone(), 640)?, [0, 0], 0.8, 200)?;
        p.room = 640.max(f.tree.size().1);
        p.install(&f)?;
        p.open(m, true)?;
        proof_shot(&p.host, &dir.join(format!("{name}.png")), at)?;
    }
    // Song card with lyrics: the karaoke clip mid-line and the seek bar.
    let h = Interaction::default();
    let node = panel(&ui, Panel::Player, &s, &d, &h.player)?;
    let mut p = Popup::new(&ui, Panel::Player, node, [0, 0], 0.5, 200)?;
    p.open(m, true)?;
    let ms = h.player.position_ms(&d);
    karaoke(&ui, &p.host, &d, ms, true, true, m)?;
    proof_shot(&p.host, &dir.join("song-karaoke.png"), 500)?;
    Ok(())
}
#[path = "proof.rs"]
pub mod proof;
#[path = "r11.rs"]
pub mod r11;

/// Bounded, hidden integration check. Only fixed fixtures and a non-writing callback.
pub fn panel_check() -> Result<()> {
    use control_center::{
        fixtures::{PAGES, sample},
        render::render as page_tree,
        ui::Level,
    };
    use glass_sys::memory::Reading;
    use std::io::Write;
    let mut report = std::fs::File::create("v2-panel-check.txt")?;
    writeln!(
        report,
        "INCOMPLETE until END. Fixture-only hidden API timings."
    )?;
    let ui = Ui::new()?;
    let s = Settings::default();
    let d = Data::fixture(true);
    let (layout, tree) = render(&ui, 1440, &s, &d, Time::SAMPLE, &Interaction::default(), 0)?;
    let display = Display {
        width: 1440,
        percent: 200,
        pixels: 2880,
        maximized: false,
    };
    let bar = Window::new(&ui, display, 76, layout, tree, true)?;
    let adapter = bar.host.adapter()?;
    let read = || Reading::capture(&adapter);
    let before = read()?;
    let mut peak = [before.ws, before.commit];
    write!(report, "bar ")?;
    before.write(&mut report)?;
    writeln!(report)?;
    let mut durations = Vec::new();
    let mut cc = sample();
    let motion = |preset, name: &str| resolve(&s, &d, preset, name);
    for step in 0..10 {
        cc.open(Page::Center);
        let t = Instant::now();
        let frame = page_tree(&ui, &cc, panels::theme(&s, Route::Center), 760)?;
        let mut p = Popup::new(
            &ui,
            Panel::Menu(Route::Center),
            frame.tree.clone(),
            [0, 132],
            0.8,
            display.percent,
        )?;
        p.keys = frame.install(&p.host)?;
        p.open(motion(Preset::Snappy, "menus"), true)?;
        p.effects.apply(&p.host, &frame, &cc, None, 30, motion)?;
        if p.host.visible() || bar.host.visible() {
            return Err("visible fixture".into());
        }
        let elapsed = t.elapsed();
        if step == 0 || step == 9 {
            write!(
                report,
                "open={} elapsed_us={} ",
                step + 1,
                elapsed.as_micros()
            )?;
            read()?.write(&mut report)?;
            writeln!(report)?;
        }
        if step == 9 {
            for &page in &PAGES[1..] {
                let a = Action::Open(page);
                cc.dispatch(a, 0, |_| false);
                cc.plans = true;
                cc.busy = true;
                let f = page_tree(&ui, &cc, panels::theme(&s, Route::Center), 760)?;
                p.host
                    .animate_tree(f.tree.clone(), motion(Preset::Default, a.motion()))?;
                p.keys = f.install(&p.host)?;
                p.keys.truncate(f.hits.len());
                p.effects.apply(&p.host, &f, &cc, Some(a), 30, motion)?;
                if page == Page::Sound {
                    let hit = f
                        .hits
                        .iter()
                        .find(|h| matches!(h.action, Action::Level(Level::Sound)))
                        .ok_or("slider")?;
                    for i in 0..=120 {
                        let event = match i {
                            0 => Event::Press(hit.id),
                            120 => Event::Release(hit.id),
                            _ => Event::Drag(hit.id, i, 0),
                        };
                        let x = hit.r.x as f32 + hit.r.w as f32 * i as f32 / 120.;
                        let tick = Instant::now();
                        panels::input(
                            &f,
                            &p.host,
                            x,
                            &event,
                            &mut cc,
                            motion(Preset::Snappy, "menus"),
                            |_| false,
                        )?;
                        durations.push(tick.elapsed().as_nanos());
                    }
                    if cc.data.volume != Some(100) {
                        return Err("track ended short".into());
                    }
                }
                let r = read()?;
                peak[0] = peak[0].max(r.ws);
                peak[1] = peak[1].max(r.commit);
                cc.dispatch(Action::Back, 0, |_| false);
                let back = page_tree(&ui, &cc, panels::theme(&s, Route::Center), 760)?;
                p.host
                    .animate_tree(back.tree.clone(), motion(Preset::Default, "menus"))?;
                p.keys = back.install(&p.host)?;
                p.effects
                    .apply(&p.host, &back, &cc, Some(Action::Back), 30, motion)?;
                Input::pump(&mut [])?;
                p.host.sync_dpi()?;
            }
        }
        let r = read()?;
        peak[0] = peak[0].max(r.ws);
        peak[1] = peak[1].max(r.commit);
        p.close(motion(Preset::Snappy, "menus"))?;
        Input::pump(&mut [])?;
    }
    durations.sort_unstable();
    let p99 = durations
        .get((durations.len() * 99).div_ceil(100).saturating_sub(1))
        .ok_or("no samples")?;
    let end = read()?;
    peak[0] = peak[0].max(end.ws);
    peak[1] = peak[1].max(end.commit);
    write!(report, "end ")?;
    end.write(&mut report)?;
    writeln!(report)?;
    writeln!(
        report,
        "END hidden=true dpi_percent=200 slider_samples={} slider_p99_ns={p99} peak_ws={} peak_commit={} ws_under50={} commit_under50={} displayed_fps=unmeasured",
        durations.len(),
        peak[0],
        peak[1],
        peak[0] <= 50_000_000,
        peak[1] <= 50_000_000
    )?;
    Ok(())
}

#[derive(Default)]
struct PlaybackClock {
    last: u64,
    elapsed: u64,
}
impl PlaybackClock {
    fn tick(&mut self, now: u64, playing: bool) {
        if playing {
            self.elapsed = self.elapsed.saturating_add(now.saturating_sub(self.last));
        }
        self.last = now;
    }
}
#[test]
fn local_resume_advances_only_while_shown_playing() {
    let mut playback_clock = PlaybackClock::default();

    let mut player = draw::Player::default();
    for initial in [false, true] {
        player.toggle = initial;
        playback_clock.tick(100, player.playing(initial));
        player.action(862);
        assert!(player.playing(initial));
        playback_clock.tick(350, player.playing(initial));
        player.action(862);
        playback_clock.tick(800, player.playing(initial));
        assert_eq!(playback_clock.elapsed, 250);
        playback_clock = PlaybackClock::default();
    }
}
#[test]
fn typed_question_without_receiver_reports_offline() {
    use crate::friday::Command;
    let mut deck = activities::Deck::default();
    // Unheard, a typed ask says she is offline instead of doing nothing.
    assert!(deck.friday_unheard(Command::Ask("x".into()), 0));
}
#[test]
fn friday_island_presses_reach_her() -> Result<()> {
    use crate::friday::Command;
    let ui = Ui::new()?;
    let display = Display {
        width: 1440,
        percent: 100,
        pixels: 1440,
        maximized: false,
    };
    let s = Settings::default();
    let data = Data::fixture(false);
    let mut h = Interaction {
        activities: activities::Deck::preview("friday_ask", 0),
        ..Default::default()
    };
    let (p, node) = render(&ui, 1440, &s, &data, Time::SAMPLE, &h, 0)?;
    let w = Window::new(&ui, display, 38, p, node, true)?;
    let base = draw::friday_at(&w.layout).map(|f| f.0);
    assert!(base.is_some(), "FRIDAY's island is showing");
    let base = base.unwrap_or_default();
    // The Ask buttons are hit targets only while she asks.
    assert!(w.keys.contains(&(base + 15)) && w.keys.contains(&(base + 18)));
    w.event((0, Event::Activate(base + 18)), &s, &mut h, 10);
    assert_eq!(h.friday_out.take(), Some(Command::Local(1)));
    // A second press on a stale button does nothing.
    w.event((0, Event::Activate(base + 15)), &s, &mut h, 20);
    assert_eq!(h.friday_out.take(), None);
    // Clicking her island dismisses it and tells her to stop.
    w.event((0, Event::Activate(Route::Song.key())), &s, &mut h, 30);
    assert_eq!(h.friday_out.take(), Some(Command::Cancel(1)));
    let (p, node) = render(&ui, 1440, &s, &data, Time::SAMPLE, &h, 40)?;
    let w = Window::new(&ui, display, 38, p, node, true)?;
    assert!(draw::friday_at(&w.layout).is_none() && !w.keys.contains(&(base + 15)));
    Ok(())
}
#[test]
fn friday_cards_open_results_and_answer_asks() -> Result<()> {
    use crate::friday::{Command, Phase};
    let ui = Ui::new()?;
    let display = Display {
        width: 1440,
        percent: 100,
        pixels: 1440,
        maximized: false,
    };
    let data = Data::fixture(false);
    let window = |s: &Settings, h: &Interaction| -> Result<Window> {
        let (p, node) = render(&ui, 1440, s, &data, Time::SAMPLE, h, 0)?;
        Window::new(&ui, display, 38, p, node, true)
    };
    for pick in ["grow", "below"] {
        let s = config::settings([("friday_answer".into(), pick.into())].into());
        let mut h = Interaction {
            activities: activities::Deck::preview("friday_answer", 0),
            ..Default::default()
        };
        let w = window(&s, &h)?;
        assert!(draw::friday_panel(&w.layout, &h.activities, &s.live.friday).is_none());
        // The first click on her island opens the card and tells her nothing.
        w.event((0, Event::Activate(Route::Song.key())), &s, &mut h, 10);
        assert_eq!(h.friday_out.take(), None);
        let (kind, anchor) =
            draw::friday_panel(&w.layout, &h.activities, &s.live.friday).ok_or("answer card")?;
        assert!(kind == Panel::Friday(Route::Song, false));
        let f = h.activities.friday_now().ok_or("FRIDAY")?;
        let (card, hits) = draw::friday_card(&ui, &s, f, false)?;
        assert_eq!(hits.len(), 4);
        assert!(hits.iter().any(|hit| hit.0 == draw::BUTTON + 7));
        for i in 0..3 {
            assert!(hits.iter().any(|hit| hit.0 == draw::ROW + i));
        }
        let size = card.size();
        let grow = pick == "grow";
        let (xy, pivot) = friday_xy(display, w.y, anchor, w.layout.height, size.0, grow);
        let top = if grow {
            w.y + anchor.y as i32
        } else {
            w.y + w.layout.height as i32 + 6
        };
        assert_eq!(xy[1] + 10, top, "{pick}");
        assert!(xy[0] >= 0 && xy[0] + size.0 as i32 <= 1440 && (0. ..=1.).contains(&pivot));
        // The card's rows are real hit targets in its own hidden host.
        let mut p = Popup::new(&ui, kind, card, xy, pivot, display.percent)?;
        p.keys = hits.iter().map(|h| h.0).chain([CARD]).collect();
        p.host.regions(&hits)?;
        p.open(resolve(&s, &data, Preset::Snappy, "menus"), true)?;
        assert!(!p.host.visible());
        // A row opens that result and closes the card; a stale row does nothing.
        w.event((1, Event::Activate(draw::ROW + 1)), &s, &mut h, 20);
        assert_eq!(h.friday_out.take(), Some(Command::Open(1, 1)));
        assert!(h.activities.friday_now().is_none());
        w.event((1, Event::Activate(draw::ROW)), &s, &mut h, 30);
        assert_eq!(h.friday_out.take(), None);
        // Clicking the island again closes the card and tells her to stop.
        h.activities = activities::Deck::preview("friday_answer", 0);
        w.event((0, Event::Activate(Route::Song.key())), &s, &mut h, 40);
        w.event((1, Event::Activate(CARD)), &s, &mut h, 45);
        assert_eq!(h.friday_out.take(), None, "the card body is not a button");
        w.event((0, Event::Activate(Route::Song.key())), &s, &mut h, 50);
        assert_eq!(h.friday_out.take(), Some(Command::Cancel(1)));
        // Esc on the open card closes it the same way.
        h.activities = activities::Deck::preview("friday_answer", 0);
        w.event((0, Event::Activate(Route::Song.key())), &s, &mut h, 60);
        w.event((1, Event::Close), &s, &mut h, 65);
        assert_eq!(h.friday_out.take(), Some(Command::Cancel(1)));
        assert!(h.activities.friday_now().is_none());
        // A menu over the open card: Esc closes the menu only, and the card comes back.
        h.activities = activities::Deck::preview("friday_answer", 0);
        w.event((0, Event::Activate(Route::Song.key())), &s, &mut h, 70);
        h.card = Some(Route::App);
        w.event((1, Event::Close), &s, &mut h, 75);
        assert!(h.card.is_none() && h.friday_out.is_none() && friday_card_open(&h));
        // A click into another app while the menu covers it closes the card too.
        h.card = Some(Route::App);
        dismissed(&mut h);
        assert_eq!(h.friday_out.take(), Some(Command::Cancel(1)));
        assert!(h.card.is_none() && h.activities.friday_now().is_none());
    }
    // The Ask card (2nd pick): Edit, then a stale Send does nothing.
    let s = config::settings([("friday_ask".into(), "card".into())].into());
    let mut h = Interaction {
        activities: activities::Deck::preview("friday_ask", 0),
        ..Default::default()
    };
    let w = window(&s, &h)?;
    let (kind, _) =
        draw::friday_panel(&w.layout, &h.activities, &s.live.friday).ok_or("ask card")?;
    assert!(kind == Panel::Friday(Route::Song, true));
    w.event((1, Event::Activate(draw::BUTTON + 3)), &s, &mut h, 5);
    assert!(h.friday_out.is_none());
    h.activities.friday(crate::friday::Event::MayRemember(1), 6);
    w.event((1, Event::Activate(draw::BUTTON + 3)), &s, &mut h, 7);
    assert!(h.friday_out.is_none());
    assert_eq!(
        h.activities.friday_now().and_then(|f| f.remember),
        Some(true)
    );
    w.event((1, Event::Activate(draw::BUTTON + 2)), &s, &mut h, 10);
    assert_eq!(h.friday_out.take(), Some(Command::Edit(1)));
    assert_eq!(
        h.activities.friday_now().map(|f| f.phase),
        Some(Phase::Listening)
    );
    w.event((1, Event::Activate(draw::BUTTON)), &s, &mut h, 20);
    assert_eq!(h.friday_out.take(), None);
    h.activities = activities::Deck::preview("friday_ask", 0);
    w.event((1, Event::Activate(draw::BUTTON)), &s, &mut h, 30);
    assert_eq!(h.friday_out.take(), Some(Command::Send(1)));
    for (offset, expected) in [
        (0, Command::RememberSend(1)),
        (1, Command::RememberLocal(1)),
    ] {
        h.activities = activities::Deck::preview("friday_ask", 0);
        h.activities
            .friday(crate::friday::Event::MayRemember(1), 31);
        w.event((1, Event::Activate(draw::BUTTON + 3)), &s, &mut h, 32);
        assert!(h.friday_out.is_none());
        w.event((1, Event::Activate(draw::BUTTON + offset)), &s, &mut h, 32);
        assert_eq!(h.friday_out.take(), Some(expected));
    }
    // The 1st pick keeps the chips in the island and shows no card.
    let s = Settings::default();
    h.activities = activities::Deck::preview("friday_ask", 0);
    let w = window(&s, &h)?;
    assert!(draw::friday_panel(&w.layout, &h.activities, &s.live.friday).is_none());
    Ok(())
}

#[cfg(test)]
mod tint_tests {
    /// A Glass slider move marks the bar for a redraw, and that redraw paints a different plate.
    #[test]
    fn glass_slider_redraws_the_bar() {
        let s = crate::Settings::default();
        let plate = || crate::config::glass_fill(s.bar_wash(), s.wallpaper, s.frosted);
        let (before, seen) = (glass_sys::tint::level(), glass_sys::tint::generation());
        assert!(!super::tinted(seen));
        glass_sys::tint::set(10);
        let thin = plate();
        glass_sys::tint::set(90);
        let thick = plate();
        glass_sys::tint::set(before);
        assert!(super::tinted(seen));
        assert_ne!(thin, thick);
    }
}

fn power_user(route: Route, event: Event, live: bool) -> bool {
    live && route == Route::Logo && matches!(event, Event::Context(_))
}

#[test]
fn only_live_logo_context_opens_power_user() {
    let id = Route::Logo.key();
    assert!(power_user(Route::Logo, Event::Context(id), true));
    assert!(!power_user(Route::Logo, Event::Activate(id), true));
    assert!(!power_user(Route::Logo, Event::Context(id), false));
    assert!(!power_user(
        Route::App,
        Event::Context(Route::App.key()),
        true
    ));
}

#[test]
fn island_call_hover_pin_dismiss_and_end_leave_player_untouched() -> Result<()> {
    let s = Settings::default();
    let mut h = Interaction {
        activities: activities::Deck::preview("call", 0),
        ..Default::default()
    };
    let layout = |h: &Interaction| {
        arrange(
            2880 / 2,
            &s,
            &Data::default(),
            Time::SAMPLE,
            h,
            0,
            |t, _| t.chars().count() as u32 * 7,
        )
    };
    let p = layout(&h)?;
    h.call_peek.hover(true, 10);
    assert_eq!(h.next(10), Some(430));
    assert!(call_card(&mut h, &p, 429).is_none());
    assert!(matches!(
        call_card(&mut h, &p, 430),
        Some((Panel::Call(false), _))
    ));
    assert!(!focused(Panel::Call(false)));
    h.call_peek.hover(false, 440);
    h.call_peek.hover(true, 500);
    assert!(h.call_peek.visible(1000));
    h.call_peek.hover(false, 1001);
    assert!(call_card(&mut h, &p, 1361).is_none());
    h.call_peek.toggle();
    assert!(matches!(
        call_card(&mut h, &p, 1362),
        Some((Panel::Call(true), _))
    ));
    assert!(!h.song_card(1363));
    h.hover = Some(Route::Privacy);
    assert!(call_card(&mut h, &p, 1364).is_none());
    h.hover = None;
    h.pinned = true;
    h.call_peek.toggle();
    h.activities = Default::default();
    let ended = layout(&h)?;
    assert!(call_card(&mut h, &ended, 1400).is_none());
    assert!(h.pinned);
    assert!(!h.call_peek.visible(1400));
    Ok(())
}

#[test]
fn island_call_mute_requires_exact_session_and_shown_state() {
    let mut c = glass_sys::live::Call {
        app: "Meet".into(),
        since: Instant::now(),
        muted: false,
    };
    let shown = Some((c.since, c.muted));
    assert_eq!(call_mute_target(shown, Some(&c)), Some(true));
    c.muted = true;
    assert_eq!(call_mute_target(shown, Some(&c)), None);
    assert_eq!(
        call_mute_target(Some((c.since, c.muted)), Some(&c)),
        Some(false)
    );
    c.muted = false;
    c.since += Duration::from_secs(1);
    assert_eq!(call_mute_target(shown, Some(&c)), None);
    assert_eq!(call_mute_target(shown, None), None);
}

#[test]
fn island_midnight_preserves_open_day_and_rolls_over_root() {
    use control_center::{calendar::Date, grid::Grid, state::State};
    let old = Date::new(2026, 12, 31);
    let new = Date::new(2027, 1, 1);
    for detail in [true, false] {
        let mut cc = State::new(Grid::parse(""), old);
        cc.open(Page::Calendar);
        if detail {
            cc.dispatch(Action::Date(old), 0, |_| panic!());
        }
        sync_today(&mut cc, new);
        assert_eq!(cc.today, new);
        assert_eq!(cc.calendar.selected, if detail { old } else { new });
    }
}
