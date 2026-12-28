//! The text lens (Spotlight, "text lens"): a glass plate that is dragged over anything on the
//! screen and reads the words under it, in place, large and clean. Words in another script also
//! get a line that says how they sound; that is not a translation. The read stays in memory, the
//! lens is left out of every screen read, and nothing leaves the PC: "Translate" only copies the
//! words and opens an empty Google Translate page.
use crate::{
    Result,
    pin::{plate, shut, theme, words},
};
use games_window::ui::Theme;
use glass_sys::{desktop, file_tools, preview, roman, screen, search as shell};
use glass_ui::{Appear, Event, Input, Kind, Motion, Node, Paint, Preset, Role, Ui};
use std::{
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    time::{Duration, Instant},
};

const ROOT: usize = 1;
/// Follows the pointer while dragged.
const GROUP: usize = 2;
const LOOK: usize = 3;
const LENS: usize = 4;
const BAR: usize = 5;
const FROST: usize = 6;
const NOTE: usize = 7;
const COPY: usize = 10;
const TRANSLATE: usize = 11;
const CLOSE: usize = 12;
const LINE: usize = 100;

const W: u32 = 440;
const H: u32 = 170;
const BAR_W: u32 = 232;
const BAR_H: u32 = 34;
const TALL: u32 = H + 6 + BAR_H;
/// Let go, and after this long it reads.
const PAUSE: Duration = Duration::from_millis(250);
/// Two clicks this close read again.
const TWICE: Duration = Duration::from_millis(500);
/// Always this, with none of the words in it.
const PAGE: &str = "https://translate.google.com/";

const COMES: Appear = Appear {
    ms: 180.,
    scale: 0.7,
    ..Appear::ENTER
};
const LEAVES: Appear = Appear {
    ms: 150.,
    scale: 0.8,
    ..Appear::EXIT
};

/// A line's words, its place in the read picture (pixels) and, for another script, how it sounds.
struct Line {
    text: String,
    at: [i32; 4],
    said: Option<String>,
}
/// What one read found. None: not allowed now.
type Read = Option<std::result::Result<Vec<Line>, ()>>;

/// Letters of another script than Latin: they get the second line.
fn foreign(text: &str) -> bool {
    text.chars()
        .any(|c| c.is_alphabetic() && c >= '\u{370}' && !('\u{1e00}'..='\u{1eff}').contains(&c))
}
/// Places lines from the top down: each at its own spot, moved down where it would touch one
/// already there, and left out once the lens is full. `boxes` are x, y, width, height in DIP.
fn arrange(boxes: &[[u32; 4]]) -> Vec<Option<[u32; 2]>> {
    let mut order: Vec<usize> = (0..boxes.len()).collect();
    order.sort_by_key(|&i| (boxes[i][1], boxes[i][0]));
    let mut placed: Vec<[u32; 4]> = vec![];
    let mut out = vec![None; boxes.len()];
    for i in order {
        let [x, y, w, h] = boxes[i];
        let w = w.min(W - 16);
        let x = x.min(W - 8 - w).max(8);
        let mut y = y.max(4);
        while let Some(over) = placed
            .iter()
            .find(|p| x < p[0] + p[2] && p[0] < x + w && y < p[1] + p[3] && p[1] < y + h)
        {
            y = over[1] + over[3];
        }
        if y + h <= H - 4 {
            placed.push([x, y, w, h]);
            out[i] = Some([x, y]);
        }
    }
    out
}

