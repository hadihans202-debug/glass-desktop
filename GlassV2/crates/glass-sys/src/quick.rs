//! The Control Center's quick actions V1 had (CcLayout `Buttons`): Appearance, Keyboard light,
//! Screenshot and Cast. Each can block for a moment: call them off the UI thread. Appearance is
//! only saved here: the shell's applier (desktop-extras appearance.rs) sets Windows' theme.
use std::sync::Mutex;
/// V1 Appearance modes in the CC's chip order, as saved in `appearance` (V1 default: dark).
pub const APPEARANCE: [&str; 3] = ["dark", "light", "auto"];
/// One `key=value` of the shared settings text: the key in any case, spaces around either side.
pub fn value<'a>(settings: &'a str, key: &str) -> Option<&'a str> {
    settings
        .trim_start_matches('\u{feff}')
        .lines()
        .filter_map(|l| l.split_once('='))
        .find(|(k, _)| k.trim().eq_ignore_ascii_case(key))
        .map(|(_, v)| v.trim())
}
/// The saved Appearance as an index into [`APPEARANCE`].
pub fn appearance(settings: &str) -> usize {
    let mode = value(settings, "appearance").unwrap_or("dark");
    APPEARANCE.iter().position(|m| *m == mode).unwrap_or(0)
}
/// Last acknowledged brightness command, G-Helper level at dispatch, power source.
/// A config timestamp can also change for unrelated settings. This is a software
/// estimate, not hardware readback. No verified RGB/zone protocol is available.
static MINE: Mutex<Option<(u8, Option<u8>, bool)>> = Mutex::new(None);
pub fn keyboard_light(ac: bool) -> Option<u8> {
    let saved = crate::system_toasts::keyboard_levels()[usize::from(!ac)];
    if let Ok(mut mine) = MINE.lock()
        && let Some((level, before, on)) = *mine
    {
        if on == ac && (saved.is_none() || before == saved) {
            return Some(level);
        }
        *mine = None;
    }
    saved
}
/// Sets the keyboard light the way ModePicker V2 does (HID report 0x5A `BA C5 C4 level` to the
/// ASUS keyboard): `ModePickerV2.exe --keyboard <level>`, beside this exe or installed.
pub fn set_keyboard_light(level: u8, ac: bool) -> bool {
    use std::os::windows::process::CommandExt;
    let level = level.min(3);
    if !crate::status::power().is_ok_and(|p| p.ac == Some(ac)) {
        return false;
    }
    let before = crate::system_toasts::keyboard_levels()[usize::from(!ac)];
    let exe = std::env::current_exe()
        .ok()
        .and_then(|e| Some(e.parent()?.join("ModePickerV2.exe")))
        .into_iter()
        .chain([r"C:\Program Files\G14 Tools\GlassV2\ModePickerV2.exe".into()])
        .find(|p: &std::path::PathBuf| p.is_file());
    let ok = exe.is_some_and(|exe| {
        std::process::Command::new(exe)
            .args(["--keyboard", &level.to_string()])
            .creation_flags(windows::Win32::System::Threading::CREATE_NO_WINDOW.0)
            .status()
            .is_ok_and(|s| s.success())
    });
    if ok && let Ok(mut mine) = MINE.lock() {
        *mine = Some((level, before, ac));
    }
    ok
}
/// V1's Screenshot chips: Windows' own keys (Win+Shift+S, Win+PrtScn, Win+Shift+R).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Shot {
    Area,
    Screen,
    Record,
}
const WIN: u8 = 0x5b;
const SHIFT: u8 = 0x10;
pub fn screenshot(shot: Shot) {
    crate::controls::system::keys(match shot {
        Shot::Area => &[WIN, SHIFT, b'S'],
        Shot::Screen => &[WIN, 0x2c],
        Shot::Record => &[WIN, SHIFT, b'R'],
    })
}
/// Cast (Win+K: Windows' Cast flyout) or Project (Win+P), V1's two chips.
pub fn cast(project: bool) {
    crate::controls::system::keys(&[WIN, if project { b'P' } else { b'K' }])
}
#[test]
fn appearance_reads_the_saved_mode() {
    assert_eq!(appearance("appearance=auto\r\n"), 2);
    assert_eq!(appearance("x=1\nAppearance = light"), 1);
    assert_eq!(appearance("appearance=purple"), 0);
    assert_eq!(appearance(""), 0);
}
#[test]
fn a_hand_edited_line_reads_the_same_everywhere() {
    assert_eq!(
        value("\u{feff}spotlight_web = 0", "spotlight_web"),
        Some("0")
    );
}
