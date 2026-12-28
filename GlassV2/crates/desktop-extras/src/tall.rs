//! The scrolling screenshot's window: drag a box, the page scrolls by itself, one long picture.
//! `GlassV2.exe --scroll-shot`. The joining, the wheel and the file are `glass_sys::tall`'s; the
//! pictures stay in memory until the one finished file, which the screenshot card then shows.
//!
//! The window covers every screen, is left out of screen reads, and while it scrolls it takes
//! clicks only on its pill: the page gets the wheel through the box.
use crate::{Look, Result, center, cover::drawn, rect, text};
use glass_sys::{
    mission::Toggle,
    search::{self, Eye},
    tall::{self, Page, Signs, Step},
};
use glass_ui::{Curve, Event, Host, Input, Kind, Motion, Node, Paint, Preset, Role, Ui};
use std::{
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering::Relaxed},
        mpsc,
    },
    time::{Duration, Instant},
};
use windows::{
    UI::{Color, Composition::SpriteVisual},
    Win32::{
        System::Com::CoTaskMemFree,
        UI::Shell::{FOLDERID_Screenshots, KF_FLAG_DEFAULT, SHGetKnownFolderPath},
    },
    core::Interface,
};
use windows_numerics::{Vector2, Vector3};

const ROOT: usize = 1;
const DIM: usize = 3;
const EDGE: usize = 4;
const HINT: usize = 6;
const PILL: usize = 10;
const THUMB: usize = 11;
const COUNT: usize = 12;
const STOP: usize = 16;

const PILL_W: u32 = 288;
const PILL_H: u32 = 152;
const THUMB_W: u32 = 96;
const THUMB_H: u32 = 128;
/// The smallest box worth scrolling, DIP.
const LEAST: u32 = 40;

/// The four dim pieces round a box and the four strips of its edge, `[x, y, w, h]`, in a window
/// of `full` size.
fn around([l, t, r, b]: [f32; 4], [w, h]: [f32; 2], line: f32) -> [[[f32; 4]; 4]; 2] {
    let none = |v: f32| v.max(0.);
    [
        [
            [0., 0., w, t],
            [0., b, w, none(h - b)],
            [0., t, l, b - t],
            [r, t, none(w - r), b - t],
        ],
        [
            [l - line, t - line, r - l + 2. * line, line],
            [l - line, b, r - l + 2. * line, line],
            [l - line, t, line, b - t],
            [r, t, line, b - t],
        ],
    ]
}

/// Where the pill goes: under the box, else above it, else inside its lower edge.
fn pill_at([l, t, r, b]: [u32; 4], [w, h]: [u32; 2]) -> [u32; 2] {
    let x = ((l + r) / 2).saturating_sub(PILL_W / 2);
    let y = if b + 12 + PILL_H <= h {
        b + 12
    } else if t >= PILL_H + 12 {
        t - PILL_H - 12
    } else {
        b.min(h).saturating_sub(PILL_H + 12)
    };
    [
        x.min(w.saturating_sub(PILL_W)),
        y.min(h.saturating_sub(PILL_H)),
    ]
}

/// The small growing picture of the result: the rows each step added, shrunk.
/// shortcut: it takes a step's lowest rows, so a fixed bottom bar shows more than once here (the
/// file has it once); give it `Page`'s rows if that is ever noticed.
#[derive(Default)]
struct Thumb {
    width: usize,
    dots: Vec<u8>,
}
impl Thumb {
    fn add(&mut self, shot: &[u8], width: usize, rows: usize) {
        let line = width * 4;
        let height = shot.len() / line;
        let rows = rows.min(height);
        let small = (rows * self.width).div_ceil(width);
        for y in 0..small {
            let from = height - rows + y * width / self.width;
            let row = &shot[from.min(height - 1) * line..][..line];
            for x in 0..self.width {
                let at = x * width / self.width * 4;
                self.dots.extend([row[at], row[at + 1], row[at + 2], 255]);
            }
        }
    }
    /// The last `most` rows, and how many there are.
    fn tail(&self, most: usize) -> (Arc<[u8]>, u32) {
        let line = self.width * 4;
        let rows = (self.dots.len() / line).min(most);
        (
            self.dots[self.dots.len() - rows * line..].into(),
            rows as u32,
        )
    }
}

