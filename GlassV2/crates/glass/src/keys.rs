//! The shell's global shortcuts, as V1 (Core.cs `Hotkeys`, App start): each one switched in
//! Settings > Keyboard Shortcuts, let go while a game holds the screen (so the game gets
//! Alt+F1 / Ctrl+Up / Alt+Space; Force Quit's Ctrl+Alt+Esc alone stays held), and a key another app holds is logged once and tried again
//! every 2 s while the others keep working. F6 is the HUD's, F13 (FRIDAY) the bar's.
use glass_sys::{
    companion,
    preview::{self, Shell},
};

/// Route, setting, modifiers (1 Alt, 2 Ctrl), virtual key.
pub const KEYS: [(&str, &str, u32, u32); 10] = [
    ("spotlight", "key_spotlight", 1, 0x20),  // Alt+Space
    ("apps", "key_apps", 1, 0x70),            // Alt+F1
    ("mission", "key_mission", 2, 0x26),      // Ctrl+Up
    ("force-quit", "key_forcequit", 3, 0x1B), // Ctrl+Alt+Esc
    ("control", "key_control", 3, 0x43),      // Ctrl+Alt+C, off until chosen
    ("center", "key_center", 3, 0x4D),        // Ctrl+Alt+M, off until chosen
    ("grab", "key_grab", 3, 0x51),            // Ctrl+Alt+Q, only with Grab beside Glass
    ("pin", "key_pin", 3, 0x4B),              // Ctrl+Alt+K, off until chosen
    ("prompter", "key_prompter", 3, 0x4A),    // Ctrl+Alt+J, only with a script written
    ("pill", "key_pill", 3, 0x58),            // Ctrl+Alt+X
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
    !matches!(
        glass_sys::quick::value(text, key),
        Some("0" | "false" | "off")
    )
}

/// A switch that stays off until set to 1/true/on.
pub fn opted(text: &str, key: &str) -> bool {
    matches!(
        glass_sys::quick::value(text, key),
        Some("1" | "true" | "on")
    )
}

/// Control Center and Notification Center: their bar part listens by this name.
/// shortcut: Ctrl+Alt is AltGr on some layouts and Word/Docs use both keys, so they are off
/// until switched on; offer a key choice if asked.
fn panel(route: &str) -> bool {
    matches!(route, "control" | "center")
}

/// The shortcuts to hold now. `script`: the teleprompter has one to show.
fn wanted(text: &str, game: bool, grab: bool, script: bool) -> [bool; KEYS.len()] {
    KEYS.map(|k| {
        let set = if panel(k.0) || k.0 == "pin" {
            opted(text, k.1)
        } else {
            on(text, k.1)
        };
        let there = match k.0 {
            "grab" => grab,
            "prompter" => script,
            _ => true,
        };
        (!game || k.0 == "force-quit") && there && set
    })
}

/// The teleprompter's script has been written (`desktop_extras::prompter` owns the file).
fn has_script() -> bool {
    std::env::var_os("LOCALAPPDATA").is_some_and(|d| {
        std::path::Path::new(&d)
            .join(r"GlassV2\teleprompter.txt")
            .is_file()
    })
}

/// Settings' row for these says when another app holds the key.
fn told(route: &str) -> bool {
    panel(route) || matches!(route, "pin" | "prompter" | "pill")
}

/// A game holds the screen, also while the bar peeks over it: its menu has the front then, and
/// the one-shot test alone would say "no game" (hotkeys and the pre-warm stay off).
pub fn in_game() -> bool {
    glass_sys::desktop::over_game() || glass_sys::desktop::game_holds_screen()
}

