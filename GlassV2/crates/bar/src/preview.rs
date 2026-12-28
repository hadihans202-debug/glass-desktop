//! Attended side-by-side preview. No appbar, shell replacement or system actions.
use crate::{
    animations::{Effects, redraw_motion, resolve},
    draw::{Panel, panel, render},
    live::{Sources, clock},
    *,
};
use glass_sys::error_log::Call as _;
use glass_sys::presenter;
use glass_sys::preview::{self, Display};
use glass_sys::tint::AppLook;
use glass_sys::when_done;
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
/// A skip still waits for its song. The new song empties the notice, but the polling runs on,
/// so without this the next press would say "Requesting" at once.
fn skip_waits(notice: &str) -> bool {
    matches!(notice, "Next track" | "Previous track")
}
#[test]
fn only_a_skip_still_waiting_is_called_slow() {
    assert!(skip_waits("Next track") && skip_waits("Previous track"));
    assert!(!skip_waits("") && !skip_waits("Play or pause"));
}
fn sync_today(cc: &mut control_center::state::State, today: control_center::calendar::Date) {
    if cc.today != today && cc.calendar.selected == cc.today && !cc.back() {
        cc.calendar.selected = today
    }
    cc.today = today;
}
/// Steam's downloads are read only while the island would show them.
fn steam_wanted(s: &Settings) -> bool {
    s.live.enabled(activities::Kind::Download)
        && s.options.get("steam_downloads").is_none_or(|v| v != "0")
}
/// Wheel on the sound or battery icon: notches become volume / brightness steps.
#[derive(Default)]
struct LevelWheel {
    icon: usize,
    rest: i32,
}
impl LevelWheel {
    /// None: not a level icon (the event goes on). Some(None): taken, no whole step yet.
    /// Whole steps in this turn (`unit` wheel units each), keeping the rest (None: none yet).
    fn steps(&mut self, id: usize, delta: i16, unit: i32) -> Option<i8> {
        let delta = i32::from(delta);
        if self.icon != id || self.rest.signum() * delta.signum() < 0 {
            self.rest = 0;
        }
        self.icon = id;
        self.rest += delta;
        let steps = (self.rest / unit).clamp(-100, 100) as i8;
        self.rest %= unit;
        (steps != 0).then_some(steps)
    }
    fn turn(&mut self, id: usize, delta: i16) -> Option<Option<glass_sys::controls::Command>> {
        use glass_sys::controls::Command;
        let sound = id == Route::Sound.key();
        if !sound && id != Route::Battery.key() {
            return None;
        }
        // 120 a notch: 2 % of volume (V1), 5 % of brightness.
        let unit = if sound { 60 } else { 24 };
        Some(self.steps(id, delta, unit).map(|steps| {
            if sound {
                Command::VolumeStep(steps)
            } else {
                Command::BrightnessStep(steps)
            }
        }))
    }
}
/// The level icon a wheel turn over `id` steps: the pill showing only music is volume (V1).
fn wheel_icon(layout: &Placement, id: usize) -> usize {
    if id == Route::Song.key() && layout.music.w > 0 && layout.alternate().is_none() {
        Route::Sound.key()
    } else {
        id
    }
}
/// What a click on an island pill opens, when it does more than act on the deck (V1 Tap / cards).
enum Opens {
    Menu(Route),
    Out(Outside),
}
fn pill_opens(kind: activities::Kind) -> Option<Opens> {
    use activities::Kind::*;
    Some(match kind {
        Charging | Battery => Opens::Menu(Route::Battery),
        Bluetooth | Earbuds => Opens::Menu(Route::Sound),
        Vpn | Hotspot => Opens::Menu(Route::Wifi),
        // (With a call link it opens that instead.)
        Calendar => Opens::Menu(Route::Clock),
        Rain => Opens::Out(Outside::Weather),
        Copied => Opens::Out(Outside::Clipboard),
        _ => return None,
    })
}
/// The AI helper's pill or bubble, if that is what stands at `id`.
fn helper_at(p: &Placement, id: usize) -> Option<activities::Kind> {
    let item = if id == Route::Song.key() {
        p.alternate()?
    } else {
        p.items
            .get(id.checked_sub(129).filter(|i| (1..=7).contains(i))?)?
    };
    (item.kind == activities::Kind::Ai).then_some(item.kind)
}
/// The recording card's two buttons.
fn recording_button(button: usize) -> Option<Outside> {
    [Outside::StopRecording, Outside::RecordingFolder]
        .get(button)
        .cloned()
}
/// What a click asked for outside the bar. Nothing opens over a game.
fn open_outside(out: Outside, fixture: bool) {
    use glass_sys::{island_actions, widget_data::WidgetLink};
    if fixture || glass_sys::desktop::game_holds_screen() || glass_sys::desktop::game_foreground() {
        return;
    }
    match out {
        Outside::Join(link) => _ = glass_sys::agenda::open_invitation(&link),
        Outside::Clipboard => _ = island_actions::open_clipboard_history(),
        Outside::CopyWindow => _ = island_actions::show_copy_window(),
        Outside::Steam => _ = island_actions::open_downloads(island_actions::Store::Steam),
        Outside::Epic => _ = glass_sys::epic::open_launcher(),
        Outside::Helper(window) => _ = glass_sys::ai_door::bring(window),
        Outside::StopRecording => _ = island_actions::sharex(island_actions::ShareX::StopRecording),
        Outside::RecordingFolder => _ = island_actions::sharex(island_actions::ShareX::OpenFolder),
        Outside::Clock => _ = WidgetLink::Clock.open(),
        Outside::Weather => _ = WidgetLink::Weather.open(),
        Outside::Downloads => _ = WidgetLink::Downloads.open(),
        // Selects the file in Explorer; never invokes its default verb.
        Outside::Reveal(path) => _ = glass_sys::search::reveal(&path),
    }
}
/// Only the sound meter is due: read it and keep waiting, without waking the whole bar loop.
fn meter_only(now: Instant, meter: Option<Instant>, other: Instant) -> bool {
    meter.is_some_and(|m| m < other && now >= m && now < other)
}
/// Whether this pass closes what the bar opened.
/// An empty bar click always closes; lost focus does unless a tray icon's menu has it or the
/// press that took it is `on_bar`, on something there: that click then says what happens
/// (closing first took the hover, the pinned icons and the click with it).
fn dismisses(empty: bool, tray_held: bool, lost: bool, on_bar: bool) -> bool {
    empty || (lost && !tray_held && !on_bar)
}
/// The pointer (screen px) is on something of the bar that takes clicks.
fn on_target(layout: &Placement, at: [i32; 2], y: i32, percent: u32) -> bool {
    let dip = |v: i32| u32::try_from(v).ok().map(|v| v * 100 / percent.max(1));
    let (Some(x), Some(y)) = (dip(at[0]), dip(at[1] - y)) else {
        return false;
    };
    layout.at(x, y).is_some() || layout.tray.iter().any(|b| b.contains(x, y))
}
/// Windows gives the front to the bar when a click on it takes it from an open card, or when
/// the window in front closes: typing would then reach nobody. Once per time it happens, an
/// idle bar hands it to the app under it.
fn hands_back(ours: bool, idle: bool, handed: &mut bool) -> bool {
    if !ours {
        *handed = false;
    }
    let now = ours && idle && !*handed;
    *handed |= now;
    now
}
/// The bar's rim shows the wallpaper while no app window lies under the bar. Looked at only
/// after windows moved, at most every 100 ms while they do, and once more when they rest.
#[derive(Default)]
struct Rim {
    clear: bool,
    moved: u64,
    looked: u64,
    due: Option<u64>,
    /// The wallpaper's strip has arrived.
    ready: bool,
}
impl Rim {
    fn moved(&mut self, now: u64) {
        self.moved = now;
        let next = now.max(self.looked + 100);
        self.due = Some(self.due.map_or(next, |due| due.min(next)));
    }
    /// True when the answer changed.
    fn look(&mut self, now: u64, covered: impl FnOnce() -> bool) -> bool {
        if self.due.is_none_or(|due| now < due) {
            return false;
        }
        self.looked = now;
        let before = self.clear;
        self.due = match glass_ui::backing_step(covered(), Duration::from_millis(now - self.moved))
        {
            glass_ui::Backing::Hide => {
                self.clear = false;
                None
            }
            glass_ui::Backing::Show => {
                self.clear = true;
                None
            }
            glass_ui::Backing::Wait(rest) => Some(now + (rest.as_millis() as u64).max(1)),
        };
        self.clear != before
    }
}
/// The tone of the bar from the wallpaper under it; solid black (OLED) always wears white.
fn bar_tone(s: &Settings, display: Display) -> glass_ui::Tone {
    if config::black(&s.options) {
        return glass_ui::tone(glass_ui::Behind::Black, glass_ui::Tone::Dark);
    }
    let y = display.preview_y(s.height(false));
    let h = (s.height(false) * display.percent / 100) as i32;
    glass_ui::wall_tone([0, y, display.pixels, h])
}
/// A new card's tone from what it opens over (its glass, without the 10 DIP around it). Tests
/// never look at the screen.
fn card_tone(xy: [i32; 2], size: (u32, u32), percent: u32) -> glass_ui::Tone {
    if cfg!(test) {
        return glass_ui::Tone::windows();
    }
    let px = |v: u32| ((v * percent + 50) / 100) as i32;
    let [w, h] = [size.0, size.1].map(|v| px(v.saturating_sub(20)));
    glass_ui::tone_at(
        [xy[0] + px(10), xy[1] + px(10), w, h],
        percent as f32 / 100.,
    )
}
#[test]
fn a_press_on_the_bar_answers_itself_when_it_takes_the_menus_focus() -> Result<()> {
    let s = config::settings([("bar_tray".to_owned(), "always".to_owned())].into());
    let icon = |n: usize| glass_sys::controls::tray::Icon {
        key: n.to_string(),
        tip: String::new(),
        exe: format!("{n}.exe"),
        image: None,
        inverted: None,
    };
    let d = Data {
        tray: (0..2).map(icon).collect(),
        overflow: true,
        ..Default::default()
    };
    let p = arrange(
        1440,
        &s,
        &d,
        Time::SAMPLE,
        &Interaction::default(),
        0,
        |t, _| t.len() as u32 * 7,
    )?;
    let mid = |r: Rect| [(r.x + r.w / 2) as i32 * 2, (r.y + r.h / 2) as i32 * 2];
    let clock = p.rect(Route::Clock).ok_or("clock")?;
    assert!(on_target(&p, mid(clock), 0, 200));
    let pinned = *p.tray.first().ok_or("pinned icon")?;
    assert!(on_target(&p, mid(pinned), 0, 200));
    assert!(
        !on_target(&p, [mid(pinned)[0], 900], 0, 200),
        "below the bar"
    );
    assert!(!on_target(&p, [-5, -5], 0, 200));
    // Between the islands: an empty spot closes what is open.
    let gap = (p.music.end() + p.right.x.min(p.tray[0].x)) as i32;
    assert!(!on_target(&p, [gap, 20], 0, 200));
    Ok(())
}
#[test]
fn an_idle_bar_hands_the_front_back_once() {
    let mut handed = false;
    assert!(!hands_back(true, false, &mut handed), "a card is open");
    assert!(hands_back(true, true, &mut handed));
    assert!(
        !hands_back(true, true, &mut handed),
        "no app took it: ask no more"
    );
    assert!(!hands_back(false, true, &mut handed));
    assert!(hands_back(true, true, &mut handed), "the next time");
}
#[test]
fn the_bar_rim_looks_under_itself_only_when_windows_moved() {
    let mut rim = Rim::default();
    let idle = |rim: &mut Rim, now| rim.look(now, || panic!("nothing moved"));
    assert!(!idle(&mut rim, 5000));
    rim.moved(10_000);
    assert!(!rim.look(10_000, || false), "still moving");
    assert_eq!(rim.due, Some(10_300));
    rim.moved(10_016);
    assert_eq!(rim.due, Some(10_100), "at most every 100 ms");
    assert!(!rim.look(10_100, || false));
    assert!(rim.look(10_400, || false) && rim.clear);
    assert_eq!(rim.due, None, "at rest nothing is due");
    assert!(!idle(&mut rim, 90_000));
    rim.moved(90_000);
    assert!(rim.look(90_000, || true) && !rim.clear, "covered: at once");
    assert_eq!(rim.due, None);
}
/// An app menu hangs under the title clicked (`title`), else under the app's name.
fn menu_anchor(layout: &Placement, route: Route, title: Option<usize>) -> Option<Rect> {
    if matches!(route, Route::App | Route::AppGlass)
        && let Some(pill) = layout.rect(Route::App)
    {
        let title = title.filter(|_| route == Route::App);
        let titles = &layout.menu_bounds;
        return Some(match title {
            Some(i) => titles.get(i).copied().unwrap_or(pill),
            None => Rect {
                w: titles
                    .first()
                    .map_or(pill.w, |b| b.x.saturating_sub(pill.x)),
                ..pill
            },
        });
    }
    crate::anchor(layout, route)
}
/// An inline tray icon leaves the bar only when dropped below it (`y` from the bar's top).
fn inline_unpin(y: f32, bar: u32) -> bool {
    y >= bar as f32
}
/// A More icons tile is pinned only when dropped on the bar: the menu's window starts 4 DIP
/// above the bar's lower edge.
fn panel_pin(y: f32) -> bool {
    y < 4.
}
fn released_on(r: control_center::ui::Rect, at: [f32; 2], scroll: u32) -> bool {
    let (x, y) = (at[0], at[1] + scroll as f32);
    x >= r.x as f32 && x < (r.x + r.w) as f32 && y >= r.y as f32 && y < (r.y + r.h) as f32
}
/// The Confirm page's buttons the little lid holds back.
fn shuts_down(action: Action) -> bool {
    use glass_sys::controls::Power;
    matches!(
        action,
        Action::Power(Power::ShutDown | Power::UpdateShutDown)
    )
}
/// A wheel turn over a slider, 5 % a notch (a touchpad's small steps add up): the pointer x
/// that stands for the new level. None: not a slider. Some(None): no whole step yet.
fn slider_wheel(
    wheel: &mut LevelWheel,
    cc: &control_center::state::State,
    hit: control_center::ui::Hit,
    delta: i16,
) -> Option<Option<f32>> {
    let Action::Level(level) = hit.action else {
        return None;
    };
    let value = panels::level_value(cc, level)?;
    Some(wheel.steps(hit.id, delta, 24).map(|steps| {
        let new = (i16::from(value) + i16::from(steps)).clamp(0, 100);
        hit.r.x as f32 + hit.r.w as f32 * f32::from(new) / 100.
    }))
}
/// A new tray list waits out a pass with an event: the click's index is the painted list's.
/// The bar is over a game for the Windows key: whether the pointer is on it or its open card.
fn pointer_on_ui(at: Option<[i32; 2]>, width: i32, bar: i32, card: Option<[i32; 4]>) -> bool {
    let Some([x, y]) = at else {
        return false;
    };
    ((0..width).contains(&x) && (0..=bar).contains(&y))
        || card.is_some_and(|[l, t, w, h]| (l..l + w).contains(&x) && (t..t + h).contains(&y))
}
/// Settings "bar_winkey" (on unless said otherwise).
fn winkey(options: &std::collections::BTreeMap<String, String>) -> bool {
    options.get("bar_winkey").is_none_or(|v| v != "0")
}
const WIFI_STEP_MS: u64 = 150;
/// The bar is over a game (Windows key): glass-ui and glass-sys open their two narrow gates
/// only while it shows, and they shut with the loop however it ends.
#[derive(Default)]
struct OverGame(bool);
impl OverGame {
    fn set(&mut self, on: bool) {
        if self.0 != on {
            self.0 = on;
            glass_ui::allow_over_game(on);
            glass_sys::desktop::set_over_game(on);
        }
    }
}
impl Drop for OverGame {
    fn drop(&mut self) {
        self.set(false)
    }
}
/// Alive 16: how many Wi-Fi arcs show `ms` after connecting (0: the full, resting icon).
fn wifi_step(ms: u64) -> u8 {
    match ms / WIFI_STEP_MS {
        0 => 1,
        1 => 2,
        _ => 0,
    }
}
/// Alive 16: the radio went from "not connected" to connected.
fn connected(last: &mut Option<bool>, now: Option<bool>) -> bool {
    now.is_some() && std::mem::replace(last, now) == Some(false) && now == Some(true)
}
/// Alive 19: when each of `count` bar items starts to rise.
pub(crate) fn rise_delay(i: usize, count: usize) -> f32 {
    // 30 ms apart, the whole stagger at most 350 ms (as the Dock's icons).
    (i as f32 * 30.).min(i as f32 * 350. / count.saturating_sub(1).max(1) as f32)
}
/// Item 47: the dragged "More icons" tile and how faint it is.
fn drag_dim(input: Event, dragged: Option<usize>) -> Option<(usize, f32)> {
    match input {
        Event::Drag(id, ..) if dragged != Some(id) => Some((id, 0.4)),
        Event::Release(id) if dragged == Some(id) => Some((id, 1.)),
        Event::Cancel => dragged.map(|id| (id, 1.)),
        _ => None,
    }
}
#[test]
fn the_peek_knows_the_pointer_on_the_bar_or_its_card() {
    let card = Some([100, 90, 300, 200]);
    assert!(pointer_on_ui(Some([500, 0]), 2880, 76, None));
    assert!(pointer_on_ui(Some([500, 76]), 2880, 76, None));
    assert!(!pointer_on_ui(Some([500, 77]), 2880, 76, None));
    assert!(!pointer_on_ui(Some([3000, 5]), 2880, 76, None));
    assert!(pointer_on_ui(Some([150, 250]), 2880, 76, card));
    assert!(!pointer_on_ui(Some([99, 250]), 2880, 76, card));
    assert!(!pointer_on_ui(None, 2880, 76, card));
}
#[test]
fn the_windows_key_bar_is_on_unless_switched_off() {
    let mut o = std::collections::BTreeMap::new();
    assert!(winkey(&o));
    o.insert("bar_winkey".into(), "0".into());
    assert!(!winkey(&o));
}
#[test]
fn wifi_arcs_step_once_on_a_connect_only() {
    assert_eq!([0, 149, 150, 299, 300].map(wifi_step), [1, 1, 2, 2, 0]);
    let mut last = None;
    assert!(!connected(&mut last, Some(true)), "start-up is no connect");
    assert!(!connected(&mut last, Some(false)));
    assert!(
        !connected(&mut last, None),
        "searching keeps the last answer"
    );
    assert!(connected(&mut last, Some(true)));
    assert!(!connected(&mut last, Some(true)));
}
#[test]
fn bar_icons_rise_left_to_right_within_the_stagger() {
    assert_eq!([0, 1, 2].map(|i| rise_delay(i, 5)), [0., 30., 60.]);
    assert_eq!(rise_delay(29, 30), 350.);
}
#[test]
fn a_dragged_more_icons_tile_is_faint_until_let_go() {
    assert_eq!(drag_dim(Event::Drag(7, 9, 0), None), Some((7, 0.4)));
    assert_eq!(drag_dim(Event::Release(7), Some(7)), Some((7, 1.)));
    assert_eq!(drag_dim(Event::Cancel, Some(7)), Some((7, 1.)));
    assert_eq!(drag_dim(Event::Release(7), None), None);
}
/// `deadline` draws the bar again; the look for ShareX's picker each second only wakes the loop.
/// Nothing to draw yet: the feed has said nothing and the bar is younger than 1.5 s.
fn first_wait(known: bool, now: u64) -> bool {
    !known && now < 1500
}
#[test]
fn a_new_bar_waits_for_its_first_reading() {
    assert!(first_wait(false, 0));
    assert!(!first_wait(false, 1500));
    assert!(!first_wait(true, 0));
    let source = include_str!("preview.rs").replace("\r\n", "\n");
    let run = &source[source.find("\npub fn run(").expect("run")..];
    let run = &run[..run.find("\n}\n").expect("end")];
    assert!(run.contains("let redraw = !waits_first"));
    assert!(run.contains("deadline = start + Duration::from_millis(1500);"));
}
/// Every decoration in the loop is left out when it fails, never a reason to end the bar.
#[test]
fn no_decoration_can_end_the_bar() {
    let source = include_str!("preview.rs").replace("\r\n", "\n");
    let run = &source[source.find("\npub fn run(").expect("run")..];
    let run = &run[..run.find("\n}\n").expect("end")];
    for call in [
        "squash_keys(",
        "animations::rise(",
        "animations::slide(",
        "animations::pour(",
        "animations::rim(",
        "arrive(draw::",
        "gleam_sweep(",
        "charge_card::drift(",
        "ask_card::ring(",
        "phone_card::ring(",
        "apply_level(",
        "apply_call(",
        "fx.apply(",
        ".apply(&p.host,",
    ] {
        let mut found = 0;
        for (at, _) in run.match_indices(call) {
            found += 1;
            // Inside an `adorn(` whose bracket is still open here.
            let open = run[..at].rfind("adorn(").is_some_and(|from| {
                let depth = run[from..at].chars().fold(0, |d, c| match c {
                    '(' => d + 1,
                    ')' => d - 1,
                    _ => d,
                });
                depth > 0
            });
            assert!(open, "{call} outside adorn");
        }
        assert!(found > 0, "{call} gone");
    }
}
#[test]
fn the_look_for_a_picker_never_redraws_the_bar() {
    let source = include_str!("preview.rs").replace("\r\n", "\n");
    let run = &source[source.find("\npub fn run(").expect("run")..];
    let run = &run[..run.find("\n}\n").expect("end")];
    let sets = |v: &&str| v.trim_start().starts_with("deadline = ");
    assert!(run.lines().filter(sets).count() > 1);
    assert!(!run.lines().filter(sets).any(|v| v.contains("picker")));
    assert!(run.contains("other = other.min(Instant::now() + picker.wait());"));
}
#[test]
fn the_peek_is_wired_into_the_bar_loop() {
    let source = include_str!("preview.rs").replace("\r\n", "\n");
    let run = &source[source.find("\npub fn run(").expect("run")..];
    let run = &run[..run.find("\n}\n").expect("end")];
    for call in [
        "desktop::peek(",
        "over.set(",
        "let locked = blocked && !peek;",
        "w.host.device_lost()",
        "worker.set_live(cc.live && !locked)",
        "leaving = None;\n                h = Interaction",
        "parked.is_none()\n                    && !peek",
        "brightness::subscribe(",
        "PointerWake::new(",
        "other_app_front(",
        "tray::hover(",
        "drag_dim(",
    ] {
        assert!(run.contains(call), "{call}");
    }
}
fn takes_tray(changed: bool, event: bool) -> bool {
    changed && !event
}
/// A seek drag ends without a release when the card goes or the capture is lost.
fn seek_abandoned(card_open: bool, event: Option<(usize, Event)>) -> bool {
    !card_open || matches!(event, Some((1, Event::Cancel)))
}
/// The volume or mute moved (keys, another app): an open panel reads itself again.
fn follows_volume<T: PartialEq>(shown: T, now: T, panel_open: bool, held: bool) -> bool {
    panel_open && !held && shown != now
}
#[test]
fn a_seek_drag_with_no_release_is_dropped() {
    assert!(seek_abandoned(true, Some((1, Event::Cancel))));
    assert!(seek_abandoned(false, None), "the card closed");
    assert!(!seek_abandoned(true, Some((1, Event::Drag(866, 9, 0)))));
    assert!(!seek_abandoned(true, None));
}
#[test]
fn an_open_panel_follows_the_volume_keys() {
    assert!(follows_volume(Some(10), Some(12), true, false));
    assert!(!follows_volume(Some(10), Some(10), true, false));
    // A mute alone too: the level stays.
    assert!(follows_volume(
        (Some(10), false),
        (Some(10), true),
        true,
        false
    ));
    let source = include_str!("preview.rs");
    assert!(source.contains(concat!("follows_volume(level(&d), ", "level(&new)")));
    assert!(!follows_volume(Some(10), Some(12), false, false));
    assert!(
        !follows_volume(Some(10), Some(12), true, true),
        "its own drag"
    );
}
/// A switch that is on unless it was turned off.
fn on(s: &Settings, key: &str) -> bool {
    !matches!(
        s.options.get(key).map(String::as_str),
        Some("0" | "false" | "off")
    )
}
/// Presenter mode in the Control Center: its tile, and the player tile with nothing private
/// (its buttons still work; with no song there is still no tile).
fn cc_presents(cc: &mut control_center::state::State, presenting: bool) {
    // A preview's tile is its own.
    if cc.live {
        cc.presenting = presenting;
    }
    if presenting && !cc.song.is_empty() {
        cc.song = "Music".into();
        cc.artist.clear();
        cc.cover = None;
    }
}
#[test]
fn the_presenter_signal_is_taken_and_hides_everything() {
    // A signal nobody takes would keep the Notification Center's loop awake for good.
    let center = include_str!("center/mod.rs");
    let taken = center.split("if let Some(k) = &presenter_key {").nth(1);
    assert!(taken.is_some_and(|v| v.trim_start().starts_with("k.requested();")));
    assert!(center.contains("|| feed::sharing() || presenting;"));
}
#[test]
fn presenting_drops_an_eye_break() {
    let after = include_str!("preview.rs")
        .split(concat!("if r == glass_sys::live::Request::", "EyeBreak"))
        .nth(1);
    let when = after.and_then(|v| v.split("continue;").next());
    assert!(when.is_some_and(|v| v.contains("|| presenter::active()")));
}
#[test]
fn presenting_leaves_no_song_in_the_control_center() {
    let mut cc = control_center::fixtures::sample();
    cc.live = true;
    let song = cc.song.clone();
    cc_presents(&mut cc, false);
    assert!(cc.song == song && cc.cover.is_some() && !cc.presenting);
    cc_presents(&mut cc, true);
    assert!(cc.presenting && cc.song == "Music" && cc.artist.is_empty() && cc.cover.is_none());
    cc.song.clear();
    cc_presents(&mut cc, true);
    assert!(cc.song.is_empty(), "no song, no tile");
}
/// Whether card buttons get the press feel on this card.
fn card_press(kind: Panel, song_card: bool) -> bool {
    match kind {
        Panel::Player | Panel::Song => song_card,
        Panel::Shelf
        | Panel::Friday(..)
        | Panel::Clock(_)
        | Panel::Closing(_)
        | Panel::Charge
        | Panel::Mirror
        | Panel::Ask
        | Panel::Phone
        | Panel::Menu(Route::Privacy) => true,
        _ => false,
    }
}
fn tile_click(event: Option<(usize, Event)>, card: Option<Panel>) -> Option<(usize, Event)> {
    match event {
        Some((1, Event::Activate(id))) if matches!(card, Some(Panel::Song | Panel::Player)) => {
            Some((1, Event::Activate(crate::listening::canonical(id))))
        }
        e => e,
    }
}
#[test]
fn a_tools_tile_acts_as_the_button_it_stands_for() {
    let tile = Some((1, Event::Activate(1880)));
    let button = Some((1, Event::Activate(880)));
    assert_eq!(tile_click(tile, Some(Panel::Song)), button);
    assert_eq!(tile_click(tile, Some(Panel::Player)), button);
    assert_eq!(tile_click(tile, Some(Panel::Shelf)), tile);
    assert_eq!(
        tile_click(Some((0, Event::Activate(1880))), Some(Panel::Song)),
        Some((0, Event::Activate(1880)))
    );
    assert!(include_str!("preview.rs").contains(concat!("event = tile_", "click(event")));
}
/// The island's next tick. With the screen off only the running timer's end matters.
fn island_wake(deck: &activities::Deck, now: u64, dark: bool) -> Option<u64> {
    if dark {
        deck.timer_end(now)
    } else {
        deck.next(now)
    }
}
/// The layer a press on card target `id` moves, and its depth (None: the engine's depth).
/// `line` is the box of the lyric line on show.
fn press_target(id: usize, menu: bool, line: Option<usize>) -> Option<(usize, Option<f32>)> {
    match id {
        CARD | 866 => None,
        860..=864 => Some((id, Some(0.85))),
        870..=875 if !menu => line.map(|key| (key, None)),
        _ => Some((id, None)),
    }
}
/// When the card's lyrics need the next redraw, ms from now (None: nothing to draw).
fn lyric_wake(d: &Data, p: &draw::Player, enabled: bool, dark: bool) -> Option<u64> {
    (!dark).then(|| {
        if enabled && d.lyrics.is_loaded() {
            d.lyrics.next_change(p.lyric_ms(d), 1000).max(8)
        } else {
            1000
        }
    })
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
    // A clicked card stays while its call lasts; the hover peek only while the call is in front.
    let there = if h.call_peek == CallPeek::Pinned {
        layout.music.w > 0
            && layout
                .items
                .iter()
                .any(|i| i.kind == activities::Kind::Call)
    } else {
        call_front(layout)
    };
    if !there || h.card.is_some() || h.hover == Some(Route::Privacy) {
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
    if h.hover == Some(Route::Privacy) && !h.no_tip {
        return Some(Panel::Tip(Route::Privacy));
    }
    if h.song_card(now) && !d.title.is_empty() {
        return Some(if h.pinned { Panel::Player } else { Panel::Song });
    }
    if h.no_tip {
        return None;
    }
    if h.tray_hover.is_some_and(|i| i < d.tray.len()) && now >= h.tray_since + 420 {
        // Item 50: an app that draws its own tip gets no second one from us.
        return (!h.tray_own).then_some(Panel::Tip(Route::Tray));
    }
    h.hover
        .filter(|&r| {
            (r.status() || r == Route::Grab || r == Route::Focus && d.focus.is_some())
                && now >= h.entered + 420
        })
        .map(Panel::Tip)
}
/// Half the widest tooltip (DIP).
const TIP_REACH: u32 = 160;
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
        Panel::Menu(_)
            | Panel::Player
            | Panel::Friday(_, false)
            | Panel::Shelf
            | Panel::Call(true)
            | Panel::Clock(_)
            | Panel::Closing(true)
            | Panel::Mirror
    )
}
/// `to` is the hover card `from`, pinned: the same picture.
fn pins(from: Panel, to: Panel) -> bool {
    matches!(
        (from, to),
        (Panel::Song, Panel::Player)
            | (Panel::Call(false), Panel::Call(true))
            | (Panel::Closing(false), Panel::Closing(true))
    )
}
// The hover host is WS_EX_NOACTIVATE. Promote via current() so `Popup::pin`
// takes the focus loan only after an explicit click.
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
/// "Island opens in layers": a part's step. Art first, then the names, then the rest; the
/// equaliser only fades (its transform belongs to its loop).
fn layer_of(id: usize) -> u8 {
    match id {
        846..=848 | 854 | 855 | draw::SHINE_CLIP => 0,
        851..=853 | 885 => 1,
        id if (draw::EQ..draw::EQ + crate::animations::BAR_PERIODS.len()).contains(&id) => 1,
        _ => 2,
    }
}
/// A new song card's parts arrive one step apart. Returns how many moved: none when the
/// switch or the card's own opening motion is off.
fn island_layers(
    host: &Host,
    card: &Node,
    motion: glass_ui::Motion,
    pop: glass_ui::Motion,
) -> Result<usize> {
    if !motion.live || motion.instant || !pop.live {
        return Ok(0);
    }
    let mut moved = 0;
    let plate = card.children().iter().find(|n| n.key() == Some(849));
    for id in plate
        .iter()
        .flat_map(|p| p.children())
        .filter_map(Node::key)
    {
        if host.layer(id).is_err() {
            continue;
        }
        let step = layer_of(id);
        let eq = id >= draw::EQ && id < draw::EQ + crate::animations::BAR_PERIODS.len();
        let from = glass_ui::Appear {
            ms: 220.,
            delay: 45. * step as f32,
            offset: [0., if eq { 0. } else { 8. }],
            scale: if step == 0 { 0.97 } else { 1. },
            curve: glass_ui::Curve::Out,
        };
        host.transition(id, from, false, motion)?;
        moved += 1;
    }
    Ok(moved)
}
/// "Album art": the old cover stays until the new one is decoded (a new track arrives
/// with none, or with the old picture still), then the cover turns over.
#[derive(Default)]
struct Cover {
    /// Player, title, artist.
    track: (String, String, String),
    shown: Option<Image>,
    accent: Option<u32>,
    /// What the player really says, for when the wait runs out.
    latest: (Option<Image>, Option<u32>),
    /// Waiting for the new cover until then (ms).
    until: Option<u64>,
    /// When "Previous" was last sent: that change turns back.
    previous: Option<u64>,
    forward: bool,
    /// Turn at the next redraw, this way.
    turn: Option<bool>,
}
const COVER_WAIT_MS: u64 = 1_200;
/// How long the song on screen stays when the player reports `new` (ms): a gap between two
/// songs, or another player whose cover is not decoded yet (some 50 ms after the title).
fn song_stays(old: &Data, new: &Data) -> Option<u64> {
    if old.title.is_empty() {
        None
    } else if new.title.is_empty() {
        Some(1000)
    } else {
        (new.media_id != old.media_id && new.artwork.is_none()).then_some(300)
    }
}
#[test]
fn another_players_song_waits_for_its_cover() {
    let song = |player: &str, title: &str, cover: bool| {
        let mut d = Data::fixture(true);
        (d.media_id, d.title) = (player.into(), title.into());
        d.artwork = cover.then(|| Image {
            width: 1,
            height: 1,
            pixels: vec![1; 4].into(),
        });
        d
    };
    let old = song("a", "one", true);
    let stays = |new| song_stays(&old, &new);
    assert_eq!(stays(song("b", "two", false)), Some(300));
    assert_eq!(stays(song("b", "two", true)), None);
    assert_eq!(stays(song("a", "two", false)), None, "that is Cover's job");
    assert_eq!(stays(song("b", "", false)), Some(1000));
    assert_eq!(
        song_stays(&song("a", "", false), &song("b", "two", false)),
        None
    );
}
impl Cover {
    /// Every snapshot passes through here; `on` is the switch with its motion live.
    fn read(&mut self, d: &mut Data, on: bool, now: u64) {
        let new_track = self.track.1 != d.title || self.track.2 != d.artist;
        // (Also with the turn switched off: the words slide by it.)
        if new_track {
            self.forward = self.previous.take().is_none_or(|at| now > at + 3_000);
        }
        if !on || self.track.0 != d.media_id {
            self.until = None;
        } else if new_track && self.shown.is_some() && !d.title.is_empty() {
            self.until = Some(now + COVER_WAIT_MS);
        }
        self.track = (d.media_id.clone(), d.title.clone(), d.artist.clone());
        self.latest = (d.artwork.clone(), d.accent);
        if let Some(until) = self.until {
            let fresh = d.artwork.as_ref().is_some_and(|new| {
                self.shown
                    .as_ref()
                    .is_none_or(|old| old.pixels != new.pixels)
            });
            if fresh {
                self.turn = Some(self.forward);
            } else if now < until {
                d.artwork.clone_from(&self.shown);
                d.accent = self.accent;
                return;
            }
            self.until = None;
        }
        self.shown.clone_from(&d.artwork);
        self.accent = d.accent;
    }
    /// The new cover never came: show what the player says, without a turn.
    fn expire(&mut self, d: &mut Data, now: u64) -> bool {
        if self.until.is_none_or(|until| now < until) {
            return false;
        }
        self.until = None;
        (d.artwork, d.accent) = self.latest.clone();
        self.shown.clone_from(&d.artwork);
        self.accent = d.accent;
        true
    }
}
/// The pointer (window DIP) as -1..1 across the cover (64 DIP at 30, 30). The gleam rests near
/// the cover's top, so it has only a little room to go up before it is gone.
fn lean_at(at: [f32; 2]) -> [f32; 2] {
    let [x, y] = at.map(|v| ((v - 62.) / 32.).clamp(-1., 1.));
    [x, y.max(y * 0.2)]
}
/// Where a card hangs: an open one stays where it is while the pill or icon it hangs from grows,
/// shrinks or moves with its own content. It is the same card with new content, not a new one.
/// A tooltip follows its icon, and an app menu its title.
fn card_spot(open: Option<(Panel, [i32; 2])>, kind: Panel, fresh: [i32; 2]) -> [i32; 2] {
    open.filter(|o| o.0 == kind && !matches!(kind, Panel::Tip(_) | Panel::Menu(Route::App)))
        .map_or(fresh, |o| o.1)
}
#[test]
fn an_open_card_stays_when_its_pill_changes_width() {
    let shelf = Panel::Shelf;
    let timer = Panel::Clock(activities::Kind::Timer);
    for kind in [shelf, timer, Panel::Menu(Route::Focus)] {
        assert_eq!(card_spot(Some((kind, [10, 4])), kind, [30, 4]), [10, 4]);
        assert_eq!(card_spot(None, kind, [30, 4]), [30, 4]);
    }
    assert_eq!(card_spot(Some((timer, [10, 4])), shelf, [30, 4]), [30, 4]);
    for kind in [Panel::Tip(Route::Tray), Panel::Menu(Route::App)] {
        assert_eq!(card_spot(Some((kind, [10, 4])), kind, [30, 4]), [30, 4]);
    }
}
/// The pill's words have been in sight: mounted for longer than their wait (280 ms) and fade
/// (120 ms).
fn words_seen(since: Option<u64>, now: u64) -> bool {
    since.is_some_and(|t| now >= t + 400)
}
#[test]
fn words_count_as_seen_only_after_their_wait_and_fade() {
    assert!(!words_seen(None, 0));
    assert!(!words_seen(Some(100), 300));
    assert!(words_seen(Some(100), 500));
}
/// When the words now mounted began to show; `fresh`: they replaced none.
fn words_start(since: Option<u64>, fresh: bool, now: u64) -> u64 {
    since.filter(|_| !fresh).unwrap_or(now)
}
#[test]
fn three_quick_songs_never_count_unshown_words_as_seen() {
    let mut since = None;
    for now in [0, 200, 420] {
        let worded = words_seen(since, now);
        assert!(!worded, "{now}");
        since = Some(words_start(since, !worded, now));
    }
    assert_eq!(words_start(Some(100), false, 900), 100);
}
/// The logo menu's numbers are read as soon as the pointer is on the logo, so a click finds them
/// there.
// shortcut: only the meters are read as the menu is asked for; its other words are from the last
// full read, and a later one waits for the next opening (`panels::settled`).
fn logo_wanted(h: &Interaction) -> bool {
    [h.hover, h.card, h.pressed].contains(&Some(Route::Logo))
}
#[test]
fn the_pointer_on_the_logo_reads_its_numbers() {
    let mut wait = panels::MenuWait::default();
    let (mut h, mut asked) = (Interaction::default(), 0);
    let mut step = |h: &Interaction, now| {
        wait.step(logo_wanted(h), now, || {
            asked += 1;
            true
        });
        asked
    };
    assert_eq!(step(&h, 0), 0);
    h.hover = Some(Route::Logo);
    assert_eq!(step(&h, 10), 1, "the pointer alone asks");
    (h.pressed, h.card) = (Some(Route::Logo), Some(Route::Logo));
    assert_eq!(step(&h, 20), 1, "the click asks no second time");
    assert_eq!(step(&Interaction::default(), 30), 1);
    assert_eq!(step(&h, 40), 2, "back again: read again");
}
/// The popup's cover turns only on the song card: a call card reuses its key for mute.
fn song_flip(kind: Panel, flip: Option<bool>) -> Option<bool> {
    flip.filter(|_| matches!(kind, Panel::Song | Panel::Player))
}
/// Their opacity (ms, value) over the 350 ms turn, seen only while the cover is nearly its full
/// width. No key at 0: they start from what is on screen.
const DEPTH: &[(f32, f32)] = &[(80., 0.), (230., 0.), (350., 1.)];
/// The cover's flat shadow and light cannot turn with it: returns how many sit out the turn.
fn cover_depth(host: &Host, turn: glass_ui::Motion) -> Result<usize> {
    let mut hidden = 0;
    if turn.live && !turn.instant && !turn.fade {
        for id in [846, 847, 848, draw::SHINE_CLIP] {
            if host.layer(id).is_ok() {
                crate::moments::keyframes(host, id, "Opacity", DEPTH, 0., turn)?;
                hidden += 1;
            }
        }
    }
    Ok(hidden)
}
#[test]
fn the_covers_shadow_fades_both_ways_around_the_edge_of_its_turn() {
    // Not gone within a frame of the click, out around the edge (175 ms), back as the turn ends.
    assert!(DEPTH[0].0 >= 60. && DEPTH[0].1 == 0.);
    assert!(DEPTH[1].0 > 175. && DEPTH[1].1 == 0.);
    assert_eq!(DEPTH[2], (350., 1.));
}
/// Repaint through `animate_tree`, turning the cover `id` over when the song changed.
fn turn_cover(
    host: &mut Host,
    id: usize,
    forward: Option<bool>,
    turn: glass_ui::Motion,
    tree: Node,
    movement: glass_ui::Motion,
) -> Result<()> {
    match forward {
        Some(forward) if host.layer(id).is_ok() => {
            host.turn(id, glass_ui::Axis::Y, forward, turn, |h| {
                h.animate_tree(tree, movement).map(drop)
            })
        }
        _ => host.animate_tree(tree, movement).map(drop),
    }?;
    Ok(())
}
#[test]
fn cover_waits_for_the_new_art_then_turns() {
    let art = |v: u8| {
        Some(Image {
            width: 1,
            height: 1,
            pixels: vec![v; 4].into(),
        })
    };
    let song = |title: &str, cover: Option<Image>| {
        let mut d = Data::fixture(true);
        d.media_id = "player".into();
        d.title = title.into();
        d.accent = cover.as_ref().map(|i| u32::from(i.pixels[0]));
        d.artwork = cover;
        d
    };
    let shows = |d: &Data| d.artwork.as_ref().map(|i| i.pixels[0]);
    let mut c = Cover::default();
    // The first song: nothing to turn from.
    let mut d = song("one", None);
    c.read(&mut d, true, 0);
    let mut d = song("one", art(1));
    c.read(&mut d, true, 10);
    assert_eq!((c.turn, c.until), (None, None));
    // Art-less, art-less again, the old picture under the new name, then the new one.
    for (i, cover) in [None, None, art(1)].into_iter().enumerate() {
        let mut d = song("two", cover);
        c.read(&mut d, true, 100 + i as u64);
        assert_eq!(
            (shows(&d), d.accent, c.turn),
            (Some(1), Some(1), None),
            "{i}"
        );
    }
    let mut d = song("two", art(2));
    c.read(&mut d, true, 200);
    assert_eq!((shows(&d), c.turn.take()), (Some(2), Some(true)));
    // "Previous" turns back.
    c.previous = Some(1_000);
    let mut d = song("one", art(1));
    c.read(&mut d, true, 1_100);
    assert_eq!(c.turn.take(), Some(false));
    // The same cover never turns, and the wait ends by itself.
    let mut d = song("three", art(1));
    c.read(&mut d, true, 5_000);
    assert!(!c.expire(&mut d, 5_000 + COVER_WAIT_MS - 1));
    assert!(c.expire(&mut d, 5_000 + COVER_WAIT_MS));
    assert_eq!((shows(&d), c.turn), (Some(1), None));
    // A song with no art keeps the old one only for the wait.
    let mut d = song("four", None);
    c.read(&mut d, true, 10_000);
    assert_eq!(shows(&d), Some(1));
    assert!(c.expire(&mut d, 11_200));
    assert_eq!((shows(&d), d.accent, c.turn), (None, None, None));
    // Switched off (or Reduce motion): today's instant swap, no hold, no turn.
    let mut c = Cover::default();
    for (title, cover) in [("one", art(1)), ("two", None), ("two", art(2))] {
        let mut d = song(title, cover.clone());
        c.read(&mut d, false, 0);
        assert_eq!(shows(&d), cover.map(|i| i.pixels[0]));
        assert_eq!(c.turn, None);
    }
}
#[test]
fn island_layers_and_cover_turn_follow_their_switches() -> Result<()> {
    let ui = Ui::new_proof()?;
    let s = Settings::default();
    let player = draw::Player::default();
    let motion = |id: &str, off: (&str, &str)| {
        glass_ui::Motion::resolve(
            Preset::Snappy,
            id,
            |k| (k == off.0).then_some(off.1),
            true,
            false,
            false,
        )
    };
    let data = |v: u8| {
        let mut d = Data::fixture(true);
        d.artwork = Some(Image {
            width: 4,
            height: 4,
            pixels: vec![v; 64].into(),
        });
        d
    };
    for (key, value) in [
        ("", ""),
        ("anim_island_layers", "0"),
        ("anim_art_flip", "0"),
        ("anim_menus", "0"),
        ("reduce_motion", "1"),
    ] {
        let off = (key, value);
        let card = panel(&ui, Panel::Song, &s, &data(1), &player)?;
        let mut p = Popup::new(&ui, Panel::Song, card.clone(), [0, 0], 0.5, 100)?;
        let layers = island_layers(
            &p.host,
            &card,
            motion("island_layers", off),
            motion("menus", off),
        )?;
        let expected = !matches!(key, "anim_island_layers" | "anim_menus" | "reduce_motion");
        assert_eq!(layers > 5, expected, "{key}: {layers}");
        assert!(expected || layers == 0);
        turn_cover(
            &mut p.host,
            855,
            Some(true),
            motion("art_flip", off),
            panel(&ui, Panel::Song, &s, &data(2), &player)?,
            motion("menus", off),
        )?;
        // While it turns, the old face stays on top of the new one.
        let art = p.host.layer(855)?;
        let turns = !matches!(key, "anim_art_flip" | "reduce_motion");
        assert_eq!(art.Children()?.Count()? == 2, turns, "{key}");
        let hidden = cover_depth(&p.host, motion("art_flip", off))?;
        assert_eq!(
            hidden,
            if turns { 3 } else { 0 },
            "{key}: the light sits it out too"
        );
    }
    for kind in [Panel::Song, Panel::Player] {
        assert_eq!(song_flip(kind, Some(true)), Some(true));
    }
    assert_eq!(song_flip(Panel::Call(true), Some(true)), None);
    assert!(layer_of(855) < layer_of(851) && layer_of(851) < layer_of(862));
    assert_eq!(layer_of(846), layer_of(855), "the paused dim");
    assert_eq!(layer_of(draw::SHINE_CLIP), layer_of(855), "the shine");
    Ok(())
}
/// A lyric line: its index, the page of it on show and the byte that starts at.
type LyricShown = (Option<usize>, Option<(String, usize)>);
const CARD: usize = 800;
const CARD_KEYS: [usize; 16] = [
    CARD, 853, 860, 861, 862, 863, 864, 866, 867, 870, 871, 872, 873, 874, 875, 879,
];
struct Popup<'a> {
    call_target: Option<(Instant, bool)>,
    focus: Option<glass_ui::MenuFocus>,
    kind: Panel,
    /// Its glass and ink, from what it opened over; kept while it is open.
    tone: glass_ui::Tone,
    host: Host<'a>,
    input: Input,
    body: Transform,
    /// The close's springs, from the compositor: the card goes when they land.
    closing: Option<glass_ui::Done>,
    eq: Option<u32>,
    /// The lyric line on show; None while it is not drawn.
    lyric: Option<LyricShown>,
    /// When its colour was last set moving, and from where (ms into the line, playing).
    sweep: Option<(u64, (i64, bool))>,
    /// Shuffle and repeat as the card last drew them (cross-fade on change).
    shown_mode: Option<(bool, glass_sys::controls::RepeatMode)>,
    /// The song (player, title, artist) the cover last shone for.
    shone: Option<(String, String, String)>,
    /// The shutdown countdown its ring runs to, and whether its symbol breathes.
    count: Option<(u64, bool)>,
    /// The download card: when its waves start their next drift, and whether "Done" shone.
    drift_due: u64,
    swept: bool,
    /// The pointer is on this card.
    over: bool,
    /// The button tinted under it (`Popup::tint`).
    lit: Option<usize>,
    /// The layer held down by the current press, and its depth.
    held: Option<(usize, f32)>,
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
/// Frames round the page's plate and its content. Theirs is the one edge that travels when the
/// height changes: a plate that is mounted anew at its end size, and rows that fade or arrive
/// past the edge, are cut there.
const PLATE_EDGE: usize = 797;
const PAGE_EDGE: usize = 796;
fn room(page: Node, height: u32) -> Result<Node> {
    let (w, h) = page.size();
    let frame = |w, h, key| -> Result<Node> {
        let clear = glass_ui::Paint::Rect {
            argb: 0,
            radius: 22.,
            border: None,
        };
        Ok(Node::leaf(w, h, clear)?.keyed(key).transparent())
    };
    let mut parts = page.children().to_vec().into_iter();
    let mut layers = Vec::new();
    for part in parts.by_ref() {
        let ((x, y), (w, h)) = (part.origin(), part.size());
        if matches!(part.paint(), glass_ui::Paint::Shadow { .. }) {
            layers.push((x, y, part));
        } else {
            // (the plate keeps its own height in the page: the rows' clip is read from it)
            let plate = frame(w, y + h, PLATE_EDGE)?.with_children(vec![(0, y, part)])?;
            layers.push((x, 0, plate));
            break;
        }
    }
    let rows = parts.map(|n| (n.origin().0, n.origin().1, n)).collect();
    layers.push((0, 0, frame(w, h - 10, PAGE_EDGE)?.with_children(rows)?));
    let page = page.with_children(layers)?;
    Ok(Node::leaf(w, h.max(height), glass_ui::Paint::Empty)?
        .keyed(ROOM)
        .transparent()
        .with_children(vec![(0, 0, page)])?)
}
fn menu_trim_due(now: u64, previous: Option<u64>, closed: bool, parked: bool) -> Option<u64> {
    if closed {
        Some(now + 2_000)
    } else {
        previous.or_else(|| parked.then_some(now + 2_000))
    }
}

#[test]
fn dropped_menu_gets_one_pressure_check_even_after_hover() {
    assert_eq!(menu_trim_due(0, None, false, false), None);
    let pending = menu_trim_due(100, None, true, false);
    assert_eq!(pending, Some(2100));
    assert_eq!(menu_trim_due(3000, pending, false, false), pending);
    assert_eq!(menu_trim_due(3500, pending, true, false), Some(5500));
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
        let host = ui
            .host(role, &node, fixture_percent, false)
            .call("bar.popup")?;
        let body = host.anchored(CARD, [pivot, 0.])?;
        let mut p = Self {
            kind,
            tone: glass_ui::Tone::Dark,
            focus: None,
            host,
            input: Input::default(),
            body,
            closing: None,
            eq: None,
            lyric: None,
            sweep: None,
            shown_mode: None,
            shone: None,
            drift_due: 0,
            swept: false,
            count: None,
            over: false,
            lit: None,
            held: None,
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
        self.sweep = None;
        self.shown_mode = None;
        self.shone = None;
        self.count = None;
        self.over = false;
        self.lit = None;
        self.held = None;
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
                regions.push((id, [x, draw::TRANSPORT_Y, 44, 44]))
            }
            regions.push((866, [30, 100, 280, 24]));
            regions.push((853, [108, 70, 202, 24]));
            regions.push((867, [24, h - 54, 84, 32]));
            if h > 270 {
                regions.push((875, draw::LYRIC_LINES));
            }
        }
        regions.push((CARD, [10, 10, w - 20, h - 20]));
        host.regions(&regions)?;
        // Menus scale in from 0.92 at their anchor (spec).
        host.seed(CARD, 0.92, 0.)?;
        Ok(())
    }
    /// Colour the lyric line along with the song, letter by letter: one compositor animation
    /// each for the coloured and the white copy, which runs to the end of the page. A redraw
    /// leaves it alone; `self.sweep` is None for a line or page that just came.
    fn karaoke(
        &mut self,
        ui: &Ui,
        d: &Data,
        (now, ms): (u64, u64),
        playing: bool,
        m: glass_ui::Motion,
    ) -> Result<()> {
        let host = &self.host;
        let (Some(i), Some((t, spans))) = (d.lyrics.index(ms), d.lyrics.sung(ms)) else {
            return Ok(());
        };
        let [_, _, white, word] = draw::line_keys(i);
        if host.layer(word).is_err() || host.layer(white).is_err() {
            return Ok(());
        }
        let Some((text, lit, start)) = draw::lyric_page(ui, d, ms) else {
            return Ok(());
        };
        let jump = self.sweep.is_none() || !host.swept(word) || !host.swept(white);
        // Reduce motion or no animations: word by word.
        let still = m.fade || m.instant;
        if !jump
            && !still
            && self
                .sweep
                .is_some_and(|(at, was)| lyrics::in_time(was, now.saturating_sub(at), (t, playing)))
        {
            return Ok(());
        }
        // Along the line's box from the side it is read from; the text is centred in it.
        let words = draw::lyric_words(ui, &text, draw::LYRIC_W, 0)?;
        let wide = words.size().0;
        let left = (draw::LYRIC_W - wide) / 2;
        let rtl = lyrics::rtl(&text);
        let (near, end) = if rtl {
            (0, draw::LYRIC_W - left)
        } else {
            (left, left + wide)
        };
        let x = |byte: usize| {
            let x = words.caret_x(&text[..byte]).unwrap_or_default();
            if rtl {
                (end - near) as f32 - x
            } else {
                near as f32 + x
            }
        };
        let (sung, lit) = (lyrics::sung_before(&lit), lit.trim_end());
        let fronts = lyrics::fronts(&spans, (&text, start), end as f32, x);
        for ((id, keys), part) in [word, white].into_iter().zip(fronts).zip([lit, sung]) {
            let keys = if still {
                let ms = if jump || !playing { 0. } else { 120. };
                let to = if part.is_empty() { -1. } else { x(part.len()) };
                vec![(ms, to)]
            } else if playing {
                lyrics::keys_from(&keys, t, jump)
            } else {
                vec![(if jump { 0. } else { 120. }, lyrics::front(&keys, t))]
            };
            host.sweep(id, &keys, rtl, m)?;
        }
        // (Word by word it stands still, so a sweep starts as soon as motion is back.)
        self.sweep = Some((now, (t, playing && !still)));
        Ok(())
    }
    /// The shutdown countdown's ring, started once: the card's redraws leave it alone.
    fn count_to(
        &mut self,
        end: u64,
        now: u64,
        (alive, fps): (bool, u32),
        motion: glass_ui::Motion,
    ) -> Result<()> {
        if self.count != Some((end, alive)) {
            self.count = Some((end, alive));
            draw::count_down(&self.host, end.saturating_sub(now), (alive, fps), motion)?;
        }
        Ok(())
    }
    /// Hover tint on an island card's buttons: the bar redraws on every hover, so the engine
    /// leaves them alone.
    fn tint(&mut self, id: Option<usize>, motion: glass_ui::Motion) -> Result<()> {
        if self.lit == id {
            return Ok(());
        }
        for (id, on) in [(std::mem::replace(&mut self.lit, id), false), (id, true)] {
            if let Some(id) = id
                && matches!(self.host.feedback(id), glass_ui::Feedback::Engine(_))
            {
                self.host.hover(id, on, motion)?;
            }
        }
        Ok(())
    }
    /// Press feel on the music card: down while held, the press spring back up.
    fn press(&mut self, input: Event, menu: bool, motion: glass_ui::Motion) -> Result<()> {
        match input {
            Event::Press(id) => {
                let line = self
                    .lyric
                    .as_ref()
                    .and_then(|v| v.0)
                    .map(|i| draw::line_keys(i)[0]);
                let Some((mut layer, depth)) = press_target(id, menu, line) else {
                    return Ok(());
                };
                // The Spotify cover is a hit area over the cover's own layer.
                if layer == 853 && self.host.layer(layer).is_err() {
                    layer = 855;
                }
                if self.host.layer(layer).is_err() {
                    return Ok(());
                }
                let small = self.host.layer(layer)?.Size()?.X <= 110. * self.host.scale();
                let depth = depth.or_else(|| match self.host.feedback(layer) {
                    // On a button this wide 3 % is one pixel: the tiles' depth is seen.
                    glass_ui::Feedback::Engine(_) if small => Some(0.94),
                    glass_ui::Feedback::Engine(depth) => Some(depth),
                    glass_ui::Feedback::Own => Some(0.96),
                    glass_ui::Feedback::None => None,
                });
                if let Some(depth) = depth {
                    self.host.press(layer, true, depth, motion)?;
                    self.held = Some((layer, depth));
                }
            }
            Event::Activate(_) | Event::Release(_) | Event::Cancel => {
                if let Some((layer, depth)) = self.held.take()
                    && self.host.layer(layer).is_ok()
                {
                    self.host.press(layer, false, depth, motion)?;
                }
            }
            _ => {}
        }
        Ok(())
    }
    fn install(&mut self, f: &Frame) -> Result<()> {
        use control_center::render::{ROWS, VIEWPORT};
        // Where the scrolled rows start (lower in Edit, higher on the tray page).
        let top = f.top;
        self.keys = f.install(&self.host)?;
        self.keys.truncate(f.hits.len());
        let (w, h) = f.tree.size();
        if self.room > h {
            // install's targets plus the spare room below the glass.
            let mut regions: Vec<_> = f
                .hits
                .iter()
                .filter(|hit| f.max_scroll == 0 || hit.r.y < top)
                .map(|hit| (hit.id, [hit.r.x, hit.r.y, hit.r.w, hit.r.h]))
                .collect();
            regions.push((control_center::ui::SHELL, [10, 10, w - 20, h - 20]));
            regions.push((OUTSIDE, [0, h, w, self.room - h]));
            self.host.regions(&regions)?;
            self.keys.push(OUTSIDE);
        }
        self.input.viewport(
            &self.host,
            top,
            (f.max_scroll > 0).then_some((VIEWPORT, ROWS)),
        )?;
        Ok(())
    }
    /// A click on the card that hover opened, or on its pill: the same card stays, on its way
    /// in or out as it is, and only takes the keyboard from here on.
    fn pin(&mut self, kind: Panel, hidden: bool) -> Result<()> {
        if (self.kind, kind) == (Panel::Closing(true), Panel::Closing(false)) {
            // Another window took the front: the countdown stays, without the keyboard.
            (self.kind, self.focus) = (kind, None);
        }
        if !pins(self.kind, kind) {
            return Ok(());
        }
        self.kind = kind;
        self.host.take_keys();
        if !hidden {
            self.focus = Some(self.host.show_menu()?);
        }
        Ok(())
    }
    fn open(&mut self, motion: glass_ui::Motion, hidden: bool) -> Result<()> {
        if self.closing.take().is_some() {
            // Words and glass come back first; the press after it, or the transition may
            // restart the scale from 1 and cut the spring.
            let back = glass_ui::Appear {
                scale: 1.,
                ..glass_ui::Appear::ENTER
            };
            self.host.transition(CARD, back, false, motion)?;
            self.body.press(1., motion)?;
        } else {
            self.body.press(1., motion)?;
            self.body.opacity(1., motion)?;
        }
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
    /// A parked Control Center is cloaked: its loops rest until it opens again.
    fn rest(&mut self, s: &Settings, d: &Data) -> Result<()> {
        let Some(f) = self.panel.take().filter(|_| self.room > 0) else {
            return Ok(());
        };
        // A state with nothing playing or being edited: the effects switch their loops off.
        let still = control_center::state::State::new(
            control_center::grid::Grid::parse(""),
            panels::day(clock(false).0),
        );
        adorn(
            "skipped: resting effects",
            self.effects
                .apply(&self.host, &f, &still, None, s.fps, |preset, name| {
                    resolve(s, d, preset, name)
                }),
        );
        for &id in &f.pulse {
            if self.host.layer(id).is_ok() {
                let mut off = resolve(s, d, Preset::Default, "wifi_search");
                off.live = false;
                self.host.searching(id, None, s.fps, off)?;
            }
        }
        Ok(())
    }
    /// Scale to 0.96 while the words fade before the glass; `closed` turns true when the
    /// compositor reports both landed.
    fn close(&mut self, motion: glass_ui::Motion) -> Result<()> {
        if self.closing.is_none() {
            self.focus = None;
            let body = &mut self.body;
            let out = glass_ui::Appear {
                scale: 1.,
                ..glass_ui::Appear::EXIT
            };
            self.closing = Some(self.host.batched(|h| {
                h.leave(CARD, out, motion)?;
                body.press(0.96, motion)
            })?);
        }
        Ok(())
    }
    /// The cover's gleam sweeps once for each song the card shows: when it opens, and once a
    /// new song's cover, words and colour have settled (`moving`: not yet). True when it did.
    fn shine(&mut self, cover: &Cover, moving: bool, motion: glass_ui::Motion) -> Result<bool> {
        if cover.until.is_some()
            || moving
            || self.shone.as_ref() == Some(&cover.track)
            || self.host.layer(draw::SHINE).is_err()
        {
            return Ok(false);
        }
        self.shone = Some(cover.track.clone());
        self.host.gleam_sweep(draw::SHINE, motion)?;
        Ok(motion.live && !motion.instant && !motion.fade)
    }
    /// Lean the gleam toward the pointer over the card, as the Games covers lean; back to rest
    /// when it leaves.
    fn lean(&mut self, motion: glass_ui::Motion) -> Result<()> {
        if self.host.layer(draw::SHINE).is_err() {
            return Ok(());
        }
        let at = if self.over {
            lean_at(self.input.position())
        } else {
            [0.; 2]
        };
        Ok(self.host.gleam_lean(draw::SHINE, at, motion)?)
    }
    fn closing(&self) -> bool {
        self.closing.is_some()
    }
    fn closed(&self) -> bool {
        self.closing.as_ref().is_some_and(glass_ui::Done::finished)
    }
}
/// Files held over the bar and dropped on it, from its window's hooks (same thread).
#[derive(Default)]
struct Carried {
    /// The shelf is switched on: a drop is taken.
    taken: std::cell::Cell<bool>,
    over: std::cell::Cell<bool>,
    dropped: std::cell::RefCell<Vec<std::path::PathBuf>>,
}
impl Carried {
    fn carry(&self, carry: glass_sys::desktop::dock::Carry) -> bool {
        use glass_sys::desktop::dock::Carry;
        let taken = self.taken.get();
        self.over
            .set(taken && matches!(carry, Carry::Enter(_) | Carry::Over));
        if let Carry::Drop(files) = carry
            && taken
        {
            self.dropped.borrow_mut().extend(files);
        }
        taken
    }
}
/// How the bar's window hears of files, until the result is dropped.
fn shelf_drops(host: &Host, files: &std::rc::Rc<Carried>) -> Option<Box<dyn std::any::Any>> {
    use glass_sys::desktop::dock::{Carries, Drops};
    let (f, wake) = (files.clone(), preview::wake());
    if let Ok(c) = Carries::accept(host.hwnd(), move |_, carry| {
        let was = f.over.get();
        let taken = f.carry(carry);
        if f.over.get() != was {
            wake();
        }
        taken
    }) {
        return Some(Box::new(c));
    }
    // An elevated bar hears only the drop: no hint while the files are held.
    let f = files.clone();
    let plain = Drops::accept(host.hwnd(), move |_, files| {
        f.dropped.borrow_mut().extend(files)
    });
    plain.ok().map(|d| Box::new(d) as _)
}
#[test]
fn files_over_the_bar_are_seen_until_they_leave_or_drop() {
    use glass_sys::desktop::dock::Carry;
    let c = Carried::default();
    assert!(!c.carry(Carry::Enter(vec![])) && !c.over.get(), "shelf off");
    c.taken.set(true);
    assert!(c.carry(Carry::Enter(vec![])) && c.over.get());
    c.carry(Carry::Leave);
    assert!(!c.over.get() && c.dropped.borrow().is_empty());
    c.carry(Carry::Over);
    c.carry(Carry::Drop(vec![r"C:\a".into()]));
    assert!(!c.over.get() && c.dropped.borrow().len() == 1);
}
/// A tooltip leaves in one frame: something is about to photograph the screen.
fn drop_tip(popup: &mut Option<Popup>) {
    popup.take_if(|p| matches!(p.kind, Panel::Tip(_)));
}
fn going(popup: &Option<Popup>, leaving: &Option<Popup>) -> bool {
    [popup, leaving].into_iter().flatten().any(Popup::closing)
}
/// The key of the whole bar's node (`draw::render`).
const BAR_ROOT: usize = 1;
struct Window<'a> {
    /// Files dropped on the bar go on the shelf (`shelf_drops`; released before the window).
    drops: Option<Box<dyn std::any::Any>>,
    host: Host<'a>,
    input: Input,
    layout: Placement,
    keys: Vec<usize>,
    fx: Effects,
    display: Display,
    y: i32,
    held: Option<usize>,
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
        let mut host = ui
            .host(
                Kind::Bar,
                &node,
                if hidden { display.percent } else { 0 },
                false,
            )
            .call("bar.window")?;
        host.place([0, y], 0., 0)?;
        // A click on an empty part closes what the bar opened.
        host.catch_empty();
        let mut input = Input::default();
        // A tray icon click that drifted is still a click.
        input.click_on_release();
        let mut ret = Self {
            drops: None,
            host,
            input,
            layout,
            keys: Vec::new(),
            fx: Effects::default(),
            display,
            y,
            held: None,
        };
        ret.regions()?;
        Ok(ret)
    }
    /// The target without its hover plate from the next frame on; the report comes with it.
    fn bare(&mut self, id: usize) -> Result<glass_ui::Done> {
        let still = glass_ui::Motion {
            instant: true,
            ..glass_ui::Motion::resolve(Preset::Press, "press", |_| None, false, false, false)
        };
        Ok(self.host.batched(|host| {
            if host.layer(id).is_ok() {
                host.press(id, false, 1., still)?;
            }
            Ok(())
        })?)
    }
    /// Fades the whole bar; the report comes when it is gone.
    fn fade_out(&mut self, motion: glass_ui::Motion) -> Result<glass_ui::Done> {
        self.drops = None;
        Ok(self.host.batched(|host| {
            let leave = glass_ui::Curve::Leave;
            host.ease(BAR_ROOT, "Opacity", 0., 150., leave, motion)
        })?)
    }
    fn regions(&mut self) -> Result<()> {
        self.keys = self.layout.hit.iter().map(|(r, _)| r.key()).collect();
        // Send / Keep local are buttons inside FRIDAY's island while she asks.
        if let Some((id, item, false)) = draw::friday_at(&self.layout)
            && item.friday == Some(crate::friday::Phase::Ask)
        {
            self.keys.extend([id + 15, id + 18])
        }
        self.keys.extend(draw::resume_at(&self.layout));
        self.keys.extend(draw::mirror_at(&self.layout));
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
    /// Press feel for the island's own buttons: FRIDAY's Send / Keep local, and Resume.
    fn press_ask(&mut self, input: Event, motion: glass_ui::Motion) -> Result<()> {
        match input {
            Event::Press(id)
                if (draw::resume_at(&self.layout) == Some(id)
                    || draw::mirror_at(&self.layout) == Some(id)
                    || draw::friday_at(&self.layout)
                        .is_some_and(|f| id == f.0 + 15 || id == f.0 + 18))
                    && self.host.layer(id).is_ok() =>
            {
                self.host.press(id, true, 0.96, motion)?;
                self.held = Some(id);
            }
            Event::Activate(_) | Event::Release(_) | Event::Cancel => {
                if let Some(id) = self.held.take()
                    && self.host.layer(id).is_ok()
                {
                    self.host.press(id, false, 0.96, motion)?;
                }
            }
            _ => {}
        }
        Ok(())
    }
    fn pump(&mut self, popup: &mut Option<Popup<'a>>) -> Result<Option<(usize, Event)>> {
        let bar = (&mut self.input, &mut self.host, &self.keys[..]);
        Ok(if let Some(p) = popup {
            Input::pump(&mut [bar, (&mut p.input, &mut p.host, &p.keys)]).call("bar.pump")?
        } else {
            Input::pump(&mut [bar]).call("bar.pump")?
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
                let on = id
                    .and_then(|id| id.checked_sub(crate::TRAY_ID))
                    .filter(|&i| i < self.layout.tray.len());
                if h.tray_hover != on {
                    (h.tray_hover, h.tray_since, h.no_tip) = (on, now, false);
                }
                let mut r = id.and_then(route);
                let over_call = r == Some(Route::Song) && call_front(&self.layout);
                h.call_peek.hover(over_call, now);
                // Over a game the island is shown, not used: resting on it opens no card.
                if over_call || (h.peek && r == Some(Route::Song)) {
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
                if let Some(turn) = h.swipe.step(delta, now) {
                    h.activities.rotate(&self.layout.items, turn);
                    h.fan = false;
                }
            }
            (0, Event::Press(id)) => {
                h.pressed = route(id);
                // The card opens on the release: what its opening asks about is woken now.
                if h.pressed.is_some() && !cfg!(test) {
                    glass_ui::expect_panel();
                }
                h.no_tip |= h.tray_hover.is_some();
            }
            // "Done · essay.pdf" pulled off the island, once per press.
            (0, Event::Drag(id, dx, dy))
                if id == Route::Song.key() && h.pressed == Some(Route::Song) && !h.peek =>
            {
                if let Some(item) = self.layout.alternate()
                    && let Some(file) = h.activities.drag_file(item, dx, dy)
                {
                    h.pill_drag = Some(file);
                    h.pressed = None;
                }
            }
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
                if h.tray_drag.take().is_some_and(|t| t.0 == id)
                    && inline_unpin(self.input.position()[1], self.layout.height)
                {
                    h.tray_unpin = Some(id - crate::TRAY_ID);
                }
            }
            (0, Event::Activate(id) | Event::Context(id))
                if (crate::TRAY_ID..crate::TRAY_ID + self.layout.tray.len()).contains(&id) =>
            {
                h.pressed = None;
                h.tray_drag = None;
                // Clicks go to the app's own icon, as the More icons page does.
                h.tray_out = Some((id - crate::TRAY_ID, matches!(event.1, Event::Context(_))));
            }
            (0, Event::Activate(id) | Event::Context(id)) => {
                h.pressed = None;
                let open = |h: &Interaction| (h.card, h.shelf, h.clock_card, h.pinned);
                let before = open(h);
                let ask = draw::friday_at(&self.layout).map(|f| f.0);
                let resume = draw::resume_at(&self.layout) == Some(id);
                let mirror = draw::mirror_at(&self.layout) == Some(id);
                if h.peek
                    && (id == Route::Search.key()
                        || id == Route::Song.key()
                        || id == Route::Privacy.key()
                        || (130..=136).contains(&id)
                        || resume
                        || mirror
                        || ask.is_some_and(|base| id == base + 15 || id == base + 18))
                {
                    // Over a game Search, the island and the privacy dots are shown, not used.
                } else if resume {
                    h.resume = matches!(event.1, Event::Activate(_));
                } else if mirror {
                    h.mirror_asked = matches!(event.1, Event::Activate(_));
                } else if ask.is_some_and(|base| id == base + 15 || id == base + 18) {
                    h.friday_out = h.activities.friday_choice(if ask == Some(id - 15) {
                        crate::friday::Command::Send
                    } else {
                        crate::friday::Command::Local
                    });
                } else if let Some(item) = helper_at(&self.layout, id) {
                    // In front or beside: its window comes; a right click sends it away.
                    if matches!(event.1, Event::Context(_)) {
                        h.activities.context(item, now);
                    } else {
                        h.open_out = h.activities.ai_tap().map(Outside::Helper);
                    }
                    (h.card, h.fan) = (None, false);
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
                        h.open_out = Some(Outside::Clock);
                    } else if matches!(event.1, Event::Context(_)) {
                        h.activities.context(item.kind, now);
                    } else if item.kind == activities::Kind::Call {
                        h.card = None;
                        h.enter(None, now);
                        h.call_peek.toggle();
                    } else if item.kind == activities::Kind::Download
                        && h.activities.clock_face(item.kind, now).is_none()
                    {
                        h.open_out = h.activities.download_target(&item.label);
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
                    } else if item.kind == activities::Kind::Speak {
                        h.speak_hushed = true;
                    } else if item.kind == activities::Kind::Friday {
                        h.friday_out = h.activities.friday_tap();
                        if h.presenting && friday_card_open(h) {
                            // Her card stays away, so this click already dismisses her.
                            h.friday_out = h.activities.friday_tap();
                        }
                    } else if matches!(item.kind, activities::Kind::Shelf | activities::Kind::Job) {
                        // V1: the shelf pill opens its card (a second click closes it). A file
                        // tool's card is the same one, with its Cancel on top.
                        h.shelf = !h.shelf;
                        h.tools = draw::ShelfTools {
                            on: h.shelf
                                && preview::in_shell()
                                && panels::live(s)
                                && glass_sys::file_tools::enabled(),
                            page: None,
                            phone: h.shelf
                                && preview::in_shell()
                                && panels::live(s)
                                && s.options.get("phone_send").is_none_or(|v| v != "0"),
                        };
                        (h.card, h.clock_card, h.pinned) = (None, None, false);
                        h.call_peek = CallPeek::Closed;
                    } else if item.kind == activities::Kind::Calendar
                        && let Some(link) = h.activities.meeting_link(now)
                    {
                        h.open_out = Some(Outside::Join(link.into()));
                        h.card = None;
                    } else if item.kind == activities::Kind::Idle
                        && s.live.idle == activities::IdleLook::Weather
                    {
                        h.open_out = Some(Outside::Weather);
                        h.card = None;
                    } else if let Some(to) = pill_opens(item.kind) {
                        match to {
                            // Its own page, also when one pill holds all the status icons.
                            Opens::Menu(r) => h.own_menu(r),
                            Opens::Out(out) => {
                                h.card = None;
                                h.open_out = Some(out);
                            }
                        }
                    } else if h
                        .activities
                        .clock_face(item.kind, now)
                        // A finished timer's click still dismisses it.
                        .is_some_and(|f| f.2 != Some(0.))
                    {
                        h.clock_card = (h.clock_card != Some(item.kind)).then_some(item.kind);
                        (h.card, h.shelf, h.pinned) = (None, false, false);
                        // A pinned call card must not keep taking the clicks.
                        h.call_peek = CallPeek::Closed;
                    } else {
                        h.activities.tap(item.kind, now);
                    }
                } else if id == Route::Privacy.key() {
                    h.call_peek = CallPeek::Closed;
                    h.enter(Some(Route::Privacy), now);
                    h.own_menu(Route::Privacy);
                } else if let Some(r) = route(id) {
                    // A click on the date opens Notification Center; a right click, the calendar.
                    if matches!(r, Route::Notifications | Route::Grab)
                        || (r == Route::Clock && matches!(event.1, Event::Activate(_)))
                    {
                        if preview::in_shell() && panels::live(s) && !h.peek {
                            if r == Route::Grab {
                                h.grab = true;
                            } else {
                                let _ = preview::ask("center");
                            }
                        }
                        h.card = None;
                        h.pinned = false;
                        (h.shelf, h.clock_card) = (false, None);
                        h.enter(None, now);
                    } else if power_user(
                        r,
                        event.1,
                        preview::in_shell() && panels::live(s) && !h.peek,
                    ) {
                        h.card = None;
                        h.pinned = false;
                        (h.shelf, h.clock_card) = (false, None);
                        h.enter(None, now);
                        glass_ui::open_power_user();
                    } else if matches!(event.1, Event::Context(_)) && r == Route::App && !h.peek {
                        // "Glass over <App>": the loop knows which app.
                        h.app_glass_asked = true;
                    } else if matches!(event.1, Event::Context(_)) && r == Route::Clock {
                        h.click(s, r)
                    } else if matches!(event.1, Event::Context(_)) && r.status() {
                        // V1: a right click opens that icon's own menu, grouped or not.
                        h.own_menu(r)
                    } else {
                        h.click(s, r)
                    }
                }
                // An open menu keeps the front on a press on the bar, so a click that opened
                // nothing of its own closes it here. Her ask card's buttons answer in place.
                let answered = ask.is_some_and(|base| id == base + 15 || id == base + 18);
                if before != (None, false, None, false)
                    && open(h) == before
                    && !h.peek
                    && !answered
                    && !h.app_glass_asked
                {
                    (h.card, h.shelf, h.clock_card, h.pinned) = (None, false, None, false);
                    (h.over_card, h.leave_until) = (false, 0);
                }
            }
            // Capture lost in the middle of a tray drag.
            (0, Event::Cancel) => h.tray_drag = None,
            // The countdown to a shutdown: its button and every key stop it. A click beside the
            // button gives it the keyboard.
            (1, input) if h.activities.closing_at().is_some() => match input {
                Event::Activate(CARD) => h.closing_keys = true,
                Event::Activate(_) | Event::Close | Event::Character(_) | Event::Focus(_) => {
                    h.activities.when_cancel()
                }
                _ => {}
            },
            (0, Event::Close) if h.call_peek.visible(now) => h.call_peek = CallPeek::Closed,
            (0, Event::Close) => return true,
            (1, Event::Hover(id)) if h.call_peek.visible(now) => {
                h.call_peek.hover(id.is_some(), now)
            }
            (1, Event::Close) if h.call_peek.visible(now) => h.call_peek = CallPeek::Closed,
            (1, Event::Activate(_)) if h.call_peek.visible(now) => h.call_peek = CallPeek::Pinned,
            // "Not finished": OK, any click on it and Esc put it away.
            (1, Event::Activate(_) | Event::Close)
                if h.card.is_none()
                    && h.clock_card.is_none()
                    && !friday_card_open(h)
                    && h.activities.closing().is_some() =>
            {
                h.activities.when_noted()
            }
            // The microphone card: only its button acts, a click beside it keeps the card.
            (1, Event::Activate(id)) if h.card == Some(Route::Privacy) => {
                h.mic_set = [true, false]
                    .get(id.wrapping_sub(draw::MIC_BUTTON))
                    .copied();
            }
            // The timer's / stopwatch's card.
            (1, Event::Activate(id))
                if h.card.is_none()
                    && h.clock_card.is_some()
                    && (draw::CLOCK_BUTTON..draw::CLOCK_BUTTON + 4).contains(&id) =>
            {
                if h.clock_card == Some(activities::Kind::Recording) {
                    h.open_out = recording_button(id - draw::CLOCK_BUTTON);
                    h.clock_card = None;
                } else if let Some(kind @ (activities::Kind::Download | activities::Kind::Copy)) =
                    h.clock_card
                {
                    if id == draw::CLOCK_BUTTON + 1 {
                        h.activities.when_toggle(now);
                    } else {
                        h.open_out = if kind == activities::Kind::Copy {
                            Some(Outside::CopyWindow)
                        } else {
                            h.activities.download_place()
                        };
                        h.clock_card = None;
                    }
                } else if let Some(kind) = h.clock_card
                    && !h.activities.clock_press(kind, id - draw::CLOCK_BUTTON, now)
                {
                    h.clock_card = None;
                }
            }
            (1, Event::Close) if h.card.is_none() && h.clock_card.is_some() => h.clock_card = None,
            // The shelf card: x takes a row off, Clear all; a row dragged 5 px goes out (V1).
            (1, Event::Press(id)) if h.card.is_none() && h.shelf => {
                h.shelf_press = h.activities.shelf_index(id, draw::SHELF_ROW, now).is_some()
            }
            (1, Event::Drag(id, dx, dy))
                if h.card.is_none() && h.shelf && h.shelf_press && dx.abs().max(dy.abs()) >= 5 =>
            {
                h.shelf_press = false;
                h.shelf_drag = h.activities.shelf_index(id, draw::SHELF_ROW, now);
            }
            (1, Event::Activate(id)) if h.card.is_none() && h.shelf => {
                let clicked = std::mem::take(&mut h.shelf_press);
                let job = h.activities.job_now().is_some();
                let row = |part: usize| h.activities.shelf_index(id, part, now);
                let file = |i: usize| h.activities.shelf(now).get(i).map(|f| f.to_path_buf());
                if id == draw::SHELF_CLEAR {
                    h.shelf = h.activities.unshelve(None, now) || job;
                } else if id == draw::JOB_BUTTON {
                    match h.activities.job_now() {
                        Some(j) if j.end.is_none() => glass_sys::file_tools::cancel(),
                        Some(j) => {
                            h.open_out = j.made.first().map(|f| Outside::Reveal(f.clone()));
                        }
                        None => {}
                    }
                } else if id == draw::SHELF_TOOLS {
                    // (Asked once here, on the click: a file may be gone meanwhile.)
                    let files = h.activities.shelf(now);
                    let files = files.into_iter().filter(|f| f.exists());
                    let files = files.map(|f| f.to_path_buf()).collect();
                    h.tools.open(files);
                } else if let Some(f) = row(draw::SHELF_MORE).and_then(file) {
                    h.tools.open(vec![f]);
                } else if id == draw::TOOL_BACK {
                    h.tools.back();
                } else if let Some(i) = id
                    .checked_sub(draw::TOOL_ROW)
                    .filter(|_| h.tools.page.is_some())
                {
                    if let Some((tool, files)) = h.tools.press(i) {
                        // One that asks first goes on in Spotlight.
                        h.shelf = tool.asks().is_none() && tool.warning().is_none();
                        glass_sys::file_tools::choose(tool, files);
                    }
                } else if let Some(f) = row(draw::SHELF_ROW).filter(|_| clicked).and_then(file) {
                    h.open_out = Some(Outside::Reveal(f));
                } else if let Some(i) = row(draw::SHELF_PHONE) {
                    h.phone_asked = file(i);
                    h.shelf = false;
                } else if let Some(i) = row(draw::SHELF_X) {
                    h.shelf = h.activities.unshelve(Some(i), now) || job;
                }
            }
            (1, Event::Context(id))
                if h.card.is_none()
                    && h.shelf
                    && let Some(i) = h.activities.shelf_index(id, draw::SHELF_ROW, now) =>
            {
                let file = h.activities.shelf(now).get(i).map(|f| f.to_path_buf());
                h.open_out = file.map(Outside::Reveal);
            }
            (1, Event::Close) if h.card.is_none() && h.shelf => h.shelf = false,
            // FRIDAY's card: a result row opens it, the Ask buttons answer her.
            (1, Event::Activate(id))
                if h.card.is_none()
                    && draw::friday_panel(&self.layout, h, &s.live.friday).is_some() =>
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
                h.player.hovered = id;
                if id.is_none() {
                    h.leave_until = now + 360
                }
            }
            (1, Event::Activate(id @ 860..=864)) if h.song_card(now) => h.player.action(id),
            (1, Event::Context(870..=875 | 878 | 879)) if h.song_card(now) => {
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
            // A click on the card's text or blank space pins it; it never closes it.
            (1, Event::Activate(_)) if h.card.is_none() && h.song_card(now) => h.pinned = true,
            (1, Event::Close | Event::Activate(_)) => {
                h.card = None;
                h.pinned = false;
                // The pointer still on the pill opens nothing until it has left it once.
                h.song_behind();
            }
            (_, Event::Cancel | Event::Release(_)) => h.pressed = None,
            _ => {}
        }
        false
    }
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
    /// Asked in full screen, where it may be refused: ask again when that ends.
    replay: bool,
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
    /// The next moment to wake for, never one already past.
    fn wake(&self, now: u64) -> Option<u64> {
        [self.end(), Some(self.retry_after)]
            .into_iter()
            .flatten()
            .filter(|&t| t > now)
            .min()
    }
    fn unblock(&mut self) {
        if std::mem::take(&mut self.replay) {
            self.held = !self.held;
        }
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
/// Windows' battery saver rule is restored on the first status and each time the charger is
/// plugged in, whether or not a panel is ever opened.
fn check_saver(first: bool, was_ac: bool, ac: bool) -> bool {
    ac && (first || !was_ac)
}
/// Grab can be put beside Glass or taken away while it runs: it is read again as the Control
/// Center opens. True: the button changed.
fn reread_grab(
    grab: &mut bool,
    was_open: &mut bool,
    open: bool,
    installed: impl FnOnce() -> bool,
) -> bool {
    let opens = open && !*was_open;
    *was_open = open;
    opens && {
        let now = installed();
        std::mem::replace(grab, now) != now
    }
}
#[test]
fn the_control_center_opening_reads_grab_again() {
    let (mut grab, mut open) = (false, false);
    assert!(!reread_grab(&mut grab, &mut open, false, || panic!("shut")));
    assert!(reread_grab(&mut grab, &mut open, true, || true) && grab);
    assert!(!reread_grab(&mut grab, &mut open, true, || panic!(
        "still open"
    )));
    assert!(!reread_grab(&mut grab, &mut open, false, || panic!("shut")));
    assert!(reread_grab(&mut grab, &mut open, true, || false) && !grab);
}
/// What the bar holds that a new status snapshot does not carry.
fn carry_over(old: &Data, new: &mut Data) {
    new.maximized = old.maximized;
    new.focus = old.focus;
    new.grab = old.grab;
    new.linking = old.linking;
}
#[test]
fn plugging_in_restores_the_saver_rule() {
    assert!(check_saver(true, true, true), "started on the charger");
    assert!(check_saver(false, false, true), "plugged in");
    assert!(!check_saver(false, true, true));
    assert!(!check_saver(false, true, false));
    assert!(!check_saver(true, true, false), "on battery");
}
#[test]
fn a_new_status_keeps_the_window_maximised() {
    let old = Data {
        maximized: true,
        focus: Some(1),
        grab: true,
        linking: [true, false],
        ..Data::fixture(true)
    };
    let mut new = Data::fixture(true);
    carry_over(&old, &mut new);
    assert!(new.maximized && new.focus == Some(1) && new.grab && new.linking[0]);
}
#[test]
fn an_open_panel_reads_again_when_a_radio_changes() {
    let was = Data::fixture(true);
    let reads = |change: fn(&mut Data), open| {
        let mut new = Data::fixture(true);
        change(&mut new);
        follows_volume(panels::radios(&was), panels::radios(&new), open, false)
    };
    assert!(reads(|d| d.bluetooth_clients += 1, true), "a second device");
    assert!(reads(|d| d.wifi = Some(false), true));
    assert!(!reads(|d| d.wifi = Some(false), false), "closed");
    assert!(!reads(|d| d.title = "Other".into(), true));
}
#[test]
fn expiries_fire_and_wake_in_full_screen() {
    let mut t = SleepTimer::default();
    t.select(Some(900), 15, true, "one");
    assert_eq!(t.wake(10), Some(900));
    assert!(!t.due(899, true) && t.due(900, true));
    // Tried once there: it waits for the player to pause or the screen to return, never spins.
    t.tried = true;
    assert!(!t.due(901, true) && t.due(901, false));
    assert_eq!(t.wake(901), None);
    let mut k = KeepAwake::default();
    k.read("keep_awake=hour", 10, 0);
    assert_eq!(k.wake(10), Some(10 + AWAKE_HOUR));
    assert_eq!(k.wake(10 + AWAKE_HOUR), None);
    // A release sent in full screen is sent again once it ends.
    (k.held, k.replay) = (false, true);
    k.unblock();
    assert!(k.held && !k.replay);
    k.unblock();
    assert!(k.held);
}
/// Follows Settings' Keep awake and ends it when due. Runs in full screen too.
fn keep_awake_tick(
    awake: &mut KeepAwake,
    seen: &std::sync::atomic::AtomicBool,
    worker: &glass_sys::controls::Worker,
    live: bool,
    blocked: bool,
    now: u64,
) -> bool {
    if seen.swap(false, std::sync::atomic::Ordering::AcqRel) {
        awake.read(&glass_sys::settings_text(), now, glass_core::unix_ms());
        // The same file holds the Google Calendar switch.
        if live {
            glass_sys::gcal_feed::saved();
        }
    }
    let ac = glass_sys::status::power().ok().and_then(|p| p.ac);
    let (hold, ended) = awake.want(now, ac != Some(false));
    if ended && now >= awake.retry_after {
        // A temporarily locked settings file must not spin the bar at expiry.
        awake.retry_after = now.saturating_add(2_000);
        awake.save("off", now);
    }
    if hold != awake.held {
        awake.held = hold;
        if blocked {
            // Full screen revoked the bar's permit; this one command still has to go.
            worker.set_live(live);
            awake.replay = true;
        }
        use glass_sys::controls::{Command, Toggle};
        worker.submit(Command::Toggle(Toggle::Awake, hold));
    }
    ended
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
    (h.shelf, h.clock_card) = (false, None);
    h.activities.when_noted();
    h.closing_keys = false;
    h.card = None;
    h.pinned = false;
    h.over_card = false;
    h.hover = None;
    h.leave_until = 0;
}
/// A card whose subject is over closes for good: left set, it would come back by itself with
/// the next timer or call, and take the keyboard.
fn drop_ended(h: &mut Interaction, layout: &Placement, now: u64) {
    if h.card == Some(Route::Privacy) && layout.rect(Route::Privacy).is_none() {
        h.card = None;
    }
    h.clock_card = h.clock_card.filter(|&k| {
        // (No share left: the timer rang, its pill says so.)
        (h.activities.clock_face(k, now)).is_some_and(|f| f.2 != Some(0.))
            // A finished download's card says "Done" until the download leaves the list.
            || k == activities::Kind::Download && h.activities.download_face().is_some()
    });
}
fn changed_screen(a: Display, b: Display) -> bool {
    (a.width, a.percent, a.pixels) != (b.width, b.percent, b.pixels)
}
pub fn quit() -> Result<()> {
    Ok(preview::Watch::quit()?)
}
/// Which look the app in front gets (`bar_app_glass`), 400 ms after it came: a switch that
/// comes back at once draws nothing.
#[derive(Default)]
struct AppLooks {
    wanted: AppLook,
    set: AppLook,
    due: Option<u64>,
}
impl AppLooks {
    /// `front`: None keeps the look (a window of Glass). The look to set now, if any.
    fn follow(&mut self, front: Option<AppLook>, now: u64) -> Option<AppLook> {
        if let Some(look) = front.filter(|&l| l != self.wanted) {
            (self.wanted, self.due) = (look, Some(now + 400));
        }
        if self.wanted == self.set {
            self.due = None;
        }
        self.due.take_if(|t| now >= *t)?;
        self.set = self.wanted;
        Some(self.set)
    }
    /// His own choice counts at once.
    fn choose(&mut self, look: AppLook) {
        (self.wanted, self.set, self.due) = (look, look, None);
    }
}
#[test]
fn an_app_look_waits_and_a_bounce_changes_nothing() {
    let mut a = AppLooks::default();
    assert_eq!(a.follow(Some(AppLook::Solid), 0), None);
    assert_eq!(a.follow(Some(AppLook::Same), 200), None);
    assert_eq!(a.follow(None, 900), None, "bounced back");
    assert_eq!(a.follow(Some(AppLook::Hidden), 1000), None);
    assert_eq!(a.follow(None, 1399), None);
    assert_eq!(
        a.follow(None, 1400),
        Some(AppLook::Hidden),
        "Glass in front keeps it"
    );
    a.choose(AppLook::Clear);
    assert_eq!(a.follow(Some(AppLook::Clear), 2000), None);
}
/// The ShareX picker is not looked for while a game hides the bar, so its wait never runs out
/// there (a zero wait would spin).
fn blocked_wait(wait: u64) -> Duration {
    Duration::from_millis(wait.max(1))
}
#[test]
fn a_game_never_waits_zero() {
    assert!(!blocked_wait(0).is_zero());
    let source = include_str!("preview.rs").replace("\r\n", "\n");
    let run = &source[source.find("\npub fn run(").expect("run")..];
    let run = &run[..run.find("\n}\n").expect("end")];
    assert!(run.contains("if blocked {\n            picker.active = false;"));
    assert!(run.contains("!blocked && (picker.active || picker.wait().is_zero())"));
    assert!(run.contains("Input::wait_events(None, &signals, blocked_wait(wait))"));
}
#[derive(Default)]
struct SleepTimer {
    until: Option<u64>,
    minutes: u64,
    source: Option<String>,
    /// Already asked to pause in full screen.
    tried: bool,
}
impl SleepTimer {
    fn due(&self, now: u64, blocked: bool) -> bool {
        self.until.is_some_and(|t| now >= t) && !(blocked && self.tried)
    }
    fn wake(&self, now: u64) -> Option<u64> {
        self.until.filter(|&t| t > now)
    }
    fn select(&mut self, until: Option<u64>, minutes: u64, live: bool, id: &str) {
        self.until = until;
        self.minutes = minutes;
        self.source = (until.is_some() && live && !id.is_empty()).then(|| id.to_owned());
        self.tried = false;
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
fn meetings(items: &[glass_sys::agenda::Event], now: u64, at: i64) -> Vec<activities::Meeting> {
    items
        .iter()
        .filter(|e| !e.reminder && e.start > 0 && e.end > at)
        .filter(|e| !glass_sys::gcal_api::all_day(e))
        .map(|e| {
            let ms = (e.start - at) / 10_000;
            (
                now.saturating_add_signed(ms),
                e.title.clone(),
                e.join.clone(),
            )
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
    assert_eq!(m, vec![(905_000, "Standup".to_string(), None)]);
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
/// Files deleted elsewhere leave the shelf. Each folder of this PC that holds one is watched (no
/// polling), and a worker asks the disk: never the loop or a redraw.
struct ShelfWatch {
    wake: std::sync::Arc<dyn Fn() + Send + Sync>,
    files: Vec<std::path::PathBuf>,
    open: bool,
    watches: Vec<preview::Changes>,
    stale: std::sync::Arc<std::sync::atomic::AtomicBool>,
    gone: std::sync::Arc<std::sync::Mutex<Vec<std::path::PathBuf>>>,
}
impl ShelfWatch {
    fn new(wake: impl Fn() + Send + Sync + 'static) -> Self {
        Self {
            wake: std::sync::Arc::new(wake),
            files: Vec::new(),
            open: false,
            watches: Vec::new(),
            stale: Default::default(),
            gone: Default::default(),
        }
    }
    /// The shelf as it is now, and whether its card is open. Returns the files found gone.
    fn look(&mut self, files: Vec<&std::path::Path>, open: bool) -> Vec<std::path::PathBuf> {
        use std::sync::atomic::Ordering;
        if !self
            .files
            .iter()
            .map(|f| f.as_path())
            .eq(files.iter().copied())
        {
            self.files = files.iter().map(|f| f.to_path_buf()).collect();
            let mut folders: Vec<_> = (files.iter())
                .filter(|f| preview::on_fixed_drive(f))
                .filter_map(|f| f.parent())
                .collect();
            folders.sort_unstable();
            folders.dedup();
            // shortcut: 16 folders are watched (a thread each); the card's own look covers the
            // rest.
            self.watches = (folders.into_iter().take(16))
                .filter_map(|folder| {
                    let (stale, wake) = (self.stale.clone(), self.wake.clone());
                    preview::Changes::names(folder, move || {
                        stale.store(true, Ordering::Release);
                        wake()
                    })
                    .ok()
                })
                .collect();
            self.stale.store(true, Ordering::Release);
        }
        // Folders that are not watched (network, USB) are asked as the card opens.
        if open && !std::mem::replace(&mut self.open, open) {
            self.stale.store(true, Ordering::Release);
        }
        self.open = open;
        if self.stale.swap(false, Ordering::AcqRel) && !self.files.is_empty() {
            let (files, gone, wake) = (self.files.clone(), self.gone.clone(), self.wake.clone());
            let _ = std::thread::Builder::new()
                .name("shelf-look".into())
                .spawn(move || {
                    // Only "not there" in a folder that is: an unplugged disk or a sleeping
                    // server drops nothing.
                    let missing = files.into_iter().filter(|f| {
                        std::fs::symlink_metadata(f)
                            .is_err_and(|e| e.kind() == std::io::ErrorKind::NotFound)
                            && f.parent().is_some_and(|p| p.is_dir())
                    });
                    let mut missing: Vec<_> = missing.collect();
                    if !missing.is_empty()
                        && let Ok(mut gone) = gone.lock()
                    {
                        // Two looks can overlap (one delete wakes the watcher twice): name it once.
                        missing.retain(|m| !gone.contains(m));
                        gone.extend(missing);
                        wake();
                    }
                });
        }
        self.gone
            .lock()
            .map_or_else(|_| Vec::new(), |mut g| std::mem::take(&mut *g))
    }
}
#[test]
fn a_deleted_file_is_found_gone_and_nothing_else() -> std::io::Result<()> {
    let dir = std::env::temp_dir().join(format!("glass-shelf-watch-{}", std::process::id()));
    std::fs::create_dir_all(&dir)?;
    let (kept, lost) = (dir.join("kept"), dir.join("lost"));
    std::fs::write(&kept, "")?;
    std::fs::write(&lost, "")?;
    // Its folder is not there either: an unplugged disk, not a deleted file.
    let away = dir.join("no-such-folder").join("away");
    let shelf = [kept.as_path(), lost.as_path(), away.as_path()];
    let (tx, rx) = std::sync::mpsc::channel();
    let tx = std::sync::Mutex::new(tx);
    let mut watch = ShelfWatch::new(move || {
        let _ = tx.lock().map(|tx| tx.send(()));
    });
    assert!(watch.look(shelf.to_vec(), false).is_empty());
    std::fs::remove_file(&lost)?;
    let mut gone = Vec::new();
    let end = Instant::now() + Duration::from_secs(5);
    while gone.is_empty() && Instant::now() < end {
        let _ = rx.recv_timeout(Duration::from_millis(100));
        gone = watch.look(shelf.to_vec(), false);
    }
    assert_eq!(gone, std::slice::from_ref(&lost));
    drop(watch);
    let _ = std::fs::remove_dir_all(dir);
    Ok(())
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
static NOTE: std::sync::OnceLock<fn(&'static str, Option<i32>)> = std::sync::OnceLock::new();
/// Where the reason the bar went or was rebuilt, or left a decoration out, is written (fixed
/// words and a code only). Set by the shell.
pub fn on_note(write: fn(&'static str, Option<i32>)) {
    let _ = NOTE.set(write);
}
fn note(reason: &'static str) {
    note_code(reason, None)
}
fn note_code(reason: &'static str, code: Option<i32>) {
    if let Some(write) = NOTE.get() {
        write(reason, code)
    }
}
/// A decoration that fails is noted and left out: it must never end the bar (B118).
pub(crate) fn adorn<T, E: Into<Box<dyn std::error::Error>>>(
    what: &'static str,
    done: std::result::Result<T, E>,
) {
    if let Err(e) = done {
        let e = e.into();
        note_code(what, glass_sys::search::hresult(e.as_ref()));
    }
}
#[test]
fn a_failed_decoration_is_noted_and_left_out() -> Result<()> {
    let ui = Ui::new_proof()?;
    let node = Node::leaf(8, 8, glass_ui::Paint::Empty)?;
    let host = ui.host(Kind::Bar, &node, 100, false)?;
    let motion = glass_ui::Motion::resolve(Preset::Default, "island", |_| None, true, false, false);
    let missing = host.arrive(999_999, [0., 4.], motion);
    assert!(missing.is_err());
    adorn("skipped: a test", missing);
    Ok(())
}
/// The bar that should be on screen and is not (the game gate refused its show at a moment
/// that has passed, a park that was never undone) is shown again. Asked once per pass of the
/// loop, so by events only; over a game the gate still refuses.
fn heal(w: &Window) -> Result<()> {
    if w.host.shown() {
        return Ok(());
    }
    w.host.show_inactive()?;
    note(if w.host.shown() {
        "bar was not on screen: shown again"
    } else {
        "bar not on screen: a full screen holds it"
    });
    Ok(())
}
type Shots = std::sync::Arc<std::sync::Mutex<Vec<(std::path::PathBuf, Option<crate::Image>)>>>;
/// Watches the screenshot folders (Windows, Lightshot, ShareX), once for the life of the bar.
fn watch_shots(shots: &Shots, rest: &std::sync::Arc<std::sync::atomic::AtomicBool>) {
    use glass_sys::shot_folders;
    let mut seen = Vec::new();
    for (dir, deep, lightshot) in [
        (shot_folders::screenshots(), false, false),
        (shot_folders::lightshot_folder(), false, true),
        (shot_folders::sharex_dir(), true, false),
    ] {
        let Some(dir) = dir.filter(|d| !seen.contains(d)) else {
            continue;
        };
        seen.push(dir.clone());
        let (shots, wake) = (shots.clone(), preview::wake());
        shot_folders::watch_folder(dir, deep, lightshot, rest.clone(), move |path| {
            // An old file renamed or moved in is not a new screenshot.
            let made = std::fs::metadata(&path).and_then(|m| m.created());
            let fresh = made.is_ok_and(|t| t.elapsed().is_ok_and(|e| e.as_secs() <= 30));
            if !fresh {
                return;
            }
            let picture = shot_folders::thumb(&path, 64).map(|i| crate::Image {
                width: i.width,
                height: i.height,
                pixels: i.pixels,
            });
            if let Ok(mut list) = shots.lock() {
                list.push((path, picture));
            }
            wake();
        });
    }
}
pub fn run(profile: config::Profile) -> Result<()> {
    let mut s = profile.initial.clone();
    let manual = profile.games.clone();
    let ui = Ui::new().call("bar.ui")?;
    // This thread's dropdowns and pages are menus glass; the bar's own tree switches to the
    // bar's level while it is drawn and mounted (bar_glass below).
    glass_sys::tint::draw_as(Some(glass_sys::tint::Surface::Menus));
    let Some(mut sources) = Sources::new()? else {
        return Ok(());
    };
    let mut window: Option<Window> = None;
    // The bar in its old style, under the new one until it has faded.
    let mut old_bar: Option<(Window, Option<glass_ui::Done>)> = None;
    // Grab opens when this ends: the bar without its tip and hover is on the screen then.
    let mut grab: Option<glass_ui::Done> = None;
    let mut popup: Option<Popup> = None;
    // A replaced menu keeps running its close while the next one opens.
    let mut leaving: Option<Popup> = None;
    // The tone of the card that opened last: the next one's first guess.
    let mut last_tone: Option<glass_ui::Tone> = None;
    // One Control Center host made up front and kept parked between opens (H-B2-4).
    let mut parked: Option<Popup> = None;
    let mut pressure_check: Option<u64> = None;
    let mut cc = panels::initial(&s, clock(false).0);
    let mut shown_wall = (0, 0, 0);
    let worker = glass_sys::controls::Worker::new(cc.live, preview::wake())?;
    // The tray host (a later wave) publishes icons; the chevron shows while there are any.
    glass_sys::controls::tray::set_wake(preview::wake());
    let job_news = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(true));
    {
        let (news, wake) = (job_news.clone(), preview::wake());
        glass_sys::file_tools::set_wake(move || {
            news.store(true, std::sync::atomic::Ordering::Release);
            wake()
        });
    }
    let mut shelf_watch = ShelfWatch::new(preview::wake());
    let mut tray_seen = (u64::MAX, false);
    let mut tray_list: Vec<glass_sys::controls::tray::Icon> = Vec::new();
    let mut d = Data {
        grab: glass_sys::companion::installed().is_some(),
        ..Data::default()
    };
    let mut consent_mic = false;
    let mut center_open = false;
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
    let mut menu_wait = panels::MenuWait::default();
    let mut logo_wait = panels::MenuWait::default();
    let mut loader = lyrics::Loader::default();
    let mut script_choice = lyrics::ScriptChoice::default();
    let mut paste = lyrics::Paste::default();
    let mut playback_clock = PlaybackClock::default();
    // Until when the settings read back may be older than the last timing click.
    let mut lyric_fix_until = 0u64;
    use glass_sys::controls::Media;
    let mut sleep = SleepTimer::default();
    let mut blank: Option<(u64, Data)> = None;
    let mut cover = Cover::default();
    let mut skip_checks = None;
    // The song whose end already asked the player again.
    let mut ended = String::new();
    // Screen off or locked: nothing visual is polled; redraw once on return.
    let _screen = glass_sys::screen::subscribe(preview::wake());
    let mut was_dark = false;
    let mut feedback = ModeFeedback::default();
    let start = Instant::now();
    let mut deadline = start;
    // Whether the feed has answered at all.
    let mut known = false;
    let mut reduce = s.reduce;
    let mut epoch = glass_ui::preferences_epoch();
    // The Glass slider (glass_sys::tint): a change redraws the bar and its open card.
    let mut tint = glass_sys::tint::generation();
    let mut sound = crate::animations::Sound::default();
    let mut voice = crate::animations::Sound::default();
    let mut accent = preview::glass_tone();
    let mut washed = None;
    // The Dock's Control Center tile asks for it (a toggle, like the bar's own icon).
    let control = glass_sys::preview::listen("control")?;
    // Presenter mode: goes on after a shell restart, and follows a mirrored screen.
    let presents = preview::in_shell() && !s.options.contains_key("live_fixture");
    if presents {
        presenter::load();
    }
    let mut mirror = presenter::Follow::default();
    // The camera mirror, the key to speak, the tile on the pointer and what ModePicker's lid
    // was told.
    let mut camera: Option<draw::mirror_card::Mirror> = None;
    let camera_asked = if preview::in_shell() {
        preview::listen("mirror")?
    } else {
        None
    };
    let mut asked_mirror = false;
    // When the battery card's waves start their next drift (0: no card moving).
    let mut waves_due = 0u64;
    let mut speak = crate::extras::Speak::default();
    let mut lid_sends = crate::extras::LidSends::default();
    let mut tile = crate::cc_drag::TileDrag::default();
    // The charge card: what it says, when it is read again, and the count of its percent.
    let mut charge: Option<draw::charge_card::Says> = None;
    let (mut charge_due, mut charge_limit) = (0u64, None);
    let mut counting: Option<(u64, u8, u8, u32)> = None;
    // Another app heard him while muted: the island says it, and shakes once.
    let _muted = preview::in_shell()
        .then(|| glass_sys::muted_talk::watch_island(preview::wake()))
        .flatten();
    let mut muted_seen = glass_sys::muted_talk::island_generation();
    let mut shake = false;
    // OLED care: what the black sheets show now.
    let _rest = preview::in_shell().then(|| glass_sys::rest::subscribe(preview::wake()));
    let mut resting = [0f32; 2];
    let mut in_call = false;
    if preview::in_shell() {
        glass_sys::file_tools::clips::apply(&glass_sys::settings_text());
    }
    // Spotlight's "Ask FRIDAY" row rings here: this part holds her link.
    let asked = glass_sys::preview::listen("friday")?;
    // Settings > Focus "Open Focus".
    let focus_page = glass_sys::preview::listen("focus-page")?;
    // Ctrl+Alt+Q and Spotlight open Grab through here.
    let grab_asked = if preview::in_shell() {
        glass_sys::preview::listen(glass_sys::companion::DOOR)?
    } else {
        None
    };
    let focus_change = if preview::in_shell() {
        preview::listen("focus-change")?
    } else {
        None
    };
    let signals: Vec<_> = std::iter::once(sources.watch.handle())
        .chain(control.as_ref().map(|c| c.signals()[0]))
        .chain(asked.as_ref().map(|c| c.signals()[0]))
        .chain(focus_change.as_ref().map(|c| c.signals()[0]))
        .chain(focus_page.as_ref().map(|c| c.signals()[0]))
        .chain(grab_asked.as_ref().map(|c| c.signals()[0]))
        .chain(camera_asked.as_ref().map(|c| c.signals()[0]))
        .collect();
    // FRIDAY runs as her own private program next to Glass, when installed.
    let friday_exe = glass_sys::friday_link::installed_companion();
    let mut friday: Option<glass_sys::friday_link::Link> = None;
    // Any assistant program may show its state on the island through this door.
    let mut door: Option<glass_sys::rings_door::Door> = None;
    let mut door_wanted = false;
    // And any AI helper that works in a terminal or an app through this one.
    let mut helpers: Option<glass_sys::ai_door::Door> = None;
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
    if let Some(feed) = &live {
        feed.set_steam(steam_wanted(&s));
    }
    let agenda = live_sources.then(|| glass_sys::gcal_feed::start(preview::wake()));
    // The side view is a drawing of one laptop: any other has no reader and no card.
    let ports = (live_sources && glass_sys::ports::drawn_laptop())
        .then(|| crate::port_feed::PortFeed::start(preview::wake(), glass_sys::ports::Ports::read))
        .flatten();
    // The little laptop of a held Shut Down, while the Confirm page is up.
    let mut little: Option<control_center::lid::Held> = None;
    let headphones = (live_sources && preview::in_shell())
        .then(|| glass_sys::headphones::Watch::start(preview::wake()))
        .flatten();
    // Listened to only while "Shut down when done" is on.
    let mut lid: Option<when_done::Lid> = None;
    // What the last reading was asked for, and whether the next one is only remembered.
    let mut port_marks = None;
    let mut port_retry = None;
    let mut port_quiet = true;
    // Files dropped on the bar window, for the shelf (the drop arrives while pumping).
    let carried = std::rc::Rc::new(Carried::default());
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
    let mut level_wheel = LevelWheel::default();
    let mut saver_checked = false;
    // Island moments: the next number, and the slide, pour and rim already played.
    let mut moment = 0u32;
    // The song card button tinted right now.
    let mut tinted_button: Option<usize> = None;
    let mut played = [0u32; 3];
    // Since when the pill has had the song's words on it.
    let mut words_since: Option<u64> = None;
    // Alive 12: unlocks seen, and the day last greeted (saved, so a restart is quiet).
    let mut unlocked = glass_sys::screen::unlocks();
    // Not a bar setting (`s.options` drops it): read where it is written.
    let mut greeted = greeted_day();
    let mut greet_until = 0;
    // Windows key in a game: the bar shows while this says so.
    let mut over = OverGame::default();
    // Video over the whole screen: a resting pointer is waited for, not polled (battery 9).
    let edge_wake = glass_sys::raw_input::PointerWake::new(preview::wake());
    let mut pointed = None;
    // M10: an open panel follows the brightness keys.
    let _brightness = live_sources.then(|| glass_sys::brightness::subscribe(preview::wake()));
    let mut brightness = glass_sys::brightness::generation();
    // Alive 16 and 19: what played last, so each plays once.
    let (mut wifi_known, mut wifi_since) = (None, None::<u64>);
    let (mut was_muted, mut mute_until) = (None, 0u64);
    let (mut risen, mut rise) = (glass_sys::screen::unlocks(), false);
    // The tray app last told the pointer rests on its icon (item 50).
    let mut told: Option<String> = None;
    // The game in front when the bar hid for it, and since when (V1 GameSession).
    let mut game: Option<(String, Instant)> = None;
    // The wallpaper in the bar's rim, and whether an idle bar gave the front back.
    let mut rim = Rim::default();
    let mut window_tone = None;
    let mut handed = false;
    // Allow or Deny AI helpers: the server (Some(None): it could not start) and the request on show.
    let mut ai_ask: Option<Option<glass_sys::ai_ask::Server>> = None;
    let mut asking: Option<draw::ask_card::Asking> = None;
    let mut phone: Option<draw::phone_card::Phone> = None;
    let (mut phone_seen, mut phone_tick) = (None, false);
    let mut app_looks = AppLooks::default();
    // A bar that started again in the same process still has its last look set.
    glass_sys::tint::set_app_look(AppLook::Same);
    // The bar slid off for an app whose glass is "Hidden", and the top edge that calls it back.
    let (mut away, mut away_edge) = (false, VideoEdge::default());
    // It has just come back: its clicks too.
    let mut back = false;
    // How long the parked panel may stay (Settings > memory); Some(None): as long as before.
    let mut parked_until: Option<Option<u64>> = None;
    // New screenshots, read and made small on their own threads; in memory only.
    let shots = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
    let shots_rest = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let mut shot_landed = false;
    if preview::in_shell() && !s.options.contains_key("live_fixture") {
        watch_shots(&shots, &shots_rest);
    }
    loop {
        let mut event = if let Some(w) = &mut window {
            // The pump below draws the whole tree again on a new device.
            if w.host.device_lost() {
                note("bar redrawn: graphics device lost");
            }
            w.pump(&mut popup)?
        } else {
            Input::pump(&mut []).call("bar.pump")?
        };
        if sources.watch.stopped() {
            return Ok(());
        }
        // The card's shine leans on the compositor: a move draws nothing.
        if let (Some((1, Event::Hover(_) | Event::Move(_))), Some(p)) = (event, &mut popup)
            && !p.closing()
        {
            p.over = !matches!(event, Some((_, Event::Hover(None))));
            if matches!(p.kind, Panel::Song | Panel::Player) {
                adorn(
                    "skipped: card lean",
                    p.lean(resolve(&s, &d, Preset::Press, "art_flip")),
                );
            }
        }
        // Control Center's fog wipes under the pointer; nothing is drawn again for it.
        if let (Some((1, Event::Move(_))), Some(p)) = (event, &mut popup)
            && p.effects.foggy()
        {
            adorn("skipped: fog wipe", p.effects.wipe(p.input.position()));
        }
        if matches!(event, Some((1, Event::Move(_)))) {
            event = None;
        }
        let now = start.elapsed().as_millis() as u64;
        // The ask and phone cards answer themselves: nothing under them hears these clicks.
        let mut card_click = None;
        if let Some((1, input @ (Event::Activate(_) | Event::Context(_) | Event::Close))) = event
            && let Some(p) = popup
                .as_mut()
                .filter(|p| matches!(p.kind, Panel::Ask | Panel::Phone))
        {
            if let Event::Activate(id) = input
                && !p.closing()
            {
                card_click = Some((p.kind, id, p.input.take_by_hand()));
            }
            event = None;
        }
        playback_clock.tick(now, h.player.playing(d.playing));
        // A changed clock or time zone is seen on the next pass, not at the next minute.
        let wall = preview::time();
        let wall = (wall.wHour, wall.wMinute, wall.wDay);
        let moved_on = std::mem::replace(&mut shown_wall, wall) != wall;
        let (mut snapshot, held, foreground) = sources.read(
            &manual,
            !blocked && (picker.active || picker.wait().is_zero()),
        )?;
        known |= snapshot.is_some();
        use glass_sys::desktop::FullscreenKind;
        if let Some(k) = held {
            video = k == FullscreenKind::Video;
        }
        // ShareX can show a nonactivating overlay without changing foreground.
        // Check window events, and recheck while it is up in case its destroy
        // event is missed. Capture is not a game or a power-mode change.
        let was_capturing = picker.active;
        // A game has no picker to get out of the way of, and costs no look for one.
        if blocked {
            picker.active = false;
        } else {
            picker.update(sources.stirred, glass_sys::desktop::capture_overlay);
        }
        let capturing = picker.active;
        // Do not tear down the bar or start game tracking for a picker. An
        // ordinary window move also must not invalidate the entire bar.
        let fullscreen = held
            .filter(|_| !capturing)
            .map(|k| k != FullscreenKind::None)
            .filter(|&full| full != blocked);
        // Item 120: the icon's app opened its own window from the panel.
        if cc.page == Page::Tray && popup.is_some() {
            let before = h.tray_before;
            h.tray_opened(|| glass_sys::desktop::other_app_front(before));
        }
        // Over a game, a click on the bar or its card can close Start and hand the game the
        // front: the pointer says it is still ours.
        let on_ui = over.0 && {
            let screen = preview::display();
            let card = popup.as_ref().filter(|p| !p.closing()).and_then(|p| {
                let size = p.host.layer(CARD).ok()?.Size().ok()?;
                let edge = (20. * p.host.scale()) as i32;
                Some([p.xy[0], p.xy[1], size.X as i32 + edge, size.Y as i32 + edge])
            });
            pointer_on_ui(
                glass_sys::widget_data::pointer(),
                screen.pixels,
                ((s.height(false) + 6) * screen.percent / 100) as i32,
                card,
            )
        };
        // A tray icon's own menu or flyout taking the front is not a click elsewhere.
        let tray_held = h.tray_held(now, glass_sys::controls::tray::menu_up);
        if foreground && !tray_held && !on_ui {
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
                playback_clock.take(new, false, &d);
                d.position_ms = new.position_ms;
                d.duration = new.duration;
                snapshot = None;
            } else if let Some(wait) = song_stays(&d, new) {
                let until = blank.as_ref().map_or(now + wait, |v| v.0.min(now + wait));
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
                // Not a new report: the clock keeps running from the last one.
                (new.stamp, new.position_ms) = playback_clock.report;
                new.age_ms = d.age_ms;
            } else {
                blank = None
            }
        }
        if blank.as_ref().is_some_and(|b| now >= b.0) {
            snapshot = blank.take().map(|b| b.1)
        }
        if let Some(new) = snapshot.as_mut() {
            let flip = resolve(&s, new, Preset::Smooth, "art_flip");
            if let Some(back) = glass_sys::controls::take_skip() {
                cover.previous = back.then_some(now);
            }
            cover.read(new, flip.live && !flip.instant, now);
        }
        if let Some((until, _)) = &blank {
            deadline = deadline.min(start + Duration::from_millis(*until))
        }
        if let Some(until) = cover.until {
            deadline = deadline.min(start + Duration::from_millis(until))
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
        let peek = blocked
            && !video
            && !capturing
            && winkey(&s.options)
            && glass_sys::desktop::peek(
                over.0,
                true,
                glass_sys::desktop::exclusive_game(),
                glass_sys::desktop::front(h.tray_menu.is_some()),
                on_ui,
            );
        over.set(peek);
        h.peek = peek;
        // Nothing acts while the bar is hidden or only drawn over a video.
        let locked = blocked && !peek;
        // (Another app in front closes the open card: seen at once, not at the next redraw.)
        let mut changed = snapshot.is_some() || foreground || moved_on;
        // A snapshot above is already current; this is the wait running out on its own.
        if snapshot.is_none() {
            changed |= cover.expire(&mut d, now);
        }
        changed |= cc.expire_focus();
        changed |= h.activities.expire_confirmation(now);
        // Not under an open timer card: it would close while he reads it.
        if h.clock_card != Some(activities::Kind::Timer) {
            changed |= h.activities.expire_timer(now);
        }
        // Allow or Deny AI helpers: only with Settings "Ask on the island" on.
        let asks = preview::in_shell()
            && panels::live(&s)
            && !s.options.contains_key("live_fixture")
            && s.options.get("ai_ask").is_some_and(|v| v == "1");
        if !asks {
            changed |= asking.take().is_some();
            ai_ask = None;
        } else if ai_ask.is_none() {
            // Refused (an old bar still holds the pipe): tried again at the next start.
            ai_ask = Some(glass_sys::ai_ask::Server::start(preview::wake()).ok());
        }
        if let Some(server) = ai_ask.as_ref().and_then(Option::as_ref) {
            let resting = blocked || glass_sys::screen::off() || presenter::active();
            server.rest(resting);
            if asking.is_some() && (resting || server.gone()) {
                (asking, changed) = (None, true);
            }
            if !resting
                && asking.is_none()
                && let Some(ask) = server.next()
            {
                match draw::ask_card::lines(&ask.text, draw::ask_card::columns(&ui)?) {
                    Some(lines) => {
                        asking = Some(draw::ask_card::Asking {
                            ask,
                            lines,
                            since: now,
                            shown: None,
                        });
                        // In place of any card.
                        (h.card, h.shelf, h.clock_card, h.pinned) = (None, false, None, false);
                        h.call_peek = CallPeek::Closed;
                        (camera, changed) = (None, true);
                    }
                    // Too long to be read whole: the helper's own prompt asks.
                    None => server.answer(None),
                }
            }
            if let Some((Panel::Ask, id, by_hand)) = card_click
                && let Some(a) = &asking
                && let Some(answer) = a.answer(id, by_hand, now)
            {
                server.answer(answer);
                (asking, changed) = (None, true);
            }
        }
        // Send to phone: the card holds the port, so whatever takes its place closes it.
        if phone.is_some()
            && (matches!(
                card_click,
                Some((Panel::Phone, draw::phone_card::CANCEL, _))
            ) || blocked
                || glass_sys::screen::off()
                // (A viewer on the same Wi-Fi could scan the code.)
                || presenter::active()
                || h.call_peek.visible(now)
                || asking.is_some()
                || h.card.is_some()
                || h.shelf
                || h.clock_card.is_some()
                || camera.is_some()
                || phone.as_mut().is_some_and(|m| m.over(now)))
        {
            (phone, changed) = (None, true);
        }
        let seen = phone.as_ref().map(|m| m.view(now).key());
        if seen != phone_seen {
            phone_tick = seen.is_some_and(|k| k.0 == Ok(glass_sys::phone_send::State::Sent));
            (phone_seen, changed) = (seen, true);
        }
        // New screenshots join the shelf.
        shots_rest.store(
            s.options.get("shelf_shots").is_some_and(|v| v == "0")
                || s.options.get("live_shelf").is_some_and(|v| v == "0")
                || blocked && !video,
            std::sync::atomic::Ordering::Release,
        );
        let new_shots = shots.lock().map(|mut l| std::mem::take(&mut *l));
        for (file, picture) in new_shots.unwrap_or_default() {
            let quiet = blocked || presenter::active();
            h.activities.shot(file, picture, now, quiet);
            (shot_landed, changed) = (!quiet, true);
        }
        // "Different glass for different apps": the bar and the Dock follow the app in front.
        if preview::in_shell() && !blocked {
            let front = if d.app_key.is_empty() {
                (d.app == "Desktop").then_some(AppLook::Same)
            } else {
                let value = s.options.get("bar_app_glass").map_or("", String::as_str);
                Some(
                    config::app_glass(value)
                        .get(&d.app_key)
                        .copied()
                        .unwrap_or_default(),
                )
            };
            if let Some(look) = app_looks.follow(front, now) {
                glass_sys::tint::set_app_look(look);
            }
        }
        let unlocks = glass_sys::screen::unlocks();
        if unlocks != unlocked && live_sources {
            unlocked = unlocks;
            // shortcut: 10 s for the bar to come back; behind full screen longer, the next
            // unlock greets.
            greet_until = now + 10_000;
        }
        if greets(&mut greet_until, now, blocked || capturing) {
            let today = glass_sys::screen::today();
            if glass_sys::screen::first_of_day(&mut greeted, today) {
                if preview::in_shell()
                    && let Ok(mut shared) = glass_core::shared()
                {
                    // Unsaved, a restart greets once more: harmless.
                    let _ = shared.set("greeted_day", &today.to_string());
                }
                let t = glass_sys::preview::time();
                h.activities
                    .greet(&d, u64::from(t.wHour) * 60 + u64::from(t.wMinute), now);
                changed = true;
            }
        }
        if h.player.slide.as_ref().is_some_and(|v| v.until <= now) {
            h.player.slide = None;
        }
        if h.player.pour.as_ref().is_some_and(|v| v.until <= now) {
            h.player.pour = None;
        }
        if focus_change.as_ref().is_some_and(|c| c.requested())
            && let Some(name) = crate::center::take_focus_change()
            && !blocked
            && !capturing
            && live_sources
        {
            h.activities.focus_changed(name, now);
            changed = true;
        }
        // The Focus icon: the same signal wakes the bar for it.
        if live_sources && d.focus != crate::center::focus_now() {
            d.focus = crate::center::focus_now();
            changed = true;
        }
        // Some apps signal the skip before publishing the track and never
        // signal a second time. Only poll after a transport command, off-thread.
        if let Some((at, index)) = skip_checks
            && now >= at
        {
            if !locked && index < SKIP_DELAYS.len() {
                // 445 ms after the click the player has not answered: say so.
                if index == 3 && skip_waits(h.player.notice) {
                    h.player.slow = true;
                    changed = true;
                }
                sources.status.check_track();
                skip_checks = Some((now + SKIP_DELAYS[index], index + 1));
            } else {
                skip_checks = None;
                // The command can be accepted by the queue but refused by
                // the player. Never leave a predicted icon inverted forever.
                h.player.toggle = false;
                h.player.notice = "";
                h.player.slow = false;
                playback_clock.unskip(&mut d);
                changed = true;
            }
        }
        if grab_asked.as_ref().is_some_and(|c| c.requested()) {
            // Without a bar on screen there is nothing to take out of the picture.
            if window.is_none() || blocked {
                glass_sys::companion::start();
            } else {
                (h.grab, changed) = (true, true);
            }
        }
        // Taken before the branches that skip the rest of the pass, or its event stays set and
        // the wait spins. Under a game or a picker it is dropped, never opened later.
        asked_mirror |= camera_asked.as_ref().is_some_and(|c| c.requested());
        asked_mirror &= !blocked && !capturing;
        if control.as_ref().is_some_and(|c| c.requested()) && !blocked {
            h.click(&s, Route::Center);
            changed = true;
        }
        if focus_page.as_ref().is_some_and(|c| c.requested()) && !blocked {
            h.open_focus();
            changed = true;
        }
        h.activities.charge_card = s.live.battery_fill && preview::in_shell();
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
            // An eye break is dropped, never queued, where a pill would disturb.
            if r == glass_sys::live::Request::EyeBreak
                && (blocked
                    || capturing
                    || recording
                    || h.activities.active_call().is_some()
                    || glass_sys::notifications::sharing()
                    || presenter::active()
                    || crate::center::quiet_now())
            {
                continue;
            }
            h.activities.request(r, now);
            changed = true;
        }
        // V1 Countdown: the chime at once (also in a game), and a banner, which the
        // Notification Center holds until no game holds the screen.
        if h.activities.timer_rang(now) {
            if glass_sys::sounds::enabled() {
                glass_sys::sounds::play(glass_sys::sounds::Sound::TimerDone);
            } else {
                glass_sys::live::chime();
            }
            let _ = glass_sys::preview::ask("lid-timer");
            let _ = glass_sys::preview::ask(if h.activities.in_session() {
                "break-done"
            } else {
                "timer-done"
            });
            changed = true;
        }
        // The focus session's quiet, also when it rings during a game.
        if let Some(q) = h.activities.take_quiet(now)
            && live_sources
            && preview::in_shell()
            && panels::live(&s)
        {
            let quiet = crate::center::quiet_now();
            h.activities.quiet_is(crate::center::session_quiet(q), now);
            // The session rang or was reset by itself: the quiet just went off, say so now (the
            // center's own word for it comes a frame later). A click on Stop says it below.
            if quiet && !blocked && !capturing && !crate::center::quiet_now() {
                h.activities.focus_changed("Focus off", now);
                changed = true;
            }
        }
        if let Some(Ok(items)) = agenda.as_ref().map(glass_sys::gcal_feed::Feed::try_recv) {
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
        let want = live_sources && preview::in_shell() && s.live.enabled(activities::Kind::Friday);
        if want != door_wanted {
            door_wanted = want;
            door = want
                .then(|| {
                    let name = glass_sys::rings_door::name().ok()?;
                    glass_sys::rings_door::Door::open(name, preview::wake()).ok()
                })
                .flatten();
            if door.is_none() {
                changed |= h.activities.assistant(None, now);
            }
        }
        let want = live_sources && preview::in_shell() && s.live.enabled(activities::Kind::Ai);
        if want != helpers.is_some() {
            // (A name that cannot be read is asked for again: it does not fail in practice.)
            helpers = want
                .then(glass_sys::ai_door::name)
                .and_then(|n| n.ok())
                .map(|n| glass_sys::ai_door::Door::open(n, preview::wake()));
            if helpers.is_none() {
                changed |= h.activities.ai(None, now);
            }
        }
        // Not behind a game or a dark screen: "done" is said when it can be seen.
        if let Some(door) = &helpers {
            let rests = blocked || glass_sys::screen::off();
            door.rest(rests);
            if !rests && let Some(said) = door.take() {
                changed |= h.activities.ai(Some(said), now);
            }
        }
        let mut voiced = None;
        if let Some(door) = &door {
            door.rest(blocked);
            if let Some(said) = door.take() {
                voiced = said.as_ref().map(|(_, say)| say.level);
                changed |= h.activities.assistant(said, now);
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
            // M10: an open panel follows the volume keys. (Brightness is not sampled here.)
            let open = popup
                .as_ref()
                .is_some_and(|p| p.panel.is_some() && !p.closing());
            let level = |d: &Data| (d.volume, d.muted);
            // The radios too: a network or device that came or went by itself.
            if follows_volume(level(&d), level(&new), open, cc.pressed.is_some())
                || follows_volume(panels::radios(&d), panels::radios(&new), open, false)
            {
                worker.request();
            }
            let track = new.media_id != d.media_id
                || new.title != d.title
                || new.album != d.album
                || new.artist != d.artist
                || new.duration != d.duration;
            playback_clock.take(&mut new, track, &d);
            if track {
                // Metadata often arrives before Playing when skipping while
                // paused. Keep the bounded playback reads through that gap.
                paste.cancel();
                if !s.options.contains_key("live_fixture") {
                    loader.request(&s.lyrics, &new);
                }
                let drawer = std::mem::take(&mut h.player.listening);
                let hovered = h.player.hovered;
                h.player = Default::default();
                h.player.hovered = hovered;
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
            if cc.live && check_saver(!saver_checked, d.ac, new.ac) {
                saver_checked = true;
                worker.request_system(false);
            }
            let alive = !blocked
                && crate::animations::lively(&s, &new, Preset::Default, "status").is_some();
            if connected(&mut wifi_known, new.wifi) && alive {
                wifi_since = Some(now);
            }
            if new.volume.is_some() && was_muted.replace(new.muted) == Some(false) {
                mute_until = if new.muted && alive { now + 450 } else { 0 };
            }
            carry_over(&d, &mut new);
            if !blocked
                && crate::animations::lively(&s, &new, Preset::Default, "art_flip").is_some()
            {
                moment += 1;
                if let Some(mut v) = draw::Slide::between(&d, &new, cover.forward, now, moment) {
                    v.worded = words_seen(words_since, now);
                    v.room = window.as_ref().map_or(0, |w| w.layout.music.w);
                    h.player.slide = Some(v);
                }
                if let Some(v) = draw::Pour::between(&d, &new, now, moment) {
                    h.player.pour = Some(v);
                }
            }
            d = new;
            d.menu_labels = panels::menu_labels(&cc.menus);
        }
        // (Also behind a game or a full-screen video: the music would go on from the speakers.)
        if headphones.as_ref().is_some_and(|w| w.gone())
            && cc.live
            && !d.media_id.is_empty()
            && glass_sys::headphones::pauses(
                on(&s, "pause_on_headphones_out"),
                d.playing,
                glass_sys::desktop::game_foreground() || glass_sys::desktop::game_holds_screen(),
                recording || h.activities.active_call().is_some(),
            )
        {
            worker.set_live(true);
            if worker.submit_player(Media::Pause, &d.media_id, &d.title) {
                h.activities.headphones_out(d.media_id.clone(), now);
                changed = true;
            }
        }
        if presents {
            presenter::expire();
            let wanted = on(&s, "presenter_auto");
            let screens = glass_ui::display_generation();
            if let Some(mode) = mirror.step(screens, wanted, presenter::mode(), presenter::mirrored)
            {
                presenter::set(mode);
            }
        }
        // (A new snapshot above came without it.)
        changed |= d.presenting != presenter::active();
        d.presenting = presenter::active();
        h.present(d.presenting);
        if changed && live_sources {
            let line = if on(&s, "power_warnings") {
                h.activities.cut_off()
            } else {
                String::new()
            };
            glass_sys::cut_off::publish(&line);
            glass_sys::cut_off::share(&line);
        }
        let dark = glass_sys::screen::off();
        changed |= was_dark && !dark;
        was_dark = dark;
        let when = h.activities.when_on() && live_sources && preview::in_shell();
        if when {
            let game = blocked && !video || peek || glass_sys::desktop::game_foreground();
            let around = when_done::Around {
                game,
                lid: lid.as_ref().is_some_and(when_done::Lid::closed),
                video: blocked && video,
            };
            if h.activities.when_tick(now, around, &mut when_done::Windows) {
                // Someone who is typing keeps his keys: only a countdown nobody sits at takes them.
                h.closing_keys = h.activities.closing_at().is_some() && when_done::away();
                changed = true;
            }
        }
        changed |= h.activities.when_back(now, !when_done::away());
        if !when {
            lid = None;
        } else if lid.is_none() {
            lid = when_done::Lid::watch(preview::wake()).ok();
        }
        if let Some(feed) = &ports {
            if dark || !s.live.enabled(activities::Kind::Port) {
                // Whatever happens now is no news later.
                (port_quiet, port_marks) = (true, None);
            } else if !blocked && !capturing {
                let marks = Some((
                    d.ac,
                    glass_sys::meter::devices_generation(),
                    glass_ui::display_generation(),
                ));
                let old = feed.take();
                if port_marks.is_none() {
                    // Back from a game or a dark screen: what waited is old news.
                    feed.ask();
                    port_marks = marks;
                } else {
                    if let Some(seen) = old {
                        h.activities
                            .ports(seen, std::mem::take(&mut port_quiet), now);
                        changed = true;
                    }
                    let retry = h.activities.ports_retry();
                    if port_marks != marks || retry.is_some_and(|t| now >= t && port_retry != retry)
                    {
                        feed.ask();
                        port_marks = marks;
                        port_retry = retry;
                    }
                }
            }
        }
        if live_sources {
            let gone = shelf_watch.look(h.activities.shelf(now), h.shelf);
            if h.activities.drop_missing(&gone) {
                if h.activities.shelf(now).is_empty() && h.activities.job_now().is_none() {
                    h.shelf = false;
                }
                changed = true;
            }
        }
        // A file tool: the island is seen from here on, so a result's 8 seconds start now.
        if live_sources && !dark && !blocked && !capturing {
            if job_news.swap(false, std::sync::atomic::Ordering::AcqRel) {
                h.activities
                    .job(glass_sys::file_tools::view(), &s.live, now);
                changed = true;
            }
            // Its line goes only once the pointer has left the card: the rows below would move
            // up just before a click.
            let read =
                (popup.as_ref()).is_some_and(|p| p.kind == Panel::Shelf && p.over && !p.closing());
            if !read && h.activities.job_over(now) {
                glass_sys::file_tools::clear();
                changed = true;
            }
        }
        let step = wifi_since.map_or(0, |t| wifi_step(now - t));
        if step == 0 {
            wifi_since = None;
        }
        let stroke = now < mute_until;
        if (step, stroke) != (d.wifi_step, d.mute_line) {
            (d.wifi_step, d.mute_line) = (step, stroke);
            changed = true;
        }
        let unlocks = glass_sys::screen::unlocks();
        if unlocks != risen {
            risen = unlocks;
            rise = !blocked && !capturing;
            changed = true;
        }
        let level = glass_sys::brightness::generation();
        if level != brightness {
            brightness = level;
            if cc.pressed.is_none()
                && popup
                    .as_ref()
                    .is_some_and(|p| p.panel.is_some() && !p.closing())
            {
                worker.request();
            }
        }
        let metering = d.playing
            && !dark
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
        sound.poll(metering, Instant::now(), s.fps);
        // Against what is drawn: the inner wait may have seen the flip first.
        changed |= d.quiet != sound.quiet;
        d.quiet = sound.quiet;
        if foreground {
            cc.menus.clear();
            d.menu_labels.clear();
        }
        if (foreground || sources.renames) && !blocked && s.menus {
            worker.request_menus();
        }
        if let Some(mut new) = profile.take() {
            if preview::in_shell() {
                glass_sys::file_tools::clips::apply(&glass_sys::settings_text());
            }
            cc.live = panels::live(&new);
            worker.set_live(cc.live && !locked);
            if !panels::same_style(&s, &new) {
                cc = panels::initial(&new, clock(false).0);
                preload_controls = cc.live;
                popup = None;
                parked = None;
                if let Some(w) = window.take() {
                    old_bar = Some((w, None));
                }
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
            if now < lyric_fix_until {
                new.lyrics.keep_offsets(&s.lyrics);
            }
            if new.lyrics != s.lyrics && !new.options.contains_key("live_fixture") {
                loader.request(&new.lyrics, &d);
            }
            reduce = new.reduce;
            // An app pinned or unpinned (here or in Settings): the tray list is sorted again.
            if ["tray_hidden", "tray_pins"]
                .iter()
                .any(|&k| new.options.get(k) != s.options.get(k))
            {
                tray_seen.0 = u64::MAX;
                d.tray_rev = u64::MAX;
            }
            s = new;
            if let Some(feed) = &live {
                feed.set_steam(steam_wanted(&s));
            }
            changed = true;
        }
        if capturing || blocked {
            // Both paths can skip the normal meter tick and sleep until the desktop returns.
            voice.poll_call(false, Instant::now(), s.fps);
            h.call_peek = CallPeek::Closed;
        }
        if capturing && !blocked {
            // A picker is up: bar, islands and card stay as they are (B148). Nothing is
            // shown, raised or rebuilt until it closes; its own window lies above them.
            // The mirror is left out of captures, so the camera is given back.
            camera = None;
            // And the key to speak: it holds Esc, which is the picker's way out.
            speak.register(None);
            speak.run = None;
            h.activities.speaking(None);
            // (a style that changes under a picker leaves no bar up in its picture)
            old_bar = None;
            if !was_capturing {
                h.picker_up(now);
                cc.pressed = None;
            }
            // Esc is the picker's: a card in front hands the keyboard back.
            if let Some(focus) = popup.as_ref().and_then(|p| p.focus.as_ref()) {
                focus.give_back();
            }
            pill = None;
            Input::wait_events(None, &signals, picker.wait()).call("bar.wait")?;
            continue;
        }
        // Redrawn, never shown again here: that would raise it. `heal` covers a lost show.
        if was_capturing && !blocked {
            changed = true;
        }
        let video_watch = blocked
            && video
            && !capturing
            && s.options.get("bar_fullscreen").is_none_or(|v| v != "hide");
        if !video_watch && (blocked || !away) {
            edge_wake.disarm();
        }
        let revealed = peek
            || if video_watch {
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
            // Nothing below runs in a game or full screen: the camera and the key to speak
            // are given back here.
            camera = None;
            speak.register(None);
            speak.run = None;
            h.activities.speaking(None);
            old_bar = None;
            cc.hear(false, glass_sys::app_sound::AppSound::shared, preview::wake);
            port_quiet = true;
            port_marks = None;
            if window.is_some() || fullscreen.is_some() || capturing {
                h.activities.quiet();
                worker.set_live(false);
                worker.watch(None);
                cc.pressed = None;
                popup = None;
                parked = None;
                if window.take().is_some() {
                    note(if video {
                        "bar hidden: full-screen video"
                    } else {
                        "bar hidden: game or full screen"
                    });
                }
                leaving = None;
                h = Interaction {
                    activities: std::mem::take(&mut h.activities),
                    ..Default::default()
                };
            }
            // Woken for the timer's alert too (the island itself stays hidden).
            let mut wait = h
                .activities
                .timer_end(now)
                .into_iter()
                .chain(h.activities.when_next(now))
                .min()
                .map_or(3_600_000, |t| t.saturating_sub(now).max(1));
            // Sleep timer and Keep awake expire here too (after the teardown above, which
            // revokes the permit).
            let live_player = cc.live && !d.fixture && !s.options.contains_key("live_fixture");
            sleep.update(live_player, &d.media_id);
            if sleep.tried && !d.playing {
                sleep = SleepTimer::default();
            }
            if sleep.due(now, true) {
                if live_player && d.playing && sleep.follows(&d.media_id) {
                    // Kept until the player reads paused: if refused here, it fires again
                    // once full screen ends.
                    sleep.tried = true;
                    worker.set_live(cc.live);
                    worker.submit_player(Media::Pause, &d.media_id, &d.title);
                } else {
                    sleep = SleepTimer::default();
                }
            }
            if live_sources {
                keep_awake_tick(&mut awake, &awake_seen, &worker, cc.live, true, now);
            }
            let due = [sleep.wake(now), awake.wake(now).filter(|_| live_sources)];
            if let Some(t) = due.into_iter().flatten().min() {
                wait = wait.min(t - now);
            }
            // Settings > Menu Bar "Full-screen video and games" = Clock pill (V1): over
            // fullscreen video the time alone, top centre; games (or "Hide") get nothing.
            if capturing {
                wait = wait.min(100);
            }
            if video_watch {
                // A moving pointer is read ten times a second; a resting one wakes us.
                let at = glass_sys::widget_data::pointer();
                if at == pointed {
                    edge_wake.arm();
                    // Touch and pen move the pointer without raw mouse input.
                    wait = wait.min(1000);
                } else {
                    pointed = at;
                    wait = wait.min(100);
                }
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
            Input::wait_events(None, &signals, blocked_wait(wait)).call("bar.wait")?;
            continue;
        }
        pill = None;
        if fullscreen == Some(false) || (revealed && window.is_none()) {
            worker.set_live(cc.live);
        }
        if fullscreen == Some(false) {
            awake.unblock();
        }
        if live_sources {
            // (`blocked` here: the clock pill or the bar revealed over a full-screen video.)
            let ended = keep_awake_tick(&mut awake, &awake_seen, &worker, cc.live, locked, now);
            cc.system.awake_mode = AWAKE_MODES
                .iter()
                .position(|m| *m == awake.value)
                .unwrap_or(0);
            if ended && awake.value != "off" {
                deadline = deadline.min(start + Duration::from_millis(awake.retry_after));
            } else if let Some(end) = awake.end() {
                deadline = deadline.min(start + Duration::from_millis(end));
            }
        }
        if preload_controls && !peek && !glass_sys::desktop::game_holds_screen() {
            preload_controls = false;
            panels::refresh(&worker, &mut cc, false, &s);
            // The logo menu's card and recent items too: without them it opened bare and
            // filled in under the pointer half a second later.
            // shortcut: opened within that first half second, it still fills in late.
            worker.request_system(true);
        }
        if cc.quick_busy() {
            changed |= cc.poll_quick(Instant::now());
            deadline = deadline.min(Instant::now() + Duration::from_millis(100));
        }
        // (The waiting answers first: after a full-screen spell a row's time may be up.)
        if panels::sync(
            &worker,
            &mut cc,
            &mut d,
            &s,
            h.card.is_some(),
            [&mut menu_wait, &mut logo_wait],
        ) {
            changed = true
        }
        changed |= cc.rows_tick(Instant::now());
        if cc.links.unsure() {
            worker.request();
        }
        let revision = glass_sys::controls::tray::revision();
        let fresh = takes_tray(
            tray_seen.0 != revision || d.tray_rev == u64::MAX,
            event.is_some(),
        );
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
        // (u64::MAX: a reread waiting out this pass.)
        if fresh || (d.tray_rev != revision && d.tray_rev != u64::MAX) {
            d.tray = tray_list.clone();
            d.tray_rev = revision;
            changed = true;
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
                if !locked {
                    sources.status.check_track();
                }
                feedback.check = Some(now + 200);
            }
        }
        h.player.sleep_until = sleep.until;
        h.player.sleep_minutes = sleep
            .until
            .map_or(0, |until| until.saturating_sub(now).div_ceil(60000));
        // Revealed over full screen, the pause would be refused: it waits for the branch above.
        if !locked && sleep.due(now, false) {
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
            changed = true;
        }
        if let Some(w) = &window
            && changed_screen(w.display, display)
        {
            note("bar rebuilt: display changed");
            popup = None;
            parked = None;
            window = None;
            h = Interaction {
                activities: std::mem::take(&mut h.activities),
                ..Default::default()
            };
        }
        let empty = matches!(event, Some((0, Event::Press(usize::MAX))));
        let lost = popup.as_ref().is_some_and(|p| {
            !p.closing() && p.focus.as_ref().is_some_and(glass_ui::MenuFocus::lost)
        });
        // (A game or a video keeps the front whatever happens here.)
        if let Some(w) = &window {
            let ours = glass_sys::desktop::front_window() == w.host.hwnd().0 as isize;
            let idle = event.is_none()
                && h.pressed.is_none()
                && h.card.is_none()
                && !blocked
                && popup.as_ref().is_none_or(Popup::closing);
            if hands_back(ours, idle, &mut handed)
                && !glass_sys::desktop::game_holds_screen()
                && let Some(app) = glass_sys::mission::front_app()
            {
                glass_sys::mission::refront(w.host.hwnd().0 as isize, app);
            }
        }
        let on_bar = lost
            && window.as_ref().is_some_and(|w| {
                glass_sys::widget_data::pointer()
                    .is_some_and(|at| on_target(&w.layout, at, w.y, w.display.percent))
            });
        let dismiss = dismisses(empty, tray_held, lost, on_bar);
        if empty {
            // Spotlight, Apps, About and ModePicker close as for a click elsewhere.
            glass_ui::dismiss_front_menu();
            h.tray_menu = None;
        }
        if dismiss {
            dismissed(&mut h);
        }
        let interaction = event.is_some() || dismiss;
        // Press feel for every card button, read before anything below takes the event.
        let song = h.song_card(now);
        if let (Some((1, input)), Some(p)) = (event, &mut popup)
            && card_press(p.kind, song)
        {
            let press = resolve(&s, &d, Preset::Press, "press");
            adorn(
                "skipped: card press",
                p.press(input, h.player.lyric_menu, press),
            );
        }
        // (The song card's follows `h.player.hovered`, a menu's its own effects.)
        if let (Some((1, Event::Hover(id))), Some(p)) = (event, &mut popup)
            && (card_press(p.kind, false) || matches!(p.kind, Panel::Call(..)))
        {
            adorn(
                "skipped: card tint",
                p.tint(id, resolve(&s, &d, Preset::Snappy, "press")),
            );
        }
        // A tools tile presses and tints its own layer, then acts as the button it stands for.
        event = tile_click(event, popup.as_ref().map(|p| p.kind));
        changed |= listening.poll(&mut h.player.listening);
        if live_player
            && !locked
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
        // Wheel on the sound or battery icon: send the step and go on; the new level arrives
        // with Windows' own event, so the bar is not rebuilt per wheel message.
        if let Some((0, Event::Wheel(id, delta))) = event
            && !dismiss
            && s.options.get("bar_scroll").is_none_or(|v| v != "0")
            && let Some(w) = &window
            && let Some(step) = level_wheel.turn(wheel_icon(&w.layout, id), delta)
        {
            if let Some(command) = step {
                worker.submit(command);
            }
            event = None;
            if !changed && fullscreen.is_none() {
                continue;
            }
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
        // A wheel over a slider moves it: handled below as a click at its new level.
        let mut wheel_x = None;
        if let (Some((1, Event::Wheel(id, delta))), Some(p)) = (event, &popup)
            && !dismiss
            && !p.closing()
            && h.card.is_some()
            && let Some(hit) = p.panel.as_ref().and_then(|f| f.find(id))
            && let Some(step) = slider_wheel(&mut level_wheel, &cc, hit, delta)
        {
            if let Some(x) = step {
                wheel_x = Some(x);
                cc.pressed = Some(id);
                event = Some((1, Event::Activate(id)));
            } else {
                event = None;
                if !changed && fullscreen.is_none() {
                    continue;
                }
            }
        }
        if let (Some((1, input)), Some(p)) = (&event, &mut popup)
            && !p.closing()
            && !dismiss
            && let Some(scroll) = p.input.scroller()
        {
            // (Escape goes back too.)
            if p.panel.is_some()
                && matches!(input, Event::Activate(_) | Event::Press(_) | Event::Close)
            {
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
                    if let Some(f) = &p.panel
                        && let Some(hit) = f.find(*id)
                        && let top = f.top
                        && hit.r.y >= top
                    {
                        let y = (hit.r.y - top) as f32 * p.host.scale();
                        let room = p.host.layer(control_center::render::VIEWPORT)?.Size()?.Y;
                        let desired = (y + hit.r.h as f32 * p.host.scale() - room).min(y);
                        scroll.drag_to(scroll.position()?.clamp(desired, y))?;
                    }
                }
                _ => {}
            }
        }
        // A lid that closed passes its button on: only with nothing else waiting, so an Esc or a
        // let go that came late in a slow pass is heard first.
        let mut lid_shut = false;
        if !popup
            .as_ref()
            .is_some_and(|p| p.panel.is_some() && !p.closing())
            || cc.page != Page::Confirm
            || h.card.is_none()
            || dismiss
        {
            little = None;
        } else if event.is_none()
            && let Some(id) =
                control_center::lid::due(&mut little, start.elapsed().as_millis() as u64)
        {
            event = Some((1, Event::Activate(id)));
            lid_shut = true;
        }
        // Control Center's Keep awake tile, mirrored to Settings (on = Always, V1's chips).
        let mut tile_awake = None;
        // A panel that goes puts the tile back.
        if cc.held.is_some() && (h.card.is_none() || dismiss || cc.page != Page::Center) {
            cc.put_back([0.; 2]);
        }
        changed |= std::mem::take(&mut tile.dirty);
        if let (Some((1, input)), Some(p)) = (&event, &mut popup)
            && let Some(frame) = &p.panel
        {
            // A More icons tile dropped on the bar goes into it (pinned); a drifted click
            // released on its own tile is still a click.
            let mut input = *input;
            if let Some((id, faint)) = drag_dim(input, h.tray_drag.map(|t| t.0))
                && frame
                    .find(id)
                    .is_some_and(|t| matches!(t.action, Action::TrayIcon(..)))
                && p.host.layer(id).is_ok()
            {
                let m = resolve(&s, &d, Preset::Snappy, "press");
                adorn(
                    "skipped: tray tile fade",
                    p.host
                        .ease(id, "Opacity", faint, 100., glass_ui::Curve::Out, m),
                );
            }
            if input == Event::Cancel {
                h.tray_drag = None;
            }
            // Edit: a tile on the pointer. (Escape puts it back and does nothing else.)
            if cc.page == Page::Center && !dismiss && !p.closing() {
                use crate::cc_drag::Did;
                let at = p.input.position();
                if let Some(did) = tile.input(&mut cc, frame, &p.host, input, at)? {
                    // The drag keeps the Release: a press left set stops the panel's updates.
                    cc.pressed = None;
                    if did == Did::Save {
                        profile.save_layout(cc.grid.text());
                    }
                    changed |= did != Did::Nothing;
                    input = Event::Hover(None);
                }
            }
            let tile = match input {
                Event::Drag(id, ..) | Event::Release(id) => frame.find(id),
                _ => None,
            };
            if let Some(tile) = tile
                && let Action::TrayIcon(i, _) = tile.action
            {
                match input {
                    Event::Drag(id, dx, dy) => h.tray_drag = Some((id, dx, dy)),
                    Event::Release(id) if h.tray_drag.take().is_some_and(|t| t.0 == id) => {
                        let at = p.input.position();
                        if panel_pin(at[1]) {
                            if let Some(icon) = cc.tray.get(i) {
                                h.tray_pin = Some((icon.exe.clone(), true));
                            }
                        } else if released_on(
                            tile.r,
                            at,
                            if frame.max_scroll > 0 { cc.scroll } else { 0 },
                        ) {
                            input = Event::Activate(id);
                        }
                    }
                    _ => {}
                }
            }
            if matches!(input, Event::Press(OUTSIDE) | Event::Activate(OUTSIDE)) {
                // The room under a short page: closes like a click outside (macOS).
                h.card = None;
            } else if !dismiss
                && !p.closing()
                && h.card.is_some()
                && input == Event::Close
                && panels::escape_backs(&cc, menu_index)
            {
                // Escape on a sub-page: one page back (V1).
                cc.dispatch(Action::Back, 0, |command| worker.submit(command));
                action = Some(Action::Back);
            } else if !dismiss
                && !p.closing()
                && h.card.is_some()
                && !lid_shut
                && cc.little_lid
                && cc.page == Page::Confirm
                && let Some(make) = control_center::lid::maker()
                && control_center::lid::input(
                    &mut little,
                    make,
                    &input,
                    matches!(input, Event::Press(id) | Event::Activate(id)
                        if frame.find(id).is_some_and(|t| shuts_down(t.action))),
                    matches!(input, Event::Drag(id, ..)
                        if frame.find(id).is_some_and(|t| released_on(t.r, p.input.position(), 0))),
                    start.elapsed().as_millis() as u64,
                )
            {
                // The lid has it: the button acts when the lid is down.
                cc.pressed = None;
            } else if !dismiss && !p.closing() && h.card.is_some() {
                match panels::input(
                    frame,
                    &p.host,
                    wheel_x.unwrap_or(p.input.position()[0]),
                    &input,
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
                    panels::Change::Drag(moved) => {
                        // Redraw for each new percent (a Glass drag also re-tints the plate).
                        if !moved && !changed && fullscreen.is_none() && !tinted(tint) {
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
                            Action::AppGlass(look) if cc.live => {
                                let key = cc.app_glass.key.clone();
                                let value = s.options.get("bar_app_glass");
                                let mut looks = config::app_glass(value.map_or("", String::as_str));
                                if look == AppLook::Same {
                                    looks.remove(&key);
                                } else {
                                    looks.insert(key, look);
                                }
                                let value = config::app_glass_value(&looks);
                                s.options.insert("bar_app_glass".into(), value.clone());
                                // Settings lists the apps from the shared file.
                                if preview::in_shell()
                                    && let Ok(mut shared) = glass_core::shared()
                                {
                                    let _ = shared.set("bar_app_glass", &value);
                                }
                                profile.save_app_glass(value);
                                app_looks.choose(look);
                                glass_sys::tint::set_app_look(look);
                            }
                            Action::Presenter if cc.live => presenter::set(if cc.presenting {
                                presenter::Mode::Manual
                            } else {
                                presenter::Mode::Off
                            }),
                            Action::FocusMode(_) if cc.live => {
                                crate::center::save_focus(&cc.focus_mode)
                            }
                            // Sent: the menu steps aside as the app, sheet or Windows answers.
                            Action::Power(_) | Action::Launch(_) if cc.live && !cc.queue_busy() => {
                                h.card = None
                            }
                            // The page stays while the icon's own menu or flyout is up.
                            Action::TrayIcon(i, _) if cc.live && !h.peek => {
                                h.tray_before = glass_sys::desktop::front_window();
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
            // A timing click may have come while it was still reading.
            let fix = s.lyrics.offset(&d);
            d.lyrics.retime(d.duration.saturating_mul(1000), fix);
            changed = true;
        }
        if let Some((1, Event::Activate(id @ (870..=875 | 878 | 879)))) = event
            && h.song_card(now)
            && s.lyrics.enabled
            && matches!(
                popup.as_ref().map(|p| p.kind),
                Some(Panel::Song | Panel::Player)
            )
        {
            if !h.player.lyric_menu {
                h.player.lyric_menu = true;
            } else if id == 878 || id == 875 {
                h.player.lyric_menu = false;
            } else if id == 874 {
                script_choice.latin = !script_choice.latin;
                h.player.lyric_menu = false;
            } else if id <= 871 || id == 879 {
                d.lyrics.nudge(draw::lyric_step(id));
                if panels::live(&s) && !d.fixture && !s.options.contains_key("live_fixture") {
                    let fix = s.lyrics.remember(&d, d.lyrics.adjustment());
                    profile.save_lyric_offset(fix);
                    // (Covers the save's own retries.)
                    lyric_fix_until = now + 2000;
                }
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
            // Success shows as lyrics; a failure or a guess is said in their place for 3 s.
            let added = text.is_some_and(|text| d.lyrics.add(&text, d.duration));
            h.player.lyric_note = match (added, d.lyrics.guessed()) {
                (true, false) => None,
                (true, true) => Some(("Estimated timing", now + 3000)),
                (false, _) => Some(("No usable text", now + 3000)),
            };
            changed = true;
        }
        if h.player.lyric_note.is_some_and(|note| now >= note.1) {
            h.player.lyric_note = None;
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
        // M8: a drag that lost its release left the bar stuck where the finger was.
        if h.player.seek.is_some() && seek_abandoned(h.song_card(now), event) {
            h.player.seek = None;
            changed = true;
        }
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
            let before = h.player.seek;
            h.player.seek_fraction(f, d.duration);
            // The time labels follow the drag, once per shown second.
            changed |= h.player.seek != before;
            if live_player
                && matches!(event, Some((1, Event::Release(866) | Event::Activate(866))))
                && let Some(seconds) = h.player.seek.take()
                && worker.submit_player(Media::Seek(seconds), &d.media_id, &d.title)
            {
                // Stay where it was dropped until the player reports again.
                d.position_ms = seconds.saturating_mul(1000);
                (playback_clock.elapsed, h.player.elapsed_ms) = (0, 0);
            }
            h.player.notice = "Seek";
            adorn("skipped: seek fill", p.host.fill_track(857, f));
            if matches!(event, Some((1, Event::Drag(..))))
                && !changed
                && fullscreen.is_none()
                && Instant::now() < deadline
            {
                continue;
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
                    playback_clock.skip(&mut d);
                    h.player.elapsed_ms = 0;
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
                Event::Press(draw::CALL_BUTTON) => adorn(
                    "skipped: call button press",
                    p.host.press(draw::CALL_BUTTON, true, 0.95, motion),
                ),
                Event::Release(draw::CALL_BUTTON)
                | Event::Activate(draw::CALL_BUTTON)
                | Event::Cancel => adorn(
                    "skipped: call button release",
                    p.host.press(draw::CALL_BUTTON, false, 0.95, motion),
                ),
                _ => {}
            }
        }
        if matches!(event, Some((1, Event::Activate(draw::CALL_BUTTON))))
            && popup
                .as_ref()
                .is_some_and(|p| matches!(p.kind, Panel::Call(_)))
        {
            event = None;
            if !locked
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
        if let (Some(w), Some((0, input))) = (&mut window, event) {
            adorn(
                "skipped: ask press",
                w.press_ask(input, resolve(&s, &d, Preset::Press, "press")),
            );
        }
        // The buttons of the cards these drivers own.
        if let Some((1, input)) = event
            && let Some(p) = popup.as_ref().filter(|p| !p.closing())
        {
            use draw::mirror_card::{EFFECTS_BUTTON, JOIN_BUTTON};
            match (p.kind, input) {
                (Panel::Call(_), Event::Activate(draw::PROMPT_BUTTON)) => {
                    if !locked && !capturing && preview::in_shell() {
                        let _ = glass_sys::preview::launch_surface("prompter");
                    }
                    event = None;
                }
                (Panel::Charge, Event::Activate(_)) => {
                    h.activities.drop_charge();
                    h.own_menu(Route::Battery);
                    (event, changed) = (None, true);
                }
                (Panel::Mirror, Event::Activate(id)) => {
                    if id == JOIN_BUTTON {
                        let link = camera.take().and_then(|m| m.link);
                        h.open_out = link.map(Outside::Join);
                    } else if id == EFFECTS_BUTTON {
                        use glass_sys::controls::{Command, Open};
                        worker.submit(Command::Open(Open::CameraSettings));
                        camera = None;
                    }
                    (event, changed) = (None, true);
                }
                (Panel::Mirror, Event::Close) => {
                    camera = None;
                    (event, changed) = (None, true);
                }
                _ => {}
            }
        }
        let was_session = h.activities.in_session();
        if let (Some(w), Some(event)) = (&window, event)
            && w.event(event, &s, &mut h, now)
        {
            return Ok(());
        }
        // Stop ends a session that holds the quiet: said before the redraw that drops it (the
        // quiet itself is turned off next pass, once this one is painted).
        if h.activities.quiet_ended(was_session)
            && live_sources
            && !blocked
            && !capturing
            && crate::center::quiet_now()
        {
            h.activities.focus_changed("Focus off", now);
            changed = true;
        }
        if std::mem::take(&mut h.app_glass_asked) {
            if cc.live && !d.app_key.is_empty() {
                let value = s.options.get("bar_app_glass").map_or("", String::as_str);
                let look = config::app_glass(value).get(&d.app_key).copied();
                cc.open_app_glass(&d.app_key, &d.app, look.unwrap_or_default());
                h.own_menu(Route::AppGlass);
            } else {
                h.click(&s, Route::App);
            }
            changed = true;
        }
        if let Some(file) = h.phone_asked.take()
            && panels::live(&s)
        {
            let start = draw::phone_card::Phone::start(&file, now, preview::wake());
            (phone, changed) = (Some(start), true);
        }
        if std::mem::take(&mut h.resume) {
            // A toggle: only while that same player still rests.
            if let Some(player) = h.activities.resume(now)
                && cc.live
                && !locked
                && player == d.media_id
                && !d.playing
            {
                worker.submit_player(Media::Toggle, &player, &d.title);
            }
            changed = true;
        }
        cc.hear(
            cc.live && live_sources && popup.is_some() && cc.page == Page::Sound,
            glass_sys::app_sound::AppSound::shared,
            preview::wake,
        );
        changed |= cc.heard();
        if let Some(out) = h.open_out.take()
            && panels::live(&s)
            && !peek
        {
            open_outside(out, s.options.contains_key("live_fixture"));
        }
        // Tray picks act now, on the list the click was painted with.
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
            && !peek
            && let Some(icon) = d.tray.get(i)
        {
            worker.submit(glass_sys::controls::Command::Tray(icon.key.clone(), right));
            h.tray_clicked(icon.key.clone(), right, now);
            changed = true;
        }
        carried.taken.set(s.live.enabled(activities::Kind::Shelf));
        changed |= h.activities.hold_files(carried.over.get());
        let mut files = std::mem::take(&mut *carried.dropped.borrow_mut());
        if !files.is_empty() && s.live.enabled(activities::Kind::Shelf) {
            // The shelf's order is the page order of a PDF: 1, 2, 10 within one drop.
            glass_sys::file_tools::name_order(&mut files);
            h.activities.shelve(files, now);
            glass_sys::sounds::play(glass_sys::sounds::Sound::FileDrop);
            changed = true;
        }
        // A shelf row dragged out: copied wherever it lands, then off the shelf (V1 DragOut).
        if let Some(i) = h.shelf_drag.take()
            && let Some(p) = popup.as_ref().filter(|p| p.kind == Panel::Shelf)
        {
            let file = h.activities.shelf(now).get(i).map(|f| f.to_path_buf());
            if file.is_some_and(|f| glass_sys::live::drag_out(p.host.hwnd(), &f)) {
                h.shelf = h.activities.unshelve(Some(i), now) || h.activities.job_now().is_some();
            }
            changed = true;
        }
        if let Some(file) = h.pill_drag.take()
            && !blocked
            && !capturing
            && live_sources
            && panels::live(&s)
            && let Some(w) = &window
        {
            let _ = glass_sys::live::drag_out(w.host.hwnd(), &file);
            // Let go over the bar itself: not a file for the shelf.
            carried.dropped.borrow_mut().retain(|f| *f != file);
            changed = true;
        }
        if let Some(mute) = h.mic_set.take()
            && !locked
            && !capturing
            && live_sources
            && panels::live(&s)
        {
            worker.submit(glass_sys::controls::Command::MicMute(mute));
        }
        if let Some(on) = tile_awake
            && live_sources
        {
            awake.held = on;
            awake.save(if on { "always" } else { "off" }, now);
        }
        if let Some(c) = h.friday_out.take()
            && !match crate::friday::door_word(&c) {
                Some(word) => door.as_ref().is_some_and(|d| d.answer(word)),
                None => friday.as_ref().is_some_and(|l| l.send(&c)),
            }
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
        if (old_bar.as_ref()).is_some_and(|(_, gone)| gone.as_ref().is_some_and(|g| g.finished())) {
            old_bar = None;
        }
        let closed = popup.as_ref().is_some_and(Popup::closed);
        let left = leaving.as_ref().is_some_and(|p| !p.closing() || p.closed());
        if closed {
            if let Some(p) = &mut popup {
                p.rest(&s, &d)?;
            }
            park(&mut parked, popup.take());
        }
        if left {
            if let Some(p) = &mut leaving {
                p.rest(&s, &d)?;
            }
            park(&mut parked, leaving.take());
        }
        // "Give memory back": a parked panel kept longer than the setting allows goes.
        if parked.is_none() {
            parked_until = None;
        } else if parked_until.is_none() {
            let keep = glass_sys::memory::keep(&glass_sys::settings_text());
            parked_until = Some(keep.map(|t| now + t.as_millis() as u64));
        }
        if parked_until.flatten().is_some_and(|t| now >= t) && popup.is_none() && !interaction {
            (parked, parked_until) = (None, None);
            ui.trim_closed_panel();
            draw::forget();
            // Best effort: a refusal only keeps a few pages.
            let _ = glass_sys::memory::release_idle_heap();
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
                        glass_sys::memory::budget_resident(s.resident) > glass_sys::memory::WS_LIMIT
                    }) {
                        parked = None;
                        ui.trim_closed_panel();
                        draw::forget();
                        let _ = glass_sys::memory::release_idle_heap();
                        glass_sys::memory::MENU_RETIRED
                            .store(true, std::sync::atomic::Ordering::Release);
                    }
                    pressure_check = parked.is_some().then_some(now + 10_000);
                }
            }
        } else {
            pressure_check = None;
        }
        // A closed card opens on its lyrics again.
        if !h.song_card(now) {
            h.player.lyric_menu = false;
        }
        // A song at its end with the card open: ask the player for the next one, once.
        if !locked
            && skip_checks.is_none()
            && h.song_card(now)
            && d.duration > 0
            && h.player.playing(d.playing)
            && h.player.position_ms(&d) >= d.duration.saturating_mul(1000)
            && ended != d.title
        {
            ended.clone_from(&d.title);
            skip_checks = Some((now + 500, 0));
        }
        // Item 50: an icon the pointer rests on hears it, as from Explorer's tray.
        let rests = h
            .tray_hover
            .filter(|_| !h.no_tip && !peek && now >= h.tray_since + 420)
            .filter(|_| panels::live(&s) && !s.options.contains_key("live_fixture"))
            .and_then(|i| d.tray.get(i))
            .map(|i| i.key.clone());
        if rests != told {
            if let Some(key) = &told {
                glass_sys::controls::tray::hover(key, false);
            }
            h.tray_own = rests
                .as_ref()
                .is_some_and(|key| glass_sys::controls::tray::hover(key, true));
            told = rests;
        }
        // (After the click and before the bar is drawn: its icon answers in the same frame.)
        let online = d.wifi == Some(true);
        let linking = [true, false].map(|wifi| cc.links.linking(wifi, online));
        changed |= d.linking != linking;
        d.linking = linking;
        changed |= reread_grab(
            &mut d.grab,
            &mut center_open,
            h.card == Some(Route::Center),
            || glass_sys::companion::installed().is_some(),
        );
        // The key to speak: held, the words come on the island; let go, Spotlight has them.
        let may_speak = preview::in_shell()
            && panels::live(&s)
            && !s.options.contains_key("live_fixture")
            && s.live.enabled(activities::Kind::Speak)
            && !blocked
            && !locked;
        let keys = s.options.get("speak_key").map(String::as_str);
        speak.register(may_speak.then(|| crate::extras::speak_keys(keys)).flatten());
        if std::mem::take(&mut h.speak_hushed) || (!may_speak && speak.run.is_some()) {
            speak.run = None;
            h.activities.speaking(None);
            changed = true;
        }
        let held = speak
            .key
            .as_ref()
            .is_some_and(glass_sys::mission::Toggle::pressed);
        if held && speak.run.is_none() {
            let call = h.activities.active_call().is_some();
            let sharing = glass_sys::notifications::sharing();
            match crate::extras::refusal(call, d.mic_muted, sharing) {
                Some(why) => h.activities.say_line(why, '\u{e720}', 6000, now),
                None => {
                    let language = s.options.get("speak_language");
                    speak.run = glass_sys::dictate::Dictation::start(
                        speak.vk(),
                        language.map_or("Same as Windows", String::as_str),
                        preview::wake(),
                    );
                    if speak.run.is_some() {
                        speak.take_esc();
                        h.activities
                            .speaking(Some((crate::friday::Phase::Listening, "One moment".into())));
                    } else {
                        h.activities
                            .say_line("Speech did not start", '\u{e720}', 3000, now);
                    }
                }
            }
            changed = true;
        }
        // Esc ends the run and the microphone at once, and the island leaves with no word.
        if speak.esc_pressed() && speak.run.is_some() {
            speak.run = None;
            h.activities.speaking(None);
            changed = true;
        }
        if let Some(line) = speak.run.as_ref().and_then(|r| r.said()) {
            use glass_sys::rings_door::State;
            if line.state == State::Listening {
                // The newest words, as many as the island holds.
                let skip = line.words.chars().count().saturating_sub(32);
                let tail: String = line.words.chars().skip(skip).collect();
                let tail = if tail.is_empty() {
                    "Listening\u{2026}".into()
                } else {
                    tail
                };
                h.activities
                    .speaking(Some((crate::friday::Phase::Listening, tail)));
                if let Some(w) = &mut window {
                    adorn(
                        "skipped: heard line",
                        w.fx.hear(&w.host, &s, &d, line.level),
                    );
                }
            } else if line.state == State::Thinking {
                // The key is up and the words are on their way: the run goes on.
                h.activities
                    .speaking(Some((crate::friday::Phase::Thinking, "One moment".into())));
            } else {
                speak.run = None;
                h.activities.speaking(None);
                if line.state == State::Down {
                    h.activities.say_line(&line.words, '\u{e720}', 3000, now);
                } else if line.state == State::Answer {
                    if glass_sys::notifications::sharing() {
                        let why = "Not while you share the screen";
                        h.activities.say_line(why, '\u{e720}', 6000, now);
                    } else if glass_sys::search::say(&line.words) {
                        h.activities.say_line("Got it", '\u{e73e}', 1500, now);
                        let _ = glass_sys::preview::trigger_live("spotlight");
                    }
                }
            }
            changed = true;
        }
        if !crate::extras::keep_esc(speak.run.is_some(), glass_sys::dictate::key_down(0x1b)) {
            speak.esc.clear();
        }
        let heard = glass_sys::muted_talk::island_generation();
        if std::mem::replace(&mut muted_seen, heard) != heard && h.activities.muted_nudge(now) {
            (shake, changed) = (true, true);
        }
        // The teleprompter comes by itself as a call starts, when he switched that on.
        let call = h.activities.active_call().is_some();
        if call
            && !std::mem::replace(&mut in_call, call)
            && preview::in_shell()
            && panels::live(&s)
            && s.options
                .get("prompter_auto")
                .is_some_and(|v| v == "1" || v == "on")
            && !blocked
            && !locked
            && !capturing
            && crate::extras::script()
            && crate::extras::closed(crate::extras::STRIP)
        {
            let _ = glass_sys::preview::launch_surface("prompter");
        }
        in_call = call;
        for done in h.activities.sounds.drain(..) {
            glass_sys::sounds::play(done);
        }
        if preview::in_shell() && panels::live(&s) && !s.options.contains_key("live_fixture") {
            let timer = h.activities.lid_timer(now);
            let download = h.activities.lid_download();
            lid_sends.step(timer, download, now, |w, l| {
                glass_sys::picker_link::send(glass_sys::picker_link::LID, w, l)
            });
        } else {
            // Nothing is sent, so nothing waits to be said again.
            lid_sends = Default::default();
        }
        // The camera mirror: the meeting pill's chip, Control Center and Spotlight open it.
        if std::mem::take(&mut h.mirror_asked) | std::mem::take(&mut asked_mirror) {
            if camera.take().is_none()
                && preview::in_shell()
                && panels::live(&s)
                && !s.options.contains_key("live_fixture")
                && !blocked
                && !locked
                && !capturing
            {
                let link = h.activities.meeting_link(now).map(Into::into);
                camera = Some(draw::mirror_card::Mirror::new(link, now));
                (h.card, h.shelf, h.clock_card, h.pinned) = (None, false, None, false);
                h.call_peek = CallPeek::Closed;
            }
            changed = true;
        }
        if camera.as_ref().is_some_and(|m| {
            m.expired(now)
                || blocked
                || locked
                || dark
                || h.card.is_some()
                || (foreground && !tray_held && !on_ui)
        }) {
            (camera, changed) = (None, true);
        }
        if let Some(m) = &mut camera
            && let Some(p) = popup
                .as_mut()
                .filter(|p| p.kind == Panel::Mirror && !p.closing())
        {
            use draw::mirror_card::{LEVEL, PICTURE, QUIET, RING};
            changed |= m.failed();
            if let Some(cam) = &m.camera {
                let mic = cam.mic();
                if mic != m.mic {
                    (m.mic, changed) = (mic, true);
                }
                let level = cam.level().clamp(0., 1.);
                if cam.frame(&mut m.frame)
                    && let Some(image) = &mut m.image
                {
                    image.draw(&m.frame)?;
                    let motion = resolve(&s, &d, Preset::Snappy, "popup");
                    let out = glass_ui::Curve::Out;
                    if !std::mem::replace(&mut m.shown, true) {
                        p.host.ease(PICTURE, "Opacity", 1., 220., out, motion)?;
                    }
                    let grown = 1. + level * 0.08;
                    adorn("skipped: camera ring", p.host.anchored(RING, [0.5, 0.5]));
                    adorn(
                        "skipped: camera ring",
                        p.host.ease(RING, "Scale.X", grown, 80., out, motion),
                    );
                    adorn(
                        "skipped: camera ring",
                        p.host.ease(RING, "Scale.Y", grown, 80., out, motion),
                    );
                    adorn("skipped: camera level", p.host.anchored(LEVEL, [0., 0.5]));
                    adorn(
                        "skipped: camera level",
                        p.host
                            .ease(LEVEL, "Scale.X", level.max(0.02), 80., out, motion),
                    );
                    let quiet = if m.hear(level, now) { 1. } else { 0. };
                    p.host.ease(QUIET, "Opacity", quiet, 220., out, motion)?;
                }
            }
        }
        // The charge card reads the battery once a second while it is up, and only then.
        if h.activities.charge_until(now).is_none() {
            (charge, charge_due, counting) = (None, 0, None);
        } else if now >= charge_due {
            if charge_due == 0 {
                charge_limit = glass_sys::energy::charge_limit();
            }
            charge_due = now + 1000;
            let paused = glass_sys::energy::charging_paused();
            let said = draw::charge_card::says(glass_sys::status::cell(), charge_limit, paused);
            changed |= said != charge;
            charge = said;
        }
        if popup
            .as_ref()
            .is_some_and(|p| p.kind == Panel::Charge && p.over && !p.closing())
        {
            h.activities.hold_charge(now);
        }
        // The waves drift for as long as the card stays (the battery read wakes this).
        if waves_due != 0 && now >= waves_due {
            waves_due = 0;
            if let Some(p) = popup
                .as_ref()
                .filter(|p| p.kind == Panel::Charge && !p.closing())
            {
                adorn(
                    "skipped: battery waves",
                    draw::charge_card::drift(&p.host, s.fps),
                );
                waves_due = now + draw::charge_card::DRIFT_MS;
            }
        }
        // A bar just started is not drawn from empty data: the feed's first sample wakes
        // this loop, and 1.5 s is the longest it waits (B118).
        let waits_first = first_wait(known, now);
        if waits_first {
            deadline = start + Duration::from_millis(1500);
        }
        let redraw = !waits_first
            && (window.is_none()
                || interaction
                || changed
                || fullscreen.is_some()
                || epoch != glass_ui::preferences_epoch()
                || tinted(tint)
                || Instant::now() >= deadline);
        // (A menu that was open is still on its way out: that end wakes this loop too.)
        if !going(&popup, &leaving) && grab.as_ref().is_some_and(glass_ui::Done::finished) {
            grab = None;
            // The report comes with the commit: one more frame and it is what the screen shows.
            let _ = glass_ui::flush_frame();
            glass_sys::companion::start();
        }
        if redraw {
            tint = glass_sys::tint::generation();
            if epoch != glass_ui::preferences_epoch() {
                accent = preview::glass_tone();
                s.palette(&d, accent);
                s.tone = None;
                // An open card follows a new Windows look only where that decides.
                if let Some(p) = &mut popup {
                    p.tone = draw::still_tone(&p.host, p.tone);
                }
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
            let was_tone = s.tone;
            if s.tone.is_none() {
                s.tone = Some(bar_tone(&s, display));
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
            h.glow = layout.glow;
            let hidden: Vec<Page> = layout
                .hidden(&s)
                .into_iter()
                .filter_map(panels::page)
                .collect();
            if cc.hidden != hidden {
                cc.hidden = hidden;
            }
            let wash = s.bar_wash();
            let washed = washed.replace(wash).is_some_and(|was| was != wash);
            let flip = cover.turn.take();
            let shot = std::mem::take(&mut h.grab);
            let flip_motion = resolve(&s, &d, Preset::Smooth, "art_flip");
            if let Some(w) = &mut window {
                let grown = w.layout.music != layout.music;
                let mut movement = redraw_motion(&s, &d, washed, grown);
                movement.instant |= shot;
                if was_tone.is_none() && window_tone.is_some_and(|t| Some(t) != s.tone) {
                    w.host.retone(node, movement)?;
                } else {
                    turn_cover(&mut w.host, 610, flip, flip_motion, node, movement)?;
                }
                window_tone = s.tone;
                adorn(
                    "skipped: bar effects",
                    w.fx.apply(&mut w.host, Some(&w.layout), &layout, &s, &d, &h),
                );
                glass_sys::tint::draw_as(was);
                w.layout = layout;
                w.regions()?;
                if shot {
                    drop_tip(&mut popup);
                    drop_tip(&mut leaving);
                    grab = Some(w.bare(Route::Grab.key())?);
                }
            } else {
                let mut w = Window::new(
                    &ui,
                    display,
                    display.preview_y(s.height(false)),
                    layout,
                    node,
                    false,
                )?;
                adorn(
                    "skipped: bar effects",
                    w.fx.apply(&mut w.host, None, &w.layout, &s, &d, &h),
                );
                w.host.show_inactive()?;
                if let Some((old, gone @ None)) = &mut old_bar {
                    *gone = Some(old.fade_out(resolve(&s, &d, Preset::Default, "glass_colour"))?);
                }
                if revealed {
                    glass_sys::desktop::show_over_video(w.host.hwnd());
                }
                glass_sys::tint::draw_as(was);
                if parked.is_none()
                    && !peek
                    && (!live_sources
                        || glass_sys::sample().is_ok_and(|s| {
                            glass_sys::memory::budget_resident(s.resident)
                                < glass_sys::memory::WS_LIMIT
                        }))
                {
                    let room_h = (preview::screen_height().saturating_sub(w.y.max(0) as u32) * 100
                        / display.percent)
                        .saturating_sub(w.layout.height + 4);
                    let theme = panels::panel_theme(&s, Route::Center, glass_ui::Tone::windows());
                    let page = control_center::render::render(&ui, &cc, theme, room_h)?;
                    let tree = room(page.tree, room_h)?;
                    let height = tree.size().1;
                    let mut p = Popup::new(&ui, Panel::Menu(Route::Center), tree, [0, 0], 0.5, 0)?;
                    p.room = height;
                    parked = Some(p);
                }
                if live_sources {
                    carried.over.set(false);
                    w.drops = shelf_drops(&w.host, &carried);
                }
                window = Some(w);
            }
            let w = window.as_ref().ok_or("host")?;
            // No chevron left to hang from: its page is closed, not waiting to pop back.
            if h.card == Some(Route::Tray) && w.layout.rect(Route::Tray).is_none() {
                h.card = None;
            }
            drop_ended(&mut h, &w.layout, now);
            if w.layout.alternate().is_some() || h.shelf || h.clock_card.is_some() {
                h.song_behind();
            }
            let app_menu = Panel::Menu(Route::App);
            let up = popup
                .as_ref()
                .is_some_and(|p| p.kind == app_menu && !p.closing());
            menu_wait.step(h.card == Some(Route::App) && !up, now, || {
                cc.open(Page::Apps);
                if let Some(index) = menu_index {
                    cc.open_menu(index)
                }
                panels::refresh(&worker, &mut cc, true, &s);
                cc.busy
            });
            // The logo menu's numbers are read as the pointer comes onto the logo: it opens with
            // today's, not with the last ones that switch under the pointer.
            let logo_menu = Panel::Menu(Route::Logo);
            let up = popup
                .as_ref()
                .is_some_and(|p| p.kind == logo_menu && !p.closing());
            let wanted = logo_wanted(&h);
            logo_wait.step(wanted && !up, now, || {
                // The meters are cheap: read here, so a wait that runs out has today's.
                cc.system.meters = glass_sys::controls::system::meters();
                // Always sent; the menu waits for it only when it was never read (no device).
                worker.request_system(true) && cc.system.device.is_empty()
            });
            let waits = [
                (app_menu, menu_wait.until(!cc.menus.is_empty(), now)),
                (logo_menu, logo_wait.until(false, now)),
            ];
            // An open menu card goes first; FRIDAY's card comes back after it.
            // Over a game only what he opens himself: no FRIDAY or call card.
            // Another card opened: the line that nothing was shut down has been passed over.
            if h.card.is_some() || h.clock_card.is_some() {
                h.activities.when_noted();
            }
            let closing_card = {
                let middle = crate::Rect {
                    x: display.width / 2,
                    w: 0,
                    ..w.layout.music
                };
                let island = Some(w.layout.music).filter(|r| r.w > 0);
                (Panel::Closing(h.closing_keys), island.unwrap_or(middle))
            };
            let desired = h
                .activities
                .closing_at()
                .map(|_| closing_card)
                // A call card he opened is not covered by the two cards below.
                .or_else(|| {
                    (!peek && (asking.is_some() || phone.is_some()))
                        .then(|| call_card(&mut h, &w.layout, now))
                        .flatten()
                })
                .or_else(|| (asking.is_some() && !blocked).then_some((Panel::Ask, closing_card.1)))
                .or_else(|| phone.is_some().then_some((Panel::Phone, closing_card.1)))
                .or_else(|| {
                    (h.card.is_none() && !peek)
                        .then(|| draw::friday_panel(&w.layout, &h, &s.live.friday))
                        .flatten()
                })
                .or_else(|| {
                    h.shelf = h.shelf && draw::shelf_panel(&w.layout, true).is_some();
                    h.card
                        .is_none()
                        .then(|| draw::shelf_panel(&w.layout, h.shelf))
                        .flatten()
                })
                .or_else(|| camera.is_some().then_some((Panel::Mirror, closing_card.1)))
                .or_else(|| {
                    (h.card.is_none()
                        && h.clock_card.is_none()
                        && !peek
                        && !blocked
                        && !capturing
                        && charge.is_some())
                    .then_some((Panel::Charge, closing_card.1))
                })
                .or_else(|| {
                    h.clock_card
                        .filter(|_| h.card.is_none() && w.layout.music.w > 0)
                        .map(|k| (Panel::Clock(k), w.layout.music))
                })
                .or_else(|| (!peek).then(|| call_card(&mut h, &w.layout, now)).flatten())
                // (Only the countdown goes before everything else.)
                .or_else(|| {
                    (h.card.is_none() && !peek && h.activities.closing().is_some())
                        .then_some(closing_card)
                })
                .or_else(|| {
                    current(&h, &d, now)
                        .filter(|kind| !waits.iter().any(|w| w.0 == *kind && w.1.is_some()))
                        .filter(|kind| {
                            kind.route() != Route::Song || w.layout.alternate().is_none()
                        })
                        .and_then(|kind| {
                            match (kind, h.tray_hover) {
                                (Panel::Tip(Route::Tray), Some(i)) => w.layout.tray.get(i).copied(),
                                _ => menu_anchor(&w.layout, kind.route(), menu_index),
                            }
                            .map(|anchor| (kind, anchor))
                        })
                        // A tip waits while a banner or a ModePicker card is where it would hang.
                        // shortcut: it comes with the bar's next redraw once that has left,
                        // wake the bar then if that is ever felt as late.
                        .filter(|(kind, anchor)| {
                            let px = |v: u32| (v * display.percent / 100) as i32;
                            let (mid, reach) = (px(anchor.x + anchor.w / 2), px(TIP_REACH));
                            !matches!(kind, Panel::Tip(_))
                                || !(crate::center::banner_in(mid - reach, mid + reach)
                                    || crate::center::card_in(mid - reach, mid + reach))
                        })
                });
            // Allow and Deny wake a moment after the card shows, not after the request came.
            if let Some(a) = &mut asking {
                a.shown = desired
                    .is_some_and(|d| d.0 == Panel::Ask)
                    .then(|| a.shown.unwrap_or(now));
            }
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
                if let Some(p) = &mut popup {
                    p.pin(kind, false)?;
                }
                // A new card asks what it opens over, once its size is known, and is made again
                // where its first guess was wrong; an open one keeps its tone.
                let kept = popup.as_ref().filter(|p| p.kind == kind).map(|p| p.tone);
                let mut tone = kept.or(last_tone).unwrap_or_else(glass_ui::Tone::windows);
                let mut first = true;
                let (frame, content, hits, lyric_shown, xy, pivot, grow) = loop {
                    let look = s.toned(tone);
                    let mut cc_height = 0;
                    let frame = if let Panel::Menu(route) = kind
                        && let Some(page) = panels::page(route)
                    {
                        let today = panels::day(time);
                        sync_today(&mut cc, today);
                        // (The app menu's page was opened as its rows were asked for.)
                        if first
                            && page != Page::Apps
                            && popup.as_ref().is_none_or(|p| p.kind != kind || p.closing())
                        {
                            cc.open(page);
                            if panels::reads_focus(cc.live, page) {
                                crate::center::load_focus(&mut cc);
                            }
                            if page == Page::Calendar {
                                cc.calendar.selected = today;
                                glass_sys::gcal_feed::opened();
                            } else {
                                // Keep the last good snapshot while the worker refreshes.
                                // Clearing here showed an empty page on every reopen.
                                panels::reopen(&worker, &mut cc, &s)
                            }
                        }
                        cc.charge = d.battery;
                        cc.charging = d.charging;
                        cc.ac = d.ac;
                        cc.cover = if d.title.is_empty() {
                            None
                        } else {
                            Some(draw::image(
                                d.artwork.as_ref(),
                                control_center::render::COVER,
                                true,
                                false,
                            )?)
                        };
                        cc.accent = d.accent;
                        cc.eq_running =
                            d.playing && resolve(&s, &d, Preset::Default, "now_bars").live;
                        cc.song.clone_from(&d.title);
                        cc.artist.clone_from(&d.artist);
                        cc.running = glass_sys::cut_off::line();
                        cc.little_lid = control_center::lid::maker().is_some()
                            && resolve(&s, &d, Preset::Snappy, "menus").live
                            && s.options.get("hold_to_shut_down").is_none_or(|v| v != "0");
                        cc_presents(&mut cc, d.presenting);
                        cc.playing = d.playing;
                        let height = preview::screen_height().saturating_sub(w.y.max(0) as u32)
                            * 100
                            / display.percent;
                        cc_height = height.saturating_sub(w.layout.height + 4);
                        let frame = control_center::render::render(
                            &ui,
                            &cc,
                            panels::panel_theme(&s, route, tone),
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
                        let (node, list) = draw::friday_card(&ui, &look, f, ask)?;
                        hits = Some(list);
                        node
                    } else if matches!(kind, Panel::Call(_)) {
                        let status = h.activities.call_elapsed(now);
                        let live = h.activities.active_call().filter(|_| {
                            panels::live(&s) && !s.options.contains_key("live_fixture")
                        });
                        let app_muted = h.activities.app_muted() && live.is_some_and(|c| !c.muted);
                        if live.is_some() && !app_muted {
                            if first && popup.as_ref().is_none_or(|p| p.kind != kind) {
                                worker.request();
                            }
                            hits = Some(vec![(draw::CALL_BUTTON, draw::CALL_RECT)]);
                        }
                        let script =
                            preview::in_shell() && panels::live(&s) && crate::extras::script();
                        if script {
                            let rect = draw::prompt_rect(live.is_some() && !app_muted);
                            hits.get_or_insert_default()
                                .push((draw::PROMPT_BUTTON, rect));
                        }
                        draw::panel_content(
                            &ui,
                            kind,
                            &look,
                            &d,
                            &h.player,
                            Some((
                                h.activities.call_heading(),
                                &status,
                                live.map(|c| c.muted),
                                app_muted,
                                script,
                            )),
                        )?
                    } else if let (Panel::Charge, Some(says)) = (kind, &charge) {
                        let charger = h.activities.charger;
                        hits = Some(Vec::new());
                        draw::charge_card::charge_card(&ui, &look, says, charger)?
                    } else if let (Panel::Mirror, Some(m)) = (kind, &camera) {
                        let (node, list) = draw::mirror_card::mirror_card(&ui, &look, m)?;
                        hits = Some(list);
                        node
                    } else if let (Panel::Ask, Some(a)) = (kind, &asking) {
                        let (node, list) = draw::ask_card::card(&ui, &look, a, a.armed(now))?;
                        hits = Some(list);
                        node
                    } else if let (Panel::Phone, Some(m)) = (kind, &phone) {
                        let (node, list) = draw::phone_card::card(&ui, &look, &m.view(now))?;
                        hits = Some(list);
                        node
                    } else if kind == Panel::Shelf {
                        // Others see the screen: the job's line only, no file names.
                        let rows = if d.presenting {
                            Vec::new()
                        } else {
                            h.activities.shelf_rows(now)
                        };
                        let (node, list) =
                            draw::shelf_card(&ui, &look, &rows, h.activities.job_now(), &h.tools)?;
                        hits = Some(list);
                        node
                    } else if kind == Panel::Menu(Route::Privacy) {
                        if first && popup.as_ref().is_none_or(|p| p.kind != kind) {
                            // Its button waits for a first reading of the levels.
                            worker.request();
                        }
                        let (node, list) = draw::mic_card(&ui, &look, &d)?;
                        hits = Some(list);
                        node
                    } else if let Panel::Clock(k) = kind {
                        let (node, list) = draw::clock_card(&ui, &look, &h.activities, k, now)?;
                        hits = Some(list);
                        node
                    } else if let (Panel::Closing(_), Some(says)) = (kind, h.activities.closing()) {
                        let (node, list) = draw::closing_card(&ui, &look, says, now)?;
                        hits = Some(list);
                        node
                    } else {
                        if matches!(kind, Panel::Song | Panel::Player) {
                            let mut list = h.player.listening.hits(
                                if s.lyrics.enabled { 296 } else { 236 },
                                crate::listening::spotify(&d.media_id),
                            );
                            draw::card_hits(&mut list, &d, h.player.lyric_menu);
                            hits = Some(list);
                            if first && popup.as_ref().is_none_or(|p| p.kind != kind) {
                                panels::refresh(&worker, &mut cc, false, &s);
                                // A card opens on what plays now, even after a missed change.
                                sources.status.check_track();
                            }
                            if popup.as_ref().is_none_or(|p| {
                                !matches!(p.kind, Panel::Song | Panel::Player) || p.closing()
                            }) {
                                // Nothing on a new card to slide away from.
                                h.player.slide = None;
                            }
                            if let Some(output) = cc.data.outputs.iter().find(|v| v.connected) {
                                d.output.clone_from(&output.name);
                            }
                        }
                        if let Panel::Tip(r) = kind {
                            // The names are read when the tip comes up, never polled.
                            if first && cc.live && popup.as_ref().is_none_or(|p| p.kind != kind) {
                                worker.request();
                            }
                            d.detail = match h.tray_hover.and_then(|i| d.tray.get(i)) {
                                Some(icon) if r == Route::Tray => {
                                    icon.tip.replace(['\r', '\n'], " ")
                                }
                                _ => panels::tip_detail(r, &cc.data),
                            };
                        }
                        let node = panel(&ui, kind, &look, &d, &h.player)?;
                        d.detail.clear();
                        node
                    };
                    let lyric_shown = (matches!(kind, Panel::Song | Panel::Player)
                        && s.lyrics.enabled)
                        .then(|| {
                            let ms = h.player.lyric_ms(&d);
                            let page = draw::lyric_page(&ui, &d, ms);
                            (d.lyrics.index(ms), page.map(|v| (v.0, v.2)))
                        });
                    let size = content.size();
                    let grow = matches!(
                        kind,
                        Panel::Charge | Panel::Mirror | Panel::Ask | Panel::Phone
                    ) || matches!(kind, Panel::Friday(_, false))
                        && !s.live.friday.answer_below;
                    let (xy, pivot) =
                        friday_xy(display, w.y, anchor, w.layout.height, size.0, grow);
                    let open = popup.as_ref().filter(|p| !p.closing());
                    let xy = card_spot(open.map(|p| (p.kind, p.xy)), kind, xy);
                    if first && kept.is_none() {
                        let seen = card_tone(xy, size, display.percent);
                        if std::mem::replace(&mut tone, seen) != seen {
                            first = false;
                            continue;
                        }
                    }
                    break (frame, content, hits, lyric_shown, xy, pivot, grow);
                };
                let size = content.size();
                if let Some(p) = &mut popup
                    && p.kind == kind
                    && p.xy == xy
                {
                    // A new lyric line glides up on its own spring.
                    let next_line = p
                        .lyric
                        .as_ref()
                        .zip(lyric_shown.as_ref())
                        .is_some_and(|(a, b)| a.0 != b.0);
                    let movement = action.map_or_else(
                        || {
                            if next_line {
                                resolve(&s, &d, Preset::Default, "lyrics")
                            } else {
                                pop
                            }
                        },
                        |a| resolve(&s, &d, Preset::Default, a.motion()),
                    );
                    let flip = song_flip(p.kind, flip);
                    turn_cover(&mut p.host, 855, flip, flip_motion, content, movement)?;
                    if flip.is_some() {
                        adorn("skipped: cover depth", cover_depth(&p.host, flip_motion));
                    }
                    if p.closing() {
                        p.open(pop, false)?
                    }
                } else {
                    // Return the previous loan before the replacement borrows focus;
                    // the old card fades out while the new one scales in.
                    // A pinned song card on its way out: the next one's parts are already there.
                    let song = |k: Panel| matches!(k, Panel::Song | Panel::Player);
                    let layered = (song(kind) && !popup.as_ref().is_some_and(|p| song(p.kind)))
                        .then(|| content.clone());
                    let mut shone = None;
                    if let Some(mut old) = popup.take() {
                        shone = old.shone.take().filter(|_| song(kind));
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
                            // A new window is not hidden from sharing yet: the camera stops, and
                            // the mirror's card hides and checks before it opens it again.
                            if let Some(m) = &mut camera {
                                m.stop();
                            }
                            Popup::new(&ui, kind, content, xy, pivot, 0)?
                        }
                    };
                    p.room = if frame.is_some() { size.1 } else { 0 };
                    p.tone = tone;
                    last_tone = Some(tone);
                    p.shone = shone;
                    p.input.report_moves(song(kind));
                    if grow {
                        // Start at the island's width, so the island seems to grow into it.
                        let from = anchor.w as f32 / size.0.saturating_sub(20).max(1) as f32;
                        p.host.seed(CARD, from.clamp(0.4, 0.92), 0.)?;
                    }
                    p.open(pop, false)?;
                    if let Some(card) = layered {
                        let layers = resolve(&s, &d, Preset::Default, "island_layers");
                        adorn(
                            "skipped: island layers",
                            island_layers(&p.host, &card, layers, pop),
                        );
                    }
                    if let (Panel::Charge, Some(says)) = (kind, &charge) {
                        let rise = resolve(&s, &d, Preset::Gentle, "popup");
                        adorn(
                            "skipped: battery motion",
                            draw::charge_card::motion(&mut p.host, says.percent, rise, s.fps),
                        );
                        waves_due = if rise.live && !rise.instant && !rise.fade {
                            now + draw::charge_card::DRIFT_MS
                        } else {
                            0
                        };
                        let from = draw::charge_card::count_from(says.percent);
                        if rise.live && !rise.instant && !rise.fade && from != says.percent {
                            let ink = draw::charge_card::ink(&s.toned(p.tone), says.weak);
                            counting = Some((now, from, says.percent, ink));
                        }
                    }
                    if kind == Panel::Clock(activities::Kind::Download) {
                        let rise = resolve(&s, &d, Preset::Gentle, "popup");
                        adorn(
                            "skipped: liquid arrival",
                            p.host.arrive(draw::charge_card::LIQUID, [0., 40.], rise),
                        );
                    }
                    popup = Some(p);
                }
                if let Some(p) = popup.as_mut().filter(|p| matches!(p.kind, Panel::Call(_))) {
                    p.call_target = h.activities.active_call().map(|c| (c.since, c.muted));
                }
                if let (Some(p), Panel::Closing(_), Some(end)) =
                    (&mut popup, kind, h.activities.closing_at())
                {
                    let motion = resolve(&s, &d, Preset::Default, "live_bubbles");
                    let alive = crate::animations::lively(&s, &d, Preset::Default, "live_bubbles");
                    adorn(
                        "skipped: count up",
                        p.count_to(end, now, (alive.is_some(), s.fps), motion),
                    );
                }
                if let (Some(p), Some(list)) = (&mut popup, hits) {
                    p.keys = list.iter().map(|h| h.0).chain([CARD]).collect();
                    let card = (CARD, [10, 10, size.0 - 20, size.1 - 20]);
                    p.host
                        .regions(&list.into_iter().chain([card]).collect::<Vec<_>>())?;
                }
                if let (Some(p), Some(f)) = (&mut popup, frame) {
                    p.install(&f)?;
                    let settle = resolve(&s, &d, Preset::Smooth, "menus");
                    tile.installed(&mut cc, &f, &mut p.host, settle)?;
                    if matches!(action, Some(Action::Open(_) | Action::Back))
                        && let Some(scroll) = p.input.scroller()
                    {
                        cc.scroll = f.reveal.min(f.max_scroll);
                        scroll.reveal_to(
                            cc.scroll as f32 * p.host.scale(),
                            resolve(&s, &d, Preset::Default, "menus"),
                        )?;
                    }
                    adorn(
                        "skipped: panel effects",
                        p.effects
                            .apply(&p.host, &f, &cc, action, s.fps, |preset, name| {
                                resolve(&s, &d, preset, name)
                            }),
                    );
                    let fog = p.effects.foggy();
                    p.input
                        .report_moves(matches!(kind, Panel::Song | Panel::Player) || fog);
                    p.input.report_bare_moves(fog);
                    p.panel = Some(f);
                }
                if let Some(p) = &mut popup
                    && matches!(kind, Panel::Song | Panel::Player)
                {
                    adorn(
                        "skipped: cover gleam",
                        p.shine(
                            &cover,
                            h.player.moving(),
                            resolve(&s, &d, Preset::Default, "art_flip"),
                        ),
                    );
                    if std::mem::take(&mut listening.transition) {
                        let slide = resolve(&s, &d, Preset::Default, "menus");
                        for &id in &p.keys {
                            if (880..=903).contains(&id) && p.host.layer(id).is_ok() {
                                adorn("skipped: list reveal", p.host.reveal(id, false, slide));
                            }
                        }
                    }
                    let eq = h.player.playing(d.playing)
                        && resolve(&s, &d, Preset::Default, "now_bars").live;
                    let rate = eq.then_some(s.fps);
                    if p.eq != rate {
                        for i in 0..crate::animations::BAR_PERIODS.len() {
                            adorn(
                                "skipped: music bar",
                                crate::animations::bar(&p.host, draw::EQ + i, i, s.fps, eq),
                            );
                        }
                        p.eq = rate;
                    }
                    let lyric_motion = resolve(&s, &d, Preset::Default, "lyrics");
                    let playing = h.player.playing(d.playing);
                    let mode = (h.player.shuffle, h.player.repeat);
                    if let Some(was) = p.shown_mode.replace(mode) {
                        for (id, changed) in [(960, was.0 != mode.0), (964, was.1 != mode.1)] {
                            if changed && p.host.layer(id).is_ok() {
                                adorn(
                                    "skipped: mode reveal",
                                    p.host.reveal(id, false, lyric_motion),
                                );
                            }
                        }
                    }
                    let old = std::mem::replace(&mut p.lyric, lyric_shown);
                    if let Some((index, page)) = &p.lyric {
                        let new_line = old.as_ref().is_none_or(|o| o.0 != *index);
                        let new_page = old.as_ref().is_some_and(|o| o.1 != *page);
                        if let (true, Some(i)) = (old.is_some(), *index) {
                            let keys = draw::line_keys(i);
                            // A new line's dim copy crossfades to the larger size as it
                            // arrives; a new page of the same line crossfades every copy.
                            let changed = if new_line {
                                &keys[1..2]
                            } else if new_page {
                                &keys[1..]
                            } else {
                                &[]
                            };
                            for &id in changed {
                                if p.host.layer(id).is_ok() {
                                    adorn(
                                        "skipped: lyric reveal",
                                        p.host.reveal(id, false, lyric_motion),
                                    );
                                }
                            }
                        }
                        // A new page starts afresh too: gliding back would flash it sung.
                        if new_line || new_page {
                            p.sweep = None;
                        }
                        let ms = h.player.lyric_ms(&d);
                        adorn(
                            "skipped: karaoke",
                            p.karaoke(&ui, &d, (now, ms), playing, lyric_motion),
                        );
                    }
                    // The seek bar runs on the compositor between samples (H-B1-3).
                    if d.duration > 0 && h.player.seek.is_none() && p.host.layer(857).is_ok() {
                        let at = h.player.position_ms(&d) as f32 / (d.duration as f32 * 1000.);
                        let rate = if playing { 1. / d.duration as f32 } else { 0. };
                        adorn(
                            "skipped: seek run",
                            p.host.fill_seek(857, at.clamp(0., 1.), rate, lyric_motion),
                        );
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
            // (Behind a closing menu Grab waits for that end, not for its own, which is over.)
            let shot = grab.as_ref().filter(|_| !going(&popup, &leaving));
            for done in (old_bar.iter().filter_map(|b| b.1.as_ref())).chain(shot) {
                deadline = deadline.min(Instant::now() + done.left());
            }
            for timer in [
                h.next(now),
                waits[0].1,
                waits[1].1,
                island_wake(&h.activities, now, dark),
                h.activities.when_next(now),
                h.activities.when_back_next(now),
                h.player.sleep_until.filter(|&t| t > now),
                (paste.pending() || loader.pending() || script_choice.pending())
                    .then_some(now + 60),
                // Lyrics: wake at the next word (its clip glides meanwhile), else each second.
                (syncing && desired.is_some_and(|(p, _)| p.route() == Route::Song))
                    .then(|| lyric_wake(&d, &h.player, s.lyrics.enabled, dark))
                    .flatten()
                    .map(|wait| now + wait),
                h.player.lyric_note.map(|note| note.1),
                h.player.slide.as_ref().map(|v| v.until),
                h.player.pour.as_ref().map(|v| v.until),
                blank.as_ref().map(|v| v.0),
                cover.until,
                wifi_since.map(|t| t + ((now - t) / WIFI_STEP_MS + 1) * WIFI_STEP_MS),
                (mute_until > now).then_some(mute_until),
                (charge_due != 0).then_some(charge_due),
                asking
                    .as_ref()
                    .and_then(|a| a.shown)
                    .map(|t| t + draw::ask_card::ARM_MS)
                    .filter(|&t| t > now),
                phone.as_ref().and_then(|m| m.next(now)),
                app_looks.due.filter(|&t| t > now),
                parked_until.flatten().filter(|&t| t > now),
                camera
                    .as_ref()
                    .map(|m| m.since + draw::mirror_card::LONGEST_MS),
                lid_sends.next(),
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
        if redraw
            && std::mem::take(&mut shake)
            && let Some(w) = &window
            && w.host.layer(Route::Song.key()).is_ok()
        {
            let keys = [
                ([1.04, 1.], 90.),
                ([0.97, 1.], 180.),
                ([1.02, 1.], 270.),
                ([1., 1.], 360.),
            ];
            let motion = resolve(&s, &d, Preset::Snappy, "island");
            adorn(
                "skipped: pill squash",
                w.host
                    .squash_keys(Route::Song.key(), [0.5, 0.5], &keys, motion),
            );
        }
        // OLED care: the sheets over the bar's words, kept through a redraw and eased when the
        // answer changes. The pointer on the bar, an open card or a lit rim lifts them.
        if let Some(w) = &window {
            let lifted = h.hover.is_some()
                || h.tray_hover.is_some()
                || popup.as_ref().is_some_and(|p| !p.closing())
                || h.activities.rim(now).is_some();
            let want = crate::animations::sheet(glass_sys::rest::level(), lifted);
            let changed_rest = want != resting;
            if redraw || changed_rest {
                if redraw {
                    // (A new tree starts from what showed.)
                    crate::animations::rest(&w.host, resting, 0.)?;
                }
                if changed_rest {
                    let into = want[0] > resting[0];
                    crate::animations::rest(&w.host, want, if into { 300. } else { 180. })?;
                }
                resting = want;
            }
        }
        // The camera starts only once its card is out of screen sharing and recording.
        if let Some(m) = &mut camera
            && let Some(p) = popup
                .as_mut()
                .filter(|p| p.kind == Panel::Mirror && !p.closing())
        {
            use draw::mirror_card::{HIDDEN_REFUSED, LEVEL, PICTURE, QUIET};
            if m.camera.is_none() && m.why.is_none() {
                let hwnd = p.host.hwnd();
                let opened = draw::mirror_card::open_hidden(
                    || glass_sys::search::keep_from_captures(hwnd, true),
                    || p.host.capture_excluded().unwrap_or(false),
                    || glass_sys::mirror::Camera::open(preview::wake()),
                );
                if opened.is_none() {
                    m.why = Some(HIDDEN_REFUSED);
                    deadline = Instant::now();
                }
                m.camera = opened;
            }
            // A card drawn again has new layers: its picture is bound again.
            if redraw && m.why.is_none() && p.host.layer(PICTURE).is_ok() {
                let side = glass_sys::mirror::SIDE as u32;
                let image = p.host.live_image(PICTURE, [side, side])?;
                if m.shown {
                    image.draw(&m.frame)?;
                } else {
                    p.host.seed(PICTURE, 1., 0.)?;
                }
                m.image = Some(image);
                p.host.seed(QUIET, 1., if m.quiet { 1. } else { 0. })?;
                // The level rests empty until something is heard.
                adorn("skipped: camera level", p.host.anchored(LEVEL, [0., 0.5]));
                let at_once = resolve(&s, &d, Preset::Snappy, "popup");
                adorn(
                    "skipped: camera level",
                    p.host
                        .ease(LEVEL, "Scale.X", 0.02, 0., glass_ui::Curve::Out, at_once),
                );
            }
        }
        // One-off island moments, played once on the layers this redraw mounted.
        if redraw
            && std::mem::take(&mut rise)
            && let Some(w) = &window
            && let Some(motion) = crate::animations::lively(&s, &d, Preset::Default, "layout")
        {
            adorn(
                "skipped: unlock rise",
                crate::animations::rise(&w.host, &w.layout, &s, motion),
            );
        }
        if redraw {
            let hosts = [
                window.as_ref().map(|w| &w.host),
                // Tooltips and the call card reuse these layer keys.
                popup
                    .as_ref()
                    .filter(|p| matches!(p.kind, Panel::Song | Panel::Player) && !p.closing())
                    .map(|p| &p.host),
            ];
            let now_playing = [
                h.player.slide.as_ref().map_or(0, |v| v.seq),
                h.player.pour.as_ref().map_or(0, |v| v.seq),
                h.activities.rim(now).map_or(0, |v| v.1),
            ];
            for host in hosts.into_iter().flatten() {
                let motion = resolve(&s, &d, Preset::Default, "art_flip");
                if now_playing[0] != played[0]
                    && let Some(v) = &h.player.slide
                {
                    adorn(
                        "skipped: song slide",
                        crate::animations::slide(host, v.forward, v.worded, motion),
                    );
                }
                if now_playing[1] != played[1] && now_playing[1] != 0 {
                    adorn(
                        "skipped: colour pour",
                        crate::animations::pour(host, motion),
                    );
                }
                if now_playing[2] != played[2]
                    && now_playing[2] != 0
                    && let Some(motion) = crate::animations::edge_light(&s, &d)
                {
                    adorn("skipped: rim light", crate::animations::rim(host, motion));
                }
            }
            // New words over a pill that showed none wait again before they count as seen, and
            // as much longer as `animations::slide` held them for the bars to slide away.
            let fresh =
                now_playing[0] != played[0] && h.player.slide.as_ref().is_some_and(|v| !v.worded);
            let wait = if fresh {
                (window.as_ref()).map_or(0, |w| crate::animations::words_hold(&w.host) as u64)
            } else {
                0
            };
            played = now_playing;
            words_since = window
                .as_ref()
                .filter(|w| w.host.layer(611).is_ok())
                .map(|_| words_start(words_since, fresh, now + wait));
        }
        // Hover tint on the song card's buttons (the card redraws on hover, so the engine
        // does not tint them).
        if let Some(p) = popup
            .as_ref()
            .filter(|p| matches!(p.kind, Panel::Song | Panel::Player) && !p.closing())
        {
            if h.player.hovered != tinted_button {
                let motion = resolve(&s, &d, Preset::Snappy, "press");
                for (id, on) in [(tinted_button, false), (h.player.hovered, true)] {
                    // As the engine does: buttons tint, the seek slider does not.
                    if let Some(id) = id
                        && matches!(p.host.feedback(id), glass_ui::Feedback::Engine(_))
                    {
                        adorn("skipped: card hover", p.host.hover(id, on, motion));
                    }
                }
                tinted_button = h.player.hovered;
            }
        } else {
            (tinted_button, h.player.hovered) = (None, None);
        }
        // Use the final painted item, never the music endpoint or a decorative loop.
        let listen = recording
            && !dark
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
        // A new level only moves the assistant's bars: no redraw.
        if let (Some(level), Some(w)) = (voiced, &mut window) {
            adorn("skipped: heard level", w.fx.hear(&w.host, &s, &d, level));
        }
        if (redraw || voice.dirty)
            && let Some(w) = &window
            && w.layout
                .alternate()
                .is_some_and(activities::Item::call_meter)
        {
            adorn("skipped: call meter", voice.apply_call(&w.host));
        }
        if (redraw || voice.dirty)
            && let Some(p) = popup
                .as_ref()
                .filter(|p| matches!(p.kind, Panel::Call(_)) && !p.closing())
        {
            adorn("skipped: call strip", voice.apply_call_strip(&p.host));
        }
        if sound.dirty || (redraw && metering) {
            if let Some(w) = &window {
                adorn("skipped: sound level", sound.apply_level(&w.host));
            }
            if let Some(p) = popup
                .as_ref()
                .filter(|p| matches!(p.kind, Panel::Song | Panel::Player))
            {
                adorn("skipped: card sound level", sound.apply_level(&p.host));
            }
        }
        if let Some(w) = &window {
            if !blocked {
                heal(w)?;
            }
            if sources.stirred || fullscreen.is_some() || rim.looked == 0 {
                rim.moved(now.max(1));
            }
            let spot = [
                0,
                w.y,
                w.display.pixels,
                (w.layout.height * w.display.percent / 100) as i32,
            ];
            let turned = !blocked && rim.look(now, || glass_sys::desktop::dock::covered(spot));
            if redraw || turned || !rim.ready {
                let was = bar_glass();
                let ready = w.host.backing(rim.clear && !blocked)?;
                glass_sys::tint::draw_as(was);
                // The strip under the bar is read now: its brightness may say another tone.
                if std::mem::replace(&mut rim.ready, ready) != ready
                    && ready
                    && s.tone.is_some_and(|t| t != bar_tone(&s, w.display))
                {
                    s.tone = None;
                    deadline = Instant::now();
                }
            }
        } else {
            rim = Rim::default();
        }
        if let Some(at) = cc.rows_next() {
            deadline = deadline.min(at);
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
        // A notification banner keeps clear of an open dropdown.
        crate::center::panel_at(
            popup
                .as_ref()
                .filter(|p| !matches!(p.kind, Panel::Tip(_)) && !p.closing())
                .and_then(|p| {
                    let width = p.host.layer(CARD).ok()?.Size().ok()?.X;
                    let edge = 20. * p.host.scale();
                    Some((p.xy[0], p.xy[0] + (width + edge) as i32))
                }),
        );
        // Live Wi-Fi/Bluetooth lists only while their page is open.
        worker.watch(
            popup
                .as_ref()
                .filter(|p| p.panel.is_some() && !p.closing())
                .and_then(|_| panels::watching(&cc)),
        );
        if !interaction {
            // (a sound-meter read wakes the loop without redrawing the bar)
            let mut other = deadline
                .min(skip_checks.map_or(deadline, |(at, _)| start + Duration::from_millis(at)))
                .min(
                    feedback
                        .check
                        .map_or(deadline, |at| start + Duration::from_millis(at)),
                );
            if revealed {
                other = other.min(Instant::now() + Duration::from_millis(100));
            }
            // Esc is still held after the run: look again soon to give it back.
            if speak.run.is_none() && !speak.esc.is_empty() {
                other = other.min(Instant::now() + Duration::from_millis(50));
            }
            other = other.min(voice.due().unwrap_or(other));
            // A closing or opening lid is drawn every frame (not in `deadline`: that is the bar).
            let now = start.elapsed().as_millis() as u64;
            if let Some(l) = &little
                && let Some(p) = popup.as_mut().filter(|p| !p.closing())
                && p.host.layer(control_center::lid::KEY).is_ok()
            {
                let picture = control_center::lid::picture(l.lid.as_ref(), now, p.host.scale())?;
                p.host.replace(
                    control_center::lid::KEY,
                    picture.keyed(control_center::lid::KEY),
                )?;
                glass_ui::flush_frame()?;
                if l.lid.moving(now) {
                    other = Instant::now();
                }
            }
            // A tile held near an end of the rows scrolls them.
            if cc.held.is_some()
                && let Some(p) = popup.as_mut().filter(|p| !p.closing())
                && let at = p.input.position()
                && let Some(scroll) = p.input.scroller()
                && let Some(f) = &p.panel
                && f.max_scroll > 0
            {
                let scale = p.host.scale();
                // Already DIP (`Input::position`).
                let [x, y] = at;
                let room = p.host.layer(control_center::render::VIEWPORT)?.Size()?.Y / scale;
                let top = f.top as f32;
                let step = crate::cc_drag::edge_step(y, top, top + room);
                let next = (cc.scroll as f32 + step).clamp(0., f.max_scroll as f32) as u32;
                if next != cc.scroll {
                    cc.scroll = next;
                    scroll.drag_to(next as f32 * scale)?;
                    tile.scrolled(&mut cc, f, [x, y]);
                    glass_ui::flush_frame()?;
                    other = Instant::now();
                }
            }
            if redraw && let Some(p) = popup.as_ref().filter(|p| !p.closing()) {
                let motion = resolve(&s, &d, Preset::Bouncy, "popup");
                match (p.kind, &asking, &phone) {
                    (Panel::Ask, Some(a), _) => adorn(
                        "skipped: ask ring",
                        draw::ask_card::ring(&p.host, a.since, now, motion),
                    ),
                    (Panel::Phone, _, Some(m)) => {
                        adorn(
                            "skipped: phone ring",
                            draw::phone_card::ring(&p.host, m.since, now, motion),
                        );
                        if std::mem::take(&mut phone_tick)
                            && p.host.layer(draw::phone_card::TICK).is_ok()
                        {
                            adorn(
                                "skipped: phone tick",
                                p.host.arrive(draw::phone_card::TICK, [0., 10.], motion),
                            );
                        }
                    }
                    _ => {}
                }
            }
            // A new screenshot hops into the shelf pill.
            if redraw
                && std::mem::take(&mut shot_landed)
                && let Some(w) = &window
                && w.host.layer(draw::SHOT_PICTURE).is_ok()
            {
                let motion = resolve(&s, &d, Preset::Bouncy, "island");
                adorn(
                    "skipped: screenshot hop",
                    w.host.arrive(draw::SHOT_PICTURE, [0., 12.], motion),
                );
            }
            // The download card: waves only while bytes move, one sweep when it is done.
            if let Some(p) = popup
                .as_mut()
                .filter(|p| p.kind == Panel::Clock(activities::Kind::Download) && !p.closing())
                && let Some(face) = h.activities.download_face()
            {
                let lively = crate::animations::lively(&s, &d, Preset::Default, "live_bubbles");
                let flows = face.flows && !blocked && lively.is_some();
                // A drift ends on a whole wavelength by itself: nothing stops it.
                if flows && now >= p.drift_due {
                    adorn(
                        "skipped: download waves",
                        draw::charge_card::drift(&p.host, s.fps),
                    );
                    p.drift_due = now + draw::charge_card::DRIFT_MS;
                }
                if face.done && !std::mem::replace(&mut p.swept, true) {
                    let motion = resolve(&s, &d, Preset::Gentle, "popup");
                    adorn(
                        "skipped: done gleam",
                        p.host.gleam_sweep(draw::charge_card::GLEAM, motion),
                    );
                }
                if p.drift_due > now {
                    other = other.min(start + Duration::from_millis(p.drift_due));
                }
            }
            // "Hidden" glass over this app: the bar slides off (its strip stays) until the
            // pointer touches the top edge.
            if let Some(w) = &window {
                let hide = !blocked && glass_sys::tint::app_hidden() && {
                    let screen = preview::display();
                    let strip = ((s.height(false) + 6) * screen.percent / 100) as i32;
                    let busy = popup.as_ref().is_some_and(|p| !p.closing()) || h.card.is_some();
                    let at = glass_sys::widget_data::pointer();
                    !away_edge.shown(now, at, screen.pixels, strip, busy)
                };
                if hide != away || hide && redraw {
                    let up = if hide {
                        let screen = preview::display();
                        -(((s.height(false) + 6) * screen.percent / 100) as f32)
                    } else {
                        0.
                    };
                    let ms = if hide == away { 0. } else { 150. };
                    let motion = resolve(&s, &d, Preset::Snappy, "menus");
                    let curve = if hide {
                        glass_ui::Curve::Leave
                    } else {
                        glass_ui::Curve::Out
                    };
                    w.host.ease(BAR_ROOT, "Offset.Y", up, ms, curve, motion)?;
                    back |= away && !hide;
                    away = hide;
                    if hide {
                        w.host.regions(&[])?;
                    }
                }
                if hide {
                    // A moving pointer is read ten times a second; a resting one wakes us.
                    let at = glass_sys::widget_data::pointer();
                    let wait = if at == pointed {
                        edge_wake.arm();
                        1000
                    } else {
                        pointed = at;
                        100
                    };
                    other = other.min(Instant::now() + Duration::from_millis(wait));
                }
            }
            if let Some(w) = window
                .as_mut()
                .filter(|_| !away && std::mem::take(&mut back))
            {
                w.regions()?;
            }
            // The charge card's percent counts up once, as the liquid rises.
            if let Some((since, from, to, ink)) = counting {
                let shown = popup
                    .as_mut()
                    .filter(|p| p.kind == Panel::Charge && !p.closing())
                    .filter(|p| p.host.layer(draw::charge_card::PERCENT).is_ok());
                if let Some(p) = shown {
                    let t = (now.saturating_sub(since) as f32 / 900.).min(1.);
                    let eased = 1. - (1. - t).powi(3);
                    let value = from + (f32::from(to - from) * eased).round() as u8;
                    let words = draw::charge_card::percent(&ui, value, ink)?;
                    p.host.replace(draw::charge_card::PERCENT, words)?;
                    glass_ui::flush_frame()?;
                    if t < 1. {
                        other = Instant::now();
                    } else {
                        counting = None;
                    }
                } else {
                    counting = None;
                }
            }
            // (Not in `deadline`: a look for ShareX's picker and for a game is not a redraw.)
            if !blocked {
                other = other.min(Instant::now() + picker.wait());
            }
            // (not in `deadline`: a window being dragged asks for a look at the rim ten times a
            // second, never for the bar to be drawn again)
            if let Some(due) = rim.due.filter(|_| !blocked && window.is_some()) {
                other = other.min(start + Duration::from_millis(due));
            }
            // At rest the pointer over other windows wakes the wait (its hook callbacks), which
            // is nothing to the bar. (A message sent beside one is seen in a second at most.)
            let resting =
                popup.is_none() && leaving.is_none() && old_bar.is_none() && grab.is_none();
            let seen = (
                glass_ui::display_generation(),
                glass_sys::rest::generation(),
                glass_sys::muted_talk::island_generation(),
            );
            loop {
                let meter = sound.due();
                let timed_out = Input::wait_timed(
                    window.as_ref().map(|w| &w.host),
                    &signals,
                    meter
                        .map_or(other, |m| m.min(other))
                        .saturating_duration_since(Instant::now()),
                )
                .call("bar.wait")?;
                if !timed_out
                    && resting
                    && preview::only_hooks_woke(&signals)
                    // (Its own signal, not in `signals`: only the pass below repairs it.)
                    && !window.as_ref().is_some_and(|w| w.host.device_lost())
                    && !sources.news()
                    && (epoch, seen)
                        == (
                            glass_ui::preferences_epoch(),
                            (
                                glass_ui::display_generation(),
                                glass_sys::rest::generation(),
                                glass_sys::muted_talk::island_generation(),
                            ),
                        )
                {
                    continue;
                }
                if !timed_out || !meter_only(Instant::now(), meter, other) {
                    break;
                }
                // Battery 3: only the meter is due, so read it here and keep waiting.
                let was = sound.quiet;
                sound.poll(metering, Instant::now(), s.fps);
                if sound.quiet != was {
                    break;
                }
                if sound.dirty {
                    if let Some(w) = &window {
                        adorn("skipped: sound level", sound.apply_level(&w.host));
                    }
                    if let Some(p) = popup
                        .as_ref()
                        .filter(|p| matches!(p.kind, Panel::Song | Panel::Player))
                    {
                        adorn("skipped: card sound level", sound.apply_level(&p.host));
                    }
                }
            }
        }
    }
}
#[test]
fn a_meter_tick_alone_does_not_wake_the_bar() {
    let t = Instant::now();
    let ms = Duration::from_millis;
    assert!(meter_only(t + ms(40), Some(t + ms(33)), t + ms(1000)));
    assert!(
        !meter_only(t + ms(10), Some(t + ms(33)), t + ms(1000)),
        "woken early"
    );
    assert!(
        !meter_only(t + ms(1000), Some(t + ms(33)), t + ms(1000)),
        "clock due"
    );
    assert!(!meter_only(t + ms(40), None, t + ms(1000)));
}
#[test]
fn copied_copy_and_recording_pills_open_their_own_thing() -> Result<()> {
    use activities::Kind::{Copied, Copy, Recording};
    assert!(matches!(
        pill_opens(Copied),
        Some(Opens::Out(Outside::Clipboard))
    ));
    // A copy has its own card (with "Shut down when done"), which opens its window.
    assert!(pill_opens(Copy).is_none());
    let mut deck = activities::Deck::default();
    deck.live(
        glass_sys::live::Snapshot {
            recording: Some(Instant::now()),
            ..Default::default()
        },
        0,
    );
    assert!(deck.clock_face(Recording, 0).is_some(), "it has a card");
    let ui = Ui::new_proof()?;
    let (_, hits) = draw::clock_card(&ui, &Settings::default(), &deck, Recording, 0)?;
    assert_eq!(hits.len(), 2, "Stop and Open folder");
    assert_eq!(recording_button(0), Some(Outside::StopRecording));
    assert_eq!(recording_button(1), Some(Outside::RecordingFolder));
    assert_eq!(recording_button(2), None);
    Ok(())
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
    // "Headphones out": a click on Resume asks once; not over a game, not with the right button.
    let mut out = Interaction {
        activities: activities::Deck::preview("headphones_out", 0),
        ..Default::default()
    };
    let (p, node) = render(&ui, 1280, &s, &Data::fixture(false), Time::SAMPLE, &out, 0)?;
    let mut pill = Window::new(&ui, display, 38, p, node, true)?;
    let resume = draw::resume_at(&pill.layout).ok_or("no Resume")?;
    pill.regions()?;
    assert!(pill.keys.contains(&resume), "it can be clicked");
    pill.event((0, Event::Context(resume)), &s, &mut out, 0);
    assert!(!out.resume);
    out.peek = true;
    pill.event((0, Event::Activate(resume)), &s, &mut out, 0);
    assert!(!out.resume);
    out.peek = false;
    pill.event((0, Event::Activate(resume)), &s, &mut out, 0);
    assert!(out.resume);
    // An AI helper beside the song or in front: a click asks for its window, a finished one goes
    // with it, a right click sends it away, and over a game it does nothing.
    for playing in [true, false] {
        let mut d = Data::fixture(false);
        d.playing = playing;
        if playing {
            d.title = "One".into();
        }
        let mut ai = Interaction::default();
        let said = glass_sys::ai_door::Say::parse("done glass");
        ai.activities.ai(said.clone(), 0);
        let (p, node) = render(&ui, 1280, &s, &d, Time::SAMPLE, &ai, 0)?;
        let at = p.items.iter().position(|i| i.kind == activities::Kind::Ai);
        assert_eq!(at, Some(usize::from(playing)));
        let pill = Window::new(&ui, display, 38, p, node, true)?;
        let id = if playing { 130 } else { Route::Song.key() };
        assert_eq!(helper_at(&pill.layout, id), Some(activities::Kind::Ai));
        assert_eq!(helper_at(&pill.layout, 131), None);
        let there = |h: &Interaction| {
            let all = h.activities.ordered(&s.live, &d, 1);
            all.iter().any(|i| i.kind == activities::Kind::Ai)
        };
        ai.peek = true;
        pill.event((0, Event::Activate(id)), &s, &mut ai, 0);
        assert!(there(&ai), "over a game");
        ai.peek = false;
        pill.event((0, Event::Activate(id)), &s, &mut ai, 0);
        assert!(
            !there(&ai) && ai.open_out.is_none(),
            "seen; it had no window"
        );
        ai.activities
            .ai(glass_sys::ai_door::Say::parse("needs_you glass"), 0);
        pill.event((0, Event::Activate(id)), &s, &mut ai, 0);
        assert!(there(&ai), "it still waits");
        pill.event((0, Event::Context(id)), &s, &mut ai, 0);
        assert!(!there(&ai));
    }
    for (route, target) in [
        (Route::Wifi, Route::Center),
        (Route::Clock, Route::Clock),
        (Route::App, Route::App),
    ] {
        assert!(!w.event((0, Event::Press(route.key())), &s, &mut h, 0));
        assert_eq!(h.pressed, Some(route));
        // (The date opens its calendar by a right click; a left one opens Notification Center.)
        let click = if route == Route::Clock {
            Event::Context(route.key())
        } else {
            Event::Activate(route.key())
        };
        w.event((0, click), &s, &mut h, 0);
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
    // B83: the words leave before the glass, also with Reduce motion, and an opening half
    // way through brings them back.
    let fades = |p: &Popup, id| -> Result<bool> {
        let layer = p.host.layer(id)?;
        Ok(layer.TryGetAnimationController(&"Opacity".into()).is_ok())
    };
    for motion in [m, glass_ui::Motion { fade: true, ..m }] {
        p.close(motion)?;
        assert!(fades(&p, CARD)? && fades(&p, PAGE_EDGE)? && !fades(&p, PLATE_EDGE)?);
        p.open(motion, true)?;
        assert!(!p.closing() && fades(&p, PAGE_EDGE)?);
    }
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
/// Every page fits its frames at any height: a part past them would fail the whole panel.
#[test]
fn every_page_fits_the_frames_that_cut_it() -> Result<()> {
    let ui = Ui::new_proof()?;
    let theme = panels::theme(&Settings::default(), Route::Center);
    use Page::*;
    for page in [
        Center, Wifi, Bluetooth, Sound, Battery, Display, Power, Studio, Focus, Buttons, Calendar,
        Apps, Logo, Recent, Confirm, Tray, Join,
    ] {
        for (height, message) in [(240, ""), (640, "Unavailable"), (1400, "")] {
            let mut cc = control_center::fixtures::sample();
            cc.open(page);
            cc.message = message;
            let tree = control_center::render::render(&ui, &cc, theme, height)?.tree;
            room(tree, height).map_err(|e| format!("{page:?} at {height}: {e}"))?;
        }
    }
    Ok(())
}
/// A day opened from the Calendar and Back again: one edge travels both ways, with nothing
/// below it. With iPhone corners a new size mounts a new plate, which once began at its end size.
#[test]
fn a_calendar_page_change_moves_one_edge_with_nothing_below_it() -> Result<()> {
    let ui = Ui::new_proof()?;
    let d = Data::fixture(true);
    for squircle in [false, true] {
        let s = Settings {
            squircle,
            ..Default::default()
        };
        let m = resolve(&s, &d, Preset::Default, "menus");
        let theme = panels::panel_theme(&s, Route::Clock, glass_ui::Tone::Light);
        let mut cc = control_center::fixtures::sample();
        cc.open(Page::Calendar);
        let page =
            |cc: &control_center::state::State| control_center::render::render(&ui, cc, theme, 700);
        let f = page(&cc)?;
        let kind = Panel::Menu(Route::Clock);
        let mut p = Popup::new(&ui, kind, room(f.tree.clone(), 700)?, [0, 0], 0.5, 100)?;
        p.room = 700;
        p.install(&f)?;
        p.open(m, true)?;
        let mut observer = glass_ui::diagnostics::Observer::proof(&p.host)?;
        // Every frame for `ms`: the plate's bottom edge, and the lowest row with anything on it
        // but the plate's shadow.
        let mut watch = |p: &Popup, ms: u64| -> Result<Vec<(usize, usize)>> {
            let (mut seen, start) = (Vec::new(), Instant::now());
            while start.elapsed() < Duration::from_millis(ms) {
                Input::pump(&mut [])?;
                Input::wait(&p.host, Duration::from_millis(2))?;
                observer.inspect_fixture(None, |w, _, px| {
                    let rows = px.chunks_exact(w as usize * 4);
                    let last = |on: &dyn Fn(&[u8]) -> bool| rows.clone().rposition(on);
                    let edge = last(&|row| row[16 * 4 + 3] > 60).unwrap_or(0);
                    let ink =
                        last(&|row| row.as_chunks::<4>().0.iter().any(|p| p[3] > 60)).unwrap_or(0);
                    seen.push((edge, ink));
                })?;
            }
            Ok(seen)
        };
        watch(&p, 600)?;
        let full = f.tree.size().1 as usize - 10;
        // Twice: a plate that has already sprung once must not begin at its end size.
        let day = Action::Date(cc.today);
        for action in [day, Action::Back, day, Action::Back] {
            let grows = matches!(action, Action::Back);
            cc.dispatch(action, 0, |_| false);
            p.host.animate_tree(room(page(&cc)?.tree, 700)?, m)?;
            let seen = watch(&p, 900)?;
            let end = seen.last().ok_or("no frame")?.0;
            assert!(
                end.abs_diff(full) < 30 || !grows,
                "{squircle} ends at {end}"
            );
            let on_the_way = seen.iter().filter(|(e, _)| (180..full - 40).contains(e));
            assert!(
                on_the_way.count() > 0,
                "{squircle} {grows} jumped: {seen:?}"
            );
            for (edge, ink) in seen {
                assert!(ink <= edge + 24, "{squircle} {grows}: {ink} below {edge}");
            }
        }
    }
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
    // Song card with lyrics: the sweep mid-line and the seek bar.
    let h = Interaction::default();
    let node = panel(&ui, Panel::Player, &s, &d, &h.player)?;
    let mut p = Popup::new(&ui, Panel::Player, node, [0, 0], 0.5, 200)?;
    p.open(m, true)?;
    let ms = h.player.position_ms(&d);
    p.karaoke(&ui, &d, (0, ms), true, m)?;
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
    /// The last real report: (stamp, position_ms).
    report: (i64, u64),
    /// Position and elapsed before a skip reset them.
    undo: Option<(u64, u64)>,
    last: u64,
    elapsed: u64,
}
impl PlaybackClock {
    /// Merge a new sample's time line into the one on screen. Only a new report (or another
    /// player) restarts the clock: play, pause, an unchanged read, or a title or length that
    /// came after its time report keep the time already shown.
    fn take(&mut self, new: &mut Data, track: bool, d: &Data) {
        let report = (new.stamp, new.position_ms);
        let restart = track && (new.stamp == 0 || new.media_id != d.media_id);
        if restart || report != self.report {
            (self.report, self.elapsed, self.undo) = (report, new.age_ms, None);
        } else {
            if track {
                self.undo = None;
            }
            new.position_ms = d.position_ms;
        }
    }
    /// Next or Previous was accepted: the new song starts at 0, shown at once.
    fn skip(&mut self, d: &mut Data) {
        self.undo.get_or_insert((d.position_ms, self.elapsed));
        (d.position_ms, self.elapsed) = (0, 0);
    }
    /// The player never answered the skip.
    fn unskip(&mut self, d: &mut Data) {
        if let Some((position, elapsed)) = self.undo.take() {
            (d.position_ms, self.elapsed) = (position, elapsed);
        }
    }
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
        assert!(draw::friday_panel(&w.layout, &h, &s.live.friday).is_none());
        // The first click on her island opens the card and tells her nothing.
        w.event((0, Event::Activate(Route::Song.key())), &s, &mut h, 10);
        assert_eq!(h.friday_out.take(), None);
        let (kind, anchor) =
            draw::friday_panel(&w.layout, &h, &s.live.friday).ok_or("answer card")?;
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
        // The menu keeps the front on a press on the bar, so the click itself closes it.
        h.activities = activities::Deck::preview("friday_answer", 0);
        h.card = Some(Route::Wifi);
        w.event((0, Event::Activate(Route::Song.key())), &s, &mut h, 66);
        assert!(h.card.is_none() && friday_card_open(&h), "{:?}", h.card);
        h.pinned = true;
        w.event((0, Event::Activate(Route::Privacy.key())), &s, &mut h, 68);
        assert!(!h.pinned && h.hover == Some(Route::Privacy));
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
    // Presenting, neither card shows; an open answer does not come back by itself afterwards.
    let s = config::settings([("friday_ask".into(), "card".into())].into());
    for name in ["friday_answer", "friday_ask"] {
        let mut h = Interaction {
            activities: activities::Deck::preview(name, 0),
            ..Default::default()
        };
        let w = window(&s, &h)?;
        let card = |h: &Interaction| draw::friday_panel(&w.layout, h, &s.live.friday).is_some();
        let answer = name == "friday_answer";
        if answer {
            w.event((0, Event::Activate(Route::Song.key())), &s, &mut h, 10);
        }
        assert!(card(&h));
        h.present(true);
        assert!(!card(&h));
        h.present(false);
        assert_eq!(card(&h), !answer);
        // A click on her pill meanwhile dismisses her at once.
        h.present(true);
        w.event((0, Event::Activate(Route::Song.key())), &s, &mut h, 20);
        assert_eq!(h.friday_out.take(), Some(Command::Cancel(1)));
    }
    // The Ask card (2nd pick): Edit, then a stale Send does nothing.
    let mut h = Interaction {
        activities: activities::Deck::preview("friday_ask", 0),
        ..Default::default()
    };
    let w = window(&s, &h)?;
    let (kind, _) = draw::friday_panel(&w.layout, &h, &s.live.friday).ok_or("ask card")?;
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
    assert!(draw::friday_panel(&w.layout, &h, &s.live.friday).is_none());
    // An outside assistant's long question is never sent half read: the card opens by itself.
    for (words, card) in [("Send it?".to_owned(), false), ("word ".repeat(60), true)] {
        let mut h = Interaction::default();
        let say = glass_sys::rings_door::Say {
            state: glass_sys::rings_door::State::Ask,
            level: 0.,
            words,
        };
        h.activities.assistant(Some((1, say)), 0);
        let w = window(&s, &h)?;
        let panel = draw::friday_panel(&w.layout, &h, &s.live.friday);
        assert_eq!(panel.is_some(), card);
    }
    Ok(())
}

#[cfg(test)]
mod tint_tests {
    /// A Glass slider move marks the bar for a redraw, and that redraw paints a different plate.
    #[test]
    fn glass_slider_redraws_the_bar() {
        let s = crate::Settings::default();
        let plate = || crate::config::glass_fill(s.bar_wash(), s.wallpaper, s.frosted);
        let (before, seen) = (glass_sys::tint::liquid(), glass_sys::tint::generation());
        assert!(!super::tinted(seen));
        glass_sys::tint::set_liquid(90);
        let thin = plate();
        glass_sys::tint::set_liquid(10);
        let thick = plate();
        glass_sys::tint::set_liquid(before);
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

#[test]
fn wheel_on_the_sound_and_battery_icons_becomes_steps() {
    use glass_sys::controls::Command::*;
    let (sound, battery) = (Route::Sound.key(), Route::Battery.key());
    let mut w = LevelWheel::default();
    // One notch: 2 % of volume, 5 % of brightness.
    assert!(w.turn(sound, 120) == Some(Some(VolumeStep(2))));
    assert!(w.turn(sound, -120) == Some(Some(VolumeStep(-2))));
    assert!(w.turn(battery, 120) == Some(Some(BrightnessStep(5))));
    assert!(w.turn(battery, -240) == Some(Some(BrightnessStep(-10))));
    // A touchpad's small deltas add up.
    assert!(w.turn(sound, 30) == Some(None));
    assert!(w.turn(sound, 30) == Some(Some(VolumeStep(1))));
    // A change of direction or icon drops the rest.
    assert!(w.turn(sound, 40) == Some(None));
    assert!(w.turn(sound, -40) == Some(None));
    assert!(w.turn(sound, -20) == Some(Some(VolumeStep(-1))));
    assert!(w.turn(sound, 40) == Some(None));
    assert!(w.turn(battery, 20) == Some(None));
    // The song and the island bubbles keep their wheel.
    assert!(w.turn(Route::Song.key(), 120).is_none());
    assert!(w.turn(130, 120).is_none());
}

#[cfg(test)]
mod card_tests {
    use super::*;
    fn sample(stamp: i64, position_ms: u64, playing: bool) -> Data {
        Data {
            stamp,
            position_ms,
            playing,
            duration: 200,
            ..Data::default()
        }
    }
    #[test]
    fn only_a_new_report_restarts_the_clock_and_a_skip_shows_at_once() {
        let mut clock = PlaybackClock::default();
        let mut d = sample(0, 0, true);
        let merge = |clock: &mut PlaybackClock, d: &mut Data, mut new: Data| {
            clock.take(&mut new, false, d);
            *d = new;
        };
        merge(&mut clock, &mut d, sample(1, 10_000, true));
        clock.elapsed = 4000;
        // Pause, then resume, with the same report: the shown time stays.
        for playing in [false, true] {
            merge(&mut clock, &mut d, sample(1, 10_000, playing));
            assert_eq!((d.position_ms, clock.elapsed), (10_000, 4000));
        }
        // A skip shows 0 at once; the old report cannot bring the time back.
        clock.skip(&mut d);
        assert_eq!((d.position_ms, clock.elapsed), (0, 0));
        merge(&mut clock, &mut d, sample(1, 10_000, true));
        assert_eq!(d.position_ms, 0);
        // Refused: the time comes back.
        clock.unskip(&mut d);
        assert_eq!((d.position_ms, clock.elapsed), (10_000, 4000));
        // Accepted: a new report arrives and nothing is put back.
        clock.skip(&mut d);
        merge(&mut clock, &mut d, sample(2, 300, true));
        clock.unskip(&mut d);
        assert_eq!(d.position_ms, 300);
    }
    #[test]
    fn a_late_title_does_not_restart_the_song_clock() {
        let mut clock = PlaybackClock::default();
        let d = sample(5, 0, true);
        clock.report = (5, 0);
        clock.elapsed = 700;
        // The report's age reads 0 the second time it is seen.
        let mut new = sample(5, 0, true);
        new.title = "New".into();
        clock.take(&mut new, true, &d);
        assert_eq!((new.position_ms, clock.elapsed), (0, 700));
        // Another player, or one that never stamps its reports, starts over.
        let mut other = sample(5, 0, true);
        other.media_id = "other".into();
        clock.take(&mut other, true, &d);
        assert_eq!(clock.elapsed, 0);
        (clock.report, clock.elapsed) = ((0, 0), 700);
        clock.take(&mut sample(0, 0, true), true, &sample(0, 0, true));
        assert_eq!(clock.elapsed, 0);
    }
    #[test]
    fn a_line_is_swept_once_and_again_only_for_a_seek_or_a_pause() -> Result<()> {
        let ui = Ui::new_proof()?;
        let s = Settings::default();
        let mut d = Data::fixture(true);
        let m = glass_ui::Motion {
            preset: Preset::Default,
            fade: false,
            live: true,
            instant: false,
            speed: 1.,
        };
        let node = |d: &Data| panel(&ui, Panel::Player, &s, d, &draw::Player::default());
        let mut p = Popup::new(&ui, Panel::Player, node(&d)?, [0, 0], 0.5, 200)?;
        assert!(!p.host.swept(953));
        p.karaoke(&ui, &d, (0, 71_300), true, m)?;
        assert!(p.host.swept(953) && p.host.swept(949));
        let first = p.sweep;
        assert_eq!(first, Some((0, (300, true))));
        // The next word's redraw leaves the running sweep alone.
        p.karaoke(&ui, &d, (600, 71_900), true, m)?;
        assert_eq!(p.sweep, first);
        p.karaoke(&ui, &d, (700, 72_900), true, m)?;
        assert_eq!(p.sweep, Some((700, (1900, true))), "a seek in the line");
        p.karaoke(&ui, &d, (900, 73_100), false, m)?;
        assert_eq!(p.sweep, Some((900, (2100, false))), "a pause");
        d.lyrics.nudge(250);
        p.karaoke(&ui, &d, (950, 73_100), false, m)?;
        assert_eq!(p.sweep, Some((950, (2350, false))), "a timing fix");
        // New ink is a new picture of the words: it must not show the whole line lit.
        d.accent = Some(0xff2040c0);
        p.host.animate_tree(node(&d)?, m)?;
        assert!(!p.host.swept(953) && p.host.swept(949));
        p.karaoke(&ui, &d, (960, 73_100), false, m)?;
        assert!(p.host.swept(953));
        // Word by word (Reduce motion, battery) and back within a line: the next redraw sweeps.
        let still = glass_ui::Motion { fade: true, ..m };
        p.karaoke(&ui, &d, (1000, 71_300), true, still)?;
        let words = p.sweep;
        p.karaoke(&ui, &d, (1200, 71_500), true, m)?;
        assert!(p.sweep != words && p.sweep.is_some_and(|s| s.0 == 1200));
        Ok(())
    }
    #[test]
    fn every_card_button_has_a_press_and_the_lyric_line_presses_its_box() {
        assert_eq!(press_target(862, false, None), Some((862, Some(0.85))));
        for id in [853, 867, 880, 881, 885, 900] {
            assert_eq!(press_target(id, false, None), Some((id, None)), "{id}");
        }
        assert_eq!(press_target(875, false, Some(941)), Some((941, None)));
        assert_eq!(press_target(875, false, None), None);
        assert_eq!(press_target(872, true, Some(941)), Some((872, None)));
        for id in [CARD, 866] {
            assert_eq!(press_target(id, false, None), None, "{id}");
        }
    }
    #[test]
    fn lyrics_wake_leads_and_rests_with_the_screen_off() {
        let d = Data::fixture(true);
        let mut p = draw::Player::default();
        let next = d.lyrics.next_change(p.lyric_ms(&d), 1000).max(8);
        assert_eq!(lyric_wake(&d, &p, true, false), Some(next));
        assert_eq!(lyric_wake(&d, &p, true, true), None);
        // The line stays on show over its options.
        p.lyric_menu = true;
        assert_eq!(lyric_wake(&d, &p, true, false), Some(next));
        assert_eq!(lyric_wake(&d, &p, false, false), Some(1000));
    }
    #[test]
    fn wheel_on_the_music_pill_is_volume_and_a_card_click_only_pins() -> Result<()> {
        let ui = Ui::new_proof()?;
        let d = Data::fixture(true);
        let s = Settings::default();
        let mut h = Interaction::default();
        let (layout, node) = render(&ui, 1280, &s, &d, Time::SAMPLE, &h, 0)?;
        assert_eq!(wheel_icon(&layout, Route::Song.key()), Route::Sound.key());
        assert_eq!(wheel_icon(&layout, 130), 130);
        let display = Display {
            width: 1280,
            percent: 100,
            pixels: 1280,
            maximized: false,
        };
        let w = Window::new(&ui, display, 38, layout, node, true)?;
        h.pinned = true;
        w.event((1, Event::Activate(CARD)), &s, &mut h, 100);
        assert!(h.pinned && h.song_card(5000));
        Ok(())
    }
}
#[cfg(test)]
mod island_tests {
    use super::*;
    use activities::Kind;
    const SCREEN: Display = Display {
        width: 1440,
        percent: 100,
        pixels: 1440,
        maximized: false,
    };
    /// One island event on a hidden bar showing `h`'s deck.
    fn send(ui: &Ui, h: &mut Interaction, event: (usize, Event), now: u64) -> Result<()> {
        let s = Settings::default();
        let d = Data::fixture(false);
        let (p, node) = render(ui, 1440, &s, &d, Time::SAMPLE, h, now)?;
        let w = Window::new(ui, SCREEN, 38, p, node, true)?;
        w.event(event, &s, h, now);
        Ok(())
    }
    fn with(deck: &str) -> Interaction {
        Interaction {
            activities: activities::Deck::preview(deck, 0),
            ..Default::default()
        }
    }
    const PILL: (usize, Event) = (0, Event::Activate(101 + 1));
    #[derive(Default)]
    struct Count(u32);
    impl when_done::ShutDown for Count {
        fn shut_down(&mut self) -> bool {
            self.0 += 1;
            true
        }
    }
    /// A deck with one download: running, or finished.
    fn loading(deck: &mut activities::Deck, finished: bool, now: u64) {
        let one = glass_sys::live::Download {
            key: r"C:\x\a.crdownload".into(),
            name: "a.zip".into(),
            source: "Browser",
            done: 4,
            total: 10,
            speed: 0.,
            finished,
        };
        let live = glass_sys::live::Snapshot {
            downloads: vec![one],
            work: vec![(7, finished)],
            ..Default::default()
        };
        deck.live(live, now);
    }
    /// That deck in its countdown, which ends at 80 000.
    fn closing(act: &mut Count) -> Interaction {
        let mut h = Interaction::default();
        loading(&mut h.activities, false, 0);
        h.activities.when_toggle(0);
        loading(&mut h.activities, true, 0);
        assert!(h.activities.when_tick(20_000, Default::default(), act));
        assert_eq!(h.activities.closing(), Some(Ok(80_000)));
        h
    }
    #[test]
    fn a_running_downloads_card_has_the_shutdown_switch() -> Result<()> {
        let ui = Ui::new_proof()?;
        let (o, d) = (Default::default(), Data::fixture(false));
        let mut h = Interaction::default();
        loading(&mut h.activities, false, 0);
        send(&ui, &mut h, PILL, 5000)?;
        assert_eq!(h.clock_card, Some(Kind::Download));
        assert_eq!(h.open_out, None, "the card has a button for that");
        let glyph = |h: &Interaction| h.activities.ordered(&o, &d, 5000)[0].glyph;
        let plain = glyph(&h);
        let switch = (1, Event::Activate(draw::CLOCK_BUTTON + 1));
        send(&ui, &mut h, switch, 5000)?;
        assert!(
            h.activities.when_on() && glyph(&h) != plain,
            "seen on the pill"
        );
        assert_eq!(h.clock_card, Some(Kind::Download), "the card stays");
        send(&ui, &mut h, switch, 5000)?;
        assert!(!h.activities.when_on() && glyph(&h) == plain);
        send(&ui, &mut h, (1, Event::Activate(draw::CLOCK_BUTTON)), 5000)?;
        assert!(matches!(h.open_out.take(), Some(Outside::Reveal(_))));
        assert_eq!(h.clock_card, None);
        // Presenter mode: the card stays (it has the switch) and names no file.
        h.clock_card = Some(Kind::Download);
        h.present(true);
        assert_eq!(h.clock_card, Some(Kind::Download));
        let line = |h: &Interaction| {
            let face = h.activities.clock_face(Kind::Download, 5000);
            face.expect("a running download").0
        };
        assert_eq!(line(&h), "Download · 40%");
        h.present(false);
        assert!(line(&h).contains("a.zip"));
        // Finished: the click shows the file, as before.
        loading(&mut h.activities, true, 5000);
        send(&ui, &mut h, PILL, 5000)?;
        assert!(h.clock_card.is_none() && h.open_out.is_some());
        // A new start of Glass has a new deck: nothing is remembered.
        assert!(!activities::Deck::default().when_on());
        Ok(())
    }
    #[test]
    fn not_finished_is_passed_over_by_a_click_and_never_holds_first_place() -> Result<()> {
        let mut act = Count::default();
        let mut h = Interaction::default();
        loading(&mut h.activities, false, 0);
        h.activities.when_toggle(0);
        // The download leaves the list unfinished.
        h.activities.live(Default::default(), 0);
        assert!(h.activities.when_tick(20_000, Default::default(), &mut act));
        assert!(matches!(h.activities.closing(), Some(Err(_))));
        assert_eq!(
            h.activities.closing_at(),
            None,
            "no countdown: menus open over it"
        );
        dismissed(&mut h);
        assert_eq!(h.activities.closing(), None);
        // No click at all: it goes by itself half a minute after he is back.
        loading(&mut h.activities, false, 30_000);
        h.activities.when_toggle(30_000);
        h.activities.live(Default::default(), 30_000);
        assert!(h.activities.when_tick(50_000, Default::default(), &mut act));
        assert!(!h.activities.when_back(50_000, false));
        assert!(
            !h.activities.when_back(9_000_000, false),
            "all night if nobody comes"
        );
        assert!(!h.activities.when_back(9_000_000, true));
        assert!(!h.activities.when_back(9_029_999, true));
        assert!(h.activities.when_back(9_030_000, true));
        assert_eq!(h.activities.closing(), None);
        assert_eq!(h.activities.when_back_next(9_030_000), None);
        // The countdown itself is not passed over by a click outside.
        let mut h = closing(&mut act);
        dismissed(&mut h);
        assert_eq!(h.activities.closing_at(), Some(80_000));
        Ok(())
    }
    #[test]
    fn every_key_and_cancel_on_the_countdown_card_stop_the_shutdown() -> Result<()> {
        let ui = Ui::new_proof()?;
        let mut act = Count::default();
        let cancels = [
            (1, Event::Activate(draw::CLOCK_BUTTON)),
            (1, Event::Close),
            (1, Event::Character(b'x'.into())),
            (1, Event::Focus(draw::CLOCK_BUTTON)),
            PILL,
        ];
        for event in cancels {
            let mut h = closing(&mut act);
            let front = &h
                .activities
                .ordered(&Default::default(), &Data::default(), 20_000)[0];
            assert_eq!(front.kind, Kind::Closing);
            send(&ui, &mut h, event, 30_000)?;
            assert_eq!(h.activities.closing(), None, "{event:?}");
            assert!(!(h.activities).when_tick(80_000, Default::default(), &mut act));
        }
        // The pointer passing, or a click beside the button, stops nothing; the click gives the
        // card the keyboard, a click elsewhere takes it back and the countdown stays.
        let mut h = closing(&mut act);
        send(&ui, &mut h, (1, Event::Hover(Some(CARD))), 30_000)?;
        assert!(!h.closing_keys);
        send(&ui, &mut h, (1, Event::Activate(CARD)), 30_000)?;
        assert!(h.closing_keys && focused(Panel::Closing(true)));
        assert!(pins(Panel::Closing(false), Panel::Closing(true)));
        dismissed(&mut h);
        assert!(!h.closing_keys && !focused(Panel::Closing(false)));
        assert_eq!(h.activities.closing(), Some(Ok(80_000)));
        assert_eq!(act.0, 0);
        assert!(h.activities.when_tick(80_000, Default::default(), &mut act) && act.0 == 1);
        Ok(())
    }
    #[test]
    fn the_countdown_wakes_a_dark_bar_and_a_failure_is_said() -> Result<()> {
        let mut act = Count::default();
        let mut h = Interaction::default();
        loading(&mut h.activities, false, 0);
        assert_eq!(h.activities.when_next(0), None, "nothing to wake for");
        h.activities.when_toggle(0);
        h.activities.live(Default::default(), 1000);
        assert_eq!(h.activities.when_next(1000), Some(21_000));
        assert!(h.activities.when_tick(21_000, Default::default(), &mut act));
        let item = &h
            .activities
            .ordered(&Default::default(), &Data::default(), 21_000)[0];
        assert_eq!(item.label, "Not finished: nothing was shut down");
        assert_eq!((h.activities.when_next(21_000), act.0), (None, 0));
        let h = closing(&mut act);
        assert_eq!(h.activities.when_next(20_000), Some(80_000));
        assert_eq!(h.activities.next(20_300), Some(21_000), "and once a second");
        Ok(())
    }
    #[test]
    fn the_song_card_remembers_the_button_under_the_pointer() -> Result<()> {
        let ui = Ui::new_proof()?;
        let s = Settings::default();
        let mut h = Interaction {
            pinned: true,
            ..Default::default()
        };
        let d = Data::fixture(true);
        assert!(h.song_card(5));
        let (p, node) = render(&ui, 1440, &s, &d, Time::SAMPLE, &h, 5)?;
        let w = Window::new(&ui, SCREEN, 38, p, node, true)?;
        w.event((1, Event::Hover(Some(862))), &s, &mut h, 10);
        assert_eq!(h.player.hovered, Some(862));
        w.event((1, Event::Hover(None)), &s, &mut h, 20);
        assert_eq!(h.player.hovered, None);
        // Buttons tint; the seek slider's clear strip does not.
        let card = panel(&ui, Panel::Song, &s, &d, &h.player)?;
        let p = Popup::new(&ui, Panel::Song, card, [0, 0], 0.5, 0)?;
        for id in [861, 862, 863] {
            assert!(
                matches!(p.host.feedback(id), glass_ui::Feedback::Engine(_)),
                "{id}"
            );
        }
        assert!(!matches!(
            p.host.feedback(866),
            glass_ui::Feedback::Engine(_)
        ));
        // Line 19: every button of the Spotify card, and every tools tile, takes the tint.
        let mut d = d;
        d.media_id = "Spotify.exe".into();
        let motion = resolve(&s, &d, Preset::Snappy, "press");
        for (page, ids) in [
            (
                crate::listening::Page::Player,
                &[860, 861, 862, 863, 864, 880, 881, 882, 883][..],
            ),
            (
                crate::listening::Page::Tools,
                &[884, 1880, 1881, 1882, 1885, 1867, 1887][..],
            ),
        ] {
            let mut player = draw::Player::default();
            player.listening.page = page;
            let card = panel(&ui, Panel::Player, &s, &d, &player)?;
            let p = Popup::new(&ui, Panel::Player, card, [0, 0], 0.5, 0)?;
            for &id in ids {
                assert!(
                    matches!(p.host.feedback(id), glass_ui::Feedback::Engine(_))
                        && p.host.hover(id, true, motion)?,
                    "{id}"
                );
            }
        }
        Ok(())
    }
    #[test]
    fn island_pills_open_what_they_say() -> Result<()> {
        assert_eq!(PILL.1, Event::Activate(Route::Song.key()));
        let ui = Ui::new_proof()?;
        let s = Settings::default();
        for (deck, route) in [
            ("charging", Route::Battery),
            ("battery", Route::Battery),
            ("bluetooth", Route::Sound),
            ("earbuds", Route::Sound),
            ("vpn", Route::Wifi),
            ("hotspot", Route::Wifi),
            ("calendar", Route::Clock),
        ] {
            let mut h = with(deck);
            send(&ui, &mut h, PILL, 10)?;
            assert_eq!(h.card, Some(route), "{deck}");
            assert!(panels::page(route).is_some(), "{deck} has a page");
        }
        let mut h = with("rain");
        send(&ui, &mut h, PILL, 10)?;
        assert_eq!(h.open_out, Some(Outside::Weather));
        // A meeting with a call link opens the call, not the calendar.
        let link = "https://teams.live.com/meet/1";
        let mut h = Interaction::default();
        h.activities
            .meetings(vec![(480_000, "Design".into(), Some(link.into()))]);
        send(&ui, &mut h, PILL, 10)?;
        assert_eq!(h.open_out, Some(Outside::Join(link.into())));
        assert_eq!(h.card, None);
        // A card whose bar icon has no room hangs under the island.
        let (p, _) = render(
            &ui,
            1440,
            &s,
            &Data::fixture(false),
            Time::SAMPLE,
            &with("vpn"),
            0,
        )?;
        let mut bare = p;
        bare.hit.retain(|r| !r.0.status());
        assert_eq!(crate::anchor(&bare, Route::Wifi), Some(bare.music));
        assert_eq!(crate::anchor(&bare, Route::Sound), Some(bare.music));
        bare.hit.clear();
        assert_eq!(crate::anchor(&bare, Route::Clock), Some(bare.music));
        Ok(())
    }
    #[test]
    fn a_finished_download_is_dragged_out_once_per_press() -> Result<()> {
        let ui = Ui::new_proof()?;
        let song = Route::Song.key();
        let mut h = Interaction::default();
        h.activities.live(
            glass_sys::live::Snapshot {
                downloads: vec![glass_sys::live::Download {
                    key: r"C:\x\essay.pdf".into(),
                    name: "essay.pdf".into(),
                    source: "Browser",
                    done: 1,
                    total: 1,
                    speed: 0.,
                    finished: true,
                }],
                ..Default::default()
            },
            0,
        );
        send(&ui, &mut h, (0, Event::Drag(song, 9, 0)), 10)?;
        assert_eq!(h.pill_drag, None, "no press");
        send(&ui, &mut h, (0, Event::Press(song)), 20)?;
        send(&ui, &mut h, (0, Event::Drag(song, 4, 0)), 30)?;
        assert_eq!(h.pill_drag, None, "too short");
        send(&ui, &mut h, (0, Event::Drag(song, 6, 0)), 40)?;
        assert_eq!(h.pill_drag.take(), Some(r"C:\x\essay.pdf".into()));
        send(&ui, &mut h, (0, Event::Drag(song, 9, 0)), 50)?;
        assert_eq!(h.pill_drag, None, "a late move starts no second drag");
        Ok(())
    }
    #[test]
    fn the_mic_card_toggles_mutes_and_never_comes_back_by_itself() -> Result<()> {
        let ui = Ui::new_proof()?;
        let mut h = Interaction::default();
        let dots = (0, Event::Activate(Route::Privacy.key()));
        send(&ui, &mut h, dots, 10)?;
        let d = Data::default();
        assert!(matches!(
            current(&h, &d, 10),
            Some(Panel::Menu(Route::Privacy))
        ));
        for (id, set) in [
            (draw::MIC_BUTTON, Some(true)),
            (draw::MIC_BUTTON + 1, Some(false)),
            (CARD, None),
        ] {
            send(&ui, &mut h, (1, Event::Activate(id)), 20)?;
            assert_eq!(h.mic_set.take(), set, "{id}");
            assert_eq!(h.card, Some(Route::Privacy), "the card stays");
        }
        send(&ui, &mut h, dots, 30)?;
        assert_eq!(h.card, None);
        assert!(current(&h, &d, 30).is_none(), "no tooltip in its place");
        send(&ui, &mut h, dots, 40)?;
        send(&ui, &mut h, (1, Event::Close), 50)?;
        assert_eq!(h.card, None);
        // The app let go of the mic: closed, also for the next call.
        let s = Settings::default();
        let place = |d: &Data| {
            let none = Interaction::default();
            render(&ui, 1440, &s, d, Time::SAMPLE, &none, 0).map(|p| p.0)
        };
        h.card = Some(Route::Privacy);
        let on = Data {
            mic: true,
            ..Data::default()
        };
        drop_ended(&mut h, &place(&on)?, 60);
        assert_eq!(h.card, Some(Route::Privacy));
        drop_ended(&mut h, &place(&d)?, 70);
        assert_eq!(h.card, None);
        // A timer that rang closes its card the same way.
        h.activities.start_timer(1, 0);
        h.clock_card = Some(Kind::Timer);
        drop_ended(&mut h, &place(&d)?, 900);
        assert_eq!(h.clock_card, Some(Kind::Timer));
        drop_ended(&mut h, &place(&d)?, 1000);
        assert_eq!(h.clock_card, None);
        Ok(())
    }
    #[test]
    fn a_download_click_shows_the_file_or_the_folder() {
        use glass_sys::live::{Download, Snapshot};
        let part = |key: &str, finished| Download {
            key: key.into(),
            name: "a".into(),
            source: "Firefox",
            done: 1,
            total: 2,
            speed: 0.,
            finished,
        };
        let deck = |list: Vec<Download>| {
            let mut d = activities::Deck::default();
            d.live(
                Snapshot {
                    downloads: list,
                    ..Default::default()
                },
                0,
            );
            d
        };
        let file = r"C:\x\a.part";
        assert_eq!(
            deck(vec![part(file, false)]).download_target(""),
            Some(Outside::Reveal(file.into()))
        );
        assert_eq!(
            deck(vec![part(file, false), part(r"C:\x\b.part", false)]).download_target(""),
            Some(Outside::Downloads)
        );
        // Steam has no file and no folder to show.
        assert_eq!(
            deck(vec![part("steam:7", false)]).download_target(""),
            Some(Outside::Steam)
        );
        assert_eq!(
            deck(vec![part("epic:Seven", false)]).download_target(""),
            Some(Outside::Epic)
        );
        assert_eq!(deck(vec![]).download_target(""), None);
    }
    #[test]
    fn one_swipe_flips_one_activity() {
        let mut w = Swipe::default();
        let turns = |w: &mut Swipe, steps: &[(i16, u64)]| {
            steps.iter().filter_map(|&(d, t)| w.step(d, t)).count()
        };
        let swipe: Vec<(i16, u64)> = (0..30).map(|i| (-15, 1000 + i * 16)).collect();
        assert_eq!(turns(&mut w, &swipe), 1);
        assert_eq!(turns(&mut w, &[(-15, 3000), (-15, 3016)]), 0, "under 40");
        assert_eq!(turns(&mut w, &[(-15, 3032)]), 1);
        assert_eq!(turns(&mut w, &[(-120, 3040), (-120, 3050)]), 2, "notches");
        assert_eq!(turns(&mut w, &[(-60, 3060)]), 0, "locked after a notch");
    }
    #[test]
    fn timer_and_stopwatch_pills_open_a_card_with_buttons() -> Result<()> {
        let ui = Ui::new_proof()?;
        let mut h = with("timer");
        send(&ui, &mut h, PILL, 10)?;
        assert_eq!(h.clock_card, Some(Kind::Timer));
        assert!(
            !h.activities
                .ordered(&Default::default(), &Data::default(), 10)[0]
                .paused
        );
        send(&ui, &mut h, PILL, 20)?;
        assert_eq!(h.clock_card, None, "a second click closes it");
        let first = |deck: &activities::Deck, now| {
            deck.ordered(&Default::default(), &Data::default(), now)
                .into_iter()
                .next()
        };
        let mut deck = activities::Deck::default();
        deck.start_timer(60, 0);
        assert!(deck.clock_press(Kind::Timer, 0, 1000));
        assert!(first(&deck, 1000).is_some_and(|i| i.paused));
        assert!(deck.clock_press(Kind::Timer, 1, 1000));
        assert_eq!(
            first(&deck, 1000).map(|i| i.label),
            Some("1:59 · Paused".into())
        );
        assert!(deck.clock_press(Kind::Timer, 2, 1000));
        assert_eq!(
            first(&deck, 1000).map(|i| i.label),
            Some("6:59 · Paused".into())
        );
        assert!(!deck.clock_press(Kind::Timer, 3, 1000), "Stop closes");
        assert!(first(&deck, 1000).is_none());
        deck.start_stopwatch(0);
        let mut h = Interaction {
            activities: deck,
            ..Default::default()
        };
        send(&ui, &mut h, PILL, 1000)?;
        assert_eq!(h.clock_card, Some(Kind::Stopwatch));
        assert!(h.activities.clock_press(Kind::Stopwatch, 1, 3000));
        assert!(h.activities.clock_press(Kind::Stopwatch, 1, 8000));
        assert_eq!(h.activities.laps(), [3000, 5000]);
        assert!(!h.activities.clock_press(Kind::Stopwatch, 2, 9000), "Reset");
        assert!(first(&h.activities, 9000).is_none());
        Ok(())
    }
    #[test]
    fn the_clock_cards_buttons_hold_their_words() -> Result<()> {
        let ui = Ui::new_proof()?;
        let s = Settings::default();
        let mut deck = activities::Deck::default();
        deck.request(glass_sys::live::Request::Focus(86_400), 0);
        deck.start_stopwatch(0);
        // Paused: "Resume" is the longest word.
        deck.clock_press(Kind::Timer, 0, 10);
        deck.clock_press(Kind::Stopwatch, 0, 10);
        for (kind, words) in [
            (Kind::Timer, &["Resume", "+1 min", "+5 min", "Stop"][..]),
            (Kind::Stopwatch, &["Resume", "Lap", "Reset"]),
        ] {
            let (node, hits) = draw::clock_card(&ui, &s, &deck, kind, 20)?;
            let (w, h) = node.size();
            assert_eq!(hits.len(), words.len());
            let mut free = 30;
            for ((_, [x, y, bw, bh]), word) in hits.into_iter().zip(words) {
                assert!(x >= free && x + bw + 30 <= w && y + bh + 20 <= h, "{word}");
                free = x + bw + 8;
                let text = ui.label(word, 12., 500, 8192, false, 0xffffffff)?;
                assert!(text.size().0 + 8 <= bw, "{word}");
            }
        }
        Ok(())
    }
    #[test]
    fn a_timer_card_over_a_pinned_call_has_working_buttons() -> Result<()> {
        let ui = Ui::new_proof()?;
        let mut h = with("timer");
        h.call_peek = CallPeek::Pinned;
        send(&ui, &mut h, PILL, 10)?;
        assert_eq!(h.clock_card, Some(Kind::Timer));
        send(&ui, &mut h, (1, Event::Activate(draw::CLOCK_BUTTON)), 20)?;
        assert!(
            h.activities
                .ordered(&Default::default(), &Data::default(), 20)[0]
                .paused
        );
        Ok(())
    }
    #[test]
    fn open_cards_stay_when_another_activity_comes_forward() -> Result<()> {
        let ui = Ui::new_proof()?;
        let s = Settings::default();
        let d = Data::fixture(false);
        let mut h = with("shelf.call");
        h.activities.pick(Kind::Call);
        h.shelf = true;
        h.call_peek = CallPeek::Pinned;
        let (p, _) = render(&ui, 1440, &s, &d, Time::SAMPLE, &h, 0)?;
        assert!(draw::shelf_panel(&p, true).is_some());
        h.activities.pick(Kind::Shelf);
        let (p, _) = render(&ui, 1440, &s, &d, Time::SAMPLE, &h, 0)?;
        assert!(matches!(
            call_card(&mut h, &p, 10),
            Some((Panel::Call(true), _))
        ));
        Ok(())
    }
    #[test]
    fn grab_has_a_tooltip_and_its_click_opens_no_card() -> Result<()> {
        let ui = Ui::new_proof()?;
        let (s, d) = (
            Settings::default(),
            Data {
                grab: true,
                ..Data::fixture(false)
            },
        );
        let mut h = with("vpn");
        h.enter(Some(Route::Grab), 0);
        assert!(!h.over_right() && current(&h, &d, 419).is_none());
        assert!(current(&h, &d, 420) == Some(Panel::Tip(Route::Grab)));
        assert_eq!(d.tooltip(Route::Grab), "Grab");
        for event in [
            Event::Activate(Route::Grab.key()),
            Event::Context(Route::Grab.key()),
        ] {
            (h.card, h.shelf) = (Some(Route::Center), true);
            let (p, node) = render(&ui, 1440, &s, &d, Time::SAMPLE, &h, 500)?;
            Window::new(&ui, SCREEN, 38, p, node, true)?.event((0, event), &s, &mut h, 500);
            assert!(h.card.is_none() && !h.shelf && current(&h, &d, 1000).is_none());
        }
        Ok(())
    }
    /// Grab photographs the screen: the bar's tip and the icon's hover plate are gone first.
    #[test]
    fn grab_opens_after_the_tip_and_the_hover_are_off_the_screen() -> Result<()> {
        let ui = Ui::new_proof()?;
        let (s, d) = (
            Settings::default(),
            Data {
                grab: true,
                ..Data::fixture(false)
            },
        );
        let key = Route::Grab.key();
        let mut h = Interaction::default();
        h.enter(Some(Route::Grab), 0);
        let (p, node) = render(&ui, 1440, &s, &d, Time::SAMPLE, &h, 500)?;
        let mut w = Window::new(&ui, SCREEN, 38, p, node, true)?;
        w.host
            .press(key, true, 0.94, resolve(&s, &d, Preset::Press, "press"))?;
        let tip = panel(&ui, Panel::Tip(Route::Grab), &s, &d, &h.player)?;
        let mut tip = Some(Popup::new(
            &ui,
            Panel::Tip(Route::Grab),
            tip,
            [0, 0],
            0.5,
            200,
        )?);
        // What `Event::Activate` leaves, then the redraw.
        h.enter(None, 500);
        let still = glass_ui::Motion {
            instant: true,
            ..resolve(&s, &d, Preset::Default, "layout")
        };
        let (_, node) = render(&ui, 1440, &s, &d, Time::SAMPLE, &h, 500)?;
        w.host.animate_tree(node, still)?;
        drop_tip(&mut tip);
        let start = Instant::now();
        let done = w.bare(key)?;
        assert!(tip.is_none() && !done.finished(), "not in the same turn");
        while !done.finished() {
            Input::pump(&mut [])?;
            Input::wait(&w.host, done.left().min(Duration::from_millis(20)))?;
        }
        assert!(
            start.elapsed() < Duration::from_millis(500),
            "{:?}",
            start.elapsed()
        );
        assert_eq!(w.host.layer(key)?.Scale()?.X, 1.);
        // Only the loop starts it: at once when no bar is on screen, else once that report is in.
        let source = include_str!("preview.rs").replace("\r\n", "\n");
        let start = concat!("companion::", "start()");
        assert_eq!(source.matches(start).count(), 2);
        let waited = concat!(
            "flush_frame();\n            glass_sys::companion::",
            "start()"
        );
        assert!(source.contains(waited));
        Ok(())
    }
    #[test]
    fn using_another_menu_puts_the_shelf_card_away() -> Result<()> {
        let ui = Ui::new_proof()?;
        for id in [Route::Battery.key(), Route::Notifications.key()] {
            let mut h = with("vpn");
            h.shelf = true;
            h.clock_card = Some(Kind::Timer);
            send(&ui, &mut h, (0, Event::Activate(id)), 10)?;
            assert!(!h.shelf && h.clock_card.is_none(), "{id}");
        }
        Ok(())
    }
    #[test]
    fn a_file_jobs_pill_opens_its_card_and_clear_leaves_it_there() -> Result<()> {
        let ui = Ui::new_proof()?;
        let mut h = Interaction::default();
        let working = draw::job(1, None);
        h.activities
            .job(Some(working), &Settings::default().live, 0);
        h.activities.shelve(vec![r"C:\x\a.txt".into()], 0);
        send(&ui, &mut h, PILL, 10)?;
        assert!(h.shelf && !h.tools.on, "a preview reads no settings");
        send(&ui, &mut h, (1, Event::Activate(draw::SHELF_CLEAR)), 20)?;
        assert!(h.shelf && h.activities.shelf(20).is_empty());
        // What it made is shown, a file by its row only when the press was no drag.
        let mut done = draw::job(1, Some(Ok(())));
        done.made = vec![r"C:\x\b.txt".into()];
        h.activities.job(Some(done), &Settings::default().live, 30);
        let made = Some(Outside::Reveal(r"C:\x\b.txt".into()));
        send(&ui, &mut h, (1, Event::Activate(draw::JOB_BUTTON)), 40)?;
        assert_eq!(h.open_out.take(), made);
        let row = draw::SHELF_ROW + draw::SHELF_STEP;
        send(&ui, &mut h, (1, Event::Activate(row)), 50)?;
        assert_eq!(h.open_out, None);
        send(&ui, &mut h, (1, Event::Press(row)), 60)?;
        send(&ui, &mut h, (1, Event::Activate(row)), 70)?;
        assert_eq!(h.open_out, made);
        Ok(())
    }
    #[test]
    fn right_click_on_a_shelf_row_shows_the_file() -> Result<()> {
        let ui = Ui::new_proof()?;
        let mut h = Interaction {
            shelf: true,
            ..Default::default()
        };
        h.activities.shelve(vec![r"C:\x\a.txt".into()], 0);
        send(&ui, &mut h, (1, Event::Context(draw::SHELF_ROW)), 10)?;
        assert_eq!(h.open_out, Some(Outside::Reveal(r"C:\x\a.txt".into())));
        Ok(())
    }
    #[test]
    fn a_click_inside_the_call_card_keeps_it() -> Result<()> {
        let ui = Ui::new_proof()?;
        for was in [CallPeek::Open, CallPeek::Pinned] {
            let mut h = with("call");
            h.call_peek = was;
            send(&ui, &mut h, (1, Event::Activate(CARD)), 10)?;
            assert!(h.call_peek == CallPeek::Pinned, "kept");
            send(&ui, &mut h, (1, Event::Close), 20)?;
            assert!(h.call_peek == CallPeek::Closed, "closed");
        }
        Ok(())
    }
    #[test]
    fn island_card_and_ask_buttons_press() -> Result<()> {
        assert!(card_press(Panel::Shelf, false));
        assert!(card_press(Panel::Friday(Route::Song, true), false));
        assert!(card_press(Panel::Menu(Route::Privacy), false));
        assert!(!card_press(Panel::Menu(Route::Battery), false), "its own");
        assert!(!card_press(Panel::Song, false));
        let ui = Ui::new_proof()?;
        let s = Settings::default();
        let motion = resolve(&s, &Data::default(), Preset::Press, "press");
        // Every shelf button has a layer and a press depth.
        let file = [(std::path::Path::new(r"C:\a"), false, 0)];
        let tools = draw::ShelfTools {
            on: true,
            page: None,
            phone: true,
        };
        let (node, hits) = draw::shelf_card(&ui, &s, &file, None, &tools)?;
        let mut p = Popup::new(&ui, Panel::Shelf, node, [0, 0], 0.5, 100)?;
        for (id, _) in hits {
            p.press(Event::Press(id), false, motion)?;
            assert!(p.held.is_some_and(|h| h.0 == id), "{id}");
            p.press(Event::Release(id), false, motion)?;
            assert!(p.held.is_none());
        }
        let h = with("friday_ask");
        let (layout, node) = render(&ui, 1440, &s, &Data::default(), Time::SAMPLE, &h, 0)?;
        let mut w = Window::new(&ui, SCREEN, 38, layout, node, true)?;
        let base = draw::friday_at(&w.layout).map_or(0, |f| f.0);
        for id in [base + 15, base + 18] {
            w.press_ask(Event::Press(id), motion)?;
            assert_eq!(w.held, Some(id));
            w.press_ask(Event::Activate(id), motion)?;
            assert_eq!(w.held, None);
        }
        Ok(())
    }
    #[test]
    fn island_ticks_rest_while_the_screen_is_off() {
        let mut deck = activities::Deck::default();
        deck.start_stopwatch(0);
        assert_eq!(island_wake(&deck, 10, true), None);
        deck.start_timer(60, 0);
        assert_eq!(island_wake(&deck, 10, true), Some(60_000));
        assert_eq!(island_wake(&deck, 10, false), Some(1000));
    }
}
#[cfg(test)]
mod menu_tests {
    use super::*;
    use control_center::fixtures::sample;
    use control_center::ui::Level;
    const SCREEN: Display = Display {
        width: 1440,
        percent: 100,
        pixels: 1440,
        maximized: false,
    };
    fn bar<'a>(ui: &'a Ui, s: &Settings, d: &Data, h: &Interaction) -> Result<Window<'a>> {
        let (p, node) = render(ui, 1440, s, d, Time::SAMPLE, h, 1)?;
        Window::new(ui, SCREEN, 38, p, node, true)
    }
    fn icon(tip: &str) -> glass_sys::controls::tray::Icon {
        glass_sys::controls::tray::Icon {
            key: tip.into(),
            tip: tip.into(),
            exe: format!("{tip}.exe"),
            image: None,
            inverted: None,
        }
    }
    #[test]
    fn an_empty_bar_click_dismisses_even_while_the_tray_is_held() {
        assert!(dismisses(true, true, false, false), "empty click");
        assert!(dismisses(false, false, true, false), "focus lost");
        assert!(
            !dismisses(false, true, true, false),
            "a tray icon's own menu"
        );
        assert!(!dismisses(false, false, false, false));
        assert!(
            !dismisses(false, false, true, true),
            "its own click decides"
        );
    }
    #[test]
    fn edit_scrolled_in_a_low_panel_presses_what_is_under_the_pointer() -> Result<()> {
        use glass_ui::diagnostics::{Gesture, post_fixture};
        let ui = Ui::new_proof()?;
        let s = Settings::default();
        let mut cc = control_center::fixtures::sample();
        cc.editing = true;
        let kind = Panel::Menu(Route::Center);
        let theme = panels::panel_theme(&s, Route::Center, glass_ui::Tone::Light);
        let f = control_center::render::render(&ui, &cc, theme, 560)?;
        assert!(f.max_scroll > 0 && f.top > control_center::render::TOP);
        let mut p = Popup::new(&ui, kind, room(f.tree.clone(), 640)?, [0, 0], 0.5, 100)?;
        p.room = 640;
        p.install(&f)?;
        let scale = p.host.scale();
        let end = f.max_scroll as f32 * scale;
        p.input.scroller().ok_or("scrolls")?.drag_to(end)?;
        // The compositor moves the rows: wait until the tracker reads there.
        let start = Instant::now();
        while p.input.scroller().ok_or("scrolls")?.position()? < end - 1. {
            assert!(start.elapsed() < Duration::from_secs(3), "never scrolled");
            Input::pump(&mut [])?;
            Input::wait(&p.host, Duration::from_millis(5))?;
        }
        let reset = f.find(1100).ok_or("reset")?;
        let lowest = f.hits.iter().max_by_key(|h| h.r.y).ok_or("tile")?;
        for (hit, moved) in [(reset, 0), (*lowest, f.max_scroll)] {
            let px = |v: u32| (v as f32 * scale).round() as u32;
            let (x, y) = (hit.r.x + hit.r.w / 2, hit.r.y + hit.r.h / 2 - moved);
            post_fixture(&p.host, Gesture::Press, px(x), px(y))?;
            post_fixture(&p.host, Gesture::Release, px(x), px(y))?;
            let mut pressed = None;
            for _ in 0..50 {
                if let Some((_, Event::Press(id))) =
                    Input::pump(&mut [(&mut p.input, &mut p.host, &p.keys)])?
                {
                    pressed = Some(id);
                    break;
                }
            }
            assert_eq!(pressed, Some(hit.id), "at {x},{y}");
            // Its release is taken before the next press.
            for _ in 0..5 {
                Input::pump(&mut [(&mut p.input, &mut p.host, &p.keys)])?;
            }
        }
        Ok(())
    }
    #[test]
    fn right_click_on_a_status_icon_opens_its_own_menu() -> Result<()> {
        let ui = Ui::new()?;
        let s = Settings::default();
        let d = Data::fixture(false);
        let mut h = Interaction::default();
        let w = bar(&ui, &s, &d, &h)?;
        for r in [Route::Wifi, Route::Sound, Route::Battery] {
            h.pinned = true;
            w.event((0, Event::Context(r.key())), &s, &mut h, 1);
            assert_eq!(h.card.map(Route::key), Some(r.key()));
            assert!(!h.pinned);
        }
        w.event((0, Event::Context(Route::Battery.key())), &s, &mut h, 1);
        assert!(h.card.is_none(), "a second right click closes it");
        w.event((0, Event::Activate(Route::Wifi.key())), &s, &mut h, 1);
        assert_eq!(h.card.map(Route::key), Some(Route::Center.key()));
        Ok(())
    }
    #[test]
    fn closing_a_menu_with_its_icon_shows_no_tooltip() {
        let s = Settings {
            separate: true,
            ..Default::default()
        };
        let d = Data::fixture(false);
        let mut h = Interaction::default();
        h.enter(Some(Route::Wifi), 0);
        h.click(&s, Route::Wifi);
        h.click(&s, Route::Wifi);
        assert!(current(&h, &d, 5_000).is_none());
        h.enter(None, 6_000);
        h.enter(Some(Route::Wifi), 6_000);
        assert!(matches!(
            current(&h, &d, 7_000),
            Some(Panel::Tip(Route::Wifi))
        ));
    }
    #[test]
    fn a_tray_icon_click_closes_control_center() {
        let mut h = Interaction {
            card: Some(Route::Center),
            pinned: true,
            ..Default::default()
        };
        h.tray_clicked("app".into(), false, 5);
        assert!(h.card.is_none() && !h.pinned && h.no_tip);
        assert!(h.tray_menu.is_some());
    }
    #[test]
    fn a_hovered_tray_icon_shows_its_name() {
        let mut d = Data::fixture(false);
        d.tray = vec![icon("Discord")];
        let mut h = Interaction {
            tray_hover: Some(0),
            ..Default::default()
        };
        assert!(current(&h, &d, 100).is_none());
        assert_eq!(h.next(0), Some(420));
        assert!(matches!(
            current(&h, &d, 500),
            Some(Panel::Tip(Route::Tray))
        ));
        h.no_tip = true;
        assert!(current(&h, &d, 500).is_none());
    }
    #[test]
    fn an_app_that_draws_its_own_tip_gets_no_second_one() {
        let mut d = Data::fixture(false);
        d.tray = vec![glass_sys::controls::tray::Icon {
            key: "app".into(),
            tip: "App".into(),
            exe: String::new(),
            image: None,
            inverted: None,
        }];
        let mut h = Interaction {
            tray_hover: Some(0),
            ..Default::default()
        };
        assert!(current(&h, &d, 500).is_some());
        h.tray_own = true;
        assert!(current(&h, &d, 500).is_none());
    }
    #[test]
    fn a_peeked_bar_keeps_search_and_the_island_quiet() -> Result<()> {
        let ui = Ui::new()?;
        let s = Settings {
            search: true,
            ..Default::default()
        };
        let d = Data::fixture(false);
        let mut h = Interaction {
            peek: true,
            ..Default::default()
        };
        // A file on the shelf gives the island something a click would open.
        let file = std::env::temp_dir().join(format!("glass-peek-{}.txt", std::process::id()));
        std::fs::write(&file, "x")?;
        h.activities.shelve(vec![file.clone()], 0);
        let w = bar(&ui, &s, &d, &h)?;
        std::fs::remove_file(file)?;
        for r in [Route::Search, Route::Song, Route::Privacy] {
            w.event((0, Event::Activate(r.key())), &s, &mut h, 0);
            assert!(
                h.card.is_none() && !h.shelf && h.open_out.is_none(),
                "{r:?}"
            );
        }
        // Resting on the island opens no song card either.
        w.event((0, Event::Hover(Some(Route::Song.key()))), &s, &mut h, 0);
        assert!(!h.song_card(1000));
        // A tray click is refused over a game, so no tray menu is waited for.
        h.tray_clicked("app".into(), false, 0);
        assert!(h.tray_menu.is_none());
        h.peek = false;
        w.event((0, Event::Activate(Route::Search.key())), &s, &mut h, 0);
        assert!(h.card.is_some());
        Ok(())
    }
    #[test]
    fn each_app_menu_hangs_under_its_own_title() -> Result<()> {
        let ui = Ui::new()?;
        let s = Settings::default();
        let d = Data::fixture(false);
        let w = bar(&ui, &s, &d, &Interaction::default())?;
        let titles = &w.layout.menu_bounds;
        assert!(titles.len() > 1);
        for (i, b) in titles.iter().enumerate() {
            assert!(menu_anchor(&w.layout, Route::App, Some(i)) == Some(*b));
        }
        let name = menu_anchor(&w.layout, Route::App, None).ok_or("app name")?;
        assert!(name.end() <= titles[0].x, "the name alone");
        Ok(())
    }
    #[test]
    fn a_tray_icon_moves_only_when_dropped_on_the_other_side() {
        assert!(inline_unpin(60., 34) && !inline_unpin(20., 34));
        assert!(panel_pin(-10.) && !panel_pin(40.));
        let r = control_center::ui::Rect {
            x: 10,
            y: 70,
            w: 40,
            h: 40,
        };
        assert!(released_on(r, [30., 90.], 0));
        assert!(!released_on(r, [60., 90.], 0));
        assert!(released_on(r, [30., 60.], 30), "scrolled");
    }
    #[test]
    fn a_dragged_tray_icon_is_faint() {
        assert_eq!(crate::draw::dimmed(&[250, 100, 0, 255]), [100, 40, 0, 102]);
    }
    #[test]
    fn a_wheel_over_a_slider_steps_it() -> Result<()> {
        let ui = Ui::new_proof()?;
        let mut cc = sample();
        cc.open(Page::Center);
        let s = Settings::default();
        let frame =
            control_center::render::render(&ui, &cc, panels::theme(&s, Route::Center), 756)?;
        let hit = *frame
            .hits
            .iter()
            .find(|h| matches!(h.action, Action::Level(Level::Sound)))
            .ok_or("volume slider")?;
        let now = cc.data.volume.ok_or("volume")?;
        let mut wheel = LevelWheel::default();
        let up = slider_wheel(&mut wheel, &cc, hit, 120)
            .flatten()
            .ok_or("step")?;
        assert_eq!(hit.level(up), (now + 5).min(100));
        let down = slider_wheel(&mut wheel, &cc, hit, -120)
            .flatten()
            .ok_or("step")?;
        assert_eq!(hit.level(down), now - 5);
        assert_eq!(slider_wheel(&mut wheel, &cc, hit, 10), Some(None));
        assert_eq!(slider_wheel(&mut wheel, &cc, hit, 10), Some(None));
        assert!(slider_wheel(&mut wheel, &cc, hit, 10).flatten().is_some());
        Ok(())
    }
    #[test]
    fn a_dragged_slider_redraws_on_each_new_percent() -> Result<()> {
        let ui = Ui::new_proof()?;
        let mut cc = sample();
        cc.open(Page::Center);
        let s = Settings::default();
        let frame =
            control_center::render::render(&ui, &cc, panels::theme(&s, Route::Center), 756)?;
        let hit = *frame
            .hits
            .iter()
            .find(|h| matches!(h.action, Action::Level(Level::Sound)))
            .ok_or("volume slider")?;
        let host = ui.host(Kind::Bar, &frame.tree, 100, false)?;
        let motion = resolve(&s, &Data::default(), Preset::Snappy, "menus");
        let mut moved = |event: Event, at: f32| -> Result<bool> {
            let x = hit.r.x as f32 + hit.r.w as f32 * at;
            Ok(matches!(
                panels::input(&frame, &host, x, &event, &mut cc, motion, |_| true)?,
                panels::Change::Drag(true)
            ))
        };
        moved(Event::Press(hit.id), 0.3)?;
        assert!(moved(Event::Drag(hit.id, 20, 0), 0.5)?);
        assert!(!moved(Event::Drag(hit.id, 20, 0), 0.5)?);
        Ok(())
    }
    #[test]
    fn escape_goes_back_a_page_but_closes_a_title_menu() {
        let mut cc = sample();
        cc.open(Page::Center);
        assert!(!panels::escape_backs(&cc, None));
        cc.dispatch(Action::Open(Page::Sound), 0, |_| false);
        assert!(panels::escape_backs(&cc, None));
        cc.open(Page::Apps);
        cc.path = vec![1];
        assert!(!panels::escape_backs(&cc, Some(1)), "opened from its title");
        assert!(panels::escape_backs(&cc, None), "opened from the name");
        cc.path = vec![1, 0];
        assert!(panels::escape_backs(&cc, Some(1)));
    }
    #[test]
    fn pages_with_focus_reread_it() {
        assert!(panels::reads_focus(true, Page::Center));
        assert!(panels::reads_focus(true, Page::Focus));
        assert!(!panels::reads_focus(false, Page::Center));
        assert!(!panels::reads_focus(true, Page::Wifi));
    }
    #[test]
    fn a_tray_list_waits_for_the_click_it_was_drawn_for() {
        assert!(takes_tray(true, false));
        assert!(!takes_tray(true, true));
        assert!(!takes_tray(false, false));
    }
    #[test]
    fn only_a_refused_tray_click_rereads_the_icons() {
        use glass_sys::controls::{Command, Failure};
        let tray = Command::Tray("7:3".into(), false);
        assert!(panels::tray_failed(&tray, &Err(Failure::Busy)));
        assert!(!panels::tray_failed(&tray, &Ok(())));
        assert!(!panels::tray_failed(
            &Command::Volume(3),
            &Err(Failure::Busy)
        ));
    }
    #[test]
    fn status_tooltips_name_the_network_output_and_devices() {
        use glass_sys::panel_data::{Item, Snapshot};
        let item = |name: &str, connected, level| Item {
            name: name.into(),
            connected,
            level,
            ..Default::default()
        };
        let data = Snapshot {
            networks: vec![item("Cafe", false, None), item("Home", true, None)],
            outputs: vec![item("Speakers", true, Some(40))],
            devices: vec![item("Mouse", true, Some(80)), item("Buds", true, None)],
            ..Default::default()
        };
        assert_eq!(panels::tip_detail(Route::Wifi, &data), "Home");
        assert_eq!(panels::tip_detail(Route::Sound, &data), "Speakers");
        assert_eq!(
            panels::tip_detail(Route::Bluetooth, &data),
            "Mouse · 80%, Buds"
        );
        let mut d = Data::fixture(false);
        d.detail = "Speakers".into();
        assert_eq!(d.tooltip(Route::Sound), "Speakers · Volume 72%");
        d.detail = "Home".into();
        assert_eq!(d.tooltip(Route::Wifi), "Home");
        // One on its way says so, over the name of the one still connected.
        assert_eq!(d.tooltip(Route::Bluetooth), "Home");
        d.linking = [true; 2];
        assert_eq!(d.tooltip(Route::Wifi), "Wi-Fi connecting…");
        assert_eq!(d.tooltip(Route::Bluetooth), "Bluetooth connecting…");
        d.wifi_enabled = Some(false);
        assert_eq!(d.tooltip(Route::Wifi), "Wi-Fi off");
    }
    #[test]
    fn bar_tray_icons_press_their_own_layer() -> Result<()> {
        let ui = Ui::new()?;
        let mut s = Settings::default();
        s.options.insert("bar_tray".into(), "always".into());
        let mut d = Data::fixture(false);
        d.tray = vec![icon("Steam")];
        let w = bar(&ui, &s, &d, &Interaction::default())?;
        assert_eq!(w.layout.tray.len(), 1);
        w.host.layer(crate::TRAY_ID)?;
        Ok(())
    }
}
#[test]
fn the_cover_shine_sweeps_once_per_song_and_leans_with_the_pointer() -> Result<()> {
    let ui = Ui::new_proof()?;
    let (s, player) = (Settings::default(), draw::Player::default());
    let d = Data::fixture(true);
    let motion = |game: bool, reduce: bool| {
        glass_ui::Motion::resolve(
            Preset::Default,
            "art_flip",
            |k| (reduce && k == "reduce_motion").then_some("1"),
            true,
            false,
            game,
        )
    };
    let mut cover = Cover::default();
    cover.track.1 = "one".into();
    let card = panel(&ui, Panel::Song, &s, &d, &player)?;
    let mut p = Popup::new(&ui, Panel::Song, card, [0, 0], 0.5, 100)?;
    // Opened: once, however often it is drawn.
    assert!(p.shine(&cover, false, motion(false, false))?);
    assert!(!p.shine(&cover, false, motion(false, false))?);
    // A new song: after its cover came and its words and colour have settled.
    cover.track.1 = "two".into();
    cover.until = Some(9);
    assert!(!p.shine(&cover, false, motion(false, false))?);
    cover.until = None;
    assert!(!p.shine(&cover, true, motion(false, false))?);
    assert!(p.shine(&cover, false, motion(false, false))?);
    // In a game or with Reduce motion it rests, and does not make up for it later.
    for still in [motion(true, false), motion(false, true)] {
        cover.track.1.push('x');
        assert!(!p.shine(&cover, false, still)?);
        assert!(!p.shine(&cover, false, motion(false, false))?);
    }
    p.lean(motion(false, false))?;
    // Measured on the cover, so the light answers there; its bright middle (0.37 of a half
    // cover from the top, glass-ui `face_pixels`) moves half a unit at most and stays on it.
    let at = |x, y| lean_at([x, y]);
    assert_eq!(at(62., 62.), [0., 0.]);
    assert_eq!(at(-50., 900.), [-1., 1.], "never past the edge");
    assert_ne!(at(40., 80.), at(80., 40.));
    for (x, y) in [(30., 30.), (94., 30.), (30., 94.), (94., 94.), (62., 31.)] {
        let [u, v] = at(x, y).map(|v| v * 0.5);
        assert!(
            (-0.31 + u).abs() < 0.9 && (-0.74 + v).abs() < 0.9,
            "{x} {y}"
        );
    }
    // A tooltip has no cover: nothing to move, no error.
    let tip = panel(&ui, Panel::Tip(Route::Sound), &s, &d, &player)?;
    let mut p = Popup::new(&ui, Panel::Tip(Route::Sound), tip, [0, 0], 0.5, 100)?;
    assert!(!p.shine(&cover, false, motion(false, false))?);
    p.lean(motion(false, false))
}
#[test]
fn review_fixes_are_wired_into_the_bar_loop() {
    let source = include_str!("preview.rs").replace("\r\n", "\n");
    let run = &source[source.find("\npub fn run(").expect("run")..];
    let run = &run[..run.find("\n}\n").expect("end")];
    for call in [
        // A press on the bar that takes a menu's focus is answered by its own click.
        "dismisses(empty, tray_held, lost, on_bar)",
        "hands_back(ours, idle, &mut handed)",
        // The tone of a card comes from what it opens over, the rim from the wallpaper.
        "card_tone(",
        "bar_tone(",
        // A late re-read or a loader keeps the last timing click; the Focus card stays put.
        "if now < lyric_fix_until {\n                new.lyrics.keep_offsets(&s.lyrics);",
        "d.lyrics.retime(d.duration.saturating_mul(1000), fix);",
        "card_spot(open.map(",
        // A click on a hover card pins that card, before anything asks if it is a new one.
        "= desired {\n                if let Some(p) = &mut popup {\n                    p.pin(kind, false)?;",
        "w.host.backing(rim.clear && !blocked)",
        // The song's words count as seen only after their real wait, and another player's
        // song waits for its cover.
        "words_start(words_since, fresh, now + wait)",
        "song_stays(&d, new)",
        // A window that moves elsewhere looks at the rim, it never redraws the bar.
        "if let Some(due) = rim.due.filter(|_| !blocked && window.is_some()) {\n                other = other",
        // Island moments stay off tooltips and the call card.
        ".filter(|p| matches!(p.kind, Panel::Song | Panel::Player) && !p.closing())\n                    .map(|p| &p.host)",
        // A card opened after a skip has no outgoing title.
        "h.player.slide = None;\n                            }",
        "Feedback::Engine(_)",
        "changed |= d.quiet != sound.quiet;",
        "greeted_day(",
        "wait = wait.min(1000);",
        "other_app_front(before)",
        "h.tray_out.take()\n            && !peek",
        "greets(&mut greet_until",
        // The cover's shine: a pointer move leans it and never redraws the bar.
        "p.lean(resolve(&s, &d, Preset::Press, \"art_flip\")),",
        "if matches!(event, Some((1, Event::Move(_)))) {\n            event = None;",
        // It sweeps when the card opens and when a new song has settled.
        "p.shine(\n                            &cover,\n                            h.player.moving(),",
    ] {
        assert!(run.contains(call), "{call}");
    }
}
/// Alive 12: whether an unlock still waiting to be greeted is greeted on this pass.
fn greets(until: &mut u64, now: u64, hidden: bool) -> bool {
    if hidden {
        return false;
    }
    now < std::mem::take(until)
}
/// The day last greeted, as saved (0: never).
fn greeted_day() -> u32 {
    preview::in_shell()
        .then(|| glass_core::shared().ok())
        .flatten()
        .and_then(|s| s.get("greeted_day")?.parse().ok())
        .unwrap_or(0)
}
#[test]
fn an_unlock_behind_full_screen_is_not_greeted_hours_later() {
    let mut until = 10_000;
    assert!(!greets(&mut until, 100, true), "hidden: it waits");
    assert!(greets(&mut until, 200, false));
    assert!(!greets(&mut until, 300, false), "once");
    let mut until = 10_000;
    assert!(!greets(&mut until, 3_600_000, false), "too late");
}
/// The engine matches layers by key, so on a page change an unkeyed node takes over whichever
/// sat at its place in the tree, and a key two pages share flies between their places.
#[test]
fn song_card_pages_hand_over_only_their_own_layers() -> Result<()> {
    use crate::listening::Page::*;
    fn walk(n: &Node, unkeyed: &mut usize, out: &mut std::collections::HashMap<usize, (u32, u32)>) {
        match n.key() {
            Some(key) => assert!(out.insert(key, n.size()).is_none(), "key {key} twice"),
            None => *unkeyed += 1,
        }
        for child in n.children() {
            walk(child, unkeyed, out);
        }
    }
    let ui = Ui::new_proof()?;
    let s = Settings::default();
    let mut d = Data::fixture(true);
    d.media_id = "Spotify.exe".into();
    let row = glass_sys::spotify::Track {
        name: "Song".into(),
        artist: "Artist".into(),
        uri: String::new(),
        played_ms: 0,
    };
    let mut pages = Vec::new();
    for page in [
        Player, Tools, Queue, History, Devices, Receiver, Snapshot, Account,
    ] {
        for lyric_menu in [false, true] {
            let mut player = draw::Player {
                lyric_menu,
                repeat: glass_sys::controls::RepeatMode::One,
                sleep_minutes: 15,
                ..Default::default()
            };
            player.listening.page = page;
            player.listening.queue = vec![row.clone(); 5];
            player.listening.history = vec![row.clone(); 5];
            let card = panel(&ui, Panel::Player, &s, &d, &player)?;
            let (mut unkeyed, mut keys) = (0, std::collections::HashMap::new());
            walk(&card, &mut unkeyed, &mut keys);
            assert_eq!(unkeyed, 0, "{page:?} menu {lyric_menu}");
            pages.push((page, keys));
        }
    }
    let player = &pages[0].1;
    for (page, keys) in &pages {
        for (key, size) in keys {
            // The plate, its shadows, the equaliser and the lyric boxes keep their size;
            // a button that is another button on the next page does not.
            if let Some(was) = player.get(key) {
                assert_eq!(was, size, "{page:?} reuses {key}");
            }
        }
    }
    Ok(())
}

#[test]
fn the_logo_menu_is_read_before_its_first_open_and_banners_hear_of_panels() {
    let source = include_str!("preview.rs").replace("\r\n", "\n");
    let loop_ = &source[..source
        .find("#[test]\nfn the_logo_menu_is_read")
        .unwrap_or(0)];
    let preload = loop_
        .split("preload_controls = false;")
        .nth(1)
        .unwrap_or_default();
    assert!(preload[..400].contains("worker.request_system(true)"));
    // Its meters are read there and then, the rest is asked for at the press; only a menu
    // never read before waits, and opening reads nothing a second time.
    let waits = loop_.split("logo_wait.step(").nth(1).unwrap_or_default();
    assert!(waits[..400].contains("cc.system.meters = glass_sys::controls::system::meters();"));
    assert!(waits[..400].contains("worker.request_system(true) && cc.system.device.is_empty()"));
    assert!(waits.contains("(logo_menu, logo_wait.until(false, now)),"));
    assert!(waits.contains("panels::reopen(&worker, &mut cc, &s)"));
    assert!(loop_.contains("crate::center::panel_at("));
    assert!(loop_.contains("crate::center::banner_in("));
    assert!(loop_.contains("crate::center::card_in("));
    // A new style: the old bar stays until the new one is on screen.
    assert!(loop_.contains("old_bar = Some((w, None));"));
    let picker = loop_.split("if capturing && !blocked {").nth(1);
    let picker = picker.and_then(|v| v.split("continue;").next());
    assert!(picker.is_some_and(|v| v.contains("old_bar = None;")));
    let mut shown = loop_.split("w.host.show_inactive()?;").skip(1);
    assert!(shown.any(|v| {
        v.trim_start()
            .starts_with("if let Some((old, gone @ None))")
    }));
}
/// Wiring the loop alone holds: the tile's pointer is already DIP, a key that is up keeps the
/// run as "thinking", and Esc ends it.
#[test]
fn the_loop_passes_dip_keeps_a_thinking_run_and_listens_to_esc() {
    let source = include_str!("preview.rs").replace("\r\n", "\n");
    assert!(source.contains(concat!("let [x, y] ", "= at;\n")));
    let thinking = &source[source
        .find(concat!("line.state == State::", "Thinking {"))
        .expect("arm")..];
    let arm = &thinking[..thinking.find("} else {").expect("its end")];
    assert!(arm.contains("Phase::Thinking") && !arm.contains("speak.run = None"));
    assert!(source.contains(concat!("speak.esc_", "pressed() && speak.run.is_some()")));
    assert!(source.contains(concat!("speak.esc.", "clear();")));
    assert!(source.contains(concat!("v.worded = words_", "seen(words_since, now);")));
}
/// A panel is warned of at the press and first guesses the tone the last one had.
#[test]
fn a_pressed_opener_wakes_the_privacy_check_and_a_new_card_guesses_the_last_tone() {
    let source = include_str!("preview.rs").replace("\r\n", "\n");
    let press = &source[source.find("(0, Event::Press(id)) => {").expect("arm")..];
    assert!(press[..400].contains(concat!("glass_ui::expect_", "panel();")));
    assert!(source.contains(concat!(
        "kept.or(last_tone).unwrap_or_else",
        "(glass_ui::Tone::windows)"
    )));
    assert!(source.contains(concat!("last_tone = ", "Some(tone);")));
}
/// B148: under a picker the bar, its islands and an open card stay, and nothing raises them,
/// also not as the picker goes.
#[test]
fn a_picker_hides_nothing_on_the_bar() {
    let source = include_str!("preview.rs").replace("\r\n", "\n");
    let run = &source[source.find("\npub fn run(").expect("run")..];
    let from = &run[run.find("if capturing && !blocked {").expect("branch")..];
    let branch = &from[..from.find("continue;").expect("its end")];
    for gone in [
        ".park()",
        "popup = None",
        "leaving = None",
        "h.card = None",
        "show_inactive",
    ] {
        assert!(!branch.contains(gone), "{gone}");
    }
    assert!(branch.contains("h.picker_up(now);") && branch.contains("give_back()"));
    let from = &run[run.find("if was_capturing && !blocked {").expect("end")..];
    assert!(!from[..from.find('}').expect("its end")].contains("show_inactive"));
}
/// The loop's early branches skip everything below them, so each gives back what it must.
#[test]
fn a_game_or_a_picker_gives_back_the_camera_and_the_key() {
    let source = include_str!("preview.rs").replace("\r\n", "\n");
    let run = &source[source.find("\npub fn run(").expect("run")..];
    let branch = |start: &str| {
        let from = &run[run.find(start).expect("branch")..];
        &from[..from.find("continue;").expect("its end")]
    };
    for early in ["if capturing && !blocked {", "if blocked && !revealed {"] {
        for given in [
            "camera = None;",
            "speak.register(None);",
            "speak.run = None;",
            "h.activities.speaking(None);",
        ] {
            assert!(branch(early).contains(given), "{early} {given}");
        }
    }
    // A mirror request is read, or dropped, before them.
    let early = &run[..run.find("if capturing && !blocked {").expect("branch")];
    assert!(early.contains("asked_mirror &= !blocked && !capturing;"));
    assert!(run.contains("// The drag keeps the Release"));
}
#[test]
fn a_bar_left_off_screen_is_shown_again() -> Result<()> {
    let ui = Ui::new_proof()?;
    let (s, d, h) = (
        Settings::default(),
        Data::fixture(false),
        Interaction::default(),
    );
    let display = Display {
        width: 1280,
        percent: 100,
        pixels: 1280,
        maximized: false,
    };
    let (layout, node) = render(&ui, 1280, &s, &d, Time::SAMPLE, &h, 0)?;
    let mut w = Window::new(&ui, display, 0, layout, node, false)?;
    w.host.place([-32000, -32000], 0., 0)?;
    // Made but never shown: what a refused show leaves behind.
    assert!(!w.host.shown());
    heal(&w)?;
    assert!(w.host.shown(), "(fails while a full screen is in front)");
    // Cloaked and never uncloaked: a capture that ended without its show.
    w.host.park();
    assert!(!w.host.shown());
    heal(&w)?;
    assert!(w.host.shown());
    // Another program's close request leaves it up.
    w.host.request_close();
    assert!(w.host.shown());
    let source = include_str!("preview.rs");
    let run = &source[source.find("\npub fn run(").expect("run")..];
    assert!(run.contains("heal(w)?;"));
    Ok(())
}
#[test]
fn the_old_style_bar_fades_out_whole() -> Result<()> {
    let ui = Ui::new_proof()?;
    let (s, d, h) = (
        Settings::default(),
        Data::fixture(true),
        Interaction::default(),
    );
    let display = Display {
        width: 1280,
        percent: 100,
        pixels: 1280,
        maximized: false,
    };
    let (layout, node) = render(&ui, 1280, &s, &d, Time::SAMPLE, &h, 0)?;
    let mut w = Window::new(&ui, display, 0, layout, node, true)?;
    let gone = w.fade_out(resolve(&s, &d, Preset::Default, "glass_colour"))?;
    let start = Instant::now();
    while !gone.finished() && start.elapsed() < Duration::from_secs(3) {
        Input::pump(&mut [])?;
        Input::wait(&w.host, gone.left().min(Duration::from_millis(20)))?;
    }
    assert!(gone.finished() && start.elapsed() < Duration::from_millis(1500));
    Ok(())
}

/// The song pill shrinks with its bars moving in over the words: those are gone by then.
#[test]
fn a_shrinking_song_pill_has_lost_its_words_before_the_bars_cross_them() -> Result<()> {
    words_leave_first(false)
}
/// Presenter mode switched on with the pill open: the same exit, and nothing named is left.
#[test]
fn presenting_takes_the_words_off_the_song_pill_the_same_way() -> Result<()> {
    words_leave_first(true)
}
#[cfg(test)]
fn words_leave_first(presenting: bool) -> Result<()> {
    let ui = Ui::new_proof()?;
    let (s, d) = (Settings::default(), Data::fixture(true));
    let display = Display {
        width: 1280,
        percent: 200,
        pixels: 2560,
        maximized: false,
    };
    let open = Interaction {
        pinned: true,
        hover: Some(Route::Song),
        ..Default::default()
    };
    let (layout, node) = render(&ui, 1280, &s, &d, Time::SAMPLE, &open, 5000)?;
    let [from, to] = [layout.music.x, layout.music.end()].map(|x| x as usize * 2);
    let mut w = Window::new(&ui, display, 0, layout, node, true)?;
    let mut observer = glass_ui::diagnostics::Observer::proof(&w.host)?;
    // The most white pixels in the pill in the frames of the next `ms`.
    let mut white = |host: &Host, ms: u64| -> Result<Option<usize>> {
        let (mut most, start) = (None, Instant::now());
        while start.elapsed() < Duration::from_millis(ms) {
            Input::pump(&mut [])?;
            Input::wait(host, Duration::from_millis(2))?;
            observer.inspect_fixture(None, |w, _, px| {
                let rows = px.chunks_exact(w as usize * 4);
                let ink = |row: &[u8]| {
                    let pill = row[from * 4..to * 4].as_chunks::<4>().0.iter();
                    pill.filter(|p| p[..3].iter().all(|v| *v > 200)).count()
                };
                most = most.max(Some(rows.map(ink).sum()));
            })?;
        }
        Ok(most)
    };
    let words = white(&w.host, 400)?.ok_or("no frame")?;
    assert!(words > 200, "{words}");
    // Presenting, the pointer still rests on the pill: it may not hold it open.
    let mut after = if presenting {
        open
    } else {
        Interaction::default()
    };
    after.present(presenting);
    let d = Data { presenting, ..d };
    let (_, node) = render(&ui, 1280, &s, &d, Time::SAMPLE, &after, 5000)?;
    w.host
        .animate_tree(node, resolve(&s, &d, Preset::Default, "island"))?;
    // Gone before the bars get there, not merely before the pill has stopped.
    white(&w.host, 50)?;
    let left = white(&w.host, 230)?.ok_or("no frame")?;
    assert!(left < words / 10, "{left} of {words}");
    Ok(())
}

/// Island and shelf cards that take new content: seen frame by frame, off the screen. With
/// `GLASS_PICTURES=<dir>` each frame is written there too.
#[cfg(test)]
mod swap_tests {
    use super::*;
    const SCREEN: Display = Display {
        width: 1280,
        percent: 200,
        pixels: 2560,
        maximized: false,
    };
    /// Pixels brighter than any plate here (by their green) inside [left, top, right, bottom] (physical) in each frame of `ms`.
    fn ink(
        host: &Host,
        seen: &mut glass_ui::diagnostics::Observer,
        [l, t, r, b]: [usize; 4],
        (name, ms): (&str, u64),
    ) -> Result<Vec<(u128, usize)>> {
        let dir = std::env::var_os("GLASS_PICTURES").map(std::path::PathBuf::from);
        let (mut out, start) = (Vec::new(), Instant::now());
        while start.elapsed() < Duration::from_millis(ms) {
            Input::pump(&mut [])?;
            Input::wait(host, Duration::from_millis(2))?;
            let at = start.elapsed().as_millis();
            let path = dir.as_ref().map(|d| d.join(format!("{name}-{at:04}.png")));
            seen.inspect_fixture(path.as_deref(), |w, _, px| {
                let rows = px.chunks_exact(w as usize * 4).take(b).skip(t);
                let lit = |row: &[u8]| {
                    let row = &row[l * 4..(r * 4).min(row.len())];
                    let px = row.as_chunks::<4>().0.iter();
                    px.filter(|p| p[1] > 75).count()
                };
                out.push((at, rows.map(lit).sum()));
            })?;
        }
        Ok(out)
    }
    /// The longest time (ms) with under a tenth of either page's ink: old and new hand over at
    /// one low point, a plate that lost its parts stays empty until the new ones start.
    fn empty(frames: &[(u128, usize)], ends: usize) -> u128 {
        let (mut from, mut longest) = (None, 0);
        for &(at, n) in frames {
            if n * 10 < ends {
                longest = longest.max(at - *from.get_or_insert(at));
            } else if let Some(f) = from.take() {
                longest = longest.max(at - f);
            }
        }
        longest
    }
    fn motion(id: &str) -> glass_ui::Motion {
        resolve(
            &Settings::default(),
            &Data::fixture(true),
            Preset::Default,
            id,
        )
    }
    /// Song to timer and back: the old content is still there when the new one comes.
    #[test]
    fn the_pill_is_never_empty_while_it_switches() -> Result<()> {
        let ui = Ui::new_proof()?;
        let (s, d) = (Settings::default(), Data::fixture(true));
        let mut h = Interaction::default();
        let (layout, node) = render(&ui, 1280, &s, &d, Time::SAMPLE, &h, 0)?;
        let mut w = Window::new(&ui, SCREEN, 0, layout, node, true)?;
        w.fx.apply(&mut w.host, None, &w.layout, &s, &d, &h)?;
        let mut seen = glass_ui::diagnostics::Observer::proof(&w.host)?;
        for (name, timer) in [("timer", true), ("song", false)] {
            let area = |p: &Placement| {
                let [x, end] = [p.music.x + 6, p.music.end() - 6].map(|v| v as usize * 2);
                [
                    x,
                    2 * p.music.y as usize + 8,
                    end,
                    2 * (p.music.y + p.music.h) as usize - 8,
                ]
            };
            let was = area(&w.layout);
            let rest = ink(&w.host, &mut seen, was, ("rest", 500))?;
            let rest = rest.last().ok_or("no frame")?.1;
            if timer {
                h.activities.start_timer(600, 0);
            } else {
                h.activities.clock_press(activities::Kind::Timer, 3, 0);
            }
            let (new, node) = render(&ui, 1280, &s, &d, Time::SAMPLE, &h, 0)?;
            w.host.animate_tree(node, motion("island"))?;
            w.fx.apply(&mut w.host, Some(&w.layout), &new, &s, &d, &h)?;
            w.layout = new;
            let now = area(&w.layout);
            let both = [was[0].min(now[0]), was[1], was[2].max(now[2]), was[3]];
            let frames = ink(&w.host, &mut seen, both, (name, 500))?;
            let end = frames.last().ok_or("no frame")?.1;
            assert!(
                frames.len() > 8 && empty(&frames, rest.min(end)) < 70,
                "{name}: from {rest} to {end}: {frames:?}"
            );
        }
        Ok(())
    }
    /// The app name's pill is as wide as its name after every switch, also after a maximised
    /// window made the whole bar one plate in between.
    #[test]
    fn the_left_pill_is_as_wide_as_each_new_name() -> Result<()> {
        let ui = Ui::new_proof()?;
        let s = Settings {
            melt: true,
            ..Settings::default()
        };
        let h = Interaction::default();
        let bar = |app: &str, maximized| {
            let d = Data {
                app: app.into(),
                maximized,
                ..Data::fixture(false)
            };
            render(&ui, 1280, &s, &d, Time::SAMPLE, &h, 0)
        };
        let long = "Windows PowerShell 5.1";
        let (layout, node) = bar("Claude", false)?;
        let mut w = Window::new(&ui, SCREEN, 0, layout, node, true)?;
        let mut seen = glass_ui::diagnostics::Observer::proof(&w.host)?;
        let mut ends = Vec::new();
        for (app, maximized) in [
            (long, false),
            ("Claude", true),
            ("Claude", false),
            (long, false),
            ("Claude", false),
            (long, false),
        ] {
            let (new, node) = bar(app, maximized)?;
            assert_eq!(new.full, maximized);
            w.host.animate_tree(node, motion("layout"))?;
            w.layout = new;
            let (r, name) = (w.layout.left, w.layout.app_width);
            let end = [r.end() - 40, r.y + 6, r.end() - 8, r.end()].map(|v| v as usize * 2);
            let end = [end[0], end[1], end[2], end[1] + 40];
            let frames = ink(&w.host, &mut seen, end, ("name", 700))?;
            if app == long {
                assert!(name > 100);
                ends.push(frames.last().ok_or("no frame")?.1);
            }
        }
        assert!(
            ends[0] > 60 && ends.iter().all(|n| n.abs_diff(ends[0]) * 4 < ends[0]),
            "the end of the name shows: {ends:?}"
        );
        Ok(())
    }
    /// A pill that grows for longer words ("Under 2 MB" to "Ready: ...") shows them only once
    /// there is room: until then the pill has its old ones fading, never a cut-off end.
    #[test]
    fn new_words_wait_for_a_pill_that_grows() -> Result<()> {
        let ui = Ui::new_proof()?;
        let (s, d) = (Settings::default(), Data::fixture(false));
        let mut h = Interaction::default();
        h.activities.shelve(vec![r"C:\x\a.txt".into()], 0);
        let (layout, node) = render(&ui, 1280, &s, &d, Time::SAMPLE, &h, 0)?;
        let mut w = Window::new(&ui, SCREEN, 0, layout, node, true)?;
        w.fx.apply(&mut w.host, None, &w.layout, &s, &d, &h)?;
        let mut seen = glass_ui::diagnostics::Observer::proof(&w.host)?;
        ink(&w.host, &mut seen, [0, 0, 1, 1], ("rest", 400))?;
        h.activities.hold_files(true);
        let (new, node) = render(&ui, 1280, &s, &d, Time::SAMPLE, &h, 0)?;
        assert!(new.music.w > w.layout.music.w + 24);
        w.host.animate_tree(node, motion("island"))?;
        w.fx.apply(&mut w.host, Some(&w.layout), &new, &s, &d, &h)?;
        // The right end of the words, where the pill is not yet: the plate and its rim only.
        let [r, y] = [new.music.end() - 14, new.music.y + 6].map(|v| v as usize * 2);
        let end = [r - 60, y, r, y + 28];
        let frames = ink(&w.host, &mut seen, end, ("hint", 700))?;
        let last = frames.last().ok_or("no frame")?.1;
        let early = frames.iter().filter(|f| f.0 < 110).map(|f| f.1).max();
        assert!(
            last > 100 && early.is_some_and(|n| n * 3 < last),
            "{frames:?}"
        );
        Ok(())
    }
    /// A song whose words the pill never showed: a second song with the same artist must not
    /// pop that name up at full white before its title (B104).
    #[test]
    fn a_second_song_before_the_words_were_seen_waits_whole() -> Result<()> {
        let ui = Ui::new_proof()?;
        let song = |title: &str| {
            let mut d = Data::fixture(true);
            (d.title, d.artist) = (title.into(), "Glass Tester".into());
            d
        };
        let mut h = Interaction::default();
        let mut w = a_pill(&ui, &h, &song("A first song"))?;
        let mut seen = glass_ui::diagnostics::Observer::proof(&w.host)?;
        ink(&w.host, &mut seen, [0, 0, 1, 1], ("rest", 400))?;
        h.peek_until = 1 << 40;
        redraw(
            &ui,
            &mut w,
            &h,
            &song("A much longer name of a second song"),
        )?;
        crate::animations::slide(&w.host, true, false, motion("art_flip"))?;
        ink(&w.host, &mut seen, [0, 0, 1, 1], ("long", 200))?;
        redraw(&ui, &mut w, &h, &song("Khoj"))?;
        crate::animations::slide(&w.host, true, false, motion("art_flip"))?;
        let r = w.layout.music;
        let area = [r.x + 38, r.y + 5, r.end() - 42, r.y + r.h - 5].map(|v| v as usize * 2);
        let frames = ink(&w.host, &mut seen, area, ("short", 700))?;
        let last = frames.last().ok_or("no frame")?.1;
        let early = frames.iter().filter(|f| f.0 < 200).map(|f| f.1).max();
        assert!(
            last > 100 && early.is_some_and(|n| n * 5 < last),
            "{frames:?}"
        );
        Ok(())
    }
    /// A long title crosses the old place of the music bars, its artist does not: they still
    /// come together (B122).
    #[test]
    fn a_long_title_and_its_artist_come_together() -> Result<()> {
        let ui = Ui::new_proof()?;
        let song = |title: &str| {
            let mut d = Data::fixture(true);
            (d.title, d.artist) = (title.into(), "Glass Tester".into());
            d
        };
        let long = "A very long name of a second song that goes on and on";
        let mut arrived = Vec::new();
        for artist in [false, true] {
            let mut h = Interaction::default();
            let mut w = a_pill(&ui, &h, &song("Khoj"))?;
            let mut seen = glass_ui::diagnostics::Observer::proof(&w.host)?;
            ink(&w.host, &mut seen, [0, 0, 1, 1], ("rest", 400))?;
            h.peek_until = 1 << 40;
            redraw(&ui, &mut w, &h, &song(long))?;
            let (title, name) = (w.host.held(611), w.host.held(612));
            assert!(title > 100. && name == 0., "held: {title} and {name}");
            crate::animations::slide(&w.host, true, false, motion("art_flip"))?;
            let r = w.layout.music;
            let [l, e] = if artist {
                [r.end() - 70, r.end() - 34]
            } else {
                [r.x + 40, r.x + 160]
            };
            let area = [l, r.y + 5, e, r.y + r.h - 5].map(|v| v as usize * 2);
            let frames = ink(&w.host, &mut seen, area, ("long", 900))?;
            let last = frames.last().ok_or("no frame")?.1;
            assert!(last > 60, "{artist}: {frames:?}");
            // The cover and the bars pass through early: the last frame still without words.
            let waiting = frames.iter().rfind(|f| f.1 * 2 < last);
            arrived.push(waiting.map_or(0, |f| f.0));
        }
        assert!(arrived[0].abs_diff(arrived[1]) < 60, "{arrived:?}");
        Ok(())
    }
    /// The ring of a timer: the end of "Timer done" is drawn only where the pill has come to.
    #[test]
    fn timer_done_is_never_drawn_past_a_short_pill() -> Result<()> {
        let ui = Ui::new_proof()?;
        let (s, d) = (Settings::default(), Data::fixture(false));
        let mut h = Interaction::default();
        h.activities.request(glass_sys::live::Request::Timer(2), 0);
        let mut w = a_pill(&ui, &h, &d)?;
        let mut seen = glass_ui::diagnostics::Observer::proof(&w.host)?;
        ink(&w.host, &mut seen, [0, 0, 1, 1], ("rest", 400))?;
        assert!(h.activities.timer_rang(2000));
        let (new, node) = render(&ui, 1280, &s, &d, Time::SAMPLE, &h, 2000)?;
        let (was, now) = (w.layout.music.end(), new.music.end());
        assert!(now > was + 8, "the pill grows: {was} -> {now}");
        w.host.animate_tree(node, motion("island"))?;
        w.fx.apply(&mut w.host, Some(&w.layout), &new, &s, &d, &h)?;
        let y = new.music.y + 6;
        let end = [was, y, now - 8, y + 14].map(|v| v as usize * 2);
        let frames = ink(&w.host, &mut seen, end, ("done", 700))?;
        let last = frames.last().ok_or("no frame")?.1;
        let early = frames.iter().filter(|f| f.0 < 40).map(|f| f.1).max();
        assert!(
            last > 20 && early.is_some_and(|n| n * 3 < last),
            "{was} -> {now}, {last}: {frames:?}"
        );
        Ok(())
    }
    /// The island on `h` now, redrawn and animated as the bar's loop does it.
    fn redraw(ui: &Ui, w: &mut Window, h: &Interaction, d: &Data) -> Result<()> {
        let s = Settings::default();
        let (new, node) = render(ui, 1280, &s, d, Time::SAMPLE, h, 0)?;
        w.host.animate_tree(node, motion("island"))?;
        w.fx.apply(&mut w.host, Some(&w.layout), &new, &s, d, h)?;
        w.layout = new;
        Ok(())
    }
    /// The pill's words, right of its icon.
    fn words(p: &Placement) -> [usize; 4] {
        let r = p.music;
        [r.x + 38, r.y + 5, r.end() - 8, r.y + r.h - 5].map(|v| v as usize * 2)
    }
    fn a_pill<'a>(ui: &'a Ui, h: &Interaction, d: &Data) -> Result<Window<'a>> {
        let s = Settings::default();
        let (layout, node) = render(ui, 1280, &s, d, Time::SAMPLE, h, 0)?;
        let mut w = Window::new(ui, SCREEN, 0, layout, node, true)?;
        w.fx.apply(&mut w.host, None, &w.layout, &s, d, h)?;
        Ok(w)
    }
    /// Stop on a focus session: "Focus off" takes over from the countdown at once, also when
    /// the song had the pill for a frame in between.
    #[test]
    fn focus_off_is_there_as_soon_as_the_session_stops() -> Result<()> {
        let (ui, d) = (Ui::new_proof()?, Data::fixture(true));
        for (name, between) in [("focus", false), ("focus-song", true)] {
            let mut h = Interaction::default();
            h.activities
                .request(glass_sys::live::Request::Focus(1500), 0);
            let mut w = a_pill(&ui, &h, &d)?;
            let mut seen = glass_ui::diagnostics::Observer::proof(&w.host)?;
            ink(&w.host, &mut seen, [0, 0, 1, 1], ("rest", 500))?;
            h.activities.clock_press(activities::Kind::Timer, 3, 0);
            if between {
                redraw(&ui, &mut w, &h, &d)?;
                ink(&w.host, &mut seen, [0, 0, 1, 1], (name, 16))?;
            }
            h.activities.focus_changed("Focus off", 0);
            redraw(&ui, &mut w, &h, &d)?;
            let label = w.layout.alternate().map(|i| i.label.as_str());
            assert_eq!(label, Some("Focus off"));
            let area = words(&w.layout);
            let frames = ink(&w.host, &mut seen, area, (name, 600))?;
            let end = frames.last().ok_or("no frame")?.1;
            let blank = empty(&frames, end);
            assert!(end > 100 && blank < 100, "{name}: {blank} ms, {frames:?}");
        }
        Ok(())
    }
    /// The mode's name goes while the pill still has room for it: the pill's end never cuts it.
    #[test]
    fn a_mode_name_is_gone_before_the_pill_shrinks_over_it() -> Result<()> {
        let (ui, d) = (Ui::new_proof()?, Data::fixture(true));
        let mut h = Interaction::default();
        h.activities.focus_changed("Do Not Disturb", 0);
        let mut w = a_pill(&ui, &h, &d)?;
        let mut seen = glass_ui::diagnostics::Observer::proof(&w.host)?;
        let was = w.layout.music.w;
        // Neutral light pixels right of the icon: the name, not the song's cover or bars.
        let [l, t, r, b] = words(&w.layout);
        let dir = std::env::var_os("GLASS_PICTURES").map(std::path::PathBuf::from);
        let mut name = |w: &Window, part: &str, ms| -> Result<Vec<(u128, usize)>> {
            let (mut out, start) = (vec![], Instant::now());
            while start.elapsed() < Duration::from_millis(ms) {
                Input::pump(&mut [])?;
                Input::wait(&w.host, Duration::from_millis(2))?;
                let at = start.elapsed().as_millis();
                let file = (dir.as_ref()).map(|d| d.join(format!("name-{part}-{at:04}.png")));
                seen.inspect_fixture(file.as_deref(), |w, _, px| {
                    let rows = px.chunks_exact(w as usize * 4).take(b).skip(t);
                    let px = rows.flat_map(|row| row[l * 4..r * 4].as_chunks::<4>().0);
                    let lit = px.filter(|p| p[..3].iter().all(|c| *c > 110));
                    out.push((at, lit.count()));
                })?;
            }
            Ok(out)
        };
        let rest = name(&w, "rest", 500)?.last().ok_or("no frame")?.1;
        h.activities = Default::default();
        redraw(&ui, &mut w, &h, &d)?;
        assert!(w.layout.music.w + 30 < was && rest > 100, "{rest}");
        let frames = name(&w, "out", 400)?;
        let late: Vec<_> = frames.iter().filter(|f| f.0 >= 70).collect();
        assert!(
            late.len() > 5 && late.iter().all(|f| f.1 * 10 < rest),
            "{rest}: {frames:?}"
        );
        Ok(())
    }
    /// A conversion that ends before the pill has grown for its name: the name never came into
    /// sight, so it does not flash up to leave, and "Ready" is alone on the pill.
    #[test]
    fn words_that_never_showed_do_not_flash_when_the_next_ones_come() -> Result<()> {
        let (ui, d) = (Ui::new_proof()?, Data::fixture(false));
        let mut h = Interaction::default();
        h.activities.shelve(vec![r"C:\x\a.txt".into()], 0);
        let mut w = a_pill(&ui, &h, &d)?;
        let mut seen = glass_ui::diagnostics::Observer::proof(&w.host)?;
        ink(&w.host, &mut seen, [0, 0, 1, 1], ("rest", 500))?;
        h.activities.hold_files(true);
        redraw(&ui, &mut w, &h, &d)?;
        let mut area = words(&w.layout);
        ink(&w.host, &mut seen, [0, 0, 1, 1], ("grow", 90))?;
        h.activities.hold_files(false);
        redraw(&ui, &mut w, &h, &d)?;
        // All the room the long words had.
        area[0] = area[0].min(words(&w.layout)[0]);
        let frames = ink(&w.host, &mut seen, area, ("back", 600))?;
        let end = frames.last().ok_or("no frame")?.1;
        let most = frames.iter().map(|f| f.1).max().unwrap_or(0);
        assert!(
            end > 50 && most * 2 <= end * 3,
            "{most} of {end}: {frames:?}"
        );
        Ok(())
    }
    /// The shelf's files, its File tools page, and a tool at work: one card, never blank.
    #[test]
    fn the_shelf_card_is_never_blank_between_its_pages() -> Result<()> {
        let ui = Ui::new_proof()?;
        let s = Settings::default();
        let names = [r"C:\x\one.jpg", r"C:\x\two.jpg", r"C:\x\three.jpg"].map(std::path::Path::new);
        let files: Vec<_> = (0..3).map(|i| (names[i], false, i)).collect();
        let mut tools = draw::ShelfTools {
            on: true,
            page: None,
            phone: false,
        };
        let card = |files: &[_], job: Option<&_>, tools: &_| {
            draw::shelf_card(&ui, &s, files, job, tools).map(|c| c.0)
        };
        let mut p = Popup::new(
            &ui,
            Panel::Shelf,
            card(&files, None, &tools)?,
            [0, 0],
            0.5,
            200,
        )?;
        p.open(motion("popup"), true)?;
        let mut seen = glass_ui::diagnostics::Observer::proof(&p.host)?;
        // Under the title line, down to the shortest page's end.
        let body = [40, 110, 680, 300];
        let rest = ink(&p.host, &mut seen, body, ("rest", 600))?;
        let mut was = rest.last().ok_or("no frame")?.1;
        let page = draw::tools_sample(names[0].into());
        let work = draw::job(1, None);
        for (name, page, job) in [
            ("tools", Some(page), None),
            ("files", None, None),
            ("work", None, Some(&work)),
        ] {
            tools.page = page;
            p.host.animate_tree(
                card(&files, job, &tools)?,
                resolve(&s, &Data::default(), Preset::Snappy, "popup"),
            )?;
            let frames = ink(&p.host, &mut seen, body, (name, 600))?;
            let end = frames.last().ok_or("no frame")?.1;
            assert!(
                frames.len() > 8 && empty(&frames, was.min(end)) < 70,
                "{name}: from {was} to {end}: {frames:?}"
            );
            was = end;
        }
        // The first file goes: the second's row travels up, it does not jump.
        let row = draw::SHELF_ROW + draw::SHELF_STEP;
        let at = |p: &Popup| -> Result<f32> { Ok(p.host.layer(row)?.Offset()?.Y) };
        p.host
            .animate_tree(card(&files, None, &tools)?, motion("popup"))?;
        ink(&p.host, &mut seen, body, ("rest", 600))?;
        assert!(p.host.layer(draw::SHELF_ROW).is_ok() && at(&p).is_ok());
        p.host
            .animate_tree(card(&files[1..], None, &tools)?, motion("popup"))?;
        assert!(p.host.layer(draw::SHELF_ROW).is_err() && p.host.layer(row).is_ok());
        ink(&p.host, &mut seen, body, ("removed", 500))?;
        Ok(())
    }
    /// The ring runs out on the compositor, frame by frame, through the redraws of the seconds.
    #[test]
    fn the_countdown_ring_runs_by_itself() -> Result<()> {
        let ui = Ui::new_proof()?;
        let s = Settings::default();
        let dir = std::env::var_os("GLASS_PICTURES").map(std::path::PathBuf::from);
        let card = |now| draw::closing_card(&ui, &s, Ok(when_done::COUNT), now).map(|c| c.0);
        let node = card(0)?;
        let mut p = Popup::new(&ui, Panel::Closing(false), node, [0, 0], 0.5, 200)?;
        p.open(motion("popup"), true)?;
        let mut seen = glass_ui::diagnostics::Observer::proof(&p.host)?;
        p.count_to(when_done::COUNT, 0, (true, 30), motion("live_bubbles"))?;
        let (start, mut red, mut redrawn) = (Instant::now(), Vec::new(), false);
        while start.elapsed() < Duration::from_millis(2600) {
            Input::pump(&mut [])?;
            Input::wait(&p.host, Duration::from_millis(2))?;
            let at = start.elapsed().as_millis() as u64;
            if at >= 1000 && !redrawn {
                redrawn = true;
                p.host.animate_tree(card(at)?, motion("popup"))?;
                p.count_to(when_done::COUNT, at, (true, 30), motion("live_bubbles"))?;
            }
            let path = dir.as_ref().map(|d| d.join(format!("count-{at:04}.png")));
            seen.inspect_fixture(path.as_deref(), |_, _, px| {
                let ring = |p: &&[u8; 4]| p[2] > 190 && p[1] < 110 && p[0] < 110;
                red.push((at, px.as_chunks::<4>().0.iter().filter(ring).count()));
            })?;
        }
        let shown: Vec<_> = red.iter().filter(|f| f.0 > 500).collect();
        let (first, last) = (shown[0].1, shown[shown.len() - 1].1);
        assert!(first > 500, "no ring: {red:?}");
        assert!(last < first && last * 10 > first * 9, "{first} to {last}");
        assert!(
            shown.windows(2).all(|w| w[1].1 <= w[0].1 + first / 100),
            "it never jumps back: {shown:?}"
        );
        Ok(())
    }
    /// The timer card's buttons answer the pointer: a tint under it, a press that is seen.
    #[test]
    fn a_card_button_tints_under_the_pointer_and_presses_deep_enough() -> Result<()> {
        let ui = Ui::new_proof()?;
        let s = Settings::default();
        let mut deck = activities::Deck::default();
        deck.start_timer(600, 0);
        let kind = activities::Kind::Timer;
        let (node, hits) = draw::clock_card(&ui, &s, &deck, kind, 0)?;
        let mut p = Popup::new(&ui, Panel::Clock(kind), node, [0, 0], 0.5, 200)?;
        p.open(motion("popup"), true)?;
        let mut seen = glass_ui::diagnostics::Observer::proof(&p.host)?;
        let (id, [x, y, w, h]) = hits[1];
        let area = [x, y, x + w, y + h].map(|v| v as usize * 2);
        ink(&p.host, &mut seen, area, ("rest", 500))?;
        let mut shade = |p: &Popup| -> Result<u32> {
            let mut last = None;
            let start = Instant::now();
            while start.elapsed() < Duration::from_millis(400) {
                Input::pump(&mut [])?;
                Input::wait(&p.host, Duration::from_millis(2))?;
                // Beside the words, inside the round end.
                let at = (area[0] + 24, (area[1] + area[3]) / 2);
                seen.inspect_fixture(None, |w, _, px| {
                    let i = (at.1 * w as usize + at.0) * 4;
                    last = Some(px[i..i + 3].iter().map(|v| u32::from(*v)).sum());
                })?;
            }
            last.ok_or_else(|| "no frame".into())
        };
        let rest = shade_or(&mut shade, &p, None)?;
        p.tint(Some(id), motion("press"))?;
        // A clock tick redraws the card: the tint stays.
        let (node, _) = draw::clock_card(&ui, &s, &deck, kind, 1000)?;
        p.host.animate_tree(node, motion("popup"))?;
        let lit = shade_or(&mut shade, &p, Some(rest))?;
        assert!(lit >= rest + 8, "{rest} to {lit}");
        p.press(Event::Press(id), false, motion("press"))?;
        assert_eq!(p.held, Some((id, 0.94)));
        p.press(Event::Release(id), false, motion("press"))?;
        p.tint(None, motion("press"))?;
        let gone = shade_or(&mut shade, &p, Some(lit))?;
        assert!(gone.abs_diff(rest) <= 3, "{rest}, {lit}, {gone}");
        Ok(())
    }
    /// No frame comes when nothing changes on screen: then the last one still holds.
    fn shade_or(
        shade: &mut impl FnMut(&Popup) -> Result<u32>,
        p: &Popup,
        was: Option<u32>,
    ) -> Result<u32> {
        shade(p).or_else(|e| was.ok_or(e))
    }
    /// A click right after hover opened the card keeps that card: its opening goes on, and it
    /// never fades back.
    #[test]
    fn a_click_on_a_hover_card_only_pins_it() -> Result<()> {
        let ui = Ui::new_proof()?;
        let (s, d) = (Settings::default(), Data::fixture(true));
        let (pill, song) = (Event::Activate(Route::Song.key()), Some(Route::Song.key()));
        // While it still fades in, and right after.
        for wait in [50, 180] {
            let mut h = Interaction::default();
            let w = a_pill(&ui, &h, &d)?;
            w.event((0, Event::Hover(song)), &s, &mut h, 0);
            let hovered = current(&h, &d, 420).ok_or("no card")?;
            let card = |h: &Interaction, kind| panel(&ui, kind, &s, &d, &h.player);
            let mut p = Popup::new(&ui, hovered, card(&h, hovered)?, [0, 0], 0.5, 200)?;
            p.open(motion("popup"), true)?;
            let mut seen = glass_ui::diagnostics::Observer::proof(&p.host)?;
            // How solid the plate is, away from its words, frame by frame.
            let dir = std::env::var_os("GLASS_PICTURES").map(std::path::PathBuf::from);
            let mut solid = |p: &Popup, name: &str, ms: u64| -> Result<Vec<(u128, u8)>> {
                let (mut out, mut kept, start) = (vec![], vec![], Instant::now());
                while start.elapsed() < Duration::from_millis(ms) {
                    Input::pump(&mut [])?;
                    Input::wait(&p.host, Duration::from_millis(2))?;
                    let at = start.elapsed().as_millis();
                    seen.inspect_fading(None, |w, h, px| {
                        out.push((at, px[(60 * w as usize + 340) * 4 + 3]));
                        // (Written afterwards: that takes longer than a frame.)
                        if dir.is_some() {
                            kept.push((at, w, h, px.to_vec()));
                        }
                    })?;
                }
                for (at, w, h, px) in kept {
                    let file = format!("pin-{wait}-{name}-{at:04}.png");
                    let file = dir.as_ref().ok_or("dir")?.join(file);
                    glass_ui::diagnostics::png(&file, w, h, px)?;
                }
                Ok(out)
            };
            let mut frames = solid(&p, "hover", wait)?;
            w.event((0, pill), &s, &mut h, 600);
            let pinned = current(&h, &d, 600).ok_or("closed")?;
            assert!(focused(pinned) && !focused(hovered));
            let window = p.host.hwnd();
            p.pin(pinned, true)?;
            assert!(p.kind == pinned && p.host.hwnd() == window && !p.closing());
            p.host.animate_tree(card(&h, pinned)?, motion("popup"))?;
            frames.extend(solid(&p, "click", 400)?);
            assert!(frames.len() > 8, "{frames:?}");
            let falls = frames.windows(2).any(|f| f[1].1 + 1 < f[0].1);
            assert!(!falls, "{wait}: {frames:?}");
            assert!(frames.last().is_some_and(|f| f.1 > 100), "{frames:?}");
        }
        // The call card is pinned the same way; nothing else turns into another card.
        let call = Panel::Call;
        assert!(pins(call(false), call(true)) && !pins(call(true), call(false)));
        assert!(!pins(Panel::Player, Panel::Song) && !pins(Panel::Song, call(true)));
        Ok(())
    }
    /// Esc closes the song card also while the pointer rests on its pill, clicked open or only
    /// hovered; a click opens it again, and so does the pointer once it has left.
    #[test]
    fn esc_closes_the_song_card_under_a_resting_pointer() -> Result<()> {
        let ui = Ui::new_proof()?;
        let (s, d) = (Settings::default(), Data::fixture(true));
        let (pill, song) = (Event::Activate(Route::Song.key()), Some(Route::Song.key()));
        for clicked in [true, false] {
            let mut h = Interaction::default();
            let w = a_pill(&ui, &h, &d)?;
            let send = |h: &mut Interaction, e, now| w.event(e, &s, h, now);
            send(&mut h, (0, Event::Hover(song)), 0);
            if clicked {
                send(&mut h, (0, pill), 100);
            }
            assert!(current(&h, &d, 1000).is_some());
            send(&mut h, (1, Event::Close), 1000);
            for now in [1000, 1016, 1100, 1500, 9000] {
                // (The pointer goes on moving inside the pill.)
                send(&mut h, (0, Event::Hover(song)), now);
                assert!(current(&h, &d, now).is_none(), "{clicked}: back at {now}");
            }
            let mut again = h.clone();
            send(&mut again, (0, pill), 9100);
            assert!(
                current(&again, &d, 9100).is_some(),
                "a click still opens it"
            );
            send(&mut h, (0, Event::Hover(None)), 9200);
            send(&mut h, (0, Event::Hover(song)), 9300);
            assert!(current(&h, &d, 9300).is_none() && current(&h, &d, 9720).is_some());
        }
        Ok(())
    }
    /// The song never flashes up when the activity over it ends under the pointer.
    #[test]
    fn stopping_a_timer_opens_no_song_card() {
        let mut h = Interaction::default();
        let d = Data::fixture(true);
        h.enter(Some(Route::Song), 0);
        assert!(h.song_card(420) && current(&h, &d, 420).is_some());
        // The timer is in front, its card open, the pointer on it; then Stop.
        h.over_card = true;
        h.song_behind();
        assert!(!h.song_card(5000) && current(&h, &d, 5000).is_none());
        // It leaves and comes back: the song card opens as ever.
        h.enter(None, 6000);
        h.enter(Some(Route::Song), 6100);
        assert!(!h.song_card(6200) && h.song_card(6520));
    }
}
#[test]
fn a_new_screenshot_hops_in_without_ending_the_bar() -> Result<()> {
    let ui = Ui::new_proof()?;
    let display = Display {
        width: 1440,
        percent: 200,
        pixels: 2880,
        maximized: false,
    };
    // Only names: nothing is written, and no watched screenshot folder is touched.
    let dir = std::env::temp_dir().join("glass-shot-test");
    let mut bad = Vec::new();
    for case in 0..32u32 {
        let [song, timer, light, files, compact] = std::array::from_fn(|i| case >> i & 1 != 0);
        let run = || -> Result<()> {
            let mut s = Settings::default();
            // As on his PC: the OLED care sheets are on unless the settings file says no.
            s.options.insert("oled_protection".into(), "1".into());
            s.compact = compact;
            if light {
                s.looks |= crate::LIGHT;
                s.live.light = true;
            }
            let mut data = Data::fixture(false);
            data.ac = true;
            if song {
                data.title = "One".into();
                data.artist = "Two".into();
            }
            let mut h = Interaction::default();
            if timer {
                h.activities
                    .request(glass_sys::live::Request::Timer(2), 100_000);
            }
            if files {
                h.activities.shelve(vec![dir.join("mine")], 1);
            }
            let (layout, node) = render(&ui, display.width, &s, &data, Time::SAMPLE, &h, 100_000)?;
            let mut w = Window::new(&ui, display, 76, layout, node, true)?;
            w.fx.apply(&mut w.host, None, &w.layout, &s, &data, &h)?;
            // Two screenshots, the second right behind the first.
            for (now, name) in [(110_000, "a.png"), (110_100, "b.png")] {
                let picture = Image {
                    width: 64,
                    height: 40,
                    pixels: vec![255; 64 * 40 * 4].into(),
                };
                h.activities.shot(dir.join(name), Some(picture), now, false);
                let (layout, node) = render(&ui, display.width, &s, &data, Time::SAMPLE, &h, now)?;
                let movement = redraw_motion(&s, &data, false, w.layout.music != layout.music);
                turn_cover(&mut w.host, 610, None, movement, node, movement)?;
                w.fx.apply(&mut w.host, Some(&w.layout), &layout, &s, &data, &h)?;
                w.layout = layout;
                w.regions()?;
                if h.activities.rim(now).is_some()
                    && let Some(motion) = crate::animations::edge_light(&s, &data)
                {
                    crate::animations::rim(&w.host, motion)?;
                }
                w.host.layer(draw::SHOT_PICTURE)?;
                let motion = resolve(&s, &data, Preset::Bouncy, "island");
                w.host.arrive(draw::SHOT_PICTURE, [0., 12.], motion)?;
            }
            Ok(())
        };
        if let Err(e) = run() {
            bad.push(format!("case {case:05b}: {e}"));
        }
    }
    assert!(bad.is_empty(), "{bad:#?}");
    Ok(())
}
#[test]
fn the_compact_bar_has_room_for_the_islands_words() -> Result<()> {
    let ui = Ui::new_proof()?;
    let mut bad = Vec::new();
    // (A song too; the last two have a button in the pill.)
    for compact in [true, false] {
        for name in ["timer", "timer.download", "headphones_out", "friday_ask"] {
            for song in [false, true] {
                let mut s = Settings::default();
                s.options.insert("oled_protection".into(), "1".into());
                s.compact = compact;
                let mut data = Data::fixture(false);
                if song {
                    data.title = "One".into();
                    data.artist = "Two".into();
                    data.playing = true;
                }
                let h = Interaction {
                    activities: activities::Deck::preview(name, 0),
                    ..Interaction::default()
                };
                // The preview timer runs 74 s: plain words, the large last ten, then its end.
                for now in [0, 60_000, 64_000, 65_500, 73_500, 74_500] {
                    let drawn = render(&ui, 1440, &s, &data, Time::SAMPLE, &h, now);
                    let shown = drawn.and_then(|(layout, node)| {
                        let display = Display {
                            width: 1440,
                            percent: 200,
                            pixels: 2880,
                            maximized: false,
                        };
                        Window::new(&ui, display, 76, layout, node, true)
                    });
                    if let Err(e) = shown {
                        bad.push(format!(
                            "compact={compact} {name} song={song} at {now}: {e}"
                        ));
                    }
                }
            }
        }
    }
    assert!(bad.is_empty(), "{bad:#?}");
    Ok(())
}
