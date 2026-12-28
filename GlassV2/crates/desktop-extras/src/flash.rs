//! Anti-flashbang at night: a black click-through sheet that softens a screen which turns white
//! from dark. The shell's corner loop calls [`Controller::tick`] once a second (`cli.rs
//! shell_corners`); the guard's thread lives only while it says so.
//!
//! The look at the screen is 48 x 30 dots in memory, wiped after use; two numbers are kept.
use crate::{Result, rect};
use glass_sys::{
    brightness,
    desktop::{WindowEvents, game_holds_screen},
    search::{Eye, keep_from_captures},
};
use glass_ui::{Appear, Curve, Done, Host, Input, Kind, Motion, Node, Paint, Preset, Ui};
use std::{
    hash::{DefaultHasher, Hash, Hasher},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering::Relaxed},
        mpsc,
    },
    thread::JoinHandle,
    time::{Duration, Instant},
};
use windows::Win32::UI::WindowsAndMessaging::{GetForegroundWindow, GetWindowTextW};

/// The black rectangle inside the sheet.
const SHEET: usize = 3;
const DOWN_MS: f32 = 450.;
const BACK_MS: f32 = 700.;
/// When to look after the front window or its title changed.
const LOOKS: [u64; 5] = [0, 80, 250, 700, 1500];
/// One burst of looks per this long; a later change only moves the last look.
const BURST: Duration = Duration::from_secs(2);
/// While the sheet is up, how often the mouse may ask for a look.
const MOUSE: Duration = Duration::from_secs(1);
/// While the sheet is up with no mouse: a page or video that turned dark by itself.
const STILL: Duration = Duration::from_secs(5);

/// Whether the sheet asks for another look, `since` after the last one.
fn again(on: bool, moved: bool, since: Duration) -> bool {
    on && since >= if moved { MOUSE } else { STILL }
}

type Wake = Box<dyn Fn() + Send>;

/// Owns the guard's thread: it lives only while `run` is true.
#[derive(Default)]
pub(crate) struct Controller {
    thread: Option<(Arc<AtomicBool>, Wake, JoinHandle<()>)>,
    /// After the thread failed: not again every second.
    retry: Option<Instant>,
}