/// Scrolls and joins until the page's end, a `read` or `turn` that says stop, or the size limit.
/// `read` gives a settled picture of the box. None: the page did not move. The flag: it is as
/// tall as it can be.
fn scroll(
    mut read: impl FnMut() -> Option<Vec<u8>>,
    mut turn: impl FnMut(u32) -> bool,
    [width, height]: [u32; 2],
    mut seen: impl FnMut(&[u8], usize, u32),
) -> Option<(Page, bool)> {
    let first = read()?;
    seen(&first, height as usize, height);
    let mut page = Page::new(first, width, height)?;
    // Rows one notch moves, learned from the first; steps that did not move.
    let (mut per, mut still, mut full) = (0, 0, false);
    loop {
        let notches = if per == 0 {
            1
        } else {
            tall::notches(height, per)
        };
        if !turn(notches) {
            break;
        }
        let Some(shot) = read() else { break };
        match page.add(shot.clone()) {
            Step::Added(rows) => {
                still = 0;
                if per == 0 {
                    per = (rows as u32 / notches).max(1);
                }
                seen(&shot, rows, page.height());
            }
            Step::Same => {
                still += 1;
                if still == 2 {
                    break;
                }
            }
            Step::Full => {
                full = true;
                break;
            }
            Step::Unsure => break,
        }
    }
    (page.height() > height).then_some((page, full))
}

enum Told {
    Step(Arc<[u8]>, u32, u32),
    /// The last word, and whether it is in Screenshots.
    Done(&'static str, bool),
}

fn screenshots() -> Option<std::path::PathBuf> {
    // SAFETY: the returned string is ours to free.
    unsafe {
        let p = SHGetKnownFolderPath(&FOLDERID_Screenshots, KF_FLAG_DEFAULT, None).ok()?;
        let s = p.to_string().ok();
        CoTaskMemFree(Some(p.0.cast()));
        s.map(Into::into)
    }
}

/// The pointer still is where the run put it.
fn ours(now: Option<[i32; 2]>, middle: [i32; 2]) -> bool {
    now == Some(middle)
}
/// Why there is no picture.`refused`: Windows or a rule kept the screen from being read (a
/// call, sharing, a full-screen page).
fn no_picture(refused: bool, halted: bool) -> &'static str {
    match (refused, halted) {
        (true, _) => "Can't read the screen now",
        (_, true) => "Stopped",
        _ => "This does not scroll",
    }
}

/// A settled picture of the box. None: stopped, or `read` was refused (then `refused` is set).
fn at_rest(
    stop: &AtomicBool,
    refused: &std::cell::Cell<bool>,
    mut read: impl FnMut() -> Option<Vec<u8>>,
) -> Option<Vec<u8>> {
    tall::settled(|| {
        if stop.load(Relaxed) {
            return None;
        }
        let shot = read();
        refused.set(shot.is_none());
        shot
    })
}

