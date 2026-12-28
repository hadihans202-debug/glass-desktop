//! The selected-text pill (Ctrl+Alt+X): five buttons beside the pointer for the words selected
//! in the app in front. The app keeps the keyboard and its selection. The words stay in memory
//! while the pill is up; nothing is logged or saved, and they leave the PC only on a click on
//! Search, Translate or Define.
use crate::{
    Result,
    pin::{plate, shut, theme, words},
};
use games_window::ui::Theme;
use glass_sys::{
    click_away, desktop, phone_qr, preview, search as shell,
    selection::{self, Selected},
};
use glass_ui::{Appear, Event, Host, Input, Kind, Motion, Node, Paint, Preset, Role, Ui};
use std::{
    sync::mpsc,
    time::{Duration, Instant},
};

/// Waits for the pill's window or the shell; true: something else wants the thread, close.
pub type Wait<'a> = dyn FnMut(Option<&Host>, Duration) -> crate::Result<bool> + 'a;

/// It leaves after this long without the pointer on it.
const REST: Duration = Duration::from_secs(8);
/// A short note ("Select some text first") stands this long.
const NOTE: Duration = Duration::from_millis(1500);
/// Windows drops the keys we send to an administrator's app: say what he can do instead.
const ADMIN_PASTE: &str = "Copied. This app runs as administrator: press Ctrl+V";
const ADMIN_COPY: &str = "This app runs as administrator. Copy it, then use Spotlight";
/// The tick after "Copy clean".
const TICK: Duration = Duration::from_millis(600);
/// The most that goes into the translate address.
const TRANSLATE: usize = 1500;

const ROOT: usize = 1;
const PLATE: usize = 2;
const HIGH: usize = 3;
const BUTTON: usize = 10;
const ICON: usize = 20;
const WORD: usize = 30;
const CARD: usize = 40;
const LINE: usize = 100;

const CELL: u32 = 64;
const PILL_W: u32 = 5 * CELL + 12;
const PILL_H: u32 = 52;
const QR: u32 = 200;
/// The QR picture in pixels (200 %), inside the white sheet's round edge.
const CODE_SIDE: u32 = (QR - 8) * 2;
/// The tallest card below the buttons, and so the window's height (the plate grows inside it).
const CARD_MOST: u32 = QR + 16;
const TALL: u32 = PILL_H + CARD_MOST;
/// From the pointer to the pill.
const GAP: f32 = 18.;

const COMES: Appear = Appear {
    scale: 0.92,
    ..Appear::ENTER
};
const LEAVES: Appear = Appear {
    scale: 0.96,
    ..Appear::EXIT
};