impl Controller {
    /// `run`: the switch is on, it is night, the screen is lit and no game holds it.
    pub(crate) fn tick(&mut self, run: bool) {
        if let Some((stop, ..)) = self.thread.take_if(|t| t.2.is_finished())
            && !stop.load(Relaxed)
        {
            self.retry = Some(Instant::now() + Duration::from_secs(60));
        }
        match (run, &self.thread) {
            (true, None) if self.retry.is_none_or(|at| Instant::now() >= at) => self.start(),
            (false, Some(_)) => self.stop(),
            _ => {}
        }
    }
    fn start(&mut self) {
        let stop = Arc::new(AtomicBool::new(false));
        let (flag, (tx, rx)) = (stop.clone(), mpsc::channel::<Wake>());
        let thread = std::thread::Builder::new()
            .name("flash-guard".into())
            .spawn(move || {
                let _ = guard(&flag, tx);
            });
        let Ok(thread) = thread else { return };
        match rx.recv() {
            Ok(wake) => self.thread = Some((stop, wake, thread)),
            Err(_) => self.retry = Some(Instant::now() + Duration::from_secs(60)),
        }
    }
    /// The thread fades its sheet out and ends on its own; the next guard waits for that.
    fn stop(&self) {
        if let Some((stop, wake, _)) = &self.thread
            && !stop.swap(true, Relaxed)
        {
            wake();
        }
    }
}
impl Drop for Controller {
    fn drop(&mut self) {
        self.stop();
        if let Some((_, _, thread)) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

/// Mean light of the screen, and the share of it that is white. 0..1.
#[derive(Clone, Copy, PartialEq, Debug)]
struct Look {
    mean: f32,
    white: f32,
}
impl Look {
    /// `dots` are 0xRRGGBB.
    fn of(dots: &[u32]) -> Option<Look> {
        if dots.is_empty() {
            return None;
        }
        let (mut sum, mut white) = (0.0f32, 0usize);
        for &d in dots {
            let [b, g, r, _] = d.to_le_bytes().map(f32::from);
            let light = (0.2126 * r + 0.7152 * g + 0.0722 * b) / 255.;
            sum += light;
            white += usize::from(light > 0.85);
        }
        let n = dots.len() as f32;
        Some(Look {
            mean: sum / n,
            white: white as f32 / n,
        })
    }
}

#[derive(Default)]
struct Guard {
    last: Option<Look>,
    on: bool,
    /// He turned the brightness himself: not again until it was dark in between.
    refused: bool,
}
#[derive(Clone, Copy, PartialEq, Debug)]
enum Do {
    Nothing,
    /// The sheet's opacity.
    Soften(f32),
    Back,
}
impl Guard {
    /// `None`: the screen may not be read now (a camera, sharing, full screen).
    fn step(&mut self, now: Option<Look>) -> Do {
        let Some(now) = now else {
            self.last = None;
            return self.lift();
        };
        let last = self.last.replace(now);
        if now.mean <= 0.45 {
            self.refused = false;
        }
        if self.on {
            if now.mean < 0.50 {
                return self.lift();
            }
        } else if !self.refused
            && last.is_some_and(|l| l.mean <= 0.45)
            && now.mean >= 0.70
            && now.white >= 0.55
        {
            self.on = true;
            return Do::Soften((1. - 0.42 / now.mean).clamp(0.30, 0.55));
        }
        Do::Nothing
    }
    fn brightness_key(&mut self) -> Do {
        self.refused = true;
        self.lift()
    }
    fn lift(&mut self) -> Do {
        if std::mem::take(&mut self.on) {
            Do::Back
        } else {
            Do::Nothing
        }
    }
}

/// When the next looks are due.
#[derive(Default)]
struct Burst {
    key: (isize, u64),
    start: Option<Instant>,
    done: usize,
    last: Option<Instant>,
}
impl Burst {
    /// The front window and a mark of its title; the same as before asks for nothing.
    fn seen(&mut self, key: (isize, u64), now: Instant) {
        if key == self.key {
            return;
        }
        self.key = key;
        if self.start.is_some_and(|s| now - s < BURST) {
            self.last = Some(now + Duration::from_millis(LOOKS[4]));
        } else {
            (self.start, self.done, self.last) = (Some(now), 0, None);
        }
    }
    fn due(&self) -> Option<Instant> {
        let start = self.start?;
        match LOOKS.get(self.done) {
            Some(&ms) => Some(start + Duration::from_millis(ms)),
            None => self.last,
        }
    }
    fn looked(&mut self, now: Instant) {
        let Some(start) = self.start else { return };
        while LOOKS
            .get(self.done)
            .is_some_and(|&ms| start + Duration::from_millis(ms) <= now)
        {
            self.done += 1;
        }
        if self.done == LOOKS.len() && self.last.is_some_and(|at| at <= now) {
            self.last = None;
        }
    }
    /// It knows: no more looks for this change.
    fn known(&mut self) {
        (self.done, self.last) = (LOOKS.len(), None);
    }
}

/// The front window and a mark of its title. The title itself is not kept.
fn front() -> (isize, u64) {
    let mut title = [0u16; 256];
    // SAFETY: a borrowed handle and a bounded buffer of ours.
    let (hwnd, n) = unsafe {
        let hwnd = GetForegroundWindow();
        (hwnd, GetWindowTextW(hwnd, &mut title))
    };
    let mut mark = DefaultHasher::new();
    title[..n.clamp(0, 256) as usize].hash(&mut mark);
    title.fill(0);
    (hwnd.0 as isize, mark.finish())
}

/// A black plate over `w` x `h` DIP that starts see-through and takes no click.
fn sheet(w: u32, h: u32) -> Result<Node> {
    let black = rect(w, h, 0xff000000, 0.)?
        .continuous(false)
        .keyed(SHEET)
        .entering(Appear::NONE);
    Ok(Node::leaf(w, h, Paint::Empty)?
        .keyed(1)
        .transparent()
        .with_children(vec![(0, 0, black)])?)
}

/// The sheet's window over the main screen, or `None` when it must not be: Windows would let
/// the glass and our own look see it.
fn window(ui: &Ui, [w, h]: [i32; 2]) -> Result<Option<Host<'_>>> {
    let scale = glass_sys::preview::display().percent.max(100) as f32 / 100.;
    let dip = |v: i32| (v as f32 / scale).ceil().max(1.) as u32;
    let mut host = ui.host(Kind::Overlay, &sheet(dip(w), dip(h))?, 0, false)?;
    // Not a menu over everything, for the glass under it.
    host.out_of_reads(false);
    if !keep_from_captures(host.hwnd(), true) {
        return Ok(None);
    }
    host.place([0, 0], 0., 0)?;
    host.seed(SHEET, 1., 0.)?;
    Ok(Some(host))
}

/// The guard stops: its sheet eases away before the window goes. A `game` ends that at once.
fn fade_out(
    h: &mut Host,
    input: &mut Input,
    motion: Motion,
    game: impl Fn() -> bool,
) -> Result<()> {
    if game() {
        return Ok(());
    }
    let end = h.batched(|h| h.ease(SHEET, "Opacity", 0., BACK_MS, Curve::Standard, motion))?;
    while !end.finished() && !game() {
        Input::wait_events(Some(h), &[], end.left())?;
        while input.poll(h, &[])?.is_some() {}
    }
    Ok(())
}

fn guard(stop: &AtomicBool, told: mpsc::Sender<Wake>) -> Result<()> {
    let _com = glass_sys::status::Worker::new()?;
    let ui = Ui::new()?;
    told.send(Box::new(glass_sys::preview::wake()))?;
    let events = WindowEvents::watch_changes()?;
    let flag = |wake: Box<dyn Fn() + Send + Sync>| {
        let hit = Arc::new(AtomicBool::new(false));
        let set = hit.clone();
        (hit, move || {
            set.store(true, Relaxed);
            wake();
        })
    };
    let (dimmed, on_brightness) = flag(Box::new(glass_sys::preview::wake()));
    let _brightness = brightness::subscribe(on_brightness);
    let (moved, on_mouse) = flag(Box::new(glass_sys::preview::wake()));
    let mouse = glass_sys::raw_input::PointerWake::new(on_mouse);
    let settings = glass_core::shared()?;
    let motion = || Motion::current(Preset::Smooth, "menus", |k| settings.get(k));
    let mut eye = Eye::default();
    let (mut guard, mut burst) = (Guard::default(), Burst::default());
    // What was in front at the start is not new, but it is looked at once, to know the dark.
    burst.seen(front(), Instant::now());
    let mut host: Option<(Host, [i32; 2])> = None;
    let mut leaving: Option<Done> = None;
    let mut looked = Instant::now();
    let mut input = Input::default();
    while !stop.load(Relaxed) {
        let now = Instant::now();
        let mouse_due = guard.on.then(|| looked + MOUSE);
        if guard.on && !moved.load(Relaxed) && now >= looked + MOUSE {
            mouse.arm();
        }
        let next = [
            burst.due(),
            mouse_due.filter(|&t| t > now || moved.load(Relaxed)),
            guard.on.then(|| looked + STILL),
            leaving.as_ref().map(|d| now + d.left()),
        ]
        .into_iter()
        .flatten()
        .min();
        let wait = next.map_or(Duration::MAX, |t| t.saturating_duration_since(now));
        Input::wait_events(host.as_ref().map(|h| &h.0), &[], wait)?;
        match &mut host {
            Some((h, _)) => while input.poll(h, &[])?.is_some() {},
            // The window events and the wake arrive through this thread's queue.
            None => drop(Input::pump(&mut [])?),
        }
        if stop.load(Relaxed) {
            break;
        }
        let now = Instant::now();
        // Never over a game: gone at once, no fade.
        if game_holds_screen() {
            if let Some((h, _)) = &host {
                h.seed(SHEET, 1., 0.)?;
                h.park();
            }
            (guard, burst, leaving) = (Guard::default(), Burst::default(), None);
            mouse.disarm();
            continue;
        }
        burst.seen(front(), now);
        let mut act = Do::Nothing;
        if dimmed.swap(false, Relaxed) {
            act = guard.brightness_key();
        }
        let since = now.saturating_duration_since(looked);
        let by_hand = guard.on && since >= MOUSE && moved.swap(false, Relaxed);
        let asked = again(guard.on, by_hand, since);
        if act == Do::Nothing && (burst.due().is_some_and(|t| now >= t) || asked) {
            let [_, _, w, h] = crate::corners::screen();
            let mut dots = eye.picture([0, 0, w, h], [48, 30]);
            let look = dots.as_deref().and_then(Look::of);
            if let Some(dots) = &mut dots {
                dots.fill(0);
            }
            (looked, act) = (now, guard.step(look));
            burst.looked(now);
            if act != Do::Nothing {
                burst.known();
            }
        }
        match act {
            Do::Soften(strength) => {
                let [_, _, w, h] = crate::corners::screen();
                if host.as_ref().is_some_and(|(_, size)| *size != [w, h]) {
                    host = None;
                }
                if host.is_none() {
                    host = window(&ui, [w, h])?.map(|host| (host, [w, h]));
                }
                let Some((h, _)) = &host else { continue };
                leaving = None;
                h.show_inactive()?;
                h.ease(
                    SHEET,
                    "Opacity",
                    strength,
                    DOWN_MS,
                    Curve::Standard,
                    motion(),
                )?;
            }
            Do::Back => {
                mouse.disarm();
                if let Some((h, _)) = &mut host {
                    leaving = Some(h.batched(|h| {
                        h.ease(SHEET, "Opacity", 0., BACK_MS, Curve::Standard, motion())
                    })?);
                }
            }
            Do::Nothing => {}
        }
        if leaving.as_ref().is_some_and(Done::finished) {
            leaving = None;
            if let Some((h, _)) = &host {
                h.park();
                ui.trim_idle();
            }
        }
    }
    if (guard.on || leaving.is_some())
        && let Some((h, _)) = &mut host
    {
        fade_out(h, &mut input, motion(), game_holds_screen)?;
    }
    drop(events);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn grey(v: u32) -> Vec<u32> {
        vec![v << 16 | v << 8 | v; 48 * 30]
    }
    fn look(dots: &[u32]) -> Option<Look> {
        Look::of(dots)
    }

    #[test]
    fn dark_to_white_softens_and_dark_brings_it_back() {
        let mut g = Guard::default();
        assert_eq!(g.step(look(&grey(20))), Do::Nothing);
        let Do::Soften(a) = g.step(look(&grey(255))) else {
            panic!("softens")
        };
        assert_eq!(a, 0.55);
        // Between the two lines nothing flickers.
        for v in [150, 250, 135, 200] {
            assert_eq!(g.step(look(&grey(v))), Do::Nothing, "{v}");
        }
        assert_eq!(g.step(look(&grey(30))), Do::Back);
        let Do::Soften(a) = g.step(look(&grey(230))) else {
            panic!("softens again")
        };
        assert!((a - (1. - 0.42 / (230. / 255.))).abs() < 1e-4, "{a}");
    }
    #[test]
    fn what_is_left_alone() {
        // White that was there from the start.
        let mut g = Guard::default();
        for _ in 0..3 {
            assert_eq!(g.step(look(&grey(255))), Do::Nothing);
        }
        // A grey page, and a dark picture with a white window under 55 %.
        let mut g = Guard::default();
        g.step(look(&grey(20)));
        assert_eq!(g.step(look(&grey(150))), Do::Nothing);
        g.step(look(&grey(20)));
        let mut part = grey(20);
        part[..700].fill(0xffffff);
        assert_eq!(g.step(look(&part)), Do::Nothing);
    }
    #[test]
    fn a_refusal_or_a_brightness_key_lets_go_until_it_was_dark() {
        let mut g = Guard::default();
        g.step(look(&grey(20)));
        g.step(look(&grey(255)));
        assert_eq!(g.step(None), Do::Back);
        assert_eq!(g.step(None), Do::Nothing);
        // After a refusal the first look only fills the memory.
        assert_eq!(g.step(look(&grey(255))), Do::Nothing);
        g.step(look(&grey(20)));
        assert!(matches!(g.step(look(&grey(255))), Do::Soften(_)));
        assert_eq!(g.brightness_key(), Do::Back);
        assert_eq!(g.step(look(&grey(255))), Do::Nothing);
        g.step(look(&grey(20)));
        assert!(matches!(g.step(look(&grey(255))), Do::Soften(_)));
    }
    #[test]
    fn the_look_and_its_strength() {
        assert_eq!(Look::of(&[]), None);
        let half = Look::of(&[0x000000, 0xffffff]).expect("dots");
        assert!((half.mean - 0.5).abs() < 1e-3 && half.white == 0.5);
        for v in [218, 235, 255] {
            let mut g = Guard::default();
            g.step(look(&grey(0)));
            let Do::Soften(a) = g.step(look(&grey(v))) else {
                panic!("{v}")
            };
            assert!((0.30..=0.55).contains(&a), "{a}");
        }
    }
    #[test]
    fn a_stream_of_changes_is_looked_at_a_few_times() {
        let start = Instant::now();
        let ms = |n| start + Duration::from_millis(n);
        let mut burst = Burst::default();
        let mut looks = 0;
        // A title that changes every 100 ms for 6 s.
        for t in (0..8000).step_by(10) {
            if t % 100 == 0 && t < 6000 {
                burst.seen((1, t), ms(t));
            }
            if burst.due().is_some_and(|d| ms(t) >= d) {
                burst.looked(ms(t));
                looks += 1;
            }
        }
        assert!((12..=17).contains(&looks), "{looks}");
        assert_eq!(burst.due(), None, "at rest nothing is due");
        // The same front and title again asks for nothing.
        burst.seen((1, 5900), ms(9000));
        assert_eq!(burst.due(), None);
        burst.seen((2, 0), ms(9000));
        assert_eq!(burst.due(), Some(ms(9000)));
        burst.known();
        assert_eq!(burst.due(), None);
    }
    #[test]
    fn the_sheet_starts_clear_takes_no_click_and_no_shared_screen_sees_it() -> Result<()> {
        let ui = Ui::new_proof()?;
        let mut host = ui.host(Kind::Overlay, &sheet(300, 200)?, 0, false)?;
        host.out_of_reads(false);
        assert!(keep_from_captures(host.hwnd(), true) && host.capture_excluded()?);
        host.seed(SHEET, 1., 0.)?;
        assert_eq!(host.layer(SHEET)?.Opacity()?, 0.);
        let mut input = Input::default();
        assert!(input.poll(&mut host, &[])?.is_none() && !host.visible());
        Ok(())
    }
    /// Off (or morning): the sheet eases away, and the shell's loop does not wait for it.
    #[test]
    fn a_stop_fades_the_sheet_and_blocks_nobody_and_a_game_ends_it_at_once() -> Result<()> {
        let ui = Ui::new_proof()?;
        let mut host = ui.host(Kind::Overlay, &sheet(300, 200)?, 0, false)?;
        let mut input = Input::default();
        let motion = Motion {
            instant: false,
            fade: false,
            live: true,
            preset: Preset::Smooth,
            speed: 1.,
        };
        for (game, least, most) in [(true, 0, 100), (false, 400, 2500)] {
            host.seed(SHEET, 1., 0.5)?;
            let start = Instant::now();
            fade_out(&mut host, &mut input, motion, || game)?;
            let ms = start.elapsed().as_millis();
            assert!((least..most).contains(&ms), "game {game}: {ms} ms");
        }

        let (flag, (go, wait)) = (Arc::new(AtomicBool::new(false)), mpsc::channel::<()>());
        let thread = std::thread::spawn(move || {
            let _ = wait.recv();
        });
        let mut c = Controller {
            thread: Some((flag.clone(), Box::new(|| {}), thread)),
            retry: None,
        };
        c.tick(false);
        assert!(flag.load(Relaxed) && c.thread.is_some(), "told, not joined");
        c.tick(true);
        assert!(c.thread.is_some(), "no second guard while one fades");
        go.send(())?;
        while c.thread.as_ref().is_some_and(|t| !t.2.is_finished()) {
            std::thread::yield_now();
        }
        c.tick(false);
        assert!(c.thread.is_none() && c.retry.is_none(), "it did not fail");
        Ok(())
    }
    #[test]
    fn every_way_to_the_sheet_asks_about_a_game_and_nothing_sleeps() {
        let source = include_str!("flash.rs");
        let body = &source[source.find("\nfn guard(").expect("guard")..];
        let body = &body[..body.find("\n}").expect("end")];
        assert!(body.find("game_holds_screen()") < body.find("show_inactive()"));
        assert!(!body.contains("sleep("));
        // The guard wakes by itself while the sheet is up.
        assert!(body.contains("looked + STILL") && body.contains("again(guard.on"));
    }
    #[test]
    fn the_sheet_looks_again_also_with_no_mouse() {
        for (on, moved, secs, want) in [
            (false, true, 60, false),
            (false, false, 60, false),
            (true, true, 0, false),
            (true, true, 1, true),
            (true, false, 1, false),
            (true, false, 5, true),
        ] {
            let got = again(on, moved, Duration::from_secs(secs));
            assert_eq!(got, want, "on {on} moved {moved} {secs} s");
        }
    }
}