/// The run, on its own thread. `area` is in screen pixels. `placed`: the pointer is on the page
/// and its app takes our wheel.
fn run(
    area: [i32; 4],
    thumb_px: [u32; 2],
    placed: bool,
    stop: &AtomicBool,
    say: mpsc::Sender<Told>,
    wake: impl Fn(),
) {
    let tell = |told| {
        let _ = say.send(told);
        wake();
    };
    if !placed {
        return tell(Told::Done("Can't scroll this app", false));
    }
    let Ok(_com) = glass_sys::status::Worker::new() else {
        return tell(Told::Done("Couldn't take it", false));
    };
    let [x, y, w, h] = area;
    let middle = [x + w / 2, y + h / 2];
    let halted = || {
        stop.load(Relaxed)
            || Signs {
                esc: tall::esc_down(),
                moved: search::pointer().is_none_or(|(at, _)| at != middle),
                game: glass_sys::desktop::game_holds_screen(),
                screen_off: glass_sys::screen::off(),
                refused: false,
            }
            .stop()
    };
    let mut eye = Eye::default();
    let mut thumb = Thumb {
        width: thumb_px[0] as usize,
        dots: Vec::new(),
    };
    let refused = std::cell::Cell::new(false);
    let done = scroll(
        || {
            if halted() {
                return None;
            }
            at_rest(stop, &refused, || eye.area(area))
        },
        |notches| !halted() && tall::wheel(notches),
        [w as u32, h as u32],
        |shot, rows, height| {
            thumb.add(shot, w as usize, rows);
            let (dots, shown) = thumb.tail(thumb_px[1] as usize);
            tell(Told::Step(dots, shown, height.div_ceil(h as u32)));
        },
    );
    let Some((page, full)) = done else {
        return tell(Told::Done(no_picture(refused.get(), halted()), false));
    };
    let t = glass_sys::preview::time();
    let name = tall::shot_name(t.wYear, t.wMonth, t.wDay, t.wHour, t.wMinute, t.wSecond);
    let saved = screenshots().and_then(|dir| page.save(&dir, &name));
    tell(match saved {
        Some(_) if full => Told::Done("As tall as it can be", true),
        Some(_) => Told::Done("Saved to Screenshots", true),
        None => Told::Done("Couldn't save it", false),
    });
}
/// What the window shows under its sprites: the first hint, or the pill.
struct Scene {
    size: [u32; 2],
    /// Middle of the hint: the main screen's, in the window.
    hint: [u32; 2],
    /// The pill's place; none: the hint shows.
    pill: Option<[u32; 2]>,
    thumb: Option<(Arc<[u8]>, [u32; 2], u32)>,
    words: String,
    stop: bool,
}
impl Scene {
    fn tree(&self, ui: &Ui, look: Look) -> Result<Node> {
        let [w, h] = self.size;
        let layer = |key| -> Result<Node> {
            Ok(Node::leaf(w, h, Paint::Empty)?
                .keyed(key)
                .transparent()
                .entering(glass_ui::Appear::NONE))
        };
        let mut parts = vec![(0, 0, layer(DIM)?), (0, 0, layer(EDGE)?)];
        match self.pill {
            None => {
                let words = text(
                    ui,
                    "Drag over the part that scrolls. Esc leaves.",
                    15.,
                    500,
                    460,
                    look.ink(),
                )?;
                let (tw, _) = words.size();
                let plate = look
                    .plate(tw + 40, 44, 22., HINT)?
                    .with_children(vec![center(0, 0, tw + 40, 44, words)])?;
                let x = self.hint[0].saturating_sub((tw + 40) / 2);
                parts.push((x.min(w.saturating_sub(tw + 40)), self.hint[1], plate));
            }
            Some([px, py]) => {
                let mut inside = Vec::new();
                if let Some((dots, pixels, shown)) = &self.thumb {
                    let paint = Paint::Image {
                        width: pixels[0],
                        height: pixels[1],
                        bgra: dots.clone(),
                    };
                    let picture = Node::leaf(THUMB_W, (*shown).clamp(1, THUMB_H), paint)?;
                    let (_, th) = picture.size();
                    inside.push((12, 12 + THUMB_H - th, picture.keyed(THUMB)));
                }
                let x = 24 + THUMB_W;
                let room = PILL_W - x - 12;
                let words = text(ui, &self.words, 13., 500, room, look.ink())?.keyed(COUNT);
                inside.push((x, 28, words));
                if self.stop {
                    let label = text(ui, "Stop", 13., 500, 60, 0xffffffff)?;
                    let button = rect(room, 32, crate::BLUE, 16.)?
                        .keyed(STOP)
                        .accessible("Stop", Role::Button)
                        .with_children(vec![center(0, 0, room, 32, label)])?;
                    inside.push((x, PILL_H - 44, button));
                }
                let plate = look
                    .plate(PILL_W, PILL_H, 20., PILL)?
                    .with_children(inside)?;
                parts.push((px, py, plate));
            }
        }
        Ok(Node::leaf(w, h, Paint::Empty)?
            .keyed(ROOT)
            .transparent()
            .with_children(parts)?)
    }
}