/// The shell part: registers on this thread and runs a pressed key's route.
pub fn run(shell: Shell) -> crate::Result<()> {
    use glass_sys::error_log::Call;
    let keys = glass_sys::hotkeys::Hotkeys::new().call("keys.new")?;
    let mut held = Held::default();
    // While a panel key is refused, a named event Settings looks for, so its row says so.
    let mut taken: [Option<preview::Surface>; KEYS.len()] = Default::default();
    let mut next = std::time::Instant::now();
    let mut settings = crate::SettingsText::new();
    // Coming back from a locked or dark screen wakes the wait below at once.
    let _screen = glass_sys::screen::subscribe(preview::wake());
    while !shell.stopped() {
        let off = glass_sys::screen::off();
        if off {
            next = std::time::Instant::now();
        } else if std::time::Instant::now() >= next {
            next = std::time::Instant::now() + std::time::Duration::from_secs(2);
            // shortcut: the game test is polled every 2 s (V1 too).
            let game = in_game();
            // Put beside Glass or taken away while it runs: noticed here, never in a game.
            let grab = !game && companion::installed().is_some();
            let script = !game && has_script();
            let want = wanted(settings.text(), game, grab, script);
            let id = |i: usize| i as i32 + 1;
            for i in held.sync(
                want,
                |i| keys.take(id(i), KEYS[i].2, KEYS[i].3),
                |i| keys.release(id(i)),
            ) {
                crate::log_error(&[format!("--key-{}", KEYS[i].0)], &Taken);
            }
            for (i, k) in KEYS.iter().enumerate().filter(|(_, k)| told(k.0)) {
                if !held.lost[i] {
                    taken[i] = None;
                } else if taken[i].is_none() {
                    taken[i] = preview::listen(&format!("key-taken-{}", k.0))
                        .ok()
                        .flatten();
                }
            }
        }
        let Some(id) = keys.wait(shell, if off { 60_000 } else { 2000 }) else {
            continue;
        };
        let Some(&(name, ..)) = KEYS.get((id - 1) as usize) else {
            continue;
        };
        // Let go within 2 s of a game coming forward; a press in that gap is not the shell's.
        if name != "force-quit" && in_game() {
            continue;
        }
        // Screens are this process's resident routes; Force Quit opens its own process, and
        // only this press of its key may open it over a game.
        let _ = if name == "force-quit" {
            preview::launch_surface("force-quit-key")
        } else if name == "grab" {
            companion::open();
            Ok(())
        } else if name == "pin" {
            crate::pin::start();
            Ok(())
        } else if name == "prompter" {
            preview::launch_surface("prompter")
        } else if name == "pill" {
            preview::ask("window-pill").map(drop)
        } else if panel(name) {
            preview::ask(name).map(drop)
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
    let mut owned = [false; KEYS.len()];
    // Another app holds Alt+F1 (1): the others are taken, Alt+F1 is reported once.
    let refused = h.sync([true; KEYS.len()], |i| i != 1, |_| {});
    assert_eq!(refused, vec![1]);
    assert_eq!(h.held, std::array::from_fn(|i| i != 1));
    assert!(
        h.sync([true; KEYS.len()], |i| i != 1, |_| {}).is_empty(),
        "logged once"
    );
    // It is freed: taken on the next check.
    assert!(h.sync([true; KEYS.len()], |_| true, |_| {}).is_empty());
    assert_eq!(h.held, [true; KEYS.len()]);
    // A game comes forward: every key is let go; switched off keys stay off.
    let mut released = vec![];
    h.sync([false; KEYS.len()], |_| true, |i| released.push(i));
    assert_eq!(
        (released, h.held),
        ((0..KEYS.len()).collect(), [false; KEYS.len()])
    );
    // The game leaves, Mission is switched off in Settings: the other three come back.
    let back: [bool; KEYS.len()] = std::array::from_fn(|i| [0, 1, 3].contains(&i));
    h.sync(back, |i| !std::mem::replace(&mut owned[i], true), |_| {});
    assert_eq!(h.held, back);
    // A key refused, then switched off, then on again and still refused: reported again.
    let mut h = Held::default();
    assert_eq!(h.sync([true; KEYS.len()], |i| i != 0, |_| {}), vec![0]);
    h.sync(std::array::from_fn(|i| i != 0), |_| true, |_| {});
    assert_eq!(h.sync([true; KEYS.len()], |i| i != 0, |_| {}), vec![0]);
}
#[test]
fn force_quit_stays_registered_in_a_game() {
    let names = |w: [bool; KEYS.len()]| {
        let held = KEYS.iter().zip(w).filter(|k| k.1);
        held.map(|k| k.0.0).collect::<Vec<_>>()
    };
    assert_eq!(names(wanted("", true, true, true)), ["force-quit"]);
    assert_eq!(
        names(wanted("", false, false, false)),
        ["spotlight", "apps", "mission", "force-quit", "pill"]
    );
    assert_eq!(
        wanted("key_forcequit=0", true, true, true),
        [false; KEYS.len()]
    );
}
#[test]
fn a_bar_peek_over_a_game_is_still_a_game() {
    // Our own bar menu has the front then, so the one-shot test alone says "no game".
    glass_sys::desktop::set_over_game(true);
    let game = in_game();
    glass_sys::desktop::set_over_game(false);
    assert!(game);
    // The hotkeys and the start-up pre-warm both ask this.
    assert!(!include_str!("main.rs").contains("|| glass_sys::desktop::game_holds_screen() {"));
    assert!(include_str!("main.rs").contains("keys::in_game()"));
}
#[test]
fn switches_default_on() {
    let text = "key_apps=0\r\nkey_mission = off\r\nkey_spotlight=1\r\n";
    assert!(on(text, "key_spotlight") && on(text, "key_forcequit"));
    assert!(!on(text, "key_apps") && !on(text, "KEY_MISSION"));
}
#[test]
fn control_and_notification_keys_are_off_until_chosen_and_released_in_a_game() {
    let route = |w: [bool; KEYS.len()], name| w[KEYS.iter().position(|k| k.0 == name).expect(name)];
    for name in ["control", "center"] {
        assert!(
            !route(wanted("", false, false, false), name),
            "{name} off by default"
        );
        let text = "key_control=1\nkey_center=1\n";
        assert!(route(wanted(text, false, false, false), name), "{name} on");
        assert!(
            !route(wanted(text, true, false, false), name),
            "{name} released in a game"
        );
        assert!(!route(
            wanted("key_control=0\nkey_center=0", false, false, false),
            name
        ));
    }
}
#[test]
fn grabs_key_is_taken_only_with_grab_and_never_in_a_game() {
    let at = KEYS.iter().position(|k| k.0 == "grab").expect("grab");
    let grab = |text, game, installed| wanted(text, game, installed, false)[at];
    assert!(!grab("", false, false) && !grab("key_grab=1", false, false));
    assert!(grab("", false, true), "on by default");
    assert!(!grab("key_grab=0", false, true) && !grab("", true, true));
    // Without it every other key is as it is with it.
    let others = |installed| {
        let mut w = wanted("", false, installed, false);
        w[at] = false;
        w
    };
    assert_eq!(others(false), others(true));
}
#[test]
fn the_new_keys_need_their_switch_or_their_script() {
    let held = |text, script, name| {
        let at = KEYS.iter().position(|k| k.0 == name).expect(name);
        wanted(text, false, false, script)[at]
    };
    assert!(!held("", true, "pin") && held("key_pin=1", false, "pin"));
    assert!(!held("", false, "prompter") && held("", true, "prompter"));
    assert!(!held("key_prompter=0", true, "prompter"));
    assert!(held("", false, "pill") && !held("key_pill=0", false, "pill"));
}