#[derive(Clone, Copy, PartialEq, Debug)]
enum Choice {
    Search,
    Translate,
    Define,
    Copy,
    Code,
}
impl Choice {
    fn face(self) -> (char, &'static str, &'static str) {
        match self {
            Choice::Search => ('\u{e721}', "Search", "Search"),
            Choice::Translate => ('\u{e8c1}', "Translate", "Translate"),
            Choice::Define => ('\u{e82d}', "Define", "Define"),
            Choice::Copy => ('\u{e8c8}', "Copy clean", "Copy clean"),
            Choice::Code => ('\u{ed14}', "QR code", "Make QR"),
        }
    }
}
/// Define knows one English word.
fn one_word(text: &str) -> bool {
    let word = text.trim();
    (1..=40).contains(&word.len())
        && word.starts_with(|c: char| c.is_ascii_alphabetic())
        && word
            .chars()
            .all(|c| c.is_ascii_alphabetic() || c == '-' || c == '\'')
}
/// The buttons, and whether each can be pressed. With "Web results" off the three that send the
/// words away are not there.
fn buttons(text: &str, web: bool) -> Vec<(Choice, bool)> {
    let text = text.trim();
    let mut all = vec![];
    if web {
        all.push((Choice::Search, !text.is_empty()));
        all.push((Choice::Translate, !text.is_empty()));
        all.push((Choice::Define, one_word(text)));
    }
    all.push((Choice::Copy, !text.is_empty()));
    all.push((Choice::Code, !text.is_empty() && phone_qr::fits(text)));
    all
}
/// Google Translate with these words; it picks the language to translate into from the browser.
fn translate(text: &str) -> String {
    let mut end = text.len().min(TRANSLATE);
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    format!(
        "https://translate.google.com/?sl=auto&text={}&op=translate",
        shell::escape(&text[..end])
    )
}
/// Words parted into lines no wider than the card: `wide` measures one line.
fn wrap(text: &str, most: usize, fits: impl Fn(&str) -> bool) -> Vec<String> {
    let mut lines: Vec<String> = vec![];
    for word in text.split_whitespace() {
        let full = lines.len() == most;
        match lines.last_mut() {
            Some(line) if fits(&format!("{line} {word}")) => {
                line.push(' ');
                line.push_str(word);
            }
            _ if full => {
                if let Some(line) = lines.last_mut() {
                    line.push('…');
                }
                break;
            }
            _ => lines.push(word.to_owned()),
        }
    }
    lines
}
/// Where the pill goes (pixels) for a pointer at `p` on `screen`: under it, or above it at the
/// bottom. The window is `TALL`; true: the card grows upward, the buttons stay at its bottom.
fn place(p: [i32; 2], screen: [i32; 4], scale: f32) -> ([i32; 2], bool) {
    let px = |v: f32| (v * scale).round() as i32;
    let [w, h, tall, gap, edge] = [PILL_W as f32, PILL_H as f32, TALL as f32, GAP, 8.].map(px);
    let [left, top, right, bottom] = [
        screen[0],
        screen[1],
        screen[0] + screen[2],
        screen[1] + screen[3],
    ];
    let x = (p[0] - w / 2).min(right - edge - w).max(left + edge);
    let y = if p[1] + gap + h + edge <= bottom {
        p[1] + gap
    } else {
        p[1] - gap - h
    };
    let up = y + tall + edge > bottom;
    ([x, if up { y + h - tall } else { y }.max(top)], up)
}

