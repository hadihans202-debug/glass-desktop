//! The shell's global shortcuts, as V1 (Core.cs `Hotkeys`, App start): each one switched in
//! Settings > Keyboard Shortcuts, let go while a game holds the screen (so the game gets
//! Alt+F1 / Ctrl+Up / Alt+Space), and a key another app holds is logged once and tried again
//! every 2 s while the others keep working. F6 is the HUD's, F13 (FRIDAY) the bar's.
use glass_sys::preview::{self, Shell};

/// Route, setting, modifiers (1 Alt, 2 Ctrl), virtual key.
pub const KEYS: [(&str, &str, u32, u32); 4] = [
    ("spotlight", "key_spotlight", 1, 0x20),  // Alt+Space
    ("apps", "key_apps", 1, 0x70),            // Alt+F1
    ("mission", "key_mission", 2, 0x26),      // Ctrl+Up
    ("force-quit", "key_forcequit", 3, 0x1B), // Ctrl+Alt+Esc
];

/// Which shortcuts are registered, and which were refused (already logged).
#[derive(Default)]
pub struct Held {
    held: [bool; KEYS.len()],
    lost: [bool; KEYS.len()],
}
impl Held {
    /// One check: take every wanted key not held, let go of the unwanted ones. Returns the keys
    /// found held by another app this time (each logged once until it is taken or unwanted).
    pub fn sync(
        &mut self,
        want: [bool; KEYS.len()],
        mut take: impl FnMut(usize) -> bool,
        mut release: impl FnMut(usize),
    ) -> Vec<usize> {
        let mut refused = vec![];
        for (i, want) in want.into_iter().enumerate() {
            if want && !self.held[i] {
                self.held[i] = take(i);
                if self.held[i] {
                    self.lost[i] = false;
                } else if !std::mem::replace(&mut self.lost[i], true) {
                    refused.push(i);
                }
            } else if !want {
                if self.held[i] {
                    release(i);
                }
                self.held[i] = false;
                self.lost[i] = false;
            }
        }
        refused
    }
}

/// A switch in the settings text; on unless set to 0/false/off (V1 `Settings.On(key, true)`).
pub fn on(text: &str, key: &str) -> bool {
    !text.lines().any(|l| {
        l.split_once('=').is_some_and(|(k, v)| {
            k.trim().eq_ignore_ascii_case(key) && matches!(v.trim(), "0" | "false" | "off")
        })
    })
}

/// The shell part: registers on this thread and runs a pressed key's route.
pub fn run(shell: Shell) -> crate::Result<()> {
    let keys = glass_sys::hotkeys::Hotkeys::new()?;
    let mut held = Held::default();
    let mut next = std::time::Instant::now();
    while !shell.stopped() {
        if std::time::Instant::now() >= next {
            next = std::time::Instant::now() + std::time::Duration::from_secs(2);
            // shortcut: the small settings file and the game test are polled every 2 s (V1 too).
            let text = glass_sys::settings_text();
            let game = glass_sys::desktop::game_holds_screen();
            let want = KEYS.map(|k| !game && on(&text, k.1));
            let id = |i: usize| i as i32 + 1;
            for i in held.sync(
                want,
                |i| keys.take(id(i), KEYS[i].2, KEYS[i].3),
                |i| keys.release(id(i)),
            ) {
                crate::log_error(&[format!("--key-{}", KEYS[i].0)], &Taken);
            }
        }
        let Some(id) = keys.wait(shell, 2000) else {
            continue;
        };
        let Some(&(name, ..)) = KEYS.get((id - 1) as usize) else {
            continue;
        };
        // Let go within 2 s of a game coming forward; a press in that gap is not the shell's.
        if name != "force-quit" && glass_sys::desktop::game_holds_screen() {
            continue;
        }
        // Screens are this process's resident routes; Force Quit opens its own process.
        let _ = if name == "force-quit" {
            preview::launch_surface(name)
        } else {
            preview::trigger_live(name).map(drop)
        };
    }
    Ok(())
}
#[derive(Debug)]
struct Taken;
impl std::fmt::Display for Taken {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("shortcut taken")
    }
}
impl std::error::Error for Taken {}

#[test]
fn conflicts_are_logged_once_and_the_rest_keep_working() {
    let mut h = Held::default();
    let mut owned = [false; 4];
    // Another app holds Alt+F1 (1): the others are taken, Alt+F1 is reported once.
    let refused = h.sync([true; 4], |i| i != 1, |_| {});
    assert_eq!(refused, vec![1]);
    assert_eq!(h.held, [true, false, true, true]);
    assert!(
        h.sync([true; 4], |i| i != 1, |_| {}).is_empty(),
        "logged once"
    );
    // It is freed: taken on the next check.
    assert!(h.sync([true; 4], |_| true, |_| {}).is_empty());
    assert_eq!(h.held, [true; 4]);
    // A game comes forward: every key is let go; switched off keys stay off.
    let mut released = vec![];
    h.sync([false; 4], |_| true, |i| released.push(i));
    assert_eq!((released, h.held), (vec![0, 1, 2, 3], [false; 4]));
    // The game leaves, Mission is switched off in Settings: the other three come back.
    h.sync(
        [true, true, false, true],
        |i| !std::mem::replace(&mut owned[i], true),
        |_| {},
    );
    assert_eq!(h.held, [true, true, false, true]);
    // A key refused, then switched off, then on again and still refused: reported again.
    let mut h = Held::default();
    assert_eq!(h.sync([true; 4], |i| i != 0, |_| {}), vec![0]);
    h.sync([false, true, true, true], |_| true, |_| {});
    assert_eq!(h.sync([true; 4], |i| i != 0, |_| {}), vec![0]);
}
#[test]
fn switches_default_on() {
    let text = "key_apps=0\r\nkey_mission = off\r\nkey_spotlight=1\r\n";
    assert!(on(text, "key_spotlight") && on(text, "key_forcequit"));
    assert!(!on(text, "key_apps") && !on(text, "KEY_MISSION"));
}
