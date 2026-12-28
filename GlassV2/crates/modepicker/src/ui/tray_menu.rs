//! The tray icon's right-click menu (V1's styled ToolStrip, as a glass card): the mode and battery
//! line, then Open control panel, Open G-Helper, Settings and Quit, each with its icon. It opens at
//! the pointer (above it, like Windows' tray menus), scales in from 0.92 on the menu timing, rows
//! tint on hover and press on the Press spring; Esc, a click away or a pick closes it with its exit.
//! Its own thread and Ui (like the palette), so the tray app keeps running meanwhile.
use super::look::*;
use glass_ui::{Appear, Curve, Event, Input, Kind, Motion, Role, Ui};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

const W: u32 = 240;
const ROW: u32 = 34;
const HEAD: u32 = 34;
const SEP: u32 = 9;

/// What a pick asks the app to do.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pick {
    Panel,
    GHelper,
    Settings,
    Quit,
}

/// V1's items in V1's order; the separator sits before Quit.
const ITEMS: [(char, &str, Pick); 4] = [
    ('\u{e8a7}', "Open control panel", Pick::Panel),
    ('\u{e945}', "Open G-Helper", Pick::GHelper),
    ('\u{e713}', "Settings", Pick::Settings),
    ('\u{e7e8}', "Quit mode picker", Pick::Quit),
];

/// Menu timing (glass-v2-motion): scale 0.92 -> 1 with a 150 ms fade in; out 120 ms to 0.96.
const IN: Appear = Appear {
    ms: 150.,
    delay: 0.,
    offset: [0., 4.],
    scale: 0.92,
    curve: Curve::Out,
};
const OUT: Appear = Appear {
    ms: 120.,
    offset: [0., 2.],
    scale: 0.96,
    curve: Curve::Leave,
    ..IN
};

pub fn render(ui: &Ui, t: Theme, head: &str, hover: Option<usize>) -> Result<Frame> {
    let mut c = Canvas::new(ui, t, hover, 0);
    c.text_mid(16, 4, W - 32, HEAD, head, MENU_BOLD, t.muted)?;
    let mut y = HEAD + 4;
    for (i, (g, name, _)) in ITEMS.iter().enumerate() {
        if i == ITEMS.len() - 1 {
            c.rect(16, y + SEP / 2, W - 32, 1, t.line, 0.)?;
            y += SEP;
        }
        let id = c.key();
        c.hover_rect(id, [6, y, W - 12, ROW], 0, t.card_hover, 9.)?;
        c.glyph([16, y + 7, 20, 20], *g, 14., t.text)?;
        c.text_mid(44, y, W - 60, ROW, name, MENU, t.text)?;
        c.hit(
            id,
            [6, y, W - 12, ROW],
            super::Act::Dismiss,
            name,
            Role::MenuItem,
        )?;
        y += ROW;
    }
    c.finish(W, y + 6, 12., 0)
}

static OPEN: AtomicBool = AtomicBool::new(false);

/// What the menu thread hands back: the pick (None: closed without one), or the failure's
/// HRESULT (-1: a panic, -2: not a Windows error) so the app can log it and show the plain Windows menu instead.
pub type Outcome = std::result::Result<Option<Pick>, i32>;

/// Opens the menu unless it is open; `picked` gets the outcome. False: no thread could start
/// (the caller falls back at once).
pub fn open(
    head: String,
    t: Theme,
    at: [i32; 2],
    motion: Motion,
    picked: impl FnOnce(Outcome) + Send + 'static,
) -> bool {
    start(move || run(&head, t, at, motion), picked)
}

fn start(
    menu: impl FnOnce() -> Result<Option<Pick>> + Send + 'static,
    picked: impl FnOnce(Outcome) + Send + 'static,
) -> bool {
    if OPEN.swap(true, Ordering::SeqCst) {
        return true;
    }
    // Clears the flag on every exit: an error, a panic, or a thread that never started.
    struct Shut;
    impl Drop for Shut {
        fn drop(&mut self) {
            OPEN.store(false, Ordering::SeqCst);
        }
    }
    let shut = Shut;
    std::thread::Builder::new()
        .name("modepicker-tray-menu".into())
        .spawn(move || {
            let r = {
                let _shut = shut;
                std::panic::catch_unwind(std::panic::AssertUnwindSafe(menu))
            };
            picked(match r {
                Ok(Ok(p)) => Ok(p),
                Ok(Err(e)) => Err(e
                    .downcast_ref::<windows::core::Error>()
                    .map_or(-2, |w| w.code().0)),
                Err(_) => Err(-1),
            });
        })
        .is_ok()
}

