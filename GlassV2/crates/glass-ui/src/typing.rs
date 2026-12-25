//! Typing in a drawn field with the native `TextBox`: caret, selection, mouse, Ctrl+A, paste,
//! undo and IME come from the Windows edit control. The box sits over the field only while it
//! has focus; nothing typed is logged.
use crate::{Host, Input, TextBox};
use std::time::Duration;
use windows::{
    Win32::{
        Foundation::*,
        Graphics::Gdi::*,
        UI::{
            Controls::*, HiDpi::GetDpiForWindow, Input::KeyboardAndMouse::*, Shell::*,
            WindowsAndMessaging::*,
        },
    },
    core::{PCWSTR, Result, w},
};

/// How typing ended.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum TypeEnd {
    Enter,
    Tab,
    Escape,
    /// A click elsewhere in the window (handed back to it).
    Away,
    /// Not the typist's doing with the field: another app came forward, the window was asked
    /// to close, or (`anchored`) the page scrolled or the window moved.
    Left,
}

/// What a field needs beyond a short line on a still window.
#[derive(Default)]
pub struct Typing<'a> {
    /// Longest text in UTF-16 units; 0 keeps the box's 512.
    pub limit: u32,
    /// A paste keeps every line, joined by this, not only the control's first.
    pub paste_join: Option<&'a str>,
    /// The field is on a page that scrolls and a window that moves: end rather than drift.
    pub anchored: bool,
    /// Asked each turn: has the window been told to close?
    pub stop: Option<&'a dyn Fn() -> bool>,
}

/// Pasted text on one line: its non-blank lines, trimmed and joined.
pub fn one_line(text: &str, join: &str) -> String {
    let lines = text.lines().map(str::trim).filter(|l| !l.is_empty());
    lines.collect::<Vec<_>>().join(join)
}

/// `top` over an opaque `bottom`, both ARGB: the box needs an opaque colour.
pub fn over(top: u32, bottom: u32) -> u32 {
    let a = (top >> 24) as f32 / 255.;
    let ch = |sh: u32| {
        let (t, b) = ((top >> sh) & 0xff, (bottom >> sh) & 0xff);
        ((t as f32 * a + b as f32 * (1. - a)).round() as u32) << sh
    };
    0xff000000 | ch(16) | ch(8) | ch(0)
}

/// Theme colours for the native box: WM_CTLCOLOREDIT reaches the box's parent first here.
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

/// Every way to paste goes through `one_line`; the menu and Ctrl+V alike.
unsafe extern "system" fn paste(
    hwnd: HWND,
    msg: u32,
    w: WPARAM,
    l: LPARAM,
    _: usize,
    join: usize,
) -> LRESULT {
    // SAFETY: `join` points at the `&str` `type_in` holds until it removes this subclass.
    unsafe {
        let insert = VIRTUAL_KEY(w.0 as u16) == VK_INSERT && GetKeyState(VK_SHIFT.0 as i32) < 0;
        if msg == WM_PASTE || (msg == WM_CHAR && w.0 == 22) || (msg == WM_KEYDOWN && insert) {
            // Like every other paste here, clipboard managers' "do not read" marks are kept.
            if let Some(text) = glass_sys::lyrics_paste::read() {
                let mut one: Vec<u16> = one_line(&text, *(join as *const &str))
                    .encode_utf16()
                    .chain([0])
                    .collect();
                SendMessageW(
                    hwnd,
                    0x00C2, // EM_REPLACESEL, undoable
                    Some(WPARAM(1)),
                    Some(LPARAM(one.as_ptr() as isize)),
                );
                one.fill(0);
            }
            return LRESULT(0);
        }
        DefSubclassProc(hwnd, msg, w, l)
    }
}

fn place(hwnd: HWND) -> ([i32; 4], u32) {
    let mut r = RECT::default();
    // SAFETY: reads the rectangle and DPI of our own window.
    unsafe {
        let _ = GetWindowRect(hwnd, &mut r);
        ([r.left, r.top, r.right, r.bottom], GetDpiForWindow(hwnd))
    }
}

/// A pointer move or leave over the window behind the box: its buttons still hover.
fn hover_message(msg: &MSG, owner: HWND) -> bool {
    // 0x02A3: WM_MOUSELEAVE.
    msg.hwnd == owner && matches!(msg.message, WM_MOUSEMOVE | 0x02A3)
}

