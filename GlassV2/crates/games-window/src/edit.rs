//! Typing in a sheet's field with glass-ui's native `TextBox`: caret, selection, mouse, Ctrl+A,
//! paste, undo and IME come from the Windows edit control. The box sits over the drawn field
//! only while it has focus; nothing typed is logged.
use glass_ui::{Host, Input, Node, TextBox};
use std::time::Duration;
use windows::Win32::{
    Foundation::*,
    Graphics::Gdi::*,
    UI::{Controls::*, Input::KeyboardAndMouse::*, Shell::*, WindowsAndMessaging::*},
};

/// How typing ended.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum End {
    Enter,
    Tab,
    Escape,
    /// A click elsewhere (handed back to the window) or another app came forward.
    Away,
}

/// `id`'s rectangle in `tree` (DIP), found with the tree's own hit test.
pub fn bounds(tree: &Node, id: usize) -> Option<[i32; 4]> {
    let (w, h) = tree.size();
    let hits = |x: i32, y: i32| tree.hit(x, y, &[id]) == Some(id);
    // Fields are at least 28 DIP tall and 100 wide: an 8-DIP grid always lands inside.
    let (x, y) = (4..h as i32)
        .step_by(8)
        .flat_map(|y| (4..w as i32).step_by(8).map(move |x| (x, y)))
        .find(|&(x, y)| hits(x, y))?;
    let edge = |dx: i32, dy: i32| {
        let mut n = 0;
        while n < 2000 && hits(x + dx * (n + 1), y + dy * (n + 1)) {
            n += 1;
        }
        n
    };
    let (left, right, up, down) = (edge(-1, 0), edge(1, 0), edge(0, -1), edge(0, 1));
    Some([x - left, y - up, left + right + 1, up + down + 1])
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

/// Type into the field at `field` (DIP, from `bounds`) until Enter, Tab, Esc or a click away.
/// `bg`/`ink` are opaque ARGB. Returns the text and how typing ended.
pub fn type_in(
    host: &mut Host,
    field: [i32; 4],
    name: &str,
    text: &str,
    secret: bool,
    bg: u32,
    ink: u32,
) -> windows::core::Result<(String, End)> {
    let [x, y, w, h] = field;
    // Inside the drawn field's 12-DIP text inset, one 13-DIP line tall, centred.
    let tb = TextBox::new(host, name, [x + 12, y + (h - 20) / 2, w - 24, 20])?;
    let scale = tb.host().scale();
    let edit = tb.hwnd();
    let wide: Vec<u16> = text.encode_utf16().chain([0]).collect();
    // SAFETY: our own edit and its parent on this STA; the font outlives the control (deleted
    // after the TextBox is dropped) and the subclass is removed before that.
    let font = unsafe {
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
            windows::core::w!("Segoe UI Variable Text"),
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
        SetWindowTextW(edit, windows::core::PCWSTR(wide.as_ptr()))?;
        let end = wide.len() - 1;
        SendMessageW(
            edit,
            EM_SETSEL,
            Some(WPARAM(end)),
            Some(LPARAM(end as isize)),
        );
        (parent, font)
    };
    tb.show();
    tb.focus(true)?;
    let end = 'run: loop {
        let mut msg = MSG::default();
        // SAFETY: dispatch this STA's queue; keys reach only our edit control.
        unsafe {
            while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
                if msg.message == WM_QUIT {
                    PostQuitMessage(msg.wParam.0 as i32);
                    break 'run End::Away;
                }
                if msg.hwnd == edit && msg.message == WM_KEYDOWN {
                    let vk = VIRTUAL_KEY(msg.wParam.0 as u16);
                    match vk {
                        VK_RETURN => break 'run End::Enter,
                        VK_TAB => break 'run End::Tab,
                        VK_ESCAPE => break 'run End::Escape,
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
                    break 'run End::Away;
                }
                if matches!(msg.message, WM_CHAR | WM_SYSCHAR)
                    && msg.hwnd == edit
                    && matches!(msg.wParam.0, 9 | 13 | 27)
                {
                    continue; // no beep for keys handled above
                }
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
            let front = GetForegroundWindow();
            if front != font.0 && front != tb.host().hwnd() {
                break 'run End::Away;
            }
        }
        Input::wait(tb.host(), Duration::from_millis(250))?;
    };
    let typed = String::from_utf16_lossy(&tb.text());
    tb.focus(false)?;
    // SAFETY: undo our subclass, then free our font once the control is gone.
    unsafe {
        let _ = RemoveWindowSubclass(font.0, Some(paint), 7);
        drop(tb);
        let _ = DeleteObject(font.1.into());
    }
    Ok((typed, end))
}