/// What the card under the buttons shows.
enum Card {
    Meaning(String, String, Vec<String>),
    Waiting,
    Code(Vec<u8>),
}
impl Card {
    /// A key per kind: a change of card is a new card that enters as one piece.
    fn key(&self) -> usize {
        match self {
            Card::Meaning(..) => CARD,
            Card::Waiting => CARD + 1,
            Card::Code(_) => CARD + 2,
        }
    }
    fn height(&self) -> u32 {
        match self {
            Card::Meaning(_, _, lines) => 56 + 18 * lines.len() as u32,
            Card::Waiting => 36,
            Card::Code(_) => CARD_MOST,
        }
        .min(CARD_MOST)
    }
}
/// The pill and, once asked, its card.
struct Look {
    buttons: Vec<(Choice, bool)>,
    card: Option<Card>,
    ticked: bool,
    up: bool,
    /// The button the light stands at.
    lit: usize,
}
impl Look {
    fn height(&self) -> u32 {
        PILL_H + self.card.as_ref().map_or(0, Card::height)
    }
    /// The plate inside the window (DIP).
    fn plate(&self) -> [u32; 4] {
        let h = self.height();
        [0, if self.up { TALL - h } else { 0 }, PILL_W, h]
    }
    fn draw(&self, ui: &Ui, t: &Theme) -> Result<Node> {
        let [_, top, w, h] = self.plate();
        let row = if self.up { h - PILL_H } else { 0 };
        let start = (PILL_W - self.buttons.len() as u32 * CELL) / 2;
        let high = Node::leaf(
            CELL,
            PILL_H - 8,
            Paint::Rect {
                argb: t.control,
                radius: 14.,
                border: None,
            },
        )?
        .keyed(HIGH)
        .entering(Appear::NONE);
        // The tree alone places the light, so a plate that grows upward takes it along.
        let mut inside = vec![(start + self.lit as u32 * CELL, row + 4, high)];
        for (i, (choice, on)) in self.buttons.iter().enumerate() {
            let (glyph, name, _) = choice.face();
            let ticked = self.ticked && *choice == Choice::Copy;
            let ink = if *on { t.ink } else { t.faint };
            let glyph = if ticked { '\u{e73e}' } else { glyph };
            let word = match choice {
                Choice::Copy => "Copy",
                Choice::Code if !on => "Too long",
                Choice::Code => "QR",
                _ => name,
            };
            let icon = ui.symbol(glyph, 15., ink)?;
            let text = words(ui, word, 11., 600, CELL - 4, ink)?;
            let centred = |n: &Node| CELL.saturating_sub(n.size().0) / 2;
            // A new key for the tick: it swaps in.
            let key = ICON + i + if ticked { 5 } else { 0 };
            let cell = Node::leaf(CELL, PILL_H - 8, Paint::Empty)?
                .keyed(BUTTON + i)
                .accessible(choice.face().2, Role::Button)
                .with_children(vec![
                    (centred(&icon), 6, icon.keyed(key)),
                    (centred(&text), 25, text.keyed(WORD + i)),
                ])?;
            inside.push((start + i as u32 * CELL, row + 4, cell));
        }
        if let Some(card) = &self.card {
            let at = if self.up { 0 } else { PILL_H };
            // A plate that grows upward carries the new card past the buttons: it waits.
            let delay = match card {
                _ if !self.up => 0.,
                Card::Waiting => 120.,
                _ => 250.,
            };
            let node = card_node(ui, t, card, self.up)?
                .keyed(card.key())
                .entering(Appear {
                    delay,
                    ..Appear::ENTER
                });
            inside.push((0, at, node));
        }
        let glass = plate(w, h, (PILL_H / 2) as f32, t, t.frosted)?
            .keyed(PLATE)
            .entering(Appear::NONE)
            .with_children(inside)?;
        Ok(Node::leaf(PILL_W, TALL, Paint::Empty)?
            .keyed(ROOT)
            .transparent()
            .with_children(vec![(0, top, glass)])?)
    }
}
fn card_node(ui: &Ui, t: &Theme, card: &Card, up: bool) -> Result<Node> {
    let h = card.height();
    let mut inside = vec![];
    match card {
        Card::Waiting => {
            let text = words(ui, "Looking up…", 13., 600, PILL_W - 32, t.muted)?;
            inside.push((16, 8, text.keyed(LINE)));
        }
        Card::Meaning(word, part, lines) => {
            let head = words(ui, word, 15., 700, PILL_W - 32, t.ink)?;
            let part = words(ui, part, 12., 500, PILL_W - 32, t.muted)?;
            inside.push((16, 4, head.keyed(LINE + 1)));
            inside.push((16, 26, part.keyed(LINE + 2)));
            for (i, line) in lines.iter().enumerate() {
                let line = words(ui, line, 13., 500, PILL_W - 24, t.ink)?;
                inside.push((16, 46 + 18 * i as u32, line.keyed(LINE + 3 + i)));
            }
        }
        Card::Code(bgra) => {
            let picture = Node::leaf(
                QR - 8,
                QR - 8,
                Paint::Image {
                    width: CODE_SIDE,
                    height: CODE_SIDE,
                    bgra: bgra.as_slice().into(),
                },
            )?;
            // An image has no corner radius: the white sheet under it has.
            let sheet = Node::leaf(
                QR,
                QR,
                Paint::Rect {
                    argb: 0xffffffff,
                    radius: 12.,
                    border: None,
                },
            )?
            .keyed(LINE + 20)
            .with_children(vec![(4, 4, picture)])?;
            // Clear of the plate's round top when the card is the top of the pill.
            inside.push(((PILL_W - QR) / 2, if up { 12 } else { 4 }, sheet));
        }
    }
    Ok(Node::leaf(PILL_W, h, Paint::Empty)?.with_children(inside)?)
}
/// A short note in a tiny pill.
fn note(ui: &Ui, t: &Theme, text: &str) -> Result<Node> {
    let text = words(ui, text, 13., 600, 420, t.ink)?;
    let (w, h) = text.size();
    let (w, h) = (w + 32, h + 18);
    let glass = plate(w, h, (h / 2) as f32, t, t.frosted)?
        .keyed(PLATE)
        .entering(Appear::NONE)
        .with_children(vec![(16, 9, text.keyed(LINE))])?;
    Ok(Node::leaf(w, h, Paint::Empty)?
        .keyed(ROOT)
        .transparent()
        .with_children(vec![(0, 0, glass)])?)
}
fn motion(prefs: &str) -> Motion {
    Motion::current(Preset::Snappy, "pill", |k| {
        glass_sys::quick::value(prefs, k)
    })
}
fn leave(host: &mut Host, input: &mut Input, m: Motion) -> Result<()> {
    let done = host.batched(|h| h.transition(PLATE, LEAVES, true, m))?;
    crate::settle(host, input, done)
}
/// The note under the pointer for a moment. Never over a game.
fn stand(
    ui: &Ui,
    t: &Theme,
    text: &str,
    stands: Duration,
    m: Motion,
    wait: &mut Wait,
) -> Result<()> {
    let mut full = desktop::Fullscreen::default();
    let Some((at, screen)) = shell::pointer() else {
        return Ok(());
    };
    if shut(&mut full) {
        return Ok(());
    }
    let tree = note(ui, t, text)?;
    let (w, _) = tree.size();
    let mut host = ui.host(Kind::Bar, &tree, 0, false)?;
    let x = at[0] - (w as f32 * host.scale() / 2.) as i32;
    host.place(
        [
            x.max(screen[0])
                .min(screen[0] + screen[2] - (w as f32 * host.scale()) as i32),
            (at[1] + (GAP * host.scale()) as i32).min(screen[1] + screen[3] - 100),
        ],
        0.,
        0,
    )?;
    host.transition(PLATE, COMES, false, m)?;
    host.show_inactive()?;
    let mut input = Input::default();
    let until = Instant::now() + stands;
    while Instant::now() < until && !shut(&mut full) {
        while input.poll(&mut host, &[])?.is_some() {}
        if wait(Some(&host), until.saturating_duration_since(Instant::now()))? {
            break;
        }
    }
    leave(&mut host, &mut input, m)
}
/// The same small note for the other new windows (a pin that cannot be made).
pub(crate) fn notice(ui: &Ui, text: &str, prefs: &str, wait: &mut Wait) -> Result<()> {
    let Some((at, _)) = shell::pointer() else {
        return Ok(());
    };
    let t = theme([at[0] - 160, at[1], 320, 100], prefs);
    stand(ui, &t, text, NOTE * 2, motion(prefs), wait)
}