/// Type into the field at `field` (DIP, in the host's tree) until something ends it.
/// `bg`/`ink` are opaque ARGB. Returns the text and how typing ended.
#[allow(clippy::too_many_arguments)]
pub fn type_in(
    host: &mut Host,
    field: [i32; 4],
    name: &str,
    text: &str,
    secret: bool,
    bg: u32,
    ink: u32,
    options: &Typing,
) -> Result<(String, TypeEnd)> {
    type_in_with(
        host,
        field,
        name,
        text,
        secret,
        bg,
        ink,
        options,
        &|_, _| {},
    )
}

/// `type_in`, handing `pointer` every mouse move and leave over the window behind the box,
/// so that its buttons still hover (see `Input::pointer`).
#[allow(clippy::too_many_arguments)]
pub fn type_in_with(
    host: &mut Host,
    field: [i32; 4],
    name: &str,
    text: &str,
    secret: bool,
    bg: u32,
    ink: u32,
    options: &Typing,
    pointer: &dyn Fn(&mut Host, &MSG),
) -> Result<(String, TypeEnd)> {
    let [x, y, w, h] = field;
    // Inside the drawn field's 12-DIP text inset, one 13-DIP line tall, centred.
    let mut tb = TextBox::new(host, name, [x + 12, y + (h - 20) / 2, w - 24, 20])?;
    let scale = tb.host().scale();
    let edit = tb.hwnd();
    let owner = tb.host().hwnd();
    let mut wide: Vec<u16> = text.encode_utf16().chain([0]).collect();
    let join = options.paste_join.unwrap_or_default();
    // SAFETY: our own edit and its parent on this STA; the font outlives the control (deleted
    // after the TextBox is dropped) and the subclasses are removed before that.
    let (parent, font) = unsafe {
        let parent = GetParent(edit)?;
        SetWindowSubclass(
            parent,
            Some(paint),
            7,
            (bg as usize) | ((ink as usize) << 32),
        )
        .ok()?;
        let font = CreateFontW(
            -(13. * scale).round() as i32,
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
            w!("Segoe UI Variable Text"),
        );
        SendMessageW(
            edit,
            WM_SETFONT,
            Some(WPARAM(font.0 as usize)),
            Some(LPARAM(1)),
        );
        if secret {
            SendMessageW(edit, EM_SETPASSWORDCHAR, Some(WPARAM(0x2022)), None);
        }
        if options.limit > 0 {
            SendMessageW(
                edit,
                EM_SETLIMITTEXT,
                Some(WPARAM(options.limit as usize)),
                None,
            );
        }
        if options.paste_join.is_some() {
            SetWindowSubclass(edit, Some(paste), 8, &raw const join as usize).ok()?;
        }
        SetWindowTextW(edit, PCWSTR(wide.as_ptr()))?;
        let end = wide.len() - 1;
        SendMessageW(
            edit,
            EM_SETSEL,
            Some(WPARAM(end)),
            Some(LPARAM(end as isize)),
        );
        (parent, font)
    };
    wide.fill(0);
    tb.show();
    tb.focus(true)?;
    let placed = place(owner);
    let end = 'run: loop {
        let mut msg = MSG::default();
        // SAFETY: dispatch this STA's queue; keys reach only our edit control.
        unsafe {
            while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
                if msg.message == WM_QUIT {
                    PostQuitMessage(msg.wParam.0 as i32);
                    break 'run TypeEnd::Left;
                }
                if msg.hwnd == edit && msg.message == WM_KEYDOWN {
                    let vk = VIRTUAL_KEY(msg.wParam.0 as u16);
                    match vk {
                        // A held Enter that opened the field must not save it empty.
                        VK_RETURN if options.anchored && msg.lParam.0 & (1 << 30) != 0 => continue,
                        VK_RETURN => break 'run TypeEnd::Enter,
                        VK_TAB => break 'run TypeEnd::Tab,
                        VK_ESCAPE => break 'run TypeEnd::Escape,
                        _ if tb.key(vk, GetKeyState(VK_CONTROL.0 as i32) < 0) => continue,
                        _ => {}
                    }
                }
                if msg.hwnd != edit
                    && matches!(
                        msg.message,
                        WM_LBUTTONDOWN | WM_RBUTTONDOWN | WM_NCLBUTTONDOWN
                    )
                {
                    // The click still counts: the window gets it once the box is gone.
                    let _ = PostMessageW(Some(msg.hwnd), msg.message, msg.wParam, msg.lParam);
                    break 'run TypeEnd::Away;
                }
                if hover_message(&msg, owner) {
                    pointer(tb.host_mut(), &msg);
                }
                if options.anchored && matches!(msg.message, WM_MOUSEWHEEL | WM_MOUSEHWHEEL) {
                    let _ = PostMessageW(Some(owner), msg.message, msg.wParam, msg.lParam);
                    break 'run TypeEnd::Left;
                }
                if matches!(msg.message, WM_CHAR | WM_SYSCHAR)
                    && msg.hwnd == edit
                    && matches!(msg.wParam.0, 9 | 13 | 27)
                {
                    continue; // no beep for keys handled above
                }
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
                if msg.message == WM_CLOSE && msg.hwnd == owner {
                    break 'run TypeEnd::Left;
                }
            }
            // A box that is gone holds no text: never read it as an empty value.
            if !IsWindow(Some(edit)).as_bool() {
                break 'run TypeEnd::Escape;
            }
            let front = GetForegroundWindow();
            if front != parent && front != owner
                || options.stop.is_some_and(|stop| stop())
                || options.anchored && place(owner) != placed
            {
                break 'run TypeEnd::Left;
            }
        }
        idle(tb.host())?;
    };
    let mut units = tb.text();
    let typed = String::from_utf16_lossy(&units);
    units.fill(0);
    tb.focus(false)?;
    // SAFETY: wipe a secret from the control, undo our subclasses, then free our font once
    // the control is gone.
    unsafe {
        if secret {
            let _ = SetWindowTextW(edit, w!(""));
        }
        let _ = RemoveWindowSubclass(edit, Some(paste), 8);
        let _ = RemoveWindowSubclass(parent, Some(paint), 7);
        drop(tb);
        let _ = DeleteObject(font.into());
    }
    Ok((typed, end))
}

