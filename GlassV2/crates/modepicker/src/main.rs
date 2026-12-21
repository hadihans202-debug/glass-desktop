#![windows_subsystem = "windows"]

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    // The admin helper's entries: --helper (the elevated task), --do <job> (after UAC),
    // --run-admin / --always-admin <path> (Glass's "Run as admin" menus).
    match args.first().map(String::as_str) {
        Some("--glass-registered") => {
            if args.len() != 2 || modepicker::hw::preview_requested() {
                std::process::exit(2);
            }
            let ok = glass_sys::app_actions::registered_admin(&args[1], true);
            if !ok {
                glass_sys::app_actions::admin_notice(false);
            }
            std::process::exit(i32::from(!ok))
        }
        Some("--glass-admin") => {
            let ok = args.len() == 2
                && modepicker::helper::win::cli_client("--run-admin", &args[1]) == 0;
            if !ok && !modepicker::hw::preview_requested() {
                glass_sys::app_actions::admin_notice(true);
            }
            std::process::exit(i32::from(!ok))
        }
        Some("--glass-maintenance") => {
            std::process::exit(modepicker::helper::win::glass_job(&args[1..]))
        }
        Some("--helper") => std::process::exit(modepicker::helper::win::serve()),
        Some("--do") => std::process::exit(modepicker::helper::win::cli(&args[1..].join(" "))),
        // Glass's Control Center keyboard-light chips: sets it straight on the HID device, then exits.
        Some("--keyboard-color") => {
            let gate = modepicker::extras::os::Gate::new(!modepicker::hw::preview_requested());
            let ok = args.len() == 2 && modepicker::hw::keyboard_color(gate, &args[1]);
            std::process::exit(i32::from(!ok))
        }
        Some("--keyboard") => {
            let gate = modepicker::extras::os::Gate::new(!modepicker::hw::preview_requested());
            let ok = modepicker::hw::keyboard_arg(args.get(1).map(String::as_str))
                .is_some_and(|l| modepicker::hw::set_keyboard_light(gate, l).is_ok());
            std::process::exit(i32::from(!ok))
        }
        Some(f @ ("--run-admin" | "--always-admin")) => {
            std::process::exit(modepicker::helper::win::cli_client(f, &args[1..].join(" ")))
        }
        _ => {}
    }
    // A tray app has nowhere to show an error: exit quietly with a failure code.
    if modepicker::ui::app::run().is_err() {
        std::process::exit(1);
    }
}