/// What stands on the lens.
enum Shows {
    Clear,
    Lines(Vec<Line>),
    Note(&'static str),
}
struct Look {
    shows: Shows,
    /// Each read's words have keys of their own, so old ones leave as new ones come.
    generation: usize,
    /// Read pixels per DIP, and where the read picture starts in the lens (DIP).
    scale: f32,
    offset: [f32; 2],
}
impl Look {
    fn lines(&self, ui: &Ui, t: &Theme, lines: &[Line]) -> Result<Vec<(u32, u32, Node)>> {
        let mut made = vec![];
        for line in lines {
            let [l, top, _, b] = line.at.map(|v| v as f32 / self.scale);
            let size = ((b - top) * 0.75).clamp(11., 28.).round();
            let main = words(ui, &line.text, size, 600, W - 16, t.ink)?;
            let said = line
                .said
                .as_deref()
                .map(|s| words(ui, s, 11., 500, W - 16, t.muted))
                .transpose()?;
            let (mw, mh) = main.size();
            let (sw, sh) = said.as_ref().map_or((0, 0), Node::size);
            let at = [l + self.offset[0], top + self.offset[1]].map(|v| v.max(0.) as u32);
            made.push(([at[0], at[1], mw.max(sw), mh + sh], main, said, mh));
        }
        let boxes: Vec<[u32; 4]> = made.iter().map(|m| m.0).collect();
        let mut out = vec![];
        let mut step = 0;
        for (i, (place, (bx, main, said, mh))) in arrange(&boxes).into_iter().zip(made).enumerate()
        {
            let Some([x, y]) = place else { continue };
            let group = Node::leaf(bx[2].max(1), bx[3].max(1), Paint::Empty)?;
            let mut inside = vec![(0, 0, main)];
            if let Some(said) = said {
                inside.push((0, mh, said));
            }
            let comes = Appear {
                delay: 30. * step.min(7) as f32,
                offset: [0., 4.],
                scale: 1.,
                ..Appear::ENTER
            };
            step += 1;
            out.push((
                x,
                y,
                group
                    .with_children(inside)?
                    .keyed(LINE + self.generation * 1000 + i)
                    .entering(comes),
            ));
        }
        Ok(out)
    }
    fn draw(&self, ui: &Ui, t: &Theme, size: [u32; 2], said: &str) -> Result<Node> {
        let mut inside = vec![];
        if !matches!(self.shows, Shows::Clear) {
            inside.push((0, 0, plate(W, H, 22., t, true)?.keyed(FROST)));
        }
        match &self.shows {
            Shows::Clear => {}
            Shows::Lines(lines) => inside.extend(self.lines(ui, t, lines)?),
            Shows::Note(text) => {
                let text = words(ui, text, 15., 600, W - 24, t.ink)?;
                let (w, h) = text.size();
                inside.push((
                    W.saturating_sub(w) / 2,
                    H.saturating_sub(h) / 2,
                    text.keyed(NOTE + self.generation * 1000),
                ));
            }
        }
        let lens = plate(W, H, 22., t, t.frosted)?
            .keyed(LENS)
            .accessible(
                "Text lens: drag it, double-click to read again",
                Role::Button,
            )
            .with_children(inside)?;
        let mut bar = vec![];
        if said.is_empty() {
            for (i, (key, label)) in [(COPY, "Copy"), (TRANSLATE, "Translate"), (CLOSE, "Close")]
                .into_iter()
                .enumerate()
            {
                let text = words(ui, label, 12., 600, 72, t.ink)?;
                let (w, h) = text.size();
                let button = Node::leaf(
                    72,
                    26,
                    Paint::Rect {
                        argb: t.control,
                        radius: 13.,
                        border: None,
                    },
                )?
                .keyed(key)
                .accessible(label, Role::Button)
                .with_children(vec![(
                    72u32.saturating_sub(w) / 2,
                    26u32.saturating_sub(h) / 2,
                    text,
                )])?;
                bar.push((4 + i as u32 * 76, 4, button));
            }
        } else {
            let text = words(ui, said, 12., 600, BAR_W - 16, t.ink)?;
            let (w, h) = text.size();
            bar.push((
                BAR_W.saturating_sub(w) / 2,
                BAR_H.saturating_sub(h) / 2,
                text.keyed(NOTE + 1),
            ));
        }
        let bar = plate(BAR_W, BAR_H, 17., t, t.frosted)?
            .keyed(BAR)
            .with_children(bar)?;
        let look = Node::leaf(W, TALL, Paint::Empty)?
            .keyed(LOOK)
            .entering(Appear::NONE)
            .with_children(vec![(0, 0, lens), ((W - BAR_W) / 2, H + 6, bar)])?;
        let group = Node::leaf(W, TALL, Paint::Empty)?
            .keyed(GROUP)
            .entering(Appear::NONE)
            .with_children(vec![(0, 0, look)])?;
        Ok(Node::leaf(size[0], size[1], Paint::Empty)?
            .keyed(ROOT)
            .transparent()
            .with_children(vec![(0, 0, group)])?)
    }
}

/// Where the lens and its buttons take clicks (window DIP) for a lens at `p`.
fn areas(p: [f32; 2]) -> [(usize, [u32; 4]); 4] {
    let [x, y] = p.map(|v| v.max(0.) as u32);
    let button = |i: u32| [x + (W - BAR_W) / 2 + 4 + i * 76, y + H + 10, 72, 26];
    [
        (COPY, button(0)),
        (TRANSLATE, button(1)),
        (CLOSE, button(2)),
        (LENS, [x, y, W, H]),
    ]
}
/// The lens stands: the window's region (the page below has the rest) and the hit test follow
/// it there. The group moves by a transform, which the tree's own hit test does not see.
fn rest(host: &glass_ui::Host, p: [f32; 2]) -> Result<()> {
    let [x, y] = p.map(|v| v.max(0.) as u32);
    host.hit_area(&[[x, y, W, H], [x + (W - BAR_W) / 2, y + H + 6, BAR_W, BAR_H]])?;
    host.regions(&areas(p))?;
    Ok(())
}
/// The part of the lens rectangle (pixels) that lies on the screens: left, top, width, height.
fn on_screen([x, y, w, h]: [i32; 4], [sx, sy, sw, sh]: [i32; 4]) -> [i32; 4] {
    let (l, t) = (x.max(sx), y.max(sy));
    [l, t, (x + w).min(sx + sw) - l, (y + h).min(sy + sh) - t]
}
/// Asks to the reader (generation, rectangle) and its answers.
type Ask = mpsc::Sender<(usize, [i32; 4])>;
type Answers = mpsc::Receiver<(usize, Read)>;
/// Reads on a thread of its own, always the newest place, nothing while none is asked.
fn reader<R: FnMut([i32; 4]) -> Read>(
    make: impl FnOnce() -> R + Send + 'static,
    wake: impl Fn() + Send + 'static,
) -> (Ask, Answers) {
    let (ask, asked) = mpsc::channel::<(usize, [i32; 4])>();
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        let mut read = make();
        while let Ok(one) = asked.recv() {
            let (generation, rect) = asked.try_iter().last().unwrap_or(one);
            if tx.send((generation, read(rect))).is_err() {
                return;
            }
            wake();
        }
    });
    (ask, rx)
}
/// The words under `rect`, through the screen's privacy guard.
fn read_screen() -> impl FnMut([i32; 4]) -> Read {
    let mut eye = shell::Eye::default();
    let mut roman = None;
    move |rect| {
        let mut pixels = eye.area(rect)?;
        let found = file_tools::lines(&pixels, (rect[2] as u32, rect[3] as u32));
        pixels.fill(0);
        Some(
            found
                .map(|lines| {
                    lines
                        .into_iter()
                        .map(|l| {
                            let said = foreign(&l.text)
                                .then(|| {
                                    roman
                                        .get_or_insert_with(roman::Roman::open)
                                        .as_mut()?
                                        .convert(&l.text)
                                })
                                .flatten()
                                .filter(|s| *s != l.text);
                            Line {
                                text: l.text,
                                at: l.at,
                                said,
                            }
                        })
                        .collect()
                })
                .map_err(|_| ()),
        )
    }
}