/// Spotlight could not paste: the words are on the clipboard. Runs on the caller's worker thread.
pub(crate) fn say_admin_paste() {
    let say = || -> Result<()> {
        let _com = glass_sys::status::Worker::new()?;
        let ui = Ui::new()?;
        let prefs = glass_sys::settings_text();
        notice(&ui, ADMIN_PASTE, &prefs, &mut |host, wait| {
            Input::wait_events(host, &[], wait)?;
            Ok(false)
        })
    };
    if let Err(e) = say() {
        crate::log_error(&["--say-admin-paste".into()], &*e);
    }
}
/// The note when there are no words, and how long it stands.
fn no_words(selected: &Selected) -> (&'static str, Duration) {
    match selected {
        Selected::Admin => (ADMIN_COPY, NOTE * 2),
        Selected::Hidden => (
            "This app hides its text. Copy it, then use Spotlight",
            NOTE * 2,
        ),
        _ => ("Select some text first", NOTE),
    }
}

/// Shows the pill for the selected text until it is done.
pub fn show(ui: &Ui, wait: &mut Wait) -> Result<()> {
    // Before anything of ours is on screen, and on a worker: it may press a copy key.
    let selected = std::thread::spawn(selection::read)
        .join()
        .unwrap_or(Selected::Nothing);
    let mut full = desktop::Fullscreen::default();
    let Some((at, screen)) = shell::pointer() else {
        return Ok(());
    };
    if selected == Selected::Password || shut(&mut full) {
        return Ok(());
    }
    let prefs = glass_sys::settings_text();
    let m = motion(&prefs);
    let t = theme([at[0] - 160, at[1], 320, 100], &prefs);
    let Selected::Words(text) = selected else {
        let (text, stands) = no_words(&selected);
        return stand(ui, &t, text, stands, m, wait);
    };
    let text = selection::clean(&text);
    if text.is_empty() {
        return Ok(());
    }
    let web = !matches!(
        glass_sys::quick::value(&prefs, "spotlight_web"),
        Some("0" | "false" | "off")
    );
    let mut look = Look {
        buttons: buttons(&text, web),
        card: None,
        ticked: false,
        up: false,
        lit: 0,
    };
    let mut host = ui.host(Kind::Bar, &look.draw(ui, &t)?, 0, false)?;
    host.place(at, 0., 0)?;
    host.sync_dpi()?;
    let (origin, up) = place(at, screen, host.scale());
    look.up = up;
    host.set_tree(look.draw(ui, &t)?)?;
    host.place(origin, 0., 0)?;
    host.hit_area(&[look.plate()])?;
    // Marks the light as moved by this surface, so a press on the plate does not shrink the
    // whole pill. The mark stays on the layer.
    glass_ui::Transform::new(host.layer(HIGH)?)?;
    let mut shown = false;
    host.seed(HIGH, 1., 0.)?;
    host.transition(PLATE, COMES, false, m)?;
    let mut input = Input::default();
    input.report_moves(true);
    host.show_inactive()?;
    // A press anywhere else, or another app coming to the front, ends it.
    let outside = click_away::Watcher::new(preview::wake());
    outside.watch(Some(host.hwnd().0 as isize));
    let _events = desktop::WindowEvents::watch_stacking()?;
    let mut front = glass_ui::Front::default();
    front.switched();
    let (answer, answers) = mpsc::channel();
    let targets: Vec<usize> = std::iter::once(PLATE)
        .chain(
            look.buttons
                .iter()
                .enumerate()
                .filter(|(_, b)| b.1)
                .map(|(i, _)| BUTTON + i),
        )
        .collect();
    let mut until = Some(Instant::now() + REST);
    let mut done: Option<Instant> = None;
    let mut widest = look.height();
    let mut grew: Option<Instant> = None;
    loop {
        let event = input.poll(&mut host, &targets)?;
        let now = Instant::now();
        if outside.pressed()
            || front.switched()
            || shut(&mut full)
            || done.or(until).is_some_and(|at| now >= at)
        {
            break;
        }
        let mut next = None;
        match event {
            Some(Event::Hover(over)) => {
                until = over.is_none().then(|| now + REST);
                let lit = over.and_then(|id| id.checked_sub(BUTTON));
                shown = lit.is_some_and(|i| i < look.buttons.len());
                if let Some(i) = lit.filter(|_| shown) {
                    look.lit = i;
                    // While the pill still grows the light travels with it, on its spring.
                    let growing = grew.is_some_and(|at| now < at + Duration::from_millis(400));
                    let preset = if growing { Preset::Smooth } else { m.preset };
                    host.animate_tree(look.draw(ui, &t)?, Motion { preset, ..m })?;
                }
                host.ease(
                    HIGH,
                    "Opacity",
                    if shown { 1. } else { 0. },
                    if shown { 100. } else { 200. },
                    glass_ui::Curve::Out,
                    m,
                )?;
                continue;
            }
            Some(Event::Activate(id)) if done.is_none() => {
                let chosen = id.checked_sub(BUTTON).and_then(|i| look.buttons.get(i));
                match chosen.filter(|b| b.1).map(|b| b.0) {
                    Some(Choice::Search) => {
                        shell::open_url(&spotlight::google(&text));
                        break;
                    }
                    Some(Choice::Translate) => {
                        shell::open_url(&translate(&text));
                        break;
                    }
                    Some(Choice::Define) => {
                        next = Some(Card::Waiting);
                        let (word, answer, wake) =
                            (text.trim().to_owned(), answer.clone(), preview::wake());
                        std::thread::spawn(move || {
                            let _ = answer.send(shell::define(&word));
                            wake();
                        });
                    }
                    Some(Choice::Copy) => {
                        if !glass_sys::app_actions::copy_text(&text) {
                            continue;
                        }
                        look.ticked = true;
                        done = Some(now + TICK);
                        host.animate_tree(look.draw(ui, &t)?, m)?;
                        continue;
                    }
                    Some(Choice::Code) => {
                        next = phone_qr::encode(&text).map(|c| Card::Code(c.picture(CODE_SIDE)));
                    }
                    None => continue,
                }
            }
            Some(_) => continue,
            None => {}
        }
        if let Ok(meaning) = answers.try_recv()
            && matches!(look.card, Some(Card::Waiting))
        {
            let (part, meaning) = match meaning {
                Some((meaning, part)) => (part, meaning),
                None => (String::new(), "No meaning found".into()),
            };
            let fits = |line: &str| {
                words(ui, line, 13., 500, 4000, t.ink).is_ok_and(|n| n.size().0 <= PILL_W - 32)
            };
            let lines = wrap(&meaning, 6, fits);
            next = Some(Card::Meaning(text.trim().to_owned(), part, lines));
        }
        if let Some(card) = next {
            look.card = Some(card);
            // The region holds the taller of the two while one card gives way to the other.
            widest = widest.max(look.height());
            let top = if look.up { TALL - widest } else { 0 };
            host.hit_area(&[[0, top, PILL_W, widest]])?;
            let soft = Motion {
                preset: Preset::Smooth,
                ..m
            };
            host.animate_tree(look.draw(ui, &t)?, soft)?;
            grew = Some(now);
            // Reduce motion fades a moved layer back in: the light nobody points at stays out.
            if !shown {
                host.ease(HIGH, "Opacity", 0., 200., glass_ui::Curve::Out, m)?;
            }
            continue;
        }
        let left = done
            .or(until)
            .map_or(Duration::MAX, |at| at.saturating_duration_since(now));
        if wait(Some(&host), left)? {
            break;
        }
    }
    drop(outside);
    leave(&mut host, &mut input, m)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn on(text: &str, web: bool) -> Vec<(Choice, bool)> {
        buttons(text, web)
    }
    #[test]
    fn the_buttons_that_can_be_pressed() {
        use Choice::*;
        assert_eq!(
            on("apple", true),
            [
                (Search, true),
                (Translate, true),
                (Define, true),
                (Copy, true),
                (Code, true)
            ]
        );
        assert_eq!(on("two words", true)[2], (Define, false));
        assert_eq!(on("apple", false), [(Copy, true), (Code, true)]);
        assert_eq!(on(&"a".repeat(214), false), [(Copy, true), (Code, false)]);
        assert!(on(&"a".repeat(213), false)[1].1);
        assert!(on("  ", true).iter().all(|b| !b.1));
        assert!(!one_word("x1") && !one_word("-a") && one_word("don't") && one_word("well-known"));
    }
    #[test]
    fn the_translate_address_is_escaped_and_short() {
        assert_eq!(
            translate("a b&c=d"),
            "https://translate.google.com/?sl=auto&text=a%20b%26c%3Dd&op=translate"
        );
        // Cut on a whole letter.
        let long = translate(&"é".repeat(2000));
        assert_eq!(long.matches("%C3%A9").count(), TRANSLATE / 2);
    }
    #[test]
    fn long_meanings_are_parted_into_lines() {
        let fits = |line: &str| line.len() <= 9;
        assert_eq!(
            wrap("one two three four", 6, fits),
            ["one two", "three", "four"]
        );
        assert_eq!(wrap("one two three four", 2, fits), ["one two", "three…"]);
        assert!(wrap("", 6, fits).is_empty());
    }
    #[test]
    fn the_pill_stays_on_the_screen_and_grows_the_way_there_is_room() {
        let screen = [0, 0, 2880, 1800];
        for x in (0..=2880).step_by(160) {
            for y in (0..=1800).step_by(90) {
                let (at, up) = place([x, y], screen, 2.);
                let row = at[1] + if up { 2 * (TALL - PILL_H) as i32 } else { 0 };
                assert!(at[0] >= 16 && at[0] + 2 * PILL_W as i32 <= 2864, "{x} {y}");
                assert!(at[1] >= 0 && row + 2 * PILL_H as i32 <= 1800, "{x} {y}");
                assert!(!(row..row + 2 * PILL_H as i32).contains(&y) || y < 2 * GAP as i32 + 8);
                assert!(
                    at[1] + 2 * TALL as i32 <= 1800 + 2 * TALL as i32
                        && (up || at[1] + 2 * TALL as i32 <= 1800)
                );
            }
        }
    }
    #[test]
    fn an_administrators_app_is_named_and_the_note_is_not_cut() -> Result<()> {
        assert_eq!(no_words(&Selected::Admin), (ADMIN_COPY, NOTE * 2));
        assert_eq!(
            no_words(&Selected::Nothing),
            ("Select some text first", NOTE)
        );
        let ui = Ui::new_proof()?;
        // 420 is the note's room.
        for text in [ADMIN_PASTE, ADMIN_COPY] {
            let (wide, _) = words(&ui, text, 13., 600, 1000, 0)?.size();
            assert!(wide <= 420, "{text}: {wide}");
        }
        Ok(())
    }
    /// No window: the pill and each card drawn off screen.
    #[test]
    fn the_pill_and_its_cards_draw() -> Result<()> {
        let ui = Ui::new_proof()?;
        for (name, tone) in [("dark", 0x182233), ("light", 0xf0f0f0)] {
            let t = Theme::new(tone, 0, false);
            let code =
                phone_qr::encode("https://example.com").map(|c| Card::Code(c.picture(CODE_SIDE)));
            let meaning = Card::Meaning(
                "glass".into(),
                "noun".into(),
                vec!["A hard clear stuff".into(), "made from sand.".into()],
            );
            for (i, card) in [None, Some(meaning), code, Some(Card::Waiting)]
                .into_iter()
                .enumerate()
            {
                let up = i == 2;
                let look = Look {
                    buttons: buttons("glass", i != 3),
                    card,
                    ticked: i == 1,
                    up,
                    lit: 0,
                };
                let tree = look.draw(&ui, &t)?;
                let [_, y, w, h] = look.plate();
                assert_eq!(tree.rect_of(PLATE), Some([0, y, w, h]));
                assert!(y + h <= TALL);
                crate::pin::picture_file(&ui, &tree, &format!("pill-{name}-{i}"))?;
                // The engine presses the buttons.
                let host = ui.host(Kind::Bar, &tree, 0, false)?;
                assert!(matches!(
                    host.feedback(BUTTON),
                    glass_ui::Feedback::Engine(_)
                ));
            }
            let tree = note(&ui, &t, "Select some text first")?;
            crate::pin::picture_file(&ui, &tree, &format!("pill-{name}-note"))?;
        }
        // It never takes the keyboard from the app.
        let source = include_str!("pill.rs");
        let body = &source[..source.find("#[cfg(test)]").expect("tests")];
        assert!(body.contains("Kind::Bar") && !body.contains("show_menu"));
        Ok(())
    }
    fn code() -> Result<Card> {
        let code = phone_qr::encode("https://example.com").ok_or("a code")?;
        Ok(Card::Code(code.picture(CODE_SIDE)))
    }
    fn upward(buttons: Vec<(Choice, bool)>, card: Option<Card>, lit: usize) -> Look {
        Look {
            buttons,
            card,
            ticked: false,
            up: true,
            lit,
        }
    }
    fn find(n: &Node, key: usize) -> Option<&Node> {
        if n.key() == Some(key) {
            return Some(n);
        }
        n.children().iter().find_map(|c| find(c, key))
    }
    /// B110: the light's place is the lit button's, also when the pill has grown upward.
    #[test]
    fn the_light_stays_on_the_lit_button() -> Result<()> {
        let ui = Ui::new_proof()?;
        let t = Theme::new(0x182233, 0, false);
        for (web, lit) in [(true, 4), (false, 1)] {
            let mut look = upward(buttons("glass", web), None, lit);
            for card in [None, Some(code()?)] {
                look.card = card;
                let tree = look.draw(&ui, &t)?;
                assert!(tree.rect_of(HIGH).is_some());
                assert_eq!(tree.rect_of(HIGH), tree.rect_of(BUTTON + lit));
            }
        }
        Ok(())
    }
    /// B110: the hover picks the lit button in the drawing and never moves the light itself.
    #[test]
    fn a_hover_moves_the_light_through_the_drawing() {
        let source = include_str!("pill.rs");
        let body = &source[..source.find("#[cfg(test)]").expect("tests")];
        assert!(body.contains("look.lit = i;") && !body.contains("high.target("));
    }
    /// B112: a white sheet with round corners, clear of the plate's top.
    #[test]
    fn the_code_has_a_round_white_sheet() -> Result<()> {
        let ui = Ui::new_proof()?;
        let t = Theme::new(0x182233, 0, false);
        let card = code()?;
        let key = card.key();
        let tree = upward(buttons("glass", true), Some(card), 0).draw(&ui, &t)?;
        let sheet = find(&tree, LINE + 20).ok_or("the sheet")?;
        assert!(matches!(sheet.paint(), Paint::Rect { radius, .. } if *radius == 12.));
        let [x, y, ..] = tree.rect_of(LINE + 20).ok_or("its place")?;
        assert!(y - tree.rect_of(key).ok_or("the card")?[1] >= 12);
        let pixels = ui.offscreen(&tree, 200)?;
        let wide = tree.size().0 as usize * 2;
        let white = |x: u32, y: u32| {
            let at = (y as usize * wide + x as usize) * 4;
            pixels[at..at + 3].iter().all(|v| *v > 240)
        };
        assert!(!white(2 * x, 2 * y), "the corner is round");
        assert!(white(2 * x + QR, 2 * y + 1), "the edge is white");
        crate::pin::picture_file(&ui, &tree, "pill-code-up")?;
        Ok(())
    }
    /// B111: the code of a pill that grows upward never crosses the buttons' words.
    #[test]
    fn the_code_never_covers_the_words_on_its_way_up() -> Result<()> {
        let ui = Ui::new_proof()?;
        let t = Theme::new(0xf0f0f0, 0, false);
        let m = Motion::resolve(Preset::Smooth, "pill", |_| None, true, false, false);
        let mut look = upward(buttons("glass", true), None, 0);
        let mut host = ui.host(Kind::Bar, &look.draw(&ui, &t)?, 100, false)?;
        host.seed(HIGH, 1., 0.)?;
        let mut o = glass_ui::diagnostics::Observer::proof(&host)?;
        let mut film = |ms: u64| -> Result<(u32, Vec<Vec<u8>>)> {
            let (start, mut wide, mut out) = (Instant::now(), 0, vec![]);
            while start.elapsed() < Duration::from_millis(ms) {
                Input::pump(&mut [])?;
                glass_ui::flush_frame()?;
                o.inspect_fading(None, |w, _, px| {
                    wide = w;
                    out.push(px.to_vec());
                })?;
            }
            Ok((wide, out))
        };
        film(400)?;
        look.card = Some(code()?);
        host.animate_tree(look.draw(&ui, &t)?, m)?;
        let (wide, frames) = film(900)?;
        assert_eq!(wide, PILL_W);
        let last = frames.last().ok_or("a frame")?;
        let at = |x: u32, y: u32| ((y * wide + x) * 4 + 1) as usize;
        let band: Vec<usize> = (TALL - 27..TALL - 12)
            .flat_map(|y| (72..260).map(move |x| at(x, y)))
            .collect();
        let worst = frames
            .iter()
            .map(|f| {
                band.iter()
                    .filter(|&&i| f[i].abs_diff(last[i]) > 60)
                    .count()
            })
            .max();
        assert!(frames.len() > 10 && worst == Some(0), "{worst:?}");
        // The black code stands above the words.
        let black = (20..200)
            .flat_map(|y| (70..262).map(move |x| at(x, y)))
            .filter(|&i| last[i] < 40)
            .count();
        assert!(black > 2000, "{black}");
        if let Some(dir) = std::env::var_os("GLASS_SHOTS") {
            let path = std::path::Path::new(&dir).join("pill-code-grown.png");
            glass_ui::diagnostics::png(&path, PILL_W, TALL, last.clone())?;
        }
        Ok(())
    }
}
