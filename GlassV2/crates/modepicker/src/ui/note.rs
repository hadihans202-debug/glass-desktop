//! V1 NoteForm (Ctrl+Alt+N): a small card at the bottom right with one line to type; Enter adds
//! it to Quick Notes.txt with the time, Esc or a click away closes it. Its own thread and Ui, so
//! the tray app never waits on it. Nothing typed is logged.
// glass-ui's TextBox is single-line: Shift+Enter puts a "⏎" mark that becomes a new line on save.
use super::look::*;
use crate::extras::os::{self, Gate};
use glass_ui::{Input, Kind, TextBox, Ui};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;
use windows::Win32::{
    Foundation::*,
    Graphics::Gdi::*,
    UI::{Input::KeyboardAndMouse::*, Shell::*, WindowsAndMessaging::*},
};

const W: u32 = 420;
const H: u32 = 128;
static OPEN: AtomicBool = AtomicBool::new(false);
/// On screen (or opening), so the app doesn't trim memory under it.
pub fn showing() -> bool {
    OPEN.load(Ordering::SeqCst)
}

/// Opens the note card unless one is open already.
pub fn open(file: PathBuf, t: Theme, gate: Gate, spared: impl FnOnce() + Send + 'static) {
    if OPEN.swap(true, Ordering::SeqCst) {
        return;
    }
    let _ = std::thread::Builder::new()
        .name("modepicker-note".into())
        .spawn(move || {
            let _ = run(&file, t, gate, spared);
            OPEN.store(false, Ordering::SeqCst);
        });
}

/// Theme colours for the native box (as games-window's fields do).
unsafe extern "system" fn paint(
    hwnd: HWND,
    msg: u32,
    w: WPARAM,
    l: LPARAM,
    _: usize,
    colours: usize,
) -> LRESULT {
    // SAFETY: the parent receives a borrowed paint DC from its own EDIT child.
    unsafe {
        if msg == WM_CTLCOLOREDIT {
            let dc = HDC(w.0 as _);
            let bgr = |argb: u32| {
                COLORREF(((argb & 0xff) << 16) | (argb & 0xff00) | ((argb >> 16) & 0xff))
            };
            let (bg, fg) = (bgr(colours as u32), bgr((colours >> 32) as u32));
            SetTextColor(dc, fg);
            SetBkColor(dc, bg);
            SetDCBrushColor(dc, bg);
            return LRESULT(GetStockObject(DC_BRUSH).0 as isize);
        }
        DefSubclassProc(hwnd, msg, w, l)
    }
}

/// Opaque, the edit control's own colour: its square never shows in the rounded field.
fn field_fill(t: Theme) -> u32 {
    if t.light { 0xfff4f5f9 } else { 0xff2a2c36 }
}
fn card(ui: &Ui, t: Theme) -> Result<Frame> {
    let mut c = Canvas::new(ui, t, None, 0);
    c.text(16, 18, W - 32, "QUICK NOTE", OVERLINE, t.muted)?;
    c.rect(16, 40, W - 32, 40, field_fill(t), 12.)?;
    let foot = "Enter to save · Shift+Enter new line · Esc";
    c.text_mid(16, H - 40, W - 32, 22, foot, FOOTER, t.muted)?;
    c.finish(W, H, 15., 0)
}

/// Bottom right, 16 DIP in (V1), or as far above a Dock that reaches there. `w` and `h`: with the
/// shadow.
pub(super) fn origin(wa: RECT, dock: Option<[i32; 4]>, (w, h): (u32, u32), s: f32) -> [i32; 2] {
    let px = |v: u32| (v as f32 * s).round() as i32;
    let x = wa.right - px(w - OUTER + 16);
    let under = dock.filter(|d| d[2] > x + px(OUTER) && d[1] < wa.bottom);
    let floor = under.map_or(wa.bottom, |d| d[1]);
    [x, floor - px(h - OUTER + 16)]
}

