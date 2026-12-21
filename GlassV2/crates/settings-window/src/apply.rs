//! Rows whose change acts on Windows at once, not only through the settings file. Live window only.
use std::os::windows::process::CommandExt;

/// The V2 sign-in task the installer makes (install/common.ps1 `$V2Glass`).
pub const TASK: &str = r"\GlassV2\Glass V2";
const NO_WINDOW: u32 = 0x0800_0000;

fn args(task: &str, on: bool) -> String {
    format!(
        "/Change /TN \"{task}\" /{}",
        if on { "ENABLE" } else { "DISABLE" }
    )
}
/// schtasks as this user. The installer's task gives a normal user read access only, so this
/// fails unless Glass runs elevated or the installer grants the change (see live-fixes.md).
fn direct(task: &str, on: bool) -> bool {
    std::process::Command::new("schtasks.exe")
        .raw_arg(args(task, on))
        .creation_flags(NO_WINDOW)
        .output()
        .is_ok_and(|o| o.status.success())
}
fn startup_job(on: bool) -> &'static str {
    if on {
        "glass-start-on"
    } else {
        "glass-start-off"
    }
}
/// "Start Glass at sign-in" (V1 SettingsWindow.AutoStart): the sign-in task on or off, off the
/// window's thread (schtasks takes a moment).
pub fn autostart(on: bool) {
    std::thread::spawn(move || {
        if !direct(TASK, on) {
            let _ = glass_sys::app_actions::maintenance(startup_job(on));
        }
    });
}
/// A switch was flipped in the live window.
pub fn changed(key: &str, on: bool) {
    if key == "autostart" {
        autostart(on);
    }
}

#[test]
fn autostart_command() {
    assert_eq!(startup_job(true), "glass-start-on");
    assert_eq!(startup_job(false), "glass-start-off");
    assert_eq!(
        args(TASK, false),
        r#"/Change /TN "\GlassV2\Glass V2" /DISABLE"#
    );
    assert!(args(TASK, true).ends_with("/ENABLE"));
    // A task that doesn't exist: the direct change fails (the admin prompt is never tried here).
    assert!(!direct(r"\GlassV2Test\none-such-task", true));
}