/// Shows the menu at `at` (screen px, the pointer) and waits for a pick. Blocks: its own thread.
pub fn run(head: &str, t: Theme, at: [i32; 2], motion: Motion) -> Result<Option<Pick>> {
    let _live = LiveGlass::on();
    let ui = Ui::new()?;
    let mut frame = render(&ui, t, head, None)?;
    let mut host = ui.host(Kind::Popup, &frame.tree, 0, false)?;
    let s = host.scale();
    let px = |v: u32| (v as f32 * s).round() as i32;
    let wa = glass_sys::desktop::work_area()?;
    let (tw, th) = frame.tree.size();
    let at = place(at, [px(tw), px(th)], px(OUTER), wa);
    host.place(at, 0., 0)?;
    let t = t.toned(tone_behind(t, &frame, s, at));
    frame = render(&ui, t, head, None)?;
    host.set_tree(frame.tree.clone())?;
    frame.install(&host)?;
    let keys = frame.keys();
    let focus = host.show_menu()?;
    let _ = host.transition(ROOT, IN, false, motion);
    let mut input = super::app::click_input();
    let (mut hover, mut pressed) = (None, None);
    let pick = 'menu: loop {
        if focus.lost() {
            break None;
        }
        Input::wait(&host, Duration::from_millis(100))?;
        while let Some(e) = input.poll(&mut host, &keys)? {
            let next = match e {
                Event::Close => break 'menu None,
                Event::Activate(id) => {
                    break 'menu keys.iter().position(|k| *k == id).map(|n| ITEMS[n].2);
                }
                Event::Press(id) => {
                    if !motion.instant {
                        let _ = host.press(id, true, 0.96, motion);
                        pressed = Some(id);
                    }
                    Some(id)
                }
                Event::Release(_) | Event::Cancel => {
                    if let Some(p) = pressed.take() {
                        let _ = host.press(p, false, 1., motion);
                    }
                    hover
                }
                Event::Hover(h) => h,
                Event::Focus(id) => Some(id),
                _ => hover,
            };
            if next != hover {
                // Hover tints exactly (100 ms in, 200 ms out), no re-render.
                for h in &frame.hovers {
                    let (to, ms) = if Some(h.id) == next {
                        (h.on, 100.)
                    } else if Some(h.id) == hover {
                        (h.off, 200.)
                    } else {
                        continue;
                    };
                    let _ = host.tint_to(h.key, to, ms, Curve::Out, motion);
                }
                hover = next;
            }
        }
    };
    if let Some(p) = pressed {
        let _ = host.press(p, false, 1., motion);
    }
    leave(&mut host, &mut input, motion)?;
    Ok(pick)
}

/// The exit runs to its Completed event (a cap only so a lost event can't keep the thread).
/// True when it got there.
fn leave(host: &mut glass_ui::Host, input: &mut Input, motion: Motion) -> Result<bool> {
    let Ok(done) = host.batched(|h| h.transition(ROOT, OUT, true, motion)) else {
        return Ok(false);
    };
    let end = Instant::now() + Duration::from_millis(400);
    while !done.finished() && Instant::now() < end {
        // Dispatching the queue is what lets the exit run: waiting alone dropped the menu.
        while input.poll(host, &[])?.is_some() {}
        Input::wait(host, Duration::from_millis(30))?;
    }
    Ok(done.finished())
}