/// "Paste it there" is said once a run.
static TOLD: AtomicBool = AtomicBool::new(false);

/// Runs the lens until it is closed. On Spotlight's thread, once its glass is parked; never over
/// a game, a full-screen video or a shared screen.
pub fn run(ui: &Ui, watch: &preview::Surface) -> Result<()> {
    let mut full = desktop::Fullscreen::default();
    if shut(&mut full) || screen::off() {
        return Ok(());
    }
    let Some((at, under)) = shell::pointer() else {
        return Ok(());
    };
    let all = shell::all_screens();
    let prefs = glass_sys::settings_text();
    let m = Motion::current(Preset::Snappy, "lens", |k| {
        glass_sys::quick::value(&prefs, k)
    });
    let t = theme([at[0] - 200, at[1] - 100, 400, 200], &prefs);
    let room = |s: f32| [all[2], all[3]].map(|v| (v as f32 / s).ceil() as u32);
    let mut look = Look {
        shows: Shows::Clear,
        generation: 0,
        scale: 1.,
        offset: [0.; 2],
    };
    let mut size = room(preview::display().percent as f32 / 100.);
    let mut host = ui.host(Kind::Popup, &look.draw(ui, &t, size, "")?, 0, false)?;
    host.place([all[0], all[1]], 0., 0)?;
    host.sync_dpi()?;
    if room(host.scale()) != size {
        size = room(host.scale());
        host.set_tree(look.draw(ui, &t, size, "")?)?;
    }
    // It must never read itself: without this it does not open.
    if !shell::keep_from_captures(host.hwnd(), true) {
        return Ok(());
    }
    let scale = host.scale();
    look.scale = scale;
    // Held on the screen the pointer is on (window DIP).
    let held = |p: [f32; 2], screen: [i32; 4]| {
        [0, 1].map(|i| {
            let lo = (screen[i] - all[i]) as f32 / scale;
            let side = [W, TALL][i] as f32;
            let hi = lo + screen[i + 2] as f32 / scale - side;
            p[i].min(hi - 4.).max(lo + 4.)
        })
    };
    let pointer = [0, 1].map(|i| (at[i] - all[i]) as f32 / scale);
    let mut spot = held([pointer[0] + 16., pointer[1] + 16.], under);
    let mut follow = glass_ui::Transform::new(host.layer(GROUP)?)?;
    let still = Motion { instant: true, ..m };
    follow.target(spot.map(|v| v * scale), [1.; 2], still)?;
    rest(&host, spot)?;
    host.transition(LOOK, COMES, false, m)?;
    let mut input = Input::default();
    // Keys, for Esc; the page below may take them back and the lens stays.
    let _focus = host.show_menu()?;
    let _events = desktop::WindowEvents::watch_stacking()?;
    let (ask, answers) = reader(read_screen, preview::wake());
    let mut due = Some(Instant::now() + PAUSE);
    let mut grab: Option<[f32; 2]> = None;
    let mut dragged = false;
    let mut clicked: Option<Instant> = None;
    let mut said: Option<Instant> = None;
    const TARGETS: [usize; 4] = [LENS, COPY, TRANSLATE, CLOSE];
    macro_rules! show {
        ($said:expr) => {
            host.animate_tree(look.draw(ui, &t, size, $said)?, m)?
        };
    }
    loop {
        let event = input.poll(&mut host, &TARGETS)?;
        if watch.stopped() {
            return Ok(());
        }
        if watch.requested() {
            // Spotlight's own key: it opens again right after this.
            watch.again();
            break;
        }
        if shut(&mut full) || screen::off() {
            break;
        }
        match event {
            Some(Event::Close | Event::Context(_) | Event::Activate(CLOSE)) => break,
            Some(Event::Press(LENS)) => {
                let p = input.position();
                grab = Some([p[0] - spot[0], p[1] - spot[1]]);
                dragged = false;
                continue;
            }
            Some(Event::Drag(LENS, ..)) => {
                let Some(from) = grab else { continue };
                if !std::mem::replace(&mut dragged, true) {
                    // The words leave, the glass turns clear, nothing is read on the way.
                    look.generation += 1;
                    look.shows = Shows::Clear;
                    due = None;
                    said = None;
                    host.hit_area(&[])?;
                    host.clear_lens();
                    show!("");
                }
                let p = input.position();
                let under = shell::pointer().map_or(under, |p| p.1);
                spot = held([p[0] - from[0], p[1] - from[1]], under);
                let press = Motion {
                    preset: Preset::Press,
                    ..m
                };
                follow.target(spot.map(|v| v * scale), [1.; 2], press)?;
                continue;
            }
            Some(Event::Release(LENS) | Event::Activate(LENS) | Event::Cancel) => {
                if grab.take().is_none() {
                    continue;
                }
                if std::mem::take(&mut dragged) {
                    rest(&host, spot)?;
                    due = Some(Instant::now() + PAUSE);
                } else if clicked.take().is_some_and(|at| at.elapsed() < TWICE) {
                    due = Some(Instant::now());
                } else {
                    clicked = Some(Instant::now());
                }
                continue;
            }
            Some(Event::Activate(id @ (COPY | TRANSLATE))) => {
                let Shows::Lines(lines) = &look.shows else {
                    continue;
                };
                let texts: Vec<String> = lines.iter().map(|l| l.text.clone()).collect();
                let copied = std::thread::spawn(move || file_tools::copy_words(&texts))
                    .join()
                    .unwrap_or(false);
                let text = if !copied {
                    "Not copied"
                } else if id == TRANSLATE {
                    shell::open_url(PAGE);
                    if TOLD.swap(true, Ordering::Relaxed) {
                        "Copied"
                    } else {
                        "Copied. Paste it there."
                    }
                } else {
                    "Copied"
                };
                said = Some(Instant::now() + Duration::from_millis(1800));
                show!(text);
                continue;
            }
            Some(_) => continue,
            None => {}
        }
        let now = Instant::now();
        if said.is_some_and(|at| now >= at) {
            said = None;
            show!("");
        }
        if due.is_some_and(|at| now >= at) {
            due = None;
            look.generation += 1;
            let lens = [spot[0], spot[1], W as f32, H as f32];
            let [x, y, w, h] = lens.map(|v| (v * scale).round() as i32);
            let want = [all[0] + x, all[1] + y, w, h];
            let rect = on_screen(want, all);
            look.offset = [
                (rect[0] - want[0]) as f32 / scale,
                (rect[1] - want[1]) as f32 / scale,
            ];
            let _ = ask.send((look.generation, rect));
        }
        for (generation, read) in answers.try_iter() {
            // An answer for a place the lens has left is dropped.
            if generation != look.generation {
                continue;
            }
            look.shows = match read {
                None => Shows::Note("Not now"),
                Some(Err(())) => Shows::Note("No words here"),
                Some(Ok(lines)) => Shows::Lines(lines),
            };
            show!("");
        }
        let wait = [due, said]
            .into_iter()
            .flatten()
            .min()
            .map_or(Duration::MAX, |at| {
                at.saturating_duration_since(Instant::now())
            });
        Input::wait_events(Some(&host), &watch.signals(), wait)?;
    }
    drop(ask);
    let done = host.batched(|h| h.transition(LOOK, LEAVES, true, m))?;
    crate::settle(&mut host, &mut input, done)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lines_stay_in_the_lens_and_never_touch() {
        let boxes = [
            [10, 10, 200, 24],
            [20, 20, 200, 24],
            [300, 12, 400, 24],
            [0, 150, 100, 24],
            [0, 0, 900, 20],
        ];
        let at = arrange(&boxes);
        let placed: Vec<[u32; 4]> = at
            .iter()
            .zip(boxes)
            .filter_map(|(p, b)| p.map(|p| [p[0], p[1], b[2].min(W - 16), b[3]]))
            .collect();
        for (i, a) in placed.iter().enumerate() {
            assert!(a[0] + a[2] <= W - 8 && a[1] + a[3] <= H - 4, "{a:?}");
            for b in &placed[i + 1..] {
                let apart = a[0] + a[2] <= b[0]
                    || b[0] + b[2] <= a[0]
                    || a[1] + a[3] <= b[1]
                    || b[1] + b[3] <= a[1];
                assert!(apart, "{a:?} {b:?}");
            }
        }
        assert_eq!(at[3], None, "no room left at the bottom");
        // Two columns stay two.
        let two = arrange(&[[8, 40, 100, 20], [220, 40, 100, 20]]);
        assert_eq!(two, [Some([8, 40]), Some([220, 40])]);
    }
    #[test]
    fn only_another_script_gets_a_second_line() {
        assert!(!foreign("Grüße, ça va? Tiếng Việt 42 ©"));
        for text in ["Привет", "مرحبا", "नमस्ते", "안녕", "γεια"] {
            assert!(foreign(text), "{text}");
        }
    }
    #[test]
    fn the_click_areas_are_where_the_buttons_are_drawn() -> Result<()> {
        let ui = Ui::new_proof()?;
        let look = Look {
            shows: Shows::Clear,
            generation: 0,
            scale: 2.,
            offset: [0.; 2],
        };
        let tree = look.draw(&ui, &Theme::new(0x182233, 0, false), [W, TALL], "")?;
        for (key, at) in areas([0.; 2]) {
            assert_eq!(tree.rect_of(key), Some(at), "{key}");
        }
        // The engine presses and tints the buttons.
        let host = ui.host(glass_ui::Kind::Panel, &tree, 0, false)?;
        for key in [COPY, TRANSLATE, CLOSE] {
            assert!(matches!(host.feedback(key), glass_ui::Feedback::Engine(_)));
        }
        Ok(())
    }
    #[test]
    fn translate_sends_none_of_the_words_and_a_read_stays_on_screen() {
        assert_eq!(PAGE, "https://translate.google.com/");
        let screens = [0, 0, 2880, 1800];
        assert_eq!(on_screen([-20, 10, 880, 340], screens), [0, 10, 860, 340]);
        assert_eq!(
            on_screen([2500, 1700, 880, 340], screens),
            [2500, 1700, 380, 100]
        );
    }
    #[test]
    fn only_the_newest_place_is_read() {
        let (go, gate) = mpsc::channel::<()>();
        let (log, reads) = mpsc::channel();
        let (ask, seen) = reader(
            move || {
                move |rect: [i32; 4]| {
                    let _ = (log.send(rect[0]), gate.recv());
                    None
                }
            },
            || {},
        );
        ask.send((1, [1; 4])).expect("reader");
        assert_eq!(reads.recv(), Ok(1));
        for x in 2..=5 {
            ask.send((x, [x as i32; 4])).expect("reader");
        }
        go.send(()).expect("reader");
        go.send(()).expect("reader");
        assert_eq!(seen.recv().map(|a| a.0), Ok(1));
        assert_eq!(seen.recv().map(|a| a.0), Ok(5));
        assert_eq!(reads.try_iter().collect::<Vec<_>>(), [5]);
    }
    /// No window: the lens drawn off screen, clear, with words and with a note.
    #[test]
    fn the_lens_draws_its_words_inside_itself() -> Result<()> {
        let ui = Ui::new_proof()?;
        let line = |text: &str, at, said: Option<&str>| Line {
            text: text.into(),
            at,
            said: said.map(Into::into),
        };
        for (name, tone) in [("dark", 0x182233), ("light", 0xf0f0f0)] {
            let t = Theme::new(tone, 0, false);
            let lines = vec![
                line("Read in place, large and clean", [20, 20, 700, 60], None),
                line("Привет, мир", [20, 90, 300, 130], Some("Privet, mir")),
                line(&"a very long line ".repeat(8), [20, 200, 860, 240], None),
            ];
            for (i, shows) in [Shows::Clear, Shows::Lines(lines), Shows::Note("Not now")]
                .into_iter()
                .enumerate()
            {
                let look = Look {
                    shows,
                    generation: 1,
                    scale: 2.,
                    offset: [0.; 2],
                };
                let said = if i == 2 {
                    "Copied. Paste it there."
                } else {
                    ""
                };
                let tree = look.draw(&ui, &t, [W, TALL], said)?;
                for key in (LINE + 1000)..(LINE + 1003) {
                    if let Some([x, y, w, h]) = tree.rect_of(key) {
                        assert!(x + w <= W && y + h <= H, "line {key}");
                    }
                }
                assert_eq!(tree.rect_of(LINE + 1000).is_some(), i == 1);
                crate::pin::picture_file(&ui, &tree, &format!("lens-{name}-{i}"))?;
            }
        }
        Ok(())
    }
}