/// Plain colour sprites on layer `key`, moved without drawing anything.
fn sprites(host: &Host, key: usize, argb: u32) -> Result<Vec<SpriteVisual>> {
    let layer = host.layer(key)?;
    let c = layer.Compositor()?;
    let [b, g, r, a] = argb.to_le_bytes();
    let brush = c.CreateColorBrushWithColor(Color {
        A: a,
        R: r,
        G: g,
        B: b,
    })?;
    (0..4)
        .map(|_| {
            let sprite = c.CreateSpriteVisual()?;
            sprite.SetBrush(&brush)?;
            layer
                .Children()?
                .InsertAtTop(&sprite.cast::<windows::UI::Composition::Visual>()?)?;
            Ok(sprite)
        })
        .collect()
}
fn put(sprites: &[SpriteVisual], rects: &[[f32; 4]; 4], scale: f32) -> Result<()> {
    for (sprite, r) in sprites.iter().zip(rects) {
        let [x, y, w, h] = r.map(|v| (v * scale).round().max(0.));
        sprite.SetOffset(Vector3::new(x, y, 0.))?;
        sprite.SetSize(Vector2::new(w, h))?;
    }
    Ok(())
}

/// How long the last words stay. `out`: he asked to leave, so only a saved picture says so.
fn note_for(ok: bool, out: bool) -> Duration {
    Duration::from_millis(match (ok, out) {
        (true, _) => 500,
        (false, true) => 0,
        (false, false) => 1600,
    })
}

/// What this wake brought: "Stop", and the wish to leave. `key` is asked last: the pump is what
/// delivers it, and nothing wakes the loop a second time.
fn heard(input: &mut Input, host: &mut Host, key: impl FnOnce() -> bool) -> Result<[bool; 2]> {
    let (mut halt, mut close) = (false, false);
    while let Some(event) = input.poll(host, &[STOP])? {
        match event {
            Event::Activate(STOP) => halt = true,
            Event::Close => close = true,
            _ => {}
        }
    }
    Ok([halt, key() || close])
}