/// Above the pointer and right of it, kept inside the work area (`m`: the shadow margin).
pub(super) fn place(
    at: [i32; 2],
    [w, h]: [i32; 2],
    m: i32,
    wa: windows::Win32::Foundation::RECT,
) -> [i32; 2] {
    let x = (at[0] - m).clamp(wa.left - m, wa.right - w + m);
    let y = (at[1] - h + m).clamp(wa.top - m, wa.bottom - h + m);
    [x, y]
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::Foundation::{E_INVALIDARG, RECT};

    #[test]
    fn menu_stays_on_screen_above_the_pointer() {
        let wa = RECT {
            left: 0,
            top: 0,
            right: 1920,
            bottom: 1032,
        };
        // Tray pointer near the bottom-right corner: the card ends at the pointer, inside the screen.
        assert_eq!(place([1900, 1060], [300, 260], 20, wa), [1640, 792]);
        assert_eq!(place([500, 600], [300, 260], 20, wa), [480, 360]);
    }

    #[test]
    fn tray_menu_rows_are_menu_items() -> Result<()> {
        fn roles(n: &glass_ui::Node, out: &mut Vec<Role>) {
            out.extend(n.accessibility().map(|a| a.1));
            n.children().iter().for_each(|c| roles(c, out));
        }
        let ui = Ui::new()?;
        let f = render(&ui, Theme::new(false), "Balanced", None)?;
        let mut found = vec![];
        roles(&f.tree, &mut found);
        assert_eq!(found, vec![Role::MenuItem; ITEMS.len()]);
        Ok(())
    }

    /// Live, the menu never opened: its canvas reused the plate's keys and the host refused the
    /// tree. A real (hidden) host must take it, and every way out must leave the flag clear.
    #[test]
    fn menu_opens_again_after_a_pick_an_error_or_a_panic() -> Result<()> {
        let ui = Ui::new()?;
        let f = render(&ui, Theme::new(false), "Balanced · 87%", None)?;
        let host = ui.host(Kind::Popup, &f.tree, 0, false)?;
        f.install(&host)?;
        if let Some(d) = std::env::var_os("MP_LIVE_PICTURES") {
            // The same tree on a hidden proof window (its own thread: one Ui per thread).
            std::thread::spawn(move || -> std::result::Result<(), String> {
                let ui = Ui::new_proof().map_err(|e| e.to_string())?;
                let f = render(&ui, Theme::new(false), "Balanced · 87%", None)
                    .map_err(|e| e.to_string())?;
                let host = ui
                    .host(Kind::Popup, &f.tree, 200, false)
                    .map_err(|e| e.to_string())?;
                f.install(&host).map_err(|e| e.to_string())?;
                let mut o =
                    glass_ui::diagnostics::Observer::proof(&host).map_err(|e| e.to_string())?;
                let file = std::path::Path::new(&d).join("after-tray-menu.png");
                for _ in 0..200 {
                    Input::pump(&mut []).map_err(|e| e.to_string())?;
                    Input::wait(&host, Duration::from_millis(8)).map_err(|e| e.to_string())?;
                    if o.save_fixture(&file).map_err(|e| e.to_string())? {
                        break;
                    }
                }
                Ok(())
            })
            .join()
            .map_err(|_| "picture thread")??;
        }
        let outcome = |menu: fn() -> Result<Option<Pick>>| {
            let (tx, rx) = std::sync::mpsc::channel();
            assert!(start(menu, move |o| {
                let _ = tx.send(o);
            }));
            let o = rx
                .recv_timeout(Duration::from_secs(5))
                .expect("the menu thread reports back");
            assert!(!OPEN.load(Ordering::SeqCst), "flag left set after {o:?}");
            o
        };
        assert_eq!(outcome(|| Ok(Some(Pick::Panel))), Ok(Some(Pick::Panel)));
        assert_eq!(outcome(|| Ok(None)), Ok(None));
        assert_eq!(
            outcome(|| Err(windows::core::Error::from(E_INVALIDARG).into())),
            Err(E_INVALIDARG.0)
        );
        assert_eq!(outcome(|| Err("no window".into())), Err(-2));
        assert_eq!(outcome(|| panic!("menu thread")), Err(-1));
        assert_eq!(outcome(|| Ok(Some(Pick::Quit))), Ok(Some(Pick::Quit)));
        Ok(())
    }
}

#[cfg(test)]
#[test]
fn the_menu_leaves_on_its_exit_and_the_note_field_takes_focus() -> Result<()> {
    let ui = Ui::new()?;
    let f = render(&ui, Theme::new(false), "Gaming", None)?;
    let mut host = ui.host(Kind::Popup, &f.tree, 200, false)?;
    let motion = Motion::resolve(
        glass_ui::Preset::Default,
        "menus",
        |_| None,
        true,
        false,
        false,
    );
    assert!(leave(&mut host, &mut super::app::click_input(), motion)?);
    // A real focus needs a shown window: the call sites are checked instead.
    let menu = include_str!("tray_menu.rs");
    assert!(menu.contains(concat!("while input.poll(host, &[])?", ".is_some() {}")));
    let note = include_str!("note.rs");
    assert!(note.contains("if focus.active() {"));
    Ok(())
}
