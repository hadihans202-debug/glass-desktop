//! Window-targeted navigation and one explicit preview-only hotkey.
use windows::Win32::{
    Foundation::HWND,
    UI::{Input::KeyboardAndMouse::*, WindowsAndMessaging::*},
};

fn navigation(vk: u16) -> bool {
    matches!(vk, 9 | 13 | 27 | 32..=40 | 112..=135)
}

/// Consume one navigation key for the focused host, leaving typed text for TranslateMessage.
pub fn key(hwnd: HWND) -> Option<(u16, bool, bool)> {
    let mut msg = MSG::default();
    // SAFETY: a thread can only inspect its own message queue. Both peeks filter on
    // this focused window and the keydown message. WM_QUIT is never removed here.
    unsafe {
        if hwnd.0.is_null() || GetFocus() != hwnd {
            return None;
        }
        loop {
            if !PeekMessageW(&mut msg, Some(hwnd), WM_KEYDOWN, WM_KEYDOWN, PM_NOREMOVE).as_bool()
                || msg.hwnd != hwnd
                || msg.message != WM_KEYDOWN
            {
                return None;
            }
            // Shift or Ctrl is no key of its own: the one it goes with may wait right behind it.
            // shortcut: a Shift let go again before Tab, all in one busy pass, still reads as
            // Shift+Tab.
            if !matches!(VIRTUAL_KEY(msg.wParam.0 as u16), VK_SHIFT | VK_CONTROL) {
                break;
            }
            if !PeekMessageW(&mut msg, Some(hwnd), WM_KEYDOWN, WM_KEYDOWN, PM_REMOVE).as_bool() {
                return None;
            }
            if msg.message == WM_QUIT {
                PostQuitMessage(msg.wParam.0 as i32);
                return None;
            }
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
        if !(navigation(msg.wParam.0 as u16)
            || (msg.wParam.0 == VK_V.0 as usize && GetKeyState(VK_CONTROL.0.into()) < 0))
        {
            return None;
        }
        if !PeekMessageW(&mut msg, Some(hwnd), WM_KEYDOWN, WM_KEYDOWN, PM_REMOVE).as_bool() {
            return None;
        }
        if msg.message == WM_QUIT {
            PostQuitMessage(msg.wParam.0 as i32);
            return None;
        }
        Some((
            msg.wParam.0 as u16,
            GetKeyState(VK_CONTROL.0.into()) < 0,
            GetKeyState(VK_SHIFT.0.into()) < 0,
        ))
    }
}

#[test]
fn excludes_character_and_edit_keys() {
    assert!(
        [9, 13, 27, 32, 33, 34, 35, 36, 37, 38, 39, 40, 112, 123]
            .into_iter()
            .all(navigation)
    );
    assert!(
        [8, 16, 17, 46, 48, 65, 90, 229]
            .into_iter()
            .all(|v| !navigation(v))
    );
}

#[test]
fn a_chord_that_waits_whole_is_read_whole() {
    use windows::Win32::Foundation::{LPARAM, WPARAM};
    // SAFETY: a hidden window and the key state of this test thread only, both put back below.
    unsafe {
        let hwnd = CreateWindowExW(
            WINDOW_EX_STYLE::default(),
            windows::core::w!("STATIC"),
            windows::core::w!(""),
            WS_POPUP,
            0,
            0,
            1,
            1,
            None,
            None,
            None,
            None,
        )
        .expect("window");
        let _ = SetFocus(Some(hwnd));
        assert_eq!(GetFocus(), hwnd);
        let mut saved = [0u8; 256];
        GetKeyboardState(&mut saved).expect("keys");
        // Posted messages set no key state.
        let held = |vk: VIRTUAL_KEY| {
            let mut state = [0u8; 256];
            state[vk.0 as usize] = 0x80;
            SetKeyboardState(&state).expect("keys");
        };
        let post = |vk: u16| {
            PostMessageW(Some(hwnd), WM_KEYDOWN, WPARAM(vk.into()), LPARAM(0)).expect("post");
        };
        let mut msg = MSG::default();
        let waiting = |msg: &mut MSG| {
            PeekMessageW(msg, Some(hwnd), WM_KEYDOWN, WM_KEYDOWN, PM_REMOVE).as_bool()
        };
        held(VK_SHIFT);
        post(VK_SHIFT.0);
        post(VK_TAB.0);
        assert_eq!(key(hwnd), Some((9, false, true)));
        held(VK_CONTROL);
        post(VK_CONTROL.0);
        post(VK_V.0);
        assert_eq!(key(hwnd), Some((86, true, false)));
        held(VK_SHIFT);
        post(VK_SHIFT.0);
        assert_eq!(key(hwnd), None);
        assert!(!waiting(&mut msg), "a lone Shift is taken out");
        post(b'A'.into());
        assert_eq!(key(hwnd), None);
        assert!(waiting(&mut msg), "a letter is left for typing");
        SetKeyboardState(&saved).expect("keys");
        DestroyWindow(hwnd).expect("gone");
    }
}

/// Only the synthetic preview may claim this alternate. An occupied chord
/// simply leaves the normal pointer and navigation commands available.
pub struct Alternate(HWND);
const ALTERNATE: i32 = 0x6a1;
impl Alternate {
    pub fn preview(hwnd: HWND) -> Option<Self> {
        // SAFETY: RegisterHotKey accepts only a window owned by the calling thread.
        unsafe {
            RegisterHotKey(
                Some(hwnd),
                ALTERNATE,
                MOD_ALT | MOD_CONTROL | MOD_NOREPEAT,
                b'A'.into(),
            )
            .ok()?;
        }
        Some(Self(hwnd))
    }
    pub fn pressed(&self) -> bool {
        let mut msg = MSG::default();
        // SAFETY: filter on the registering window and the dedicated hotkey message.
        unsafe {
            PeekMessageW(&mut msg, Some(self.0), WM_HOTKEY, WM_HOTKEY, PM_NOREMOVE).as_bool()
                && msg.message == WM_HOTKEY
                && msg.wParam.0 == ALTERNATE as usize
                && PeekMessageW(&mut msg, Some(self.0), WM_HOTKEY, WM_HOTKEY, PM_REMOVE).as_bool()
        }
    }
}
impl Drop for Alternate {
    fn drop(&mut self) {
        // SAFETY: release only this preview's successful registration.
        unsafe {
            let _ = UnregisterHotKey(Some(self.0), ALTERNATE);
        }
    }
}