/// The window, until the picture is taken or he leaves. Never over a game.
pub fn window() -> Result<()> {
    let Some(_one) = glass_sys::preview::single("ScrollShot")? else {
        return Ok(());
    };
    if glass_sys::desktop::game_holds_screen() || glass_sys::screen::off() {
        return Ok(());
    }
    glass_sys::tint::load();
    glass_sys::tint::draw_as(Some(glass_sys::tint::Surface::Menus));
    let ui = Ui::new()?;
    let settings = glass_core::shared()?;
    let motion = || Motion::current(Preset::Snappy, "menus", |k| settings.get(k));
    let wall = glass_sys::preview::wallpaper_tone().unwrap_or(0x808890);
    let look = Look::new(|k| settings.get(k), wall);
    let screens = search::all_screens();
    let percent = glass_sys::preview::display().percent as f32 / 100.;
    let dip = |v: i32, s: f32| (v.max(0) as f32 / s).ceil().max(1.) as u32;
    let scene = |s: f32| Scene {
        size: [dip(screens[2], s), dip(screens[3], s)],
        hint: [
            dip(glass_sys::preview::screen_width() / 2 - screens[0], s),
            dip(-screens[1], s) + 64,
        ],
        pill: None,
        thumb: None,
        words: "1 screen".into(),
        stop: true,
    };
    let mut shown = scene(percent);
    let mut host = ui.host(Kind::Popup, &shown.tree(&ui, look)?, 0, false)?;
    host.place([screens[0], screens[1]], 0., 0)?;
    host.sync_dpi()?;
    let scale = host.scale();
    if scale != percent {
        shown = scene(scale);
        host.set_tree(shown.tree(&ui, look)?)?;
    }
    // It reads the screen: a window that would be in its own picture does not open.
    if !search::keep_from_captures(host.hwnd(), true) {
        return Ok(());
    }
    host.animate_close();
    let size = shown.size;
    let full = [size[0] as f32, size[1] as f32];
    host.regions(&[(ROOT, [0, 0, size[0], size[1]])])?;
    let mut dim = sprites(&host, DIM, 0x59000000)?;
    let mut edge = sprites(&host, EDGE, 0xfff5f7fb)?;
    // Nothing chosen: the top piece covers it all.
    let [whole, _] = around([full[0], full[1], full[0], full[1]], full, 0.);
    put(&dim, &whole, scale)?;
    host.seed(DIM, 1., 0.)?;
    let mut focus = Some(host.show_menu()?);
    if !host.visible() {
        return Ok(());
    }
    host.ease(DIM, "Opacity", 1., 150., Curve::Out, motion())?;
    let mut input = Input::default();
    let mut from = None::<[f32; 2]>;
    let mut chosen = None::<[u32; 4]>;
    let area = 'pick: loop {
        Input::wait_events(Some(&host), &[], Duration::from_secs(1))?;
        if glass_sys::desktop::game_holds_screen() || glass_sys::screen::off() {
            return Ok(());
        }
        while let Some(event) = input.poll(&mut host, &[ROOT])? {
            let at = input.position();
            match event {
                Event::Press(ROOT) => from = Some(at),
                Event::Drag(..) => {
                    let Some(from) = from else { continue };
                    let b = drawn(from, at, (size[0], size[1]));
                    let [out, line] = around(b.map(|v| v as f32), full, 1.);
                    put(&dim, &out, scale)?;
                    put(&edge, &line, scale)?;
                    chosen = Some(b);
                }
                Event::Release(_) => {
                    from = None;
                    if let Some(b) = chosen
                        && b[2] - b[0] >= LEAST
                        && b[3] - b[1] >= LEAST
                    {
                        break 'pick b;
                    }
                    put(&dim, &whole, scale)?;
                    put(&edge, &[[0.; 4]; 4], scale)?;
                    chosen = None;
                }
                Event::Close | Event::Context(_) => return Ok(()),
                _ => {}
            }
        }
    };
    let px = |v: u32| (v as f32 * scale).round() as i32;
    let [l, t, r, b] = area;
    let grab = [
        screens[0] + px(l),
        screens[1] + px(t),
        px(r).min(screens[2]) - px(l),
        px(b).min(screens[3]) - px(t),
    ];
    let pill = pill_at(area, size);
    shown.pill = Some(pill);
    host.ease(DIM, "Opacity", 0., 120., Curve::Leave, motion())?;
    host.animate_tree(shown.tree(&ui, look)?, motion())?;
    // Clicks reach only the pill and the thin edge; the box lets the wheel through to the page.
    let [_, line] = around(area.map(|v| v as f32), full, 2.);
    let mut hit: Vec<[u32; 4]> = line.iter().map(|r| r.map(|v| v.max(0.) as u32)).collect();
    hit.push([pill[0], pill[1], PILL_W, PILL_H]);
    host.hit_area(&hit)?;
    // The front goes back to the page; from here on only the shortcut hears Esc.
    let esc = Toggle::key(0, 0x1b).ok();
    drop(focus.take());
    let before = search::pointer().map(|p| p.0);
    let middle = [grab[0] + grab[2] / 2, grab[1] + grab[3] / 2];
    // Windows drops the pointer move and the wheel for an administrator's app: say so.
    let placed = tall::put_pointer(middle)
        && glass_sys::desktop::takes_input(glass_sys::desktop::front_window());
    // Forget an Esc from before the start.
    tall::esc_down();
    let stop = Arc::new(AtomicBool::new(false));
    let (say, told) = mpsc::channel();
    let thumb_px = [px(THUMB_W) as u32, px(THUMB_H) as u32];
    let wake = glass_sys::preview::wake();
    let flag = stop.clone();
    let worker = std::thread::spawn(move || run(grab, thumb_px, placed, &flag, say, wake));
    let mut leave: Option<Instant> = None;
    let (mut saved, mut out) = (false, false);
    while leave.is_none_or(|t| Instant::now() < t) {
        let wait = leave.map_or(Duration::from_secs(1), |t| {
            t.saturating_duration_since(Instant::now())
        });
        Input::wait_events(Some(&host), &[], wait)?;
        if glass_sys::desktop::game_holds_screen() {
            stop.store(true, Relaxed);
            host.park();
            break;
        }
        let [halt, close] = heard(&mut input, &mut host, || {
            esc.as_ref().is_some_and(Toggle::pressed)
        })?;
        if halt {
            stop.store(true, Relaxed);
        }
        if close {
            stop.store(true, Relaxed);
            out = true;
            // A note already up goes now.
            leave = leave.map(|_| Instant::now());
        }
        let mut again = false;
        for told in told.try_iter() {
            match told {
                Told::Step(dots, rows, screens) => {
                    shown.thumb = Some((dots, [thumb_px[0], rows], (rows as f32 / scale) as u32));
                    shown.words = if screens == 1 {
                        "1 screen".into()
                    } else {
                        format!("{screens} screens")
                    };
                    again = true;
                }
                Told::Done(words, ok) => {
                    (shown.words, shown.stop, saved) = (words.into(), false, ok);
                    let note = note_for(ok, out);
                    leave = Some(Instant::now() + note);
                    // No flash of words that leave at once.
                    again = !note.is_zero();
                }
            }
        }
        if again {
            let smooth = Motion {
                preset: Preset::Smooth,
                ..motion()
            };
            host.animate_tree(shown.tree(&ui, look)?, smooth)?;
            if saved {
                // The edge flashes once.
                host.seed(EDGE, 1., 0.2)?;
                host.ease(EDGE, "Opacity", 1., 240., Curve::Out, motion())?;
            }
        }
    }
    stop.store(true, Relaxed);
    let _ = worker.join();
    // Only from where the run held it: a mouse he moved himself stays in his hand.
    if let Some(at) = before
        && ours(search::pointer().map(|p| p.0), middle)
    {
        tall::put_pointer(at);
    }
    drop(esc);
    if host.visible() {
        let end = host.batched(|h| h.ease(ROOT, "Opacity", 0., 120., Curve::Leave, motion()))?;
        crate::cli::settle(&mut host, &mut input, &end)?;
    }
    dim.clear();
    edge.clear();
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::{
        Foundation::{LPARAM, WPARAM},
        System::Threading::GetCurrentThreadId,
        UI::WindowsAndMessaging::{MSG, PM_NOREMOVE, PeekMessageW, PostThreadMessageW, WM_APP},
    };

    const W: usize = 320;
    /// A drawn page where every row is its own.
    fn page(height: usize) -> Vec<u8> {
        let mut seed = 11u32;
        let mut out = Vec::with_capacity(W * height * 4);
        for _ in 0..height {
            let mut grey = 0;
            for x in 0..W {
                if x % 10 == 0 {
                    seed = seed.wrapping_mul(1_103_515_245).wrapping_add(12_345);
                    grey = (seed >> 16) as u8;
                }
                out.extend([grey, grey, grey, 255]);
            }
        }
        out
    }
    /// A run over a made-up page `tall` rows high in a box of 300, a notch moving 40 rows;
    /// `stop_after` turns, then "stop".
    fn made_up(tall: usize, stop_after: usize) -> (Option<u32>, Vec<u32>) {
        let whole = page(tall);
        let at = std::cell::Cell::new(0);
        let turns = std::cell::RefCell::new(Vec::new());
        let got = scroll(
            || Some(whole[at.get() * W * 4..(at.get() + 300) * W * 4].to_vec()),
            |n| {
                if turns.borrow().len() == stop_after {
                    return false;
                }
                turns.borrow_mut().push(n);
                at.set((at.get() + n as usize * 40).min(tall - 300));
                true
            },
            [W as u32, 300],
            |_, _, _| {},
        );
        (got.map(|(page, _)| page.height()), turns.into_inner())
    }

    #[test]
    fn it_scrolls_to_the_end_and_stops_there() {
        let (height, turns) = made_up(1000, 99);
        assert_eq!(height, Some(1000));
        // One notch to learn how far it goes, then about 60 % of the box, then two that
        // do not move.
        assert_eq!(turns, [1, 4, 4, 4, 4, 4, 4, 4]);
    }
    #[test]
    fn a_stop_keeps_what_it_has_and_a_still_page_makes_no_file() {
        assert_eq!(made_up(1000, 2).0, Some(500));
        assert_eq!(made_up(1000, 0).0, None);
        assert_eq!(made_up(300, 99), (None, vec![1, 1]));
        let refused = scroll(|| None, |_| true, [W as u32, 300], |_, _, _| {});
        assert!(refused.is_none());
    }
    #[test]
    fn the_last_word_is_true_and_whole_and_a_moved_pointer_is_his() -> Result<()> {
        assert_eq!(no_picture(true, false), "Can't read the screen now");
        assert_eq!(no_picture(false, true), "Stopped");
        assert_eq!(no_picture(false, false), "This does not scroll");
        assert!(ours(Some([5, 5]), [5, 5]) && !ours(Some([5, 6]), [5, 5]) && !ours(None, [5, 5]));
        let ui = Ui::new_proof()?;
        for words in [
            no_picture(true, false),
            no_picture(false, false),
            "As tall as it can be",
            "Saved to Screenshots",
            "Can't scroll this app",
        ] {
            let (wide, _) = text(&ui, words, 13., 500, 1000, 0)?.size();
            assert!(wide <= PILL_W - THUMB_W - 36, "{words}: {wide}");
        }
        Ok(())
    }
    #[test]
    fn esc_leaves_at_once_and_a_saved_picture_still_says_so() {
        let ms = |ok, out| note_for(ok, out).as_millis();
        assert_eq!([ms(false, true), ms(false, false)], [0, 1600]);
        assert_eq!([ms(true, true), ms(true, false)], [500, 500]);
        // Esc and Close both reach it, and cut a note that is already up.
        let source = include_str!("tall.rs");
        let body = &source[..source.find("#[cfg(test)]").expect("tests")];
        for line in [
            "= heard(&mut input, &mut host, || {",
            "esc.as_ref().is_some_and(Toggle::pressed)",
            "Event::Close => close = true,",
            "leave = leave.map(|_| Instant::now());",
            "note_for(ok, out);",
        ] {
            assert!(body.contains(line), "{line}");
        }
        // No moment between the two in which nobody hears Esc.
        let key = body.find("Toggle::key(0, 0x1b)").expect("the shortcut");
        assert!(
            key < body
                .find("drop(focus.take())")
                .expect("the front goes back")
        );
    }
    #[test]
    fn a_key_that_woke_the_wait_is_seen_in_the_same_turn() -> Result<()> {
        const KEY: u32 = WM_APP + 77;
        let ui = Ui::new_proof()?;
        let tree = Node::leaf(40, 40, Paint::Empty)?.keyed(ROOT);
        let mut host = ui.host(Kind::Popup, &tree, 100, false)?;
        // Stands for the shortcut's message: it counts as pressed once the pump took it.
        // SAFETY: a plain message to this thread.
        unsafe { PostThreadMessageW(GetCurrentThreadId(), KEY, WPARAM(0), LPARAM(0))? };
        let pressed = || {
            // SAFETY: a look at this thread's own queue, into a message of its own.
            unsafe { !PeekMessageW(&mut MSG::default(), None, KEY, KEY, PM_NOREMOVE).as_bool() }
        };
        assert!(!pressed(), "the message waits");
        let got = heard(&mut Input::default(), &mut host, pressed)?;
        assert_eq!(got, [false, true]);
        Ok(())
    }
    #[test]
    fn a_stop_ends_the_wait_for_a_page_that_never_rests() {
        let (stop, refused) = (AtomicBool::new(false), std::cell::Cell::new(false));
        let mut reads = 0u8;
        let got = at_rest(&stop, &refused, || {
            reads += 1;
            stop.store(reads == 3, Relaxed);
            Some(vec![reads; 4])
        });
        assert_eq!((got, reads, refused.get()), (None, 3, false));
        // A read that Windows refuses still says so.
        stop.store(false, Relaxed);
        assert!(at_rest(&stop, &refused, || None).is_none() && refused.get());
    }
    #[test]
    fn an_app_that_takes_no_wheel_is_said_not_left_in_silence() {
        let (say, told) = mpsc::channel();
        let woken = std::cell::Cell::new(0);
        run(
            [0, 0, 100, 100],
            [32, 32],
            false,
            &AtomicBool::new(false),
            say,
            || woken.set(woken.get() + 1),
        );
        let all: Vec<Told> = told.try_iter().collect();
        assert!(matches!(
            all[..],
            [Told::Done("Can't scroll this app", false)]
        ));
        assert_eq!(woken.get(), 1);
        // The window hands that on: it no longer leaves without a word.
        let source = include_str!("tall.rs");
        let body = &source[..source.find("#[cfg(test)]").expect("tests")];
        assert!(body.contains("desktop::takes_input(") && !body.contains("if !tall::put_pointer"));
    }
    #[test]
    fn the_box_the_edge_the_pill_and_the_small_picture() {
        let [dim, edge] = around([100., 50., 400., 350.], [1000., 800.], 2.);
        // The four pieces and the box fill the window exactly.
        let area: f32 = dim.iter().map(|r| r[2] * r[3]).sum();
        assert_eq!(area + 300. * 300., 1000. * 800.);
        assert_eq!(edge[0], [98., 48., 304., 2.]);
        assert_eq!(pill_at([100, 50, 400, 350], [1000, 800]), [106, 362]);
        assert_eq!(pill_at([100, 400, 400, 790], [1000, 800]), [106, 236]);
        assert_eq!(pill_at([0, 0, 1000, 800], [1000, 800]), [356, 636]);
        let mut thumb = Thumb {
            width: 32,
            dots: Vec::new(),
        };
        thumb.add(&page(300), W, 300);
        assert_eq!(thumb.dots.len(), 32 * 30 * 4);
        thumb.add(&page(300), W, 100);
        let (dots, rows) = thumb.tail(25);
        assert_eq!((rows, dots.len()), (25, 25 * 32 * 4));
    }
    /// Set GLASS_PICTURES to a folder to keep the pictures.
    #[test]
    fn the_hint_and_the_pill_fit() -> Result<()> {
        let ui = Ui::new_proof()?;
        let keep = std::env::var_os("GLASS_PICTURES").map(std::path::PathBuf::from);
        let mut scene = Scene {
            size: [720, 420],
            hint: [360, 64],
            pill: None,
            thumb: None,
            words: "3 screens".into(),
            stop: true,
        };
        for (shade, tone) in [("light", 0xf2ead8), ("dark", 0x161a3a)] {
            for name in ["hint", "pill", "done"] {
                scene.pill = (name != "hint").then_some([200, 120]);
                scene.thumb = Some((vec![0x90; 192 * 256 * 4].into(), [192, 256], 128));
                scene.stop = name == "pill";
                if name == "done" {
                    scene.words = "This does not scroll".into();
                }
                let tree = scene.tree(&ui, Look::new(|_| None, tone))?;
                let pixels = ui.offscreen(&tree, 200)?;
                if let Some(dir) = &keep {
                    let name = dir.join(format!("scrollshot-{name}-{shade}.png"));
                    glass_ui::diagnostics::png(&name, 1440, 840, pixels)?;
                }
            }
        }
        let tree = scene.tree(&ui, Look::new(|_| None, 0))?;
        let host = ui.host(Kind::Bar, &tree, 100, false)?;
        assert_eq!(sprites(&host, DIM, 0x59000000)?.len(), 4);
        assert!(search::keep_from_captures(host.hwnd(), true) && host.capture_excluded()?);
        Ok(())
    }
}
