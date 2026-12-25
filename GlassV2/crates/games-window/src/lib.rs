//! Phase 7 Part A: the Games window. Rules in `model`, trees in `ui`, runtime in `app`,
//! fixtures in `pictures`, Windows calls in `sys`, library readers in `scan` and `covers`,
//! game sessions (launch, play time, power mode, learn from play) in `session`.
pub mod app;
pub mod art;
pub mod covers;
pub mod edit;
pub mod fade;
pub mod model;
pub mod moments;
pub mod pictures;
#[path = "../../settings-window/src/plate.rs"]
mod plate;
pub mod scan;
pub mod session;
pub mod sys;
pub mod ui;
pub use app::{is_open, plate};
use glass_sys::preview::single;

/// One Games window at a time, from the Dock, bar or desktop menu.
const WINDOW: &str = "Games";
/// Held for the life of the Games process that may still be watching a game: its power mode is
/// not to be given back by anyone else.
const SESSION: &str = "GamesSession";

/// For Glass's start: finish giving back a power mode owed from before a restart.
pub fn resume_pending() {
    if matches!(single(SESSION), Ok(Some(_))) {
        session::resume_pending();
    }
}

/// The live window, then a wait for its games. `None`: a window is already open.
fn live<T>(
    window: &str,
    session: &str,
    resume: impl FnOnce(),
    show: impl FnOnce() -> T,
    busy: impl Fn() -> bool,
    mut sleep: impl FnMut(),
) -> Result<Option<T>, Box<dyn std::error::Error>> {
    let Some(one) = single(window)? else {
        return Ok(None);
    };
    let mut owner = single(session)?;
    if owner.is_some() {
        resume();
    }
    let shown = show();
    // Games can open again while the games started here are still watched.
    drop(one);
    while busy() {
        // An earlier owner may have quit: this process's games still need the cover.
        if owner.is_none() {
            owner = single(session)?;
        }
        sleep();
    }
    Ok(Some(shown))
}
#[test]
fn a_watched_game_frees_the_window_but_keeps_its_power_mode() {
    let window = format!("GamesTest{}w", std::process::id());
    let session = format!("GamesTest{}s", std::process::id());
    let (window, session) = (window.as_str(), session.as_str());
    let second = std::cell::Cell::new(None);
    let resumed = std::cell::Cell::new(false);
    // The first window is closed and its process now waits for the game.
    let first = live(
        window,
        session,
        || {},
        || (),
        || second.get().is_none(),
        || {
            let again = live(
                window,
                session,
                || resumed.set(true),
                || (),
                || false,
                || {},
            );
            second.set(Some(again.expect("second").is_some()));
        },
    );
    assert!(first.expect("first").is_some());
    assert_eq!(second.get(), Some(true), "Games opens again");
    assert!(
        !resumed.get(),
        "the watched game's mode was given back early"
    );
    let third = live(
        window,
        session,
        || resumed.set(true),
        || (),
        || false,
        || {},
    );
    assert!(third.expect("third").is_some() && resumed.get());
}

/// `GlassV2.exe --games [args]`: `--pictures [dir]` hidden renders; `--preview` (default) the
/// window on made-up games (launching, file pickers and key writes are off); `--live` the
/// window on this PC's library; `--proof [dir]` a short on-screen frame check;
/// `--memory [dir]` a hidden memory check.
pub fn run(args: &[String]) -> Result<(), Box<dyn std::error::Error>> {
    // Proof and memory reports go to the given folder or a temp one, never the live Games folder.
    // Resolve diagnostics on the running PC. A compile-time source directory
    // embeds the builder profile in the public executable despite rustc remapping.
    let dir = || -> std::io::Result<std::path::PathBuf> {
        let d = args.get(1).map_or_else(
            || std::env::temp_dir().join("glassv2-games-window"),
            std::path::PathBuf::from,
        );
        std::fs::create_dir_all(&d)?;
        Ok(d)
    };
    match args.first().map(String::as_str) {
        Some("--pictures") => {
            for name in pictures::render(&dir()?)? {
                println!("{name}");
            }
        }
        Some("--proof") => print!("{}", app::proof(&dir()?.join("frames.txt"))?),
        Some("--memory") => print!("{}", app::memory(&dir()?.join("memory.txt"))?),
        None | Some("--preview") => app::run(true)?,
        Some("--live") => {
            // This process stands in for Glass: a mode owed from before is given back first,
            // and closing the window leaves running sessions to finish before it exits.
            match live(
                WINDOW,
                SESSION,
                session::resume_pending,
                || {
                    // However it was started: the shell's glass stands here until ours can.
                    let _ = glass_sys::preview::ask("window-games");
                    app::run(false)
                },
                session::busy,
                || std::thread::sleep(std::time::Duration::from_secs(1)),
            )? {
                Some(shown) => shown?,
                // Already open: starting Games again closes it (the Dock icon toggles).
                None => {
                    // Only from in front (a Dock press leaves it there); Spotlight or a menu
                    // must not close a half-filled sheet behind another app.
                    if sys::is_front(WINDOW) {
                        sys::close_window(WINDOW);
                    }
                }
            }
        }
        _ => return Err("usage: --games [--pictures [dir] | --proof [dir] | --memory [dir] | --preview | --live]".into()),
    }
    Ok(())
}
