//! Grab: an optional program of its own beside Glass. Without it, Glass shows nothing of it.
use std::path::{Path, PathBuf};
use windows::Win32::UI::WindowsAndMessaging::AllowSetForegroundWindow;

/// Grab next to Glass, when it is there.
pub fn installed() -> Option<PathBuf> {
    beside(&std::env::current_exe().ok()?)
}
fn beside(glass: &Path) -> Option<PathBuf> {
    let path = glass.with_file_name("GlassV2Grab.exe");
    path.is_file().then_some(path)
}
/// Opens Grab, or closes the open one. Never over a game or a full-screen app.
/// The bar's door for "open Grab". Not Grab's own name ("grab", which `start` rings to close an
/// open one): with one name the bar answered its own call and asked again, for ever.
pub const DOOR: &str = "grab-open";
pub fn open() {
    // The bar hides its tip and hover plate first, so they are not in the picture.
    if !crate::preview::ask(DOOR).unwrap_or(false) {
        start();
    }
}
pub fn start() {
    crate::named("companion", || {
        run(
            installed(),
            || crate::desktop::over_game() || crate::desktop::game_holds_screen(),
            || crate::preview::ask("grab").unwrap_or(false),
            |exe| {
                if let Ok(child) = std::process::Command::new(exe).spawn() {
                    // SAFETY: a plain call with our child's process id; a refusal only costs the front.
                    let _ = unsafe { AllowSetForegroundWindow(child.id()) };
                }
            },
        )
    });
}
fn run(
    exe: Option<PathBuf>,
    busy: impl FnOnce() -> bool,
    closed: impl FnOnce() -> bool,
    open: impl FnOnce(&Path),
) {
    if let Some(exe) = exe
        && !busy()
        && !closed()
    {
        open(&exe)
    }
}
#[test]
fn it_is_there_only_as_a_file_beside_glass() -> std::io::Result<()> {
    let dir = std::env::temp_dir().join(format!("glass-companion-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir)?;
    let (glass, grab) = (dir.join("GlassV2.exe"), dir.join("GlassV2Grab.exe"));
    assert_eq!(beside(&glass), None);
    std::fs::create_dir(&grab)?;
    assert_eq!(beside(&glass), None, "a folder is no program");
    std::fs::remove_dir(&grab)?;
    std::fs::write(&grab, "")?;
    assert_eq!(beside(&glass), Some(grab));
    std::fs::remove_dir_all(&dir)
}
#[test]
fn it_opens_once_closes_on_the_second_press_and_stays_out_of_games() {
    let exe = || Some(PathBuf::from("GlassV2Grab.exe"));
    // What a press did: (asked an open one to close, opened a new one).
    let press = |exe, busy, already| {
        let (mut asked, mut opened) = (false, false);
        let ask = || {
            asked = true;
            already
        };
        run(exe, || busy, ask, |_| opened = true);
        (asked, opened)
    };
    assert_eq!(press(exe(), false, false), (true, true));
    assert_eq!(
        press(exe(), false, true),
        (true, false),
        "the open one closes"
    );
    assert_eq!(press(exe(), true, false), (false, false), "a game");
    assert_eq!(press(None, false, false), (false, false), "not installed");
}
#[test]
fn the_bars_door_is_not_grabs_own() {
    assert_ne!(DOOR, "grab");
}
