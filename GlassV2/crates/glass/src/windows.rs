//! Glass's own windows, on screen the moment they are asked for. A new process shows nothing for
//! a third of a second (its start, the graphics device, the glass effects), and the shell has all
//! three: About opens right here, and Settings and Games, which stay their own processes (their own
//! Dock icon, and they outlive a restart of Glass), get their glass from here until they can draw.
//! It also has the name and icon of an app read when its window comes, for Mission Control.
use crate::{Result, keys::in_game};
use glass_sys::preview::{self, Shell};
use std::time::{Duration, Instant};

pub fn run(shell: Shell) -> Result<()> {
    let listen = |name| preview::listen(name).map(|l| l.ok_or("already listening"));
    let (about, settings) = (listen("window-about")??, listen("window-settings")??);
    let games = listen("window-games")??;
    // Ctrl+Alt+X (keys.rs): the pill for the selected text.
    let pill = listen("window-pill")??;
    let signals = [
        about.signals(),
        settings.signals(),
        games.signals(),
        pill.signals(),
    ]
    .concat();
    // Nothing else wakes this part, so the end of the shell must.
    glass_sys::named("windows-stop", move || {
        while !shell.wait(u32::MAX) {}
        let _ = preview::ask("window-about");
    });
    let ui = glass_ui::Ui::new()?;
    let stopped = || shell.stopped();
    // The glass effects are made once, in a quiet moment after the start.
    // Asked for while the pill had the thread.
    let mut held = [false; 3];
    let mut quiet = Some(Instant::now() + Duration::from_secs(6));
    // A few events a minute. A new window comes to the front (or is uncloaked).
    let stacking = glass_sys::desktop::WindowEvents::watch_stacking()?;
    let (mut stacked, mut look) = (stacking.stacking(), None);
    while !shell.stopped() {
        glass_ui::Input::pump(&mut [])?;
        if std::mem::replace(&mut stacked, stacking.stacking()) != stacking.stacking() {
            look.get_or_insert_with(|| Instant::now() + Duration::from_millis(300));
        }
        if look.is_some_and(|at| Instant::now() >= at) {
            look = None;
            if quiet.is_none() && !in_game() {
                glass_sys::named("glass-looks", crate::mission::prepare);
            }
        }
        if pill.requested() && !in_game() {
            ui.resume_device()?;
            // Another window asked for while the pill is up closes it, and opens next.
            crate::pill::show(&ui, &mut |host, wait| {
                glass_ui::Input::wait_events(host, &signals, wait)?;
                // The key again closes it (and the event, manual reset, must be taken).
                let again = pill.requested();
                let other = [&about, &settings, &games]
                    .into_iter()
                    .enumerate()
                    .find(|(_, w)| w.requested());
                if let Some((i, _)) = other {
                    held[i] = true;
                }
                Ok(again || other.is_some() || shell.stopped())
            })?;
            ui.trim_idle();
            continue;
        }
        let mut asked = [about.requested(), settings.requested(), games.requested()];
        for (asked, held) in asked.iter_mut().zip(&mut held) {
            *asked |= std::mem::take(held);
        }
        if asked != [false; 3] && !in_game() {
            ui.resume_device()?;
            if asked[0] && !shell.stopped() {
                desktop_extras::about_here(&ui, true)?;
            }
            if asked[1] {
                settings_window::plate(&ui, true, &stopped)?;
            }
            // (The Dock's press asks too when it closes Games: looked at before the wait, or
            // Games closes during it and the glass stands alone.)
            if asked[2] && !shell.stopped() && !games_window::is_open() {
                // Until the menu that asked has gone, it would be in the glass.
                desktop_extras::front_settled()?;
                games_window::plate(&ui, true, &stopped)?;
            }
            // The window's own process asks too, and by now it stands. An ask from while another
            // window was up is as old: its glass would come after its window, or alone.
            settings.requested();
            games.requested();
            ui.trim_idle();
            continue;
        }
        if quiet.is_some_and(|at| Instant::now() >= at) {
            quiet = in_game().then_some(Instant::now() + Duration::from_secs(30));
            if quiet.is_none() {
                desktop_extras::about_here(&ui, false)?;
                settings_window::plate(&ui, false, &stopped)?;
                games_window::plate(&ui, false, &stopped)?;
                ui.trim_idle();
            }
            continue;
        }
        let next = [quiet, look].into_iter().flatten().min();
        let wait = next.map_or(Duration::MAX, |at| {
            at.saturating_duration_since(Instant::now())
        });
        glass_ui::Input::wait_events(None, &signals, wait)?;
    }
    Ok(())
}
/// From the ask to the first glass, in a process that has a device as the shell has. Hidden: both
/// are built and never shown.
#[test]
#[ignore = "timing: run it alone"]
fn the_shell_has_the_first_glass_ready() -> Result<()> {
    let ui = glass_ui::Ui::new()?;
    let memory = || glass_sys::sample().map(|s| s.private_working_set as f32 / 1048576.);
    let before = memory()?;
    for round in ["made once", "asked", "asked again"] {
        let start = Instant::now();
        desktop_extras::about_here(&ui, false)?;
        let about = start.elapsed();
        settings_window::plate(&ui, false, &|| false)?;
        let settings = start.elapsed();
        games_window::plate(&ui, false, &|| false)?;
        let ms = |d: Duration| d.as_secs_f32() * 1000.;
        eprintln!(
            "{round}: About {:.1} ms, Settings' glass {:.1} ms, Games' glass {:.1} ms",
            ms(about),
            ms(settings - about),
            ms(start.elapsed() - settings)
        );
    }
    ui.trim_idle();
    eprintln!("memory: {:.1} MB more", memory()? - before);
    Ok(())
}
/// What each thing the shell prepares after its start costs and keeps. Hidden; sizes only.
#[test]
#[ignore = "memory: run it alone; reads the open windows and app list, reports sizes only"]
fn local_start_memory() -> Result<()> {
    let ui = glass_ui::Ui::new()?;
    let mut last = glass_sys::sample()?;
    let mut note = |what: &str| -> Result<()> {
        let now = glass_sys::sample()?;
        let mb = |a: usize, b: usize| (a as f32 - b as f32) / 1048576.;
        eprintln!(
            "{what}: private bytes {:+.1} MB, private working set {:+.1} MB",
            mb(now.private_commit, last.private_commit),
            mb(now.private_working_set, last.private_working_set)
        );
        last = now;
        Ok(())
    };
    crate::apps::prepare()?;
    note("Apps first page")?;
    crate::mission::prepare();
    note("Mission Control names and icons")?;
    // A built GlassV2.exe does the reading.
    let exe = std::env::var_os("GLASS_EXE").ok_or("GLASS_EXE")?;
    crate::apps::read_ahead(exe.as_ref(), || true)?;
    std::thread::sleep(Duration::from_secs(5));
    note("every icon read ahead")?;
    desktop_extras::about_here(&ui, false)?;
    note("warm About")?;
    settings_window::plate(&ui, false, &|| false)?;
    note("warm Settings glass")?;
    games_window::plate(&ui, false, &|| false)?;
    note("warm Games glass")?;
    ui.trim_idle();
    note("after trim")?;
    Ok(())
}
