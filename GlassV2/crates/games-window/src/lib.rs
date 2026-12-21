//! Phase 7 Part A: the Games window. Rules in `model`, trees in `ui`, runtime in `app`,
//! fixtures in `pictures`, Windows calls in `sys`, library readers in `scan` and `covers`,
//! game sessions (launch, play time, power mode, learn from play) in `session`.
pub mod app;
pub mod art;
pub mod covers;
pub mod edit;
pub mod fade;
pub mod model;
pub mod pictures;
pub mod scan;
pub mod session;
pub mod sys;
pub mod ui;
/// For Glass's start: finish giving back a power mode owed from before a restart.
pub use session::resume_pending;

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
            resume_pending();
            let shown = app::run(false);
            while session::busy() {
                std::thread::sleep(std::time::Duration::from_secs(1));
            }
            shown?
        }
        _ => return Err("usage: --games [--pictures [dir] | --proof [dir] | --memory [dir] | --preview | --live]".into()),
    }
    Ok(())
}
