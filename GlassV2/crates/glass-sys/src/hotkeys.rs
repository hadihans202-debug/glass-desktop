//! The shell's global shortcuts (V1 Core.cs `Hotkeys`): one message-only window on the calling
//! thread. Which keys are wanted, and what a taken key does, is the caller's (glass/src/keys.rs).
use crate::preview::Shell;
use windows::{
    Win32::{
        Foundation::*,
        UI::{Input::KeyboardAndMouse::*, WindowsAndMessaging::*},
    },
    core::{Result, w},
};
unsafe extern "system" fn proc(h: HWND, m: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    // SAFETY: plain default handling for our own window.
    unsafe { DefWindowProcW(h, m, w, l) }
}
pub struct Hotkeys(HWND);
impl Hotkeys {
    pub fn new() -> Result<Self> {
        // SAFETY: a message-only window owned by this thread, destroyed in Drop.
        unsafe {
            let class = w!("GlassV2.Hotkeys");
            let _ = RegisterClassW(&WNDCLASSW {
                lpfnWndProc: Some(proc),
                lpszClassName: class,
                ..Default::default()
            });
            Ok(Self(CreateWindowExW(
                WINDOW_EX_STYLE::default(),
                class,
                w!(""),
                WINDOW_STYLE::default(),
                0,
                0,
                0,
                0,
                Some(HWND_MESSAGE),
                None,
                None,
                None,
            )?))
        }
    }
    /// Registers shortcut `id` (`mods`: 1 Alt, 2 Ctrl, 4 Shift, 8 Win); false if another app holds it.
    pub fn take(&self, id: i32, mods: u32, vk: u32) -> bool {
        // SAFETY: our own window, on its thread.
        unsafe {
            RegisterHotKey(Some(self.0), id, HOT_KEY_MODIFIERS(mods) | MOD_NOREPEAT, vk).is_ok()
        }
    }
    pub fn release(&self, id: i32) {
        // SAFETY: as above; releasing a key we don't hold is harmless.
        let _ = unsafe { UnregisterHotKey(Some(self.0), id) };
    }
    /// Pumps this thread for up to `ms`: Some(id) for a pressed shortcut, None on time-out or
    /// when the shell stops (check `shell.stopped()`).
    pub fn wait(&self, shell: Shell, ms: u32) -> Option<i32> {
        // SAFETY: the shell's event outlives the wait; messages are only this thread's.
        unsafe {
            let r = MsgWaitForMultipleObjects(Some(&[shell.handle()]), false, ms, QS_ALLINPUT);
            if r == WAIT_OBJECT_0 {
                return None;
            }
            let mut msg = MSG::default();
            while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
                if msg.message == WM_HOTKEY && msg.hwnd == self.0 {
                    return Some(msg.wParam.0 as i32);
                }
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
            None
        }
    }
}
impl Drop for Hotkeys {
    fn drop(&mut self) {
        // SAFETY: our window; its shortcuts go with it.
        unsafe {
            let _ = DestroyWindow(self.0);
        }
    }
}
#[test]
fn a_held_key_is_refused_and_released_keys_free_it() -> Result<()> {
    // Ctrl+Alt+Shift+F24: no real app uses it.
    let (a, b) = (Hotkeys::new()?, Hotkeys::new()?);
    assert!(a.take(7, 7, 0x87));
    assert!(!b.take(7, 7, 0x87), "taken by another owner");
    a.release(7);
    assert!(b.take(7, 7, 0x87));
    b.release(7);
    Ok(())
}
