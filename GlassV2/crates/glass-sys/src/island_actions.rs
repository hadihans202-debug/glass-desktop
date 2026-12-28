//! What a click on an island pill or card opens (interaction items 2 and 30). Each refuses while
//! a game holds the screen or is in front.
use crate::desktop;
use windows::{Win32::UI::WindowsAndMessaging::*, core::w};

fn allowed(game_holds: bool, game_front: bool) -> bool {
    !game_holds && !game_front
}
fn clear() -> bool {
    // Tests never press keys, open anything or move a window.
    !cfg!(test) && allowed(desktop::game_holds_screen(), desktop::game_foreground())
}
/// Win+V, after a "Copied" pill.
pub fn open_clipboard_history() -> bool {
    if !clear() {
        return false;
    }
    crate::controls::system::keys(&[0x5B, b'V']);
    true
}
/// Ctrl+V after the clipboard history put an item back: only into the window that was in front
/// when Spotlight opened, and only while no Ctrl, Alt, Shift or Win key is held by hand.
pub fn paste(window: isize) -> bool {
    use windows::Win32::UI::Input::KeyboardAndMouse::GetAsyncKeyState;
    if !clear() || window == 0 {
        return false;
    }
    // SAFETY: plain reads of the front window and of five keys.
    let ready = unsafe {
        GetForegroundWindow().0 as isize == window
            && ![0x10, 0x11, 0x12, 0x5B, 0x5C]
                .into_iter()
                .any(|key| GetAsyncKeyState(key) < 0)
    };
    if ready {
        crate::controls::system::keys(&[0x11, b'V']);
    }
    ready
}
/// Explorer's visible copy progress window, brought forward.
pub fn show_copy_window() -> bool {
    if !clear() {
        return false;
    }
    let mut after = None;
    // SAFETY: walks top-level windows of one class; restores and fronts the first visible one.
    unsafe {
        while let Ok(h) = FindWindowExW(None, after, w!("OperationStatusWindow"), None) {
            after = Some(h);
            if IsWindowVisible(h).as_bool() {
                if IsIconic(h).as_bool() {
                    let _ = ShowWindow(h, SW_RESTORE);
                }
                return SetForegroundWindow(h).as_bool();
            }
        }
    }
    false
}
/// The two downloads pages a click may open; nothing else.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Store {
    Steam,
    Microsoft,
}
impl Store {
    fn uri(self) -> &'static str {
        match self {
            Self::Steam => "steam://open/downloads",
            Self::Microsoft => "ms-windows-store://downloadsandupdates",
        }
    }
}
pub fn open_downloads(store: Store) -> bool {
    clear() && crate::search::execute(store.uri())
}
/// What a click on the recording pill's card does, both through the running ShareX's own
/// command line, so no path or setting of it is read.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ShareX {
    StopRecording,
    OpenFolder,
}
impl ShareX {
    fn argument(self) -> &'static str {
        match self {
            Self::StopRecording => "-StopScreenRecording",
            Self::OpenFolder => "-OpenScreenshotsFolder",
        }
    }
}
/// False when ShareX is not running (none is ever started for this).
pub fn sharex(action: ShareX) -> bool {
    if !clear() {
        return false;
    }
    let Some(path) = desktop::running_path("ShareX.exe") else {
        return false;
    };
    for pid in desktop::image_pids(&path).unwrap_or_default() {
        // SAFETY: lets the running ShareX bring its folder window forward once.
        let _ = unsafe { AllowSetForegroundWindow(pid) };
    }
    std::process::Command::new(path)
        .arg(action.argument())
        .spawn()
        .is_ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn nothing_opens_over_a_game() {
        assert!(allowed(false, false));
        assert!(!allowed(true, false) && !allowed(false, true) && !allowed(true, true));
        assert!(!clear(), "never from a test");
        // Every public act goes through the gate.
        let source = include_str!("island_actions.rs");
        let source = &source[..source.find("#[cfg(test)]").expect("tests")];
        let acts = source.matches("pub fn ").count();
        assert_eq!(
            source.matches("clear()").count(),
            acts + 1,
            "one is its own definition"
        );
    }
    #[test]
    fn only_the_fixed_pages_and_actions() {
        assert_eq!(Store::Steam.uri(), "steam://open/downloads");
        assert_eq!(
            Store::Microsoft.uri(),
            "ms-windows-store://downloadsandupdates"
        );
        assert_eq!(ShareX::StopRecording.argument(), "-StopScreenRecording");
        assert_eq!(ShareX::OpenFolder.argument(), "-OpenScreenshotsFolder");
    }
}
