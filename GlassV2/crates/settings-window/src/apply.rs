//! Rows whose change acts on Windows at once, not only through the settings file. Live window only.
use std::os::windows::process::CommandExt;
use std::sync::mpsc::{Receiver, channel};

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
/// Whether the sign-in task is on, from its XML (the triggers have their own `Enabled`).
fn enabled(xml: &str) -> Option<bool> {
    let settings = xml.split_once("<Settings>")?.1.split_once("</Settings>")?.0;
    Some(!settings.contains("<Enabled>false</Enabled>"))
}
/// The task as it is now; a normal user may read it. None: unreadable.
fn task_enabled(task: &str) -> Option<bool> {
    let o = std::process::Command::new("schtasks.exe")
        .raw_arg(format!("/Query /TN \"{task}\" /XML"))
        .creation_flags(NO_WINDOW)
        .output()
        .ok()?;
    // Some Windows builds write the XML as UTF-16.
    enabled(&String::from_utf8_lossy(&o.stdout).replace('\0', "")).filter(|_| o.status.success())
}
/// What the switch must show after a change.
fn settled(wanted: bool, changed: bool, read: Option<bool>) -> bool {
    read.unwrap_or(wanted == changed)
}
/// "Start Glass at sign-in" (V1 SettingsWindow.AutoStart): the sign-in task on or off, off the
/// window's thread (schtasks takes a moment), then the state to show. `change` None only reads.
pub fn autostart(change: Option<bool>, before: Option<Receiver<bool>>) -> Receiver<bool> {
    let (tx, rx) = channel();
    std::thread::spawn(move || {
        // Changes run one after another, so the last answer is the true one.
        if let Some(before) = before {
            let _ = before.recv();
        }
        let state = match change {
            Some(on) => {
                let changed = direct(TASK, on)
                    || glass_sys::app_actions::maintenance(startup_job(on)) == Some(0);
                Some(settled(on, changed, task_enabled(TASK)))
            }
            None => task_enabled(TASK),
        };
        if let Some(state) = state {
            let _ = tx.send(state);
        }
    });
    rx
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

#[test]
fn switch_shows_the_real_task_state() {
    for (wanted, changed, read, shown) in [
        (true, true, Some(true), true),
        (false, false, Some(true), true),
        (true, false, Some(false), false),
        // Reported done but the task disagrees: the task wins.
        (false, true, Some(true), true),
        // Unreadable: a failed change goes back, a good one stays.
        (false, false, None, true),
        (true, false, None, false),
        (false, true, None, false),
    ] {
        assert_eq!(
            settled(wanted, changed, read),
            shown,
            "{wanted} {changed} {read:?}"
        );
    }
}

#[test]
fn task_state_comes_from_the_settings_block() {
    let task = |settings: &str| {
        format!(
            "<Task><Triggers><LogonTrigger><Enabled>false</Enabled></LogonTrigger></Triggers>\
             <Settings>{settings}</Settings></Task>"
        )
    };
    assert_eq!(enabled(&task("")), Some(true));
    assert_eq!(enabled(&task("<Enabled>false</Enabled>")), Some(false));
    assert_eq!(enabled("ERROR: cannot find the file"), None);
    // A read-only query of a task that does not exist.
    assert_eq!(task_enabled(r"\GlassV2Test\none-such-task"), None);
}
