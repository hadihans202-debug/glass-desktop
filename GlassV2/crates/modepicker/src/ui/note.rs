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
pub fn open(file: PathBuf, light: bool, gate: Gate) {
    if OPEN.swap(true, Ordering::SeqCst) {
        return;
    }
    let _ = std::thread::Builder::new()
        .name("modepicker-note".into())
        .spawn(move || {
            let _ = run(&file, light, gate);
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

fn run(file: &std::path::Path, light: bool, gate: Gate) -> Result<()> {
    let ui = Ui::new()?;
    let t = Theme::new(light);
    let mut c = Canvas::new(&ui, t, None, 0);
    c.text(16, 18, W - 32, "QUICK NOTE", OVERLINE, t.muted)?;
    c.rect(16, 40, W - 32, 40, t.card, 12.)?;
    let foot = "Enter to save · Shift+Enter new line · Esc";
    c.text_mid(16, H - 40, W - 32, 22, foot, FOOTER, t.muted)?;
    let f = c.finish(W, H, 15., 0)?;
    let mut host = ui.host(Kind::Popup, &f.tree, 0, false)?;
    let s = host.scale();
    let px = |v: u32| (v as f32 * s).round() as i32;
    let wa = glass_sys::desktop::work_area()?;
    let (tw, th) = f.tree.size();
    host.place(
        [
            wa.right - px(tw) - px(16) + px(OUTER),
            wa.bottom - px(th) - px(16) + px(OUTER),
        ],
        0.,
        0,
    )?;
    f.install(&host)?;
    let _focus = host.show_menu()?;
    // Opaque colours for the edit control: the field over the panel's glass.
    let (bg, ink) = if light {
        (0xfff4f5f9_u32, t.text)
    } else {
        (0xff2a2c36_u32, t.text)
    };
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
            }
            let front = GetForegroundWindow();
            if front != parent && front != tb.host().hwnd() {
                break 'run false;
            }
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
        && let Some(entry) = crate::extras::note_entry(&crate::planner::sys::local_time(), &typed)
    {
        // A notes file that can't be read is never written over.
        let old = match std::fs::read_to_string(file) {
            Ok(t) => t,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => String::new(),
            Err(_) => return Ok(()),
        };
        os::save_atomic(gate, file, &(old + &entry));
    }
    Ok(())
}
