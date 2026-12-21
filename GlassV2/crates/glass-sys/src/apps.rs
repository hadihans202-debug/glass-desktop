//! Window-targeted navigation and one explicit preview-only hotkey.
use windows::Win32::{
    Foundation::HWND,
    UI::{Input::KeyboardAndMouse::*, WindowsAndMessaging::*},
};

fn navigation(vk: u16) -> bool {
    matches!(vk, 9 | 13 | 27 | 32..=34 | 37..=40 | 112..=135)
}

/// Consume one navigation key for the focused host, leaving typed text for TranslateMessage.
pub fn key(hwnd: HWND) -> Option<(u16, bool, bool)> {
    let mut msg = MSG::default();
    // SAFETY: a thread can only inspect its own message queue. Both peeks filter on
    // this focused window and the keydown message. WM_QUIT is never removed here.
    unsafe {
        if hwnd.0.is_null()
            || GetFocus() != hwnd
            || !PeekMessageW(&mut msg, Some(hwnd), WM_KEYDOWN, WM_KEYDOWN, PM_NOREMOVE).as_bool()
            || msg.hwnd != hwnd
            || msg.message != WM_KEYDOWN
            || !(navigation(msg.wParam.0 as u16)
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
        [9, 13, 27, 32, 33, 34, 37, 38, 39, 40, 112, 123]
            .into_iter()
            .all(navigation)
    );
    assert!(
        [8, 16, 17, 46, 48, 65, 90, 229]
            .into_iter()
            .all(|v| !navigation(v))
    );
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
    /// Hide only the registering preview. While closed, sleep in GetMessage
    /// and continue dispatching this STA's maintenance messages.
    pub fn wait_closed(&self) -> bool {
        let mut msg = MSG::default();
        // SAFETY: the registration ties this token to the preview's own UI
        // thread. No external HWND is queried, activated or hidden here.
        unsafe {
            if GetWindowThreadProcessId(self.0, None)
                != windows::Win32::System::Threading::GetCurrentThreadId()
            {
                return false;
            }
            let _ = ShowWindow(self.0, SW_HIDE);
            while GetMessageW(&mut msg, None, 0, 0).0 > 0 {
                if msg.hwnd == self.0 {
                    if msg.message == WM_HOTKEY && msg.wParam.0 == ALTERNATE as usize {
                        return true;
                    }
                    if matches!(msg.message, WM_CLOSE | WM_DESTROY | WM_ENDSESSION) {
                        return false;
                    }
                }
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
                if !IsWindow(Some(self.0)).as_bool() {
                    return false;
                }
            }
        }
        false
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