fn run(file: &std::path::Path, t: Theme, gate: Gate, spared: impl FnOnce()) -> Result<()> {
    let _live = LiveGlass::on();
    let ui = Ui::new()?;
    let mut f = card(&ui, t)?;
    let mut host = ui.host(Kind::Popup, &f.tree, 0, false)?;
    let s = host.scale();
    let dock = glass_sys::desktop::dock_plate().map(|d| d.rect);
    let at = origin(glass_sys::desktop::work_area()?, dock, f.tree.size(), s);
    host.place(at, 0., 0)?;
    let t = t.toned(tone_behind(t, &f, s, at));
    f = card(&ui, t)?;
    host.set_tree(f.tree.clone())?;
    let (bg, ink) = (field_fill(t), t.text);
    f.install(&host)?;
    let focus = host.show_menu()?;
    // Refused (a game holds the screen): build no edit control over it.
    if focus.lost() {
        return Ok(());
    }
    let field = [
        (OUTER + 28) as i32,
        (OUTER + 50) as i32,
        (W - 56) as i32,
        20,
    ];
    let tb = TextBox::new(&mut host, "Quick note", field)?;
    let edit = tb.hwnd();
    // SAFETY: our own edit and its parent on this thread; the font outlives the control (deleted
    // after the TextBox is dropped) and the subclass is removed before that.
    let (parent, font) = unsafe {
        let parent = GetParent(edit)?;
        let _ = SetWindowSubclass(
            parent,
            Some(paint),
            7,
            (bg as usize) | ((ink as usize) << 32),
        );
        let font = CreateFontW(
            -(12.67 * s).round() as i32,
            0,
            0,
            0,
            400,
            0,
            0,
            0,
            DEFAULT_CHARSET,
            OUT_DEFAULT_PRECIS,
            CLIP_DEFAULT_PRECIS,
            CLEARTYPE_QUALITY,
            0,
            windows::core::w!("Segoe UI Variable Text"),
        );
        SendMessageW(
            edit,
            WM_SETFONT,
            Some(WPARAM(font.0 as usize)),
            Some(LPARAM(1)),
        );
        (parent, font)
    };
    tb.show();
    tb.focus(true)?;
    let save = 'run: loop {
        let mut msg = MSG::default();
        // SAFETY: dispatch this thread's queue; keys reach only our edit control.
        unsafe {
            while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
                if msg.message == WM_QUIT {
                    break 'run false;
                }
                if msg.hwnd == edit && msg.message == WM_KEYDOWN {
                    let vk = VIRTUAL_KEY(msg.wParam.0 as u16);
                    match vk {
                        VK_RETURN if GetKeyState(VK_SHIFT.0 as i32) < 0 => {
                            let mark = [0x23ce_u16, 0];
                            SendMessageW(
                                edit,
                                0x00C2, // EM_REPLACESEL
                                Some(WPARAM(1)),
                                Some(LPARAM(mark.as_ptr() as isize)),
                            );
                            continue;
                        }
                        VK_RETURN => break 'run true,
                        VK_ESCAPE => break 'run false,
                        _ if tb.key(vk, GetKeyState(VK_CONTROL.0 as i32) < 0) => continue,
                        _ => {}
                    }
                }
                if matches!(msg.message, WM_CHAR)
                    && msg.hwnd == edit
                    && matches!(msg.wParam.0, 13 | 27)
                {
                    continue; // no beep for keys handled above
                }
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
                // Alt+F4 in the box arrives here as a close of the note: nothing is saved.
                if msg.message == WM_CLOSE && msg.hwnd == tb.host().hwnd() {
                    break 'run false;
                }
            }
            let front = GetForegroundWindow();
            if front != parent && front != tb.host().hwnd() {
                break 'run false;
            }
        }
        // The card takes the keyboard a moment after it opens (show_menu queues it):
        // whenever it holds it, the field gets it.
        if focus.active() {
            tb.focus(true)?;
        }
        Input::wait(tb.host(), Duration::from_millis(250))?;
    };
    let typed = String::from_utf16_lossy(&tb.text()).replace('\u{23ce}', "\n");
    tb.focus(false)?;
    // SAFETY: undo our subclass, then free our font once the control is gone.
    unsafe {
        let _ = RemoveWindowSubclass(parent, Some(paint), 7);
        drop(tb);
        let _ = DeleteObject(font.into());
    }
    if save
        && gate.allow()
        && let Some(entry) = crate::extras::note_entry(&crate::planner::sys::local_time(), &typed)
        && save_note(file, &entry, |p, t| os::save_atomic(gate, p, t))
    {
        spared();
    }
    Ok(())
}

/// Adds `entry` to the notes file; when that can't be done, to a second file beside it.
/// True when the second file took it: the writer has to be told where it went.
fn save_note(
    file: &std::path::Path,
    entry: &str,
    save: impl FnOnce(&std::path::Path, &str) -> bool,
) -> bool {
    // A notes file that can't be read is never written over.
    let old = match std::fs::read_to_string(file) {
        Ok(t) => Some(t),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Some(String::new()),
        Err(_) => None,
    };
    if old.is_some_and(|old| save(file, &(old + entry))) {
        return false;
    }
    // Appended, so nothing there needs reading. If this fails too, nothing more can be done.
    use std::io::Write;
    std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(file.with_file_name("Quick Notes (unsaved).txt"))
        .and_then(|mut f| f.write_all(entry.as_bytes()))
        .is_ok()
}

#[test]
fn a_note_in_the_second_file_is_announced() {
    let run = include_str!("note.rs");
    // The code only: the asserts below would otherwise find themselves.
    let run = &run[..run.find("#[test]").expect("tests")];
    assert!(run.contains("&& save_note(file, &entry, |p, t| os::save_atomic(gate, p, t))"));
    assert!(run.contains("        spared();"));
    let app = include_str!("app/more.rs");
    assert!(app.contains("Done::NoteSpared => self.show_card(card::note_spared())?,"));
    assert_eq!(
        app.matches("note::open(").count(),
        1,
        "one way in: it listens"
    );
}

#[test]
fn a_note_is_never_dropped() {
    let dir = std::env::temp_dir().join(format!("modepicker-note-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("dir");
    let (file, spare) = (
        dir.join("Quick Notes.txt"),
        dir.join("Quick Notes (unsaved).txt"),
    );
    let write = |p: &std::path::Path, t: &str| std::fs::write(p, t).is_ok();
    // Saved in another text format: kept as it is.
    std::fs::write(&file, [0xff, 0xfe, b'a', 0]).expect("write");
    assert!(
        save_note(&file, "one\r\n", write),
        "told it went to the spare"
    );
    assert_eq!(std::fs::read(&file).expect("kept"), [0xff, 0xfe, b'a', 0]);
    assert_eq!(std::fs::read_to_string(&spare).expect("spare"), "one\r\n");
    // A save that fails.
    std::fs::remove_file(&file).expect("remove");
    save_note(&file, "two\r\n", |_, _| false);
    assert_eq!(
        std::fs::read_to_string(&spare).expect("spare"),
        "one\r\ntwo\r\n"
    );
    assert!(!save_note(&file, "three\r\n", write));
    assert_eq!(std::fs::read_to_string(&file).expect("saved"), "three\r\n");
    let _ = std::fs::remove_dir_all(&dir);
}