/// One quiet turn of the typing loop. Without the host: a removed device's signal stays on
/// until the host syncs, which waits for typing to end.
fn idle(_: &Host) -> Result<()> {
    Input::wait_events(None, &[], Duration::from_millis(250))
}

#[test]
fn typing_sleeps_while_a_removed_device_is_pending() -> Result<()> {
    let ui = crate::Ui::new_proof()?;
    let tree = crate::Node::leaf(8, 8, crate::Paint::Empty)?;
    let host = ui.host(crate::Kind::Popup, &tree, 100, false)?;
    // SAFETY: the manual-reset event this thread's Ui owns, as a removal leaves it.
    unsafe { windows::Win32::System::Threading::SetEvent(ui.removed_event())? };
    assert!(
        host.device_lost(),
        "a resting loop must not sleep on it again"
    );
    let start = std::time::Instant::now();
    for _ in 0..4 {
        // Empty the queue first, as the typing loop does.
        let mut msg = MSG::default();
        // SAFETY: this test thread's own queue.
        unsafe {
            while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
                DispatchMessageW(&msg);
            }
        }
        idle(&host)?;
    }
    assert!(start.elapsed() >= Duration::from_millis(400), "it spun");
    Ok(())
}

#[test]
fn moves_and_leaves_of_the_window_reach_the_hover_callback() {
    let at = |n: usize| HWND(std::ptr::without_provenance_mut(n));
    let msg = |hwnd, message| MSG {
        hwnd,
        message,
        ..Default::default()
    };
    assert!(hover_message(&msg(at(1), WM_MOUSEMOVE), at(1)));
    assert!(hover_message(&msg(at(1), 0x02A3), at(1)));
    assert!(!hover_message(&msg(at(2), WM_MOUSEMOVE), at(1)), "the box");
    assert!(!hover_message(&msg(at(1), WM_LBUTTONDOWN), at(1)));
}

#[test]
fn pasted_lines_become_one() {
    let pasted = " a.ics \r\n\r\nb.ics\n";
    assert_eq!(one_line(pasted, "; "), "a.ics; b.ics");
    assert_eq!(one_line(pasted, ""), "a.icsb.ics");
    assert_eq!(one_line("C:\\x y", ""), "C:\\x y");
}
