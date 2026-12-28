//! The glass the running shell shows where a window with its own process (Settings, Games) is
//! about to stand: the window's own first frame at its own place, so the window takes over where
//! it stands. games-window reads this same file (`#[path]`).
use glass_ui::{Appear, Done, Event, Host, Input, Motion};
use std::time::{Duration, Instant};
use windows::{
    Win32::{
        Foundation::{HWND, LPARAM, LRESULT, WPARAM},
        UI::{
            Shell::{DefSubclassProc, SetWindowSubclass},
            WindowsAndMessaging::*,
        },
    },
    core::{HSTRING, Result, w},
};

/// How long the plate waits for its window before it leaves again.
const WAIT: Duration = Duration::from_secs(3);

/// The plate of the window with this title.
pub struct Plate(pub &'static str);
impl Plate {
    fn find(&self, doing: &str) -> Option<HWND> {
        let title = HSTRING::from(format!("{}{doing}", self.0));
        // SAFETY: a lookup by class and title; the window it finds is not touched.
        unsafe { FindWindowW(w!("GlassV2.Host"), &title) }.ok()
    }
    fn shown(&self, doing: &str) -> Option<HWND> {
        self.find(doing)
            // SAFETY: a read of a window handle.
            .filter(|h| unsafe { IsWindowVisible(*h) }.as_bool())
    }
    fn name(&self, hwnd: HWND, doing: &str) {
        let title = HSTRING::from(format!("{}{doing}", self.0));
        // SAFETY: only our own freshly created host window is named.
        let _ = unsafe { SetWindowTextW(hwnd, &title) };
    }
    /// The window's own process is about to stand there: too late for a plate.
    pub fn announce(&self, hwnd: HWND) {
        self.name(hwnd, " arrives");
    }
    pub fn arriving(&self) -> bool {
        self.is_open() || self.find(" arrives").is_some()
    }
    pub fn is_open(&self) -> bool {
        self.shown("").is_some()
    }
    /// The shell's plate, out of screen reads from here on. One that is still opening is waited
    /// for: the window stands at full strength, so taking over sooner cut the opening short.
    pub fn take(&self) -> Option<HWND> {
        let plate = self.shown(" opens")?;
        let mut heard = Instant::now();
        loop {
            let answer = ask(plate, true);
            if answer == OPENING {
                heard = Instant::now();
            }
            let still_shown = self.shown(" opens") == Some(plate);
            match next(answer, still_shown, heard.elapsed()) {
                Next::Take => return Some(plate),
                Next::Wait if glass_ui::flush_frame().is_ok() => {}
                _ => {
                    // It is on top: left alone it would cover the window until its own `WAIT`.
                    close(plate);
                    return None;
                }
            }
        }
    }
    /// Opens our own host as the plate, for [`hold`]. None: its window came first.
    pub fn open(
        &self,
        host: &mut Host,
        root: usize,
        appear: Appear,
        motion: Motion,
    ) -> Result<Option<Done>> {
        come(host, root, appear, motion, |host| self.present(host))
    }
    /// Shows our own host as the plate: on top, and never the active window. False: its window
    /// came first.
    fn present(&self, host: &Host) -> Result<bool> {
        let hwnd = host.hwnd();
        // SAFETY: only our own freshly created host window is restyled and shown.
        unsafe {
            let ex = GetWindowLongW(hwnd, GWL_EXSTYLE);
            SetWindowLongW(hwnd, GWL_EXSTYLE, ex | WS_EX_NOACTIVATE.0 as i32);
            self.name(hwnd, " opens");
            hear(hwnd, false);
            let _ = SetWindowPos(
                hwnd,
                Some(HWND_TOPMOST),
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_SHOWWINDOW | SWP_NOACTIVATE,
            );
        }
        // The window may have looked for the plate just before it stood: then it opens by itself.
        Input::pump(&mut [])?;
        Ok(!self.arriving())
    }
}
/// `show` turns the queue, which hands the compositor what the host looks like then: it is clear
/// before, or one frame shows it whole ahead of its own opening. None: `show` said no.
fn come(
    host: &mut Host,
    root: usize,
    appear: Appear,
    motion: Motion,
    show: impl FnOnce(&Host) -> Result<bool>,
) -> Result<Option<Done>> {
    // Full size: the opening's own first key makes it small. With Reduce motion nothing scales it
    // back up, and a smaller seed stayed.
    host.seed(root, 1., 0.)?;
    if !show(host)? {
        return Ok(None);
    }
    host.batched(|h| h.transition(root, appear, false, motion))
        .map(Some)
}
/// Stands until the window has taken over, which it may once `opening` has landed. True: none
/// came, so the plate leaves as a window does.
pub fn hold(
    host: &mut Host,
    input: &mut Input,
    opening: Done,
    stopped: &dyn Fn() -> bool,
) -> Result<bool> {
    let end = Instant::now() + WAIT;
    let mut opening = Some(opening);
    while !stopped() {
        while let Some(e) = input.poll(host, &[])? {
            if e == Event::Close {
                return Ok(false);
            }
        }
        if !host.visible() {
            return Ok(false);
        }
        let left = end.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return Ok(true);
        }
        if opening.take_if(|o| o.finished()).is_some() {
            hear(host.hwnd(), true);
        }
        Input::wait(host, opening.as_ref().map_or(left, |o| o.left().min(left)))?;
    }
    Ok(false)
}
/// The window has just been shown over the plate. A queue turn hands its drawing to the
/// compositor, one frame takes it and one shows it: only then may the plate go.
pub fn end(plate: HWND) -> Result<()> {
    Input::pump(&mut [])?;
    glass_ui::flush_frame()?;
    glass_ui::flush_frame()?;
    close(plate);
    Ok(())
}
fn close(plate: HWND) {
    // SAFETY: the plate closes itself; a stale handle fails harmlessly.
    let _ = unsafe { PostMessageW(Some(plate), WM_CLOSE, WPARAM(0), LPARAM(0)) };
}
/// Asks the plate to stay out of screen reads (0), or back in them (1): the window's glass
/// is cut from what is behind both.
fn step_aside() -> u32 {
    // SAFETY: a fixed name; Windows answers every process with the same number.
    unsafe { RegisterWindowMessageW(w!("GlassV2.Plate")) }
}
/// The plate answers [`ask_aside`]; it steps aside only once it `stands`, its opening over.
pub fn hear(hwnd: HWND, stands: bool) {
    // SAFETY: our own window on this thread; the subclass lives as long as the window, and
    // setting it again only changes its number.
    let _ = unsafe { SetWindowSubclass(hwnd, Some(on_plate), 2, usize::from(stands)) };
}
/// The plate's answers; 0 is no plate.
const DONE: usize = 1;
const OPENING: usize = 2;
/// How long a shown plate may stay silent before the window opens without it.
const SILENT: Duration = Duration::from_secs(1);
#[derive(Debug, PartialEq)]
enum Next {
    Take,
    Wait,
    GiveUp,
}
/// What the window does with the plate's answer. A plate too busy to answer in time looks like no
/// plate, but it still stands on top: it is asked again. `waited`: since it last answered.
fn next(answer: usize, still_shown: bool, waited: Duration) -> Next {
    match answer {
        DONE => Next::Take,
        OPENING => Next::Wait,
        _ if still_shown && waited < SILENT => Next::Wait,
        _ => Next::GiveUp,
    }
}
/// What the window sends the plate; true: it did it.
pub fn ask_aside(plate: HWND, aside: bool) -> bool {
    ask(plate, aside) == DONE
}
fn ask(plate: HWND, aside: bool) -> usize {
    let mut answer = 0;
    // SAFETY: a registered message, answered at once by `on_plate`; bounded wait.
    let _ = unsafe {
        SendMessageTimeoutW(
            plate,
            step_aside(),
            WPARAM(usize::from(!aside)),
            LPARAM(0),
            SMTO_ABORTIFHUNG,
            100,
            Some(&mut answer),
        )
    };
    answer
}
unsafe extern "system" fn on_plate(
    hwnd: HWND,
    msg: u32,
    w: WPARAM,
    l: LPARAM,
    _: usize,
    stands: usize,
) -> LRESULT {
    // SAFETY: our own window, on its thread; everything else goes on as before.
    unsafe {
        if msg != 0 && msg == step_aside() {
            if w.0 == 0 && stands == 0 {
                return LRESULT(OPENING as isize);
            }
            let to = if w.0 == 0 {
                WDA_EXCLUDEFROMCAPTURE
            } else {
                WDA_NONE
            };
            let _ = SetWindowDisplayAffinity(hwnd, to);
            return LRESULT(DONE as isize);
        }
        DefSubclassProc(hwnd, msg, w, l)
    }
}
/// The window opened under a plate that was only slow to answer, and stayed covered for 3 s.
#[test]
fn a_busy_plate_is_asked_again_and_never_left_on_top() {
    let ms = Duration::from_millis;
    for (answer, shown, waited, then) in [
        (0, true, ms(100), Next::Wait),
        (0, true, ms(1100), Next::GiveUp),
        (0, false, ms(0), Next::GiveUp),
        (0, false, ms(1100), Next::GiveUp),
        (DONE, true, ms(1100), Next::Take),
        (DONE, false, ms(0), Next::Take),
        (OPENING, true, ms(100), Next::Wait),
        (OPENING, true, ms(1100), Next::Wait),
    ] {
        assert_eq!(
            next(answer, shown, waited),
            then,
            "{answer} {shown} {waited:?}"
        );
    }
    let source = include_str!("plate.rs");
    let take = source.split_once("pub fn take(&self)").map_or("", |s| s.1);
    let take = take.split_once("pub fn open(").map_or("", |s| s.0);
    assert!(take.contains("match next(") && take.contains("close(plate);"));
}
/// Hidden: every frame from the one that shows the plate on is at least as strong as the last.
#[test]
fn a_plate_never_shows_before_its_opening() -> Result<()> {
    use glass_ui::{Kind, Node, Paint, Preset, diagnostics::Observer};
    let ui = glass_ui::Ui::new_proof()?;
    let white = Paint::Rect {
        argb: u32::MAX,
        radius: 0.,
        border: None,
    };
    // (a capture leaves out the opacity of the layer it is taken of)
    let plate = Node::leaf(200, 60, white)?.keyed(2);
    let tree = Node::leaf(200, 60, Paint::Empty)?
        .keyed(1)
        .transparent()
        .with_children(vec![(0, 0, plate)])?;
    let mut host = ui.host(Kind::Bar, &tree, 100, false)?;
    let mut o = Observer::proof(&host)?;
    let mut film = |ms: u64| -> Result<Vec<u8>> {
        let (start, mut out) = (Instant::now(), vec![]);
        while start.elapsed() < Duration::from_millis(ms) {
            Input::pump(&mut [])?;
            glass_ui::flush_frame()?;
            o.inspect_fixture(None, |w, _, px| {
                out.push(px[((30 * w + 100) * 4 + 3) as usize])
            })?;
        }
        Ok(out)
    };
    let m = Motion::resolve(Preset::Snappy, "windows", |_| None, true, false, false);
    let appear = Appear {
        ms: 300.,
        ..Appear::ENTER
    };
    // One whose window came first stays clear.
    assert!(come(&mut host, 2, appear, m, |_| Ok(false))?.is_none());
    // Reduce motion only fades: the plate has the window's size from the start.
    let still = Motion::resolve(
        Preset::Snappy,
        "windows",
        |k| (k == "reduce_motion").then_some("1"),
        true,
        false,
        false,
    );
    assert!(come(&mut host, 2, appear, still, |_| Ok(true))?.is_some());
    assert_eq!(host.layer(2)?.Scale()?.X, 1.);
    let mut before = vec![];
    let done = come(&mut host, 2, appear, m, |_| {
        before = film(100)?;
        Ok(true)
    })?;
    assert!(done.is_some());
    let seen = film(600)?;
    // (a picture with nothing in it may come as no frame at all)
    assert!(before.iter().all(|a| *a == 0), "{before:?}");
    assert!(seen.is_sorted() && seen.last() == Some(&255), "{seen:?}");
    let fading = seen.iter().filter(|a| (1..255).contains(*a)).count();
    assert!(fading > 3, "{seen:?}");
    Ok(())
}
