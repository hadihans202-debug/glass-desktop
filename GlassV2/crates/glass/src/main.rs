#![windows_subsystem = "windows"]
#![forbid(unsafe_code)]
#[global_allocator]
static ALLOCATOR: glass_sys::Counting = glass_sys::Counting;
mod apps;
mod check;
mod churn;
mod cleaning;
mod comparison;
mod eyes;
mod frames;
mod keys;
mod lens;
mod loupe;
mod mission;
mod perf;
mod pill;
mod pin;
mod search;
mod windows;
type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;
fn run(args: &[String]) -> Result<()> {
    match args {
        // The file tools' helper: before any window, COM or log.
        [cmd] if cmd == "--file-job" => std::process::exit(glass_sys::file_tools::serve()),
        // An AI helper's hook asks for Allow or Deny on the island: it never prints an error.
        [cmd] if cmd == "--ai-ask" => std::process::exit(glass_sys::ai_ask::client()),
        // Hold to speak: listens while the key is down, its lines go to the shell's pipe.
        [cmd, vk, language] if cmd == "--dictate" => {
            glass_sys::dictate::child(vk.parse()?, language);
            Ok(())
        }
        // The icon read-ahead's helper (apps::read_ahead): no window either.
        [cmd, px, skip] if cmd == "--read-icons" => {
            // The shell holds stdin open: this process ends when it does, however it ends.
            std::thread::spawn(|| {
                let _ = std::io::copy(&mut std::io::stdin(), &mut std::io::sink());
                std::process::exit(0);
            });
            if !apps::read_icons(px.parse()?, skip.parse()?, &mut std::io::stdout().lock())? {
                std::process::exit(apps::HELD);
            }
            Ok(())
        }
        [cmd] if matches!(cmd.as_str(), "--apps" | "--mission" | "--spotlight") => {
            let id = match cmd.as_str() {
                "--apps" => 1,
                "--mission" => 2,
                _ => 0,
            };
            glass_sys::preview::resident(id, surface)?;
            Ok(())
        }
        [cmd] if cmd == "--shell" => shell(),
        // Stops the running shell (Settings' Quit/Restart and the install scripts); a preview's
        // `--quit` never does.
        [cmd, arg] if cmd == "--shell" && arg == "--quit" => Ok(glass_sys::preview::Shell::quit()?),
        // Puts back what a killed shell left taken (the rollback script); never while one runs.
        [cmd] if cmd == "--restore" => match glass_sys::preview::Shell::claim()? {
            Some(_) => {
                // Apps a killed Glass left muted get their sound back.
                drop(glass_sys::app_sound::AppSound::shared().restore_after_crash());
                Ok(glass_sys::takeover::restore()?)
            }
            None => Err("shell running".into()),
        },
        [cmd, pid] if cmd == "--shell-after" => {
            // The freeze guard's restart: the frozen shell must be gone before claiming.
            glass_sys::preview::wait_exit(pid.parse()?, 30_000);
            shell()
        }
        [cmd] if cmd == "--phase6-warm" => warm_windows(),
        [cmd] if cmd == "--phase6-memory" => retained_memory(),
        [cmd] if cmd == "--merge-probe" => merge_probe(true),
        [cmd, only] if cmd == "--merge-probe" && only == "apps" => merge_probe(false),
        [cmd] if cmd == "--ui-probe" => ui_probe(),
        [cmd] if cmd == "--spotlight-budget" => search::budget(),
        [cmd]
            if matches!(
                cmd.as_str(),
                "--spotlight-stop" | "--apps-stop" | "--mission-stop"
            ) =>
        {
            glass_sys::preview::Surface::quit(&cmd[2..cmd.len() - 5]);
            Ok(())
        }
        [cmd, dir] if cmd == "--motion-frames" => frames::run(dir),
        [cmd] if cmd == "--warm-proof" => frames::warm(),
        [cmd] if cmd == "--force-proof" => mission::force::proof(),
        [cmd] if cmd == "--force-preview" || cmd == "--force-quit" => {
            mission::force::run(cmd == "--force-preview", false)
        }
        // The owner's Ctrl+Alt+Esc only (keys.rs): Force Quit may open over a game.
        [cmd, flag] if cmd == "--force-quit" && flag == "--over-game" => {
            mission::force::run(false, true)
        }
        [cmd] if cmd == "--mission-proof" => mission::proof(),
        [cmd] if cmd == "--mission-budget" => mission::budget(),
        [cmd] if cmd == "--mission-preview" => mission::run(None),
        [cmd] if cmd == "--apps-proof" => apps::proof(),
        [cmd] if cmd == "--apps-budget" => apps::budget(),
        [cmd] if cmd == "--apps-reopen" => apps::reopen(),
        [cmd] if cmd == "--apps-preview" => apps::run(None),
        [cmd] if cmd == "--spotlight-proof" => search::proof(),
        [cmd] if cmd == "--spotlight-preview" => search::run(None),
        [] => {
            // Production Glass V2 start: give back a power mode a game session still owes.
            // The give-back runs on a thread: stay alive until it is done (V1 L154).
            games_window::resume_pending();
            while games_window::session::busy() {
                std::thread::sleep(std::time::Duration::from_secs(1));
            }
            Ok(())
        }
        [cmd] if cmd == "--about" && glass_sys::preview::ask("window-about").unwrap_or(false) => {
            // The running shell opens it, a third of a second sooner.
            Ok(())
        }
        [cmd] if cmd == "--about" || cmd == "--whats-new" => {
            let Some(_one) = glass_sys::preview::single("About")? else {
                return Ok(());
            };
            desktop_extras::about_window(if cmd == "--about" {
                desktop_extras::Act::About
            } else {
                desktop_extras::Act::WhatsNew
            })
        }
        // "Hide private parts" (file_tools::cover): the starter's process id; the path is on stdin.
        [cmd, pid] if cmd == "--cover" => desktop_extras::cover_window(pid.parse()?),
        [cmd, pid] if cmd == "--sharpen" => desktop_extras::sharpen::window(pid.parse()?),
        [cmd] if cmd == "--scroll-shot" => desktop_extras::tall::window(),
        [cmd] if cmd == "--prompter" => desktop_extras::prompter::window(),
        [cmd] if cmd == "--prompter-edit" => desktop_extras::prompter::script_window(),
        [cmd] if cmd == "--wall-subject" => desktop_extras::wall_subject_window(),
        [cmd, rest @ ..] if cmd == "--games" => games_window::run(rest),
        [cmd, rest @ ..] if cmd == "--settings" => settings_window::run(rest),
        [cmd, rest @ ..] if cmd == "--hud-preview" => hud::run(rest),
        [cmd, rest @ ..] if cmd == "--desktop-preview" => desktop_extras::run(rest),
        [cmd] if cmd == "--glass-comparison" => comparison::run(false),
        [cmd] if cmd == "--glass-offscreen" => comparison::run(true),
        [cmd] if cmd == "--notifications-budget" => bar::center::budget(false),
        [cmd] if cmd == "--notifications-frames" => bar::center::offscreen_frames(),
        [cmd] if cmd == "--notifications-sample" => bar::center::budget(true),
        [cmd] if cmd == "--notifications-materials" => bar::center::materials(),
        [cmd] if cmd == "--notifications-proof" => bar::center::proof(),
        [cmd] if cmd == "--notifications-preview" => bar::center::run(false),
        [cmd, arg] if cmd == "--notifications-preview" && arg == "--live" => bar::center::run(true),
        [cmd, arg] if cmd == "--notifications-preview" && arg == "--quit" => bar::preview::quit(),
        [cmd] if cmd == "--dock-budget" => dock::budget::run(false, false),
        [cmd] if cmd == "--dock-hidden-budget" => dock::budget::run(false, true),
        [cmd] if cmd == "--dock-sample" => dock::budget::run(true, false),
        [cmd] if cmd == "--dock-material" => dock::material_proof(),
        [cmd] if cmd == "--dock-proof" => dock::proof(false),
        [cmd] if cmd == "--dock-fixture" => dock::proof(true),
        [cmd] if cmd == "--dock-preview" => dock::run(),
        [cmd, quit] if cmd == "--dock-preview" && quit == "--quit" => bar::preview::quit(),
        [cmd, option]
            if cmd == "--bar-proof" && matches!(option.as_str(), "timing" | "material") =>
        {
            bar::preview::proof::run(option == "material")
        }
        [cmd] if cmd == "--bar-churn" => churn::run(true, true),
        [cmd, dir] if cmd == "--panel-pictures" && !dir.is_empty() && !dir.starts_with("--") => {
            let count = bar::panels::pictures(std::path::Path::new(dir))?;
            println!("pictures={count}");
            Ok(())
        }
        [cmd] if cmd == "--island-swatches" => bar::preview::proof::swatches::run(),
        [cmd] if cmd == "--island-proof" => bar::preview::proof::island_check::visible(),
        [cmd] if cmd == "--island-check" => bar::preview::proof::island_check::hidden(),
        [cmd] if cmd == "--review-check" => bar::preview::r11::run(),
        [cmd] if cmd == "--panel-check" => bar::preview::panel_check(),
        [cmd] if cmd == "--bar-idle" => churn::bar_idle(),
        [cmd, arg] if cmd == "--bar-preview" && arg == "--quit" => bar::preview::quit(),
        [cmd, args @ ..] if cmd == "--bar-preview" => {
            bar::preview::run(bar::config::Profile::open(bar::config::overrides(args)?)?)
        }
        [cmd, dir, args @ ..]
            if cmd == "--bar-pictures" && !dir.is_empty() && !dir.starts_with("--") =>
        {
            let count = bar::draw::pictures(
                std::path::Path::new(dir),
                &bar::config::settings(bar::config::overrides(args)?),
            )?;
            println!("pictures={count}");
            Ok(())
        }
        [s] if s == "--compare" => perf::compare(false, false),
        [s, v] if s == "--compare" && v == "--visible" => perf::compare(true, false),
        [s, v, h] if s == "--compare" && v == "--visible" && h == "--stress" => {
            perf::compare(true, true)
        }
        [s] if s == "--hardware" => hardware(),
        [s, k, p] if s == "--churn" && k == "--part" => churn::split(p),
        [s] if s == "--churn" => churn::run(false, false),
        [s, k] if s == "--churn" && k == "--active" => churn::run(true, false),
        [p] if p == "--check" => check::run(None),
        [p, d] if p == "--pictures" && !d.is_empty() && !d.starts_with("--") => {
            check::run(Some(std::path::Path::new(d)))
        }
        [p] if p == "--perf" => perf::run(false),
        [p, s] if p == "--perf" && s == "--stress" => perf::run(true),
        _ => Err("unknown option".into()),
    }
}

fn report(args: &[String]) -> &'static str {
    match args.first().map(String::as_str) {
        Some("--perf") if args.get(1).is_some_and(|s| s == "--stress") => "v2-stress.txt",
        Some("--perf") => "v2-perf.txt",
        Some("--check") => "v2-check.txt",
        Some("--bar-preview") => "v2-bar-preview.txt",
        Some("--island-check" | "--island-proof") => "island-errors.txt",
        Some("--review-check") => "v2-review-check.txt",
        Some("--panel-check") => "v2-panel-check.txt",
        Some("--panel-pictures") => "v2-panel-pictures.txt",
        Some("--bar-pictures") => "v2-bar-pictures.txt",
        Some("--pictures") => "v2-pictures.txt",
        Some("--compare") => "v2-compare.txt",
        Some("--hardware") => "v2-hardware.txt",
        Some("--bar-proof") => "v2-bar-proof.txt",
        Some("--bar-churn") => "v2-bar-churn.txt",
        Some("--bar-idle") => "v2-bar-idle.txt",
        Some("--churn") => "v2-churn.txt",
        _ => "v2-errors.txt",
    }
}
fn reason(e: &(dyn std::error::Error + 'static)) -> std::borrow::Cow<'static, str> {
    // A HUD that died leaves its exit code: a panic (101) has no Windows crash record.
    if let Some(HudEnded(code)) = e.downcast_ref() {
        let code = code.map_or("none".into(), |c| format!("0x{:08X}", c as u32));
        return format!("HUD process ended with code {code}").into();
    }
    if let Some(Note(why, code)) = e.downcast_ref() {
        return match code {
            Some(code) => format!("{why} HRESULT 0x{:08X}", *code as u32).into(),
            None => (*why).into(),
        };
    }
    std::borrow::Cow::Borrowed(match e.to_string().as_str() {
        "game or fullscreen" => "stress disabled by foreground safety check",
        "V1 running" => "blocked while Glass V1 is running",
        "V1 unknown" => "blocked because Glass V1 status is unknown",
        "unknown option" => "invalid arguments",
        "motion off" => "animation disabled",
        "no samples" => "no movement samples",
        "capture failed" => "initial capture unavailable",
        "capture stalled" => "capture timed out",
        "interrupted" => "interrupted or scale changed",
        "lost marker" => "marker missing",
        "refresh changed" => "display changed",
        "sampling gap" => "insufficient cycles or suspended",
        "invalid run" | "invalid idle" | "counter reset" => "invalid measurement",
        "shortcut taken" => "held by another app; tried again every 2 s",
        "validation failed" => "fixture failed",
        "panic" => "a part panicked",
        "ended" => "a part ended",
        "froze for 20 s: restarting" => "a part froze for 20 s; restarting",
        _ => "system or output failure",
    })
}
/// Screens whose thread runs, and those parked with a warm device (bit = id).
static LIVE: std::sync::atomic::AtomicU8 = std::sync::atomic::AtomicU8::new(0);
static PARKED: std::sync::atomic::AtomicU8 = std::sync::atomic::AtomicU8::new(0);
/// Bit 0 while the shell's Notification Center part runs (Windows' banners are off only then).
static CENTER: std::sync::atomic::AtomicU8 = std::sync::atomic::AtomicU8::new(0);
/// Clears its screen's bit in LIVE or PARKED, also on a panic.
struct Flag(&'static std::sync::atomic::AtomicU8, u8);
impl Flag {
    fn set(flags: &'static std::sync::atomic::AtomicU8, id: usize) -> Self {
        flags.fetch_or(1 << id, std::sync::atomic::Ordering::SeqCst);
        Self(flags, 1 << id)
    }
}
impl Drop for Flag {
    fn drop(&mut self) {
        self.0
            .fetch_and(!self.1, std::sync::atomic::Ordering::SeqCst);
    }
}
/// When each screen last saw a press (0), was ready to show (1) and showed (2), for `--warm-proof`.
type Marks = [[Option<std::time::Instant>; 3]; 3];
static MARKS: std::sync::Mutex<Marks> = std::sync::Mutex::new([[None; 3]; 3]);
fn mark(id: usize, stage: usize) {
    if let Ok(mut v) = MARKS.lock() {
        v[id][stage] = Some(std::time::Instant::now());
    }
}
fn shown(id: usize) {
    mark(id, 2)
}
fn marks(id: usize) -> [Option<std::time::Instant>; 3] {
    MARKS.lock().map(|v| v[id]).unwrap_or_default()
}
// The HUD supervisor already wakes every two seconds. Keep that process's
// last known working set so parked surfaces don't each poll the child.
use glass_sys::memory::HUD_WS;
/// A press outside an open screen closes it: the Dock and bar take no focus, so no focus loss
/// tells of a click on them.
struct Away {
    watch: glass_sys::click_away::Watcher,
    at: Option<std::time::Instant>,
}
impl Away {
    fn new() -> Self {
        Self {
            watch: glass_sys::click_away::Watcher::new(glass_sys::preview::wake()),
            at: None,
        }
    }
    /// The open screen's window; None once it closes.
    fn open(&self, hwnd: Option<isize>) {
        self.watch.watch(hwnd)
    }
    fn pressed(&mut self) -> bool {
        let pressed = self.watch.pressed();
        if pressed {
            self.at = Some(std::time::Instant::now());
        }
        pressed
    }
    /// Whether an open request is the same click that just closed the screen.
    fn swallows(&mut self) -> bool {
        same_click(self.at.take(), std::time::Instant::now())
    }
}
/// The Dock's Apps button closes on the press and asks for the screen again on the release.
/// shortcut: a button held past this reopens it; carry the pressed button over if that is felt.
fn same_click(at: Option<std::time::Instant>, now: std::time::Instant) -> bool {
    at.is_some_and(|t| now.duration_since(t) < std::time::Duration::from_millis(600))
}
#[test]
fn the_button_that_closed_a_screen_does_not_reopen_it() {
    let now = std::time::Instant::now();
    let ms = std::time::Duration::from_millis;
    assert!(same_click(Some(now), now + ms(150)));
    assert!(!same_click(Some(now), now + ms(700)), "a new press");
    assert!(!same_click(None, now), "not closed by a press");
}
/// The settings text for a loop that wakes anyway: read again only after the Settings folder
/// changed, and once a minute in case a notice was missed.
struct SettingsText {
    dirty: std::sync::Arc<std::sync::atomic::AtomicBool>,
    watch: Option<glass_sys::preview::Changes>,
    read: Option<std::time::Instant>,
    text: String,
}
impl SettingsText {
    fn new() -> Self {
        let dirty = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let flag = dirty.clone();
        let watch = std::env::var_os("LOCALAPPDATA").and_then(|root| {
            let dir = std::path::PathBuf::from(root).join(r"GlassV2\Settings");
            glass_sys::preview::Changes::new(&dir, move || flag.store(true, SEQ)).ok()
        });
        Self {
            dirty,
            watch,
            read: None,
            text: String::new(),
        }
    }
    fn text(&mut self) -> &str {
        let changed = self.dirty.swap(false, SEQ);
        if stale(
            changed,
            self.watch.is_some(),
            self.read.map(|t| t.elapsed()),
        ) {
            self.text = glass_sys::settings_text();
            // A failed read (empty) is tried again on the next pass.
            self.read = (!self.text.is_empty()).then(std::time::Instant::now);
        }
        &self.text
    }
}
fn stale(changed: bool, watched: bool, age: Option<std::time::Duration>) -> bool {
    changed || !watched || age.is_none_or(|a| a >= std::time::Duration::from_secs(60))
}
#[test]
fn settings_are_read_again_only_when_needed() {
    let s = std::time::Duration::from_secs;
    assert!(!stale(false, true, Some(s(2))));
    assert!(stale(true, true, Some(s(2))), "the folder changed");
    assert!(stale(false, false, Some(s(2))), "no watch: every pass");
    assert!(stale(false, true, None), "never read");
    assert!(stale(false, true, Some(s(60))), "the fallback");
}
/// The wait between two housekeeping passes: 2 s, but while nobody can see the screen 5 s
/// slices, ended at once when it comes back. True: the shell stopped.
fn rest(shell: glass_sys::preview::Shell) -> bool {
    if glass_sys::screen::off() {
        glass_sys::screen::wait_on(std::time::Duration::from_secs(5));
        shell.stopped()
    } else {
        shell.wait(2000)
    }
}
fn resident_budget_used() -> Option<u64> {
    let shell = glass_sys::sample().ok()?.resident;
    Some(glass_sys::memory::budget_resident(shell))
}
/// Soon after start-up, read the first page of Apps (list and icons, no window; whatever the
/// process uses), then mount Apps (first) and Spotlight hidden (device, host and tree
/// ready), so their first open is a show instead of a 125-186 ms cold start. Each one only
/// while the process is under the 90 MB rest budget; Parked retires them as usual.
fn prewarm(shell: glass_sys::preview::Shell) {
    use std::sync::atomic::Ordering::SeqCst;
    glass_sys::named("prewarm", move || {
        // True once there is nothing more to try.
        let prepared = || !keys::in_game() && apps::prepare().unwrap_or(true);
        let mut early = false;
        for _ in 0..20 {
            if shell.wait(1500) {
                return;
            }
            early = prepared();
            if early {
                break;
            }
        }
        if early {
            read_ahead(shell);
        }
        for (id, name) in [(1, "apps"), (0, "spotlight")] {
            // Bar and Dock start first; retry until the router owns the routes.
            for _ in 0..20 {
                if shell.wait(1500) || LIVE.load(SeqCst) & (1 << id) != 0 {
                    break;
                }
                let ws = resident_budget_used().unwrap_or(u64::MAX);
                if ws >= glass_sys::memory::WS_LIMIT || keys::in_game() {
                    continue;
                }
                if glass_sys::preview::warm_live(name).unwrap_or(false) {
                    break;
                }
            }
        }
        // A game or a full screen was up all along: again, seldom, until it has gone.
        while !early {
            if shell.wait(30_000) {
                return;
            }
            early = prepared();
            if early {
                read_ahead(shell);
            }
        }
    });
}
/// The names and icons of the open apps for Mission Control's first picture, then every app's icon
/// for a letter typed in Apps: once, four at a time, slower while the owner is at work, never in
/// a game.
fn read_ahead(shell: glass_sys::preview::Shell) {
    let work = move || {
        let mut input = None;
        // False: stop reading, the shell is going or a game is up.
        let mut rest = || {
            let now = glass_ui::diagnostics::last_input().ok();
            let used = std::mem::replace(&mut input, now) != now;
            !shell.wait(if used { 300 } else { 30 }) && !keys::in_game()
        };
        let Ok(exe) = std::env::current_exe() else {
            return;
        };
        let mut named = false;
        loop {
            if rest() {
                if !named {
                    mission::prepare();
                    named = true;
                }
                if !matches!(apps::read_ahead(&exe, &mut rest), Ok(false)) {
                    return;
                }
            }
            // A game or a full screen, waited out with no reading process alive; or the end.
            if shell.wait(30_000) {
                return;
            }
        }
    };
    let _ = std::thread::Builder::new()
        .name("glass-read-ahead".into())
        .spawn(work);
}
/// Keep the window pumping while its exit plays, then return so the caller parks:
/// the compositor's batch decides the end (`Done`), never a timer.
fn settle(
    host: &mut glass_ui::Host,
    input: &mut glass_ui::Input,
    done: glass_ui::Done,
) -> Result<()> {
    loop {
        while input.poll(host, &[])?.is_some() {}
        if done.finished() {
            return Ok(());
        }
        glass_ui::Input::wait(host, done.left())?;
    }
}
// One delayed trim per startup or launcher retirement, and one per quiet spell that
// follows real input. Use the existing two-second supervisor poll. Never trim on a
// close or while using Glass.
static HEAP_DIRTY: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(true);

#[derive(Default)]
struct IdleHeap {
    pending: bool,
    /// Real input since the last trim: Dock and bar use regrows the working set.
    used: bool,
    quiet: u8,
    input: Option<u32>,
}

impl IdleHeap {
    fn due(
        &mut self,
        dirty: bool,
        live: u8,
        input: Option<u32>,
        busy: impl FnOnce() -> bool,
    ) -> bool {
        self.pending |= dirty;
        // Only a real change: a failed read is not use.
        self.used |= matches!((self.input, input), (Some(old), Some(new)) if old != new);
        if dirty || live != 0 || input.is_none() || input != self.input {
            self.input = input;
            self.quiet = 0;
        } else if self.pending || self.used {
            self.quiet += 1;
            if u64::from(self.quiet) * 2 >= glass_sys::memory::QUIET_SECS {
                self.quiet = 0;
                if !busy() {
                    (self.pending, self.used) = (false, false);
                    return true;
                }
            }
        }
        false
    }
}

#[test]
fn idle_heap_defers_through_games_then_runs_once_after_twelve_quiet_seconds() {
    let mut state = IdleHeap::default();
    assert!(!state.due(true, 0, Some(1), || false));
    for _ in 0..5 {
        assert!(!state.due(false, 0, Some(1), || false));
    }
    for input in [Some(2), None, Some(2)] {
        assert!(!state.due(false, 0, input, || false));
    }
    for _ in 0..31 {
        assert!(!state.due(false, 1, Some(2), || false));
    }
    for _ in 0..30 {
        assert!(!state.due(false, 0, Some(2), || true));
    }
    for n in 1..=65 {
        assert_eq!(state.due(false, 0, Some(2), || false), n == 6);
    }
    assert!(!state.due(true, 0, Some(2), || false));
    for n in 1..=31 {
        assert_eq!(state.due(false, 0, Some(2), || false), n == 6);
    }
}

#[test]
fn idle_heap_rearms_once_after_use_and_not_without_input() {
    let mut state = IdleHeap::default();
    assert!(!state.due(true, 0, Some(1), || false));
    for n in 1..=6 {
        assert_eq!(state.due(false, 0, Some(1), || false), n == 6);
    }
    for _ in 0..60 {
        assert!(!state.due(false, 0, Some(1), || false), "no new input");
    }
    // Real use: one more trim once it is quiet again, deferred by a game or a live launcher.
    assert!(!state.due(false, 0, Some(2), || false));
    for _ in 0..30 {
        assert!(!state.due(false, 0, Some(2), || true));
    }
    for _ in 0..30 {
        assert!(!state.due(false, 1, Some(2), || false));
    }
    for n in 1..=60 {
        assert_eq!(state.due(false, 0, Some(2), || false), n == 6);
    }
    // A failed input read is not use.
    assert!(!state.due(false, 0, None, || false));
    for _ in 0..30 {
        assert!(!state.due(false, 0, Some(3), || false));
    }
}

/// One resident screen on its own thread; false if it failed.
fn surface(i: usize, watch: std::sync::Arc<glass_sys::preview::Surface>) -> bool {
    let _live = Flag::set(&LIVE, i);
    let result = match i {
        1 => apps::run(Some(watch)),
        2 => mission::run(Some(watch)),
        _ => search::run(Some(watch)),
    };
    HEAP_DIRTY.store(true, SEQ);
    if let Err(e) = result {
        log_error(
            &[["--spotlight", "--apps", "--mission"][i].into()],
            e.as_ref(),
        );
        return false;
    }
    true
}
fn require_v1_absent<E>(running: std::result::Result<bool, E>) -> Result<()> {
    match running {
        Ok(false) => Ok(()),
        Ok(true) => Err("V1 running".into()),
        Err(_) => Err("V1 unknown".into()),
    }
}
#[test]
fn shell_and_stress_require_confirmed_absence() {
    assert!(require_v1_absent(Ok::<_, ()>(false)).is_ok());
    assert!(require_v1_absent(Ok::<_, ()>(true)).is_err());
    assert!(require_v1_absent(Err("permission denied")).is_err());
}

#[derive(Default)]
struct Lid(desktop_extras::lid::Lid);
impl bar::hold_lid::HoldLid for Lid {
    fn press(&mut self, now: u64) {
        self.0.press(now);
    }
    fn release(&mut self, now: u64) {
        self.0.release(now);
    }
    fn cancel(&mut self, now: u64) {
        self.0.cancel(now);
    }
    fn shut(&self, now: u64) -> bool {
        self.0.shut(now)
    }
    fn moving(&self, now: u64) -> bool {
        self.0.moving(now)
    }
    fn picture(&self, now: u64, scale: f32) -> ([u32; 2], Vec<u8>) {
        self.0.picture(now, scale)
    }
}

/// One run of a part, on a thread of its own under the part's name (the bar asks for it), its
/// id in `id` while it runs. What a failed run left on its thread (Windows allows one dispatcher
/// queue on each) does not reach the next one.
fn attempt(
    name: &str,
    id: &std::sync::atomic::AtomicU32,
    run: impl FnOnce() + Send,
) -> std::io::Result<()> {
    use std::sync::atomic::Ordering::Relaxed;
    let done = std::thread::scope(|scope| {
        std::thread::Builder::new()
            .name(name.into())
            .spawn_scoped(scope, || {
                id.store(glass_sys::preview::thread_id(), Relaxed);
                run();
            })
            // (a panic is the run's own to catch)
            .map(|thread| drop(thread.join()))
    });
    id.store(0, Relaxed);
    done
}
#[test]
fn each_run_of_a_part_has_a_thread_of_its_own() -> Result<()> {
    use std::sync::atomic::{AtomicU32, Ordering::Relaxed};
    let id = AtomicU32::new(0);
    let mut threads = vec![];
    let mut drew = vec![];
    for first in [true, false] {
        attempt("shell-bar", &id, || {
            let thread = std::thread::current();
            assert_eq!(thread.name(), Some("shell-bar"));
            assert_eq!(id.load(Relaxed), glass_sys::preview::thread_id());
            threads.push(thread.id());
            // A run that leaves its dispatcher queue behind does not stop the next.
            drew.push(match glass_ui::Ui::new_proof() {
                Ok(ui) => {
                    if first {
                        std::mem::forget(ui);
                    }
                    true
                }
                Err(_) => false,
            });
        })?;
        assert_eq!(id.load(Relaxed), 0, "no thread to watch between runs");
    }
    assert_eq!(drew, [true, true]);
    assert!(threads.len() == 2 && threads[0] != threads[1]);
    let main = include_str!("main.rs");
    let shell = &main[main.find(concat!("\nfn ", "shell()")).expect("shell")..];
    assert!(shell.contains(concat!("attempt(&name", "[2..], id,")));
    Ok(())
}

/// Bar, Dock and the three screens in one process: one shared graphics
/// device and one runtime instead of three (Review 22 #1). A part that ends
/// before the shell stops restarts with backoff; the others keep running.
fn shell() -> Result<()> {
    use glass_sys::preview::Shell;
    // Both direct and restart launches must check before claiming shell resources.
    require_v1_absent(glass_sys::desktop::glass_running())?;
    use glass_sys::error_log::Call;
    let Some(shell) = Shell::claim().call("shell.claim")? else {
        return Ok(());
    };
    // A power mode a game still owes from before a restart; the shell keeps the process alive.
    games_window::resume_pending();
    // Sound: unmute what a killed Glass left muted, and on the way out all it muted itself. Held here and not in
    // the bar: a restart of one part must not take back the mutes.
    let _sound = glass_sys::app_sound::AppSound::shared().restore_after_crash();
    // The little laptop on Shut Down is a drawing of one laptop.
    if glass_sys::ports::drawn_laptop() {
        bar::hold_lid::set(|| Box::new(Lid::default()));
    }
    // The one-time full V1 import into the shared V2 settings, before any part (or the Settings
    // window's narrower page import) can make the file without apps_*, reminders and the like.
    let _ = glass_core::shared();
    // The saved Glass slider level, before the bar and Notification Center draw their first glass.
    glass_sys::tint::load();
    // And again when another process saves it.
    let _glass = glass_core::settings_dir()
        .and_then(|d| glass_sys::preview::Changes::new(&d, glass_sys::tint::load).ok());
    bar::preview::on_note(|why, code| log_error(&["--shell-bar".into()], &Note(why, code)));
    type Part = fn(Shell) -> Result<()>;
    // The first FROZEN parts draw on their part thread and are watched by the freeze guard.
    const FROZEN: usize = 5;
    let parts: [(&str, Part); 11] = [
        ("--shell-bar", |_| {
            bar::preview::run(bar::config::Profile::open(bar::config::overrides(&[])?)?)
        }),
        ("--shell-dock", |_| dock::run()),
        // Banners, Notification Center, desktop widgets and reminders (shares the shell's stop).
        ("--shell-center", |_| {
            let _running = Flag::set(&CENTER, 0);
            bar::center::run(true)
        }),
        ("--shell-menu", |s| {
            desktop_extras::shell_menu(&|| s.stopped())
        }),
        ("--shell-stacks", |s| {
            desktop_extras::shell_stacks(&|| s.stopped())
        }),
        ("--shell-screens", |s| {
            use glass_sys::error_log::Call;
            prewarm(s);
            Ok(glass_sys::preview::resident_until(s, surface).call("screens.route")?)
        }),
        ("--shell-desktop", |_| desktop()),
        ("--shell-keys", keys::run),
        ("--shell-hud", hud_process),
        ("--shell-corners", |s| {
            desktop_extras::shell_corners(&|| s.stopped())
        }),
        ("--shell-windows", windows::run),
    ];
    use std::sync::atomic::{AtomicU32, Ordering::Relaxed};
    static IDS: [AtomicU32; 11] = [const { AtomicU32::new(0) }; 11];
    let names = parts.map(|p| p.0);
    let threads: Vec<_> = parts
        .into_iter()
        .zip(&IDS)
        .map(|((name, part), id)| {
            std::thread::Builder::new()
                .name(name[2..].into())
                .spawn(move || {
                    let mut delay = 1000;
                    while !shell.stopped() {
                        let started = std::time::Instant::now();
                        let run = attempt(&name[2..], id, || {
                            let result = std::panic::catch_unwind(|| part(shell));
                            if shell.stopped() {
                                return;
                            }
                            let e: Box<dyn std::error::Error> = match result {
                                Ok(Err(e)) => e,
                                Ok(Ok(())) => "ended".into(),
                                Err(_) => "panic".into(),
                            };
                            log_error(&[name.into()], e.as_ref());
                        });
                        if let Err(e) = run {
                            log_error(&[name.into()], &e);
                        }
                        if shell.stopped() {
                            break;
                        }
                        // Never give up (a driver install can block a device for
                        // a while): back off 1, 2, 4 ... 60 s, reset after a good minute.
                        if started.elapsed().as_secs() >= 60 {
                            delay = 1000;
                        }
                        // (`attempt` left no thread to watch: the wait is not a freeze)
                        if shell.wait(delay) {
                            break;
                        }
                        delay = (delay * 2).min(60_000);
                    }
                })
        })
        .collect::<std::io::Result<_>>()?;
    // Freeze guard (V1 L207): a part blocked in a call never returns, so the loop above can't
    // restart it, and its frozen windows belong to its thread. After 20 s of "Not responding"
    // the whole shell is started again.
    std::thread::spawn(move || {
        let mut silent = [0u32; FROZEN];
        while !shell.wait(5000) {
            // Bar, Dock, Notification Center, desktop menu and stacks draw on their part thread;
            // the screens' part thread only routes (each screen runs on its own thread) and waits
            // without pumping messages; the others have no windows (the HUD is its own process).
            for (i, id) in IDS.iter().enumerate().take(FROZEN) {
                silent[i] = frozen(silent[i], || {
                    glass_sys::preview::thread_hung(id.load(Relaxed))
                });
                if silent[i] >= 20 {
                    let e: Box<dyn std::error::Error> = "froze for 20 s: restarting".into();
                    log_error(&[names[i].into()], e.as_ref());
                    let pid = std::process::id().to_string();
                    let again = std::env::current_exe().and_then(|exe| {
                        std::process::Command::new(exe)
                            .args(["--shell-after", &pid])
                            .spawn()
                    });
                    // The new shell carries the takeover on from the restore file; with none
                    // coming, the taskbar must not stay hidden with nothing running.
                    if again.is_err() {
                        glass_sys::app_sound::AppSound::shared().restore_all();
                        let _ = glass_sys::takeover::restore();
                    }
                    std::process::exit(1);
                }
            }
        }
    });
    for t in threads {
        let _ = t.join();
    }
    Ok(())
}
/// What the shell takes over from Windows while it runs (V1 Core.cs TaskbarRule,
/// MenuBar.Reserve, MinimizeFx.SetWindowFx), following the bar's and the Settings window's files.
fn desktop() -> Result<()> {
    use std::sync::{
        Arc,
        atomic::{AtomicBool, Ordering::Relaxed},
    };
    let bar = bar::config::Profile::open(bar::config::overrides(&[])?)?;
    // V1 ReserveWanted: a floating island bar leaves the strip to the apps.
    let strip = |s: &bar::Settings| {
        let float = s.style != bar::Style::Full
            && s.options.get("bar_spacing").is_some_and(|v| v == "float");
        if float { 0 } else { s.height(true) }
    };
    let dir = std::path::PathBuf::from(std::env::var_os("LOCALAPPDATA").ok_or("profile")?)
        .join(r"GlassV2\Settings");
    let dirty = Arc::new(AtomicBool::new(true));
    let (flag, wake) = (dirty.clone(), glass_sys::preview::wake());
    // shortcut: with no Settings folder yet, edits are seen from the next shell start.
    let _watch = glass_sys::preview::Changes::new(&dir, move || {
        flag.store(true, Relaxed);
        wake()
    })
    .ok();
    let (mut height, mut own) = (strip(&bar.initial), [true, true]);
    use glass_sys::error_log::Call;
    Ok(glass_sys::takeover::run(move || {
        if let Some(s) = bar.take() {
            height = strip(&s);
        }
        if dirty.swap(false, Relaxed) {
            let text =
                std::fs::read_to_string(dir.join("glass-v2-settings.txt")).unwrap_or_default();
            own = ["hide_taskbar", "minimize_fx"].map(|key| keys::on(&text, key));
        }
        glass_sys::takeover::Want {
            hide: own[0],
            strip: height,
            // While the shell's banners run (--shell-center), Windows' own are off for the apps
            // Glass shows, saved first and given back on quit (takeover.rs); a failed or
            // restarting Notification Center gives them back, so no notification goes unseen.
            banners: CENTER.load(SEQ) != 0,
            wfx: own[1],
        }
    })
    .call("desktop.takeover")?)
}
/// The HUD (volume, brightness, mic, keyboard light, charger OSD, the in-game key OSD that never
/// takes focus, F6 screenshots and their thumbnail) as its own process, so a busy shell never
/// delays it; started again (by the part loop, with back-off) if it ends, and at once with new
/// settings when its keys change (it reads them only at start).
fn hud_process(shell: glass_sys::preview::Shell) -> Result<()> {
    struct ClearHudSample;
    impl Drop for ClearHudSample {
        fn drop(&mut self) {
            HUD_WS.store(0, std::sync::atomic::Ordering::Relaxed);
        }
    }
    let _clear = ClearHudSample;
    let mut heap = IdleHeap::default();
    let mut companion = glass_sys::memory::CompanionSample::default();
    use std::time::{Duration, Instant};
    let quit = |child: &mut std::process::Child| {
        let _ = hud::run(&["--quit".into()]);
        let end = Instant::now() + Duration::from_secs(3);
        while matches!(child.try_wait(), Ok(None)) && Instant::now() < end {
            std::thread::sleep(Duration::from_millis(50));
        }
        let _ = child.kill();
        let _ = child.wait();
    };
    // A HUD a dead shell left behind gives way (it holds the F6 key and the HUD's claim).
    if hud::run(&["--quit".into()]).is_ok() {
        std::thread::sleep(Duration::from_millis(500));
    }
    let mut settings = SettingsText::new();
    // Outside the loop: a HUD restart does not start the 20 minutes again.
    let (mut eyes, start) = (eyes::Eyes::default(), Instant::now());
    // Same: the day's minutes survive a HUD restart. Saves itself on drop.
    let mut screen_time = glass_sys::screentime::Recorder::new();
    loop {
        let text = settings.text().to_owned();
        take_memory_settings(&text);
        HUD_WS.store(0, std::sync::atomic::Ordering::Relaxed);
        let seen = hud_keys(&text);
        let mut child = std::process::Command::new(std::env::current_exe()?)
            .args(["--hud-preview", "--live"])
            .spawn()?;
        loop {
            companion.refresh();
            if let Ok(bytes) = glass_sys::child_resident(&child) {
                HUD_WS.store(bytes, std::sync::atomic::Ordering::Relaxed);
            }
            if glass_sys::memory::MENU_RETIRED.swap(false, SEQ) {
                heap.pending = true;
                heap.quiet = 0;
            }
            // Every poll: the input time must be seen changing.
            if heap.due(
                HEAP_DIRTY.swap(false, SEQ),
                LIVE.load(SEQ),
                glass_ui::diagnostics::last_input().ok(),
                || {
                    glass_sys::mission::glass_in_front()
                        || glass_sys::desktop::game_holds_screen()
                        || glass_sys::desktop::game_foreground()
                },
            ) {
                let over = || {
                    resident_budget_used().is_some_and(|bytes| bytes > glass_sys::memory::WS_LIMIT)
                };
                // (Balanced and Small give back what a panel let go by age has left)
                if over() || kept().is_some() {
                    let _ = glass_sys::memory::release_idle_heap();
                    // Do not evict executable and live UI pages if compaction sufficed.
                    if over() {
                        let _ = glass_sys::memory::trim_own_pages();
                    }
                }
            }
            if rest(shell) {
                quit(&mut child);
                return Ok(());
            }
            if let Some(status) = child.try_wait()? {
                return Err(HudEnded(status.code()).into());
            }
            let now = settings.text();
            // Settings' glass levels reach every surface of the shell within this poll.
            take_memory_settings(now);
            glass_sys::tint::load_levels(now);
            screen_time.step(now);
            if eyes.step(
                start.elapsed().as_millis() as u64,
                glass_ui::diagnostics::last_input().ok(),
                keys::opted(now, "eye_breaks"),
                || glass_sys::desktop::game_holds_screen() || glass_sys::desktop::game_foreground(),
            ) {
                glass_sys::live::eye_break();
            }
            if hud_keys(now) != seen {
                quit(&mut child);
                break;
            }
        }
    }
}
// Reuse the settings poll. The memory pressure limits still apply when disabled.
static FREE_FOR_GAME: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(true);
fn free_for_game(text: &str) -> bool {
    !matches!(
        glass_sys::quick::value(text, "gfx_free_game"),
        Some("0" | "false" | "off")
    )
}
/// Settings > Memory: how many seconds a closed screen is kept ready; 0 (Fast) is no limit.
static KEEP: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
fn kept() -> Option<std::time::Duration> {
    let secs = KEEP.load(SEQ);
    (secs != 0).then(|| std::time::Duration::from_secs(secs))
}
fn take_memory_settings(text: &str) {
    FREE_FOR_GAME.store(free_for_game(text), SEQ);
    KEEP.store(
        glass_sys::memory::keep(text).map_or(0, |d| d.as_secs()),
        SEQ,
    );
}
#[test]
fn release_is_optional() {
    assert!(free_for_game("") && free_for_game("gfx_free_game=1"));
    assert!(!free_for_game("gfx_free_game = 0"));
    assert_eq!(hud_keys("gfx_free_game=0"), hud_keys("gfx_free_game=1"));
}
/// The settings lines the HUD reads (hud/src/look.rs, lib.rs). Not the glass amount: the HUD
/// follows that itself, so a slider drag never restarts it.
fn hud_keys(text: &str) -> Vec<&str> {
    text.lines()
        .filter(|l| {
            let k = l.split('=').next().unwrap_or("").trim();
            ["hud_", "anim"].iter().any(|p| k.starts_with(p))
                || matches!(
                    k,
                    "key_f6"
                        | "screenshot_thumb"
                        | "games_manual"
                        | "reduce_motion"
                        | "glass_colour"
                        | "solid_glass"
                        | "icon_color"
                )
        })
        .collect()
}
#[test]
fn a_glass_drag_never_restarts_the_hud() {
    // The HUD follows these itself, through the live message and the settings file.
    for key in [
        "glass_liquid",
        "glass_tint",
        "glass_level",
        "glass_level_menus",
        "glass_level_apps",
        "glass_material",
        "glass_lens_big",
        "glass_lens_sample",
        "glass_lens_strength",
    ] {
        assert_eq!(hud_keys(&format!("{key}=0")), hud_keys(&format!("{key}=1")));
    }
    for key in ["solid_glass", "icon_color", "glass_colour"] {
        assert_ne!(hud_keys(&format!("{key}=0")), hud_keys(&format!("{key}=1")));
    }
}
#[test]
fn a_panic_an_exit_and_a_freeze_are_told_apart() {
    let source = include_str!("main.rs");
    let said = ["panic", "ended", "froze for 20 s: restarting"].map(|s| {
        assert!(source.contains(&format!("\"{s}\".into()")), "{s}");
        let e: Box<dyn std::error::Error> = s.into();
        reason(&*e).into_owned()
    });
    assert!(!said.iter().any(|s| s == "system or output failure"));
    assert!(said[0] != said[1] && said[1] != said[2] && said[0] != said[2]);
}
/// Every window names its glass surface before it is made: big ones keep one still picture,
/// the rest are live. And each process follows the settings file without polling it.
#[test]
fn every_surface_names_its_glass() {
    for (name, source, start, surface) in [
        (
            "spotlight",
            include_str!("search.rs"),
            "\npub fn run(watch",
            "PANEL",
        ),
        (
            "mission",
            include_str!("mission/screens.rs"),
            "\npub(super) fn run(",
            "PANEL",
        ),
        (
            "force quit",
            include_str!("mission/force.rs"),
            "\npub fn run(",
            "Menus",
        ),
        ("apps", include_str!("apps.rs"), "\npub fn run(", "Apps"),
    ] {
        let run = &source[source.find(start).expect(name)..];
        let named = run
            .find(&format!(
                "glass_sys::tint::draw_as(Some(glass_sys::tint::Surface::{surface}))"
            ))
            .expect(name);
        assert!(
            named
                < run
                    .find("ui.host(")
                    .or(run.find("create(&ui"))
                    .or(run.find("window(&ui"))
                    .expect(name),
            "{name}"
        );
    }
    let main = include_str!("main.rs");
    let shell = &main[main.find("\nfn shell()").expect("shell")..];
    assert!(shell.contains("Changes::new(&d, glass_sys::tint::load)"));
}

#[test]
fn hud_restarts_only_for_its_own_keys() {
    let a = "dock=1\r\nkey_f6=1\r\nhud_mic=1\r\n";
    assert_eq!(hud_keys(a), hud_keys("dock=0\r\nkey_f6=1\r\nhud_mic=1\r\n"));
    assert_ne!(hud_keys(a), hud_keys("dock=1\r\nkey_f6=0\r\nhud_mic=1\r\n"));
}
/// Seconds a part has been "Not responding", checked every 5 s.
/// A kept-ready launcher rebuilds its look when the wallpaper tone, colour or material change.
pub(crate) fn restyled(old: &games_window::ui::Theme, new: &games_window::ui::Theme) -> bool {
    // `sheet` and `field` carry the glass value.
    let of = |t: &games_window::ui::Theme| (t.tone, t.wash, t.frosted, t.sheet, t.field);
    of(old) != of(new)
}
fn frozen(silent: u32, hung: impl FnOnce() -> bool) -> u32 {
    if hung() { silent + 5 } else { 0 }
}
#[test]
fn freeze_guard_needs_20_silent_seconds() {
    let mut s = 0;
    for hung in [true, true, true, false, true, true, true] {
        s = frozen(s, || hung);
        assert!(s < 20);
    }
    assert_eq!(frozen(s, || true), 20);
}
/// A part that keeps failing logs each restart: past the limit the report starts over, one old
/// file kept.
fn cap_log(path: &std::path::Path) {
    if std::fs::metadata(path).is_ok_and(|m| m.len() > glass_core::LOG_LIMIT) {
        let _ = std::fs::rename(path, path.with_extension("old"));
    }
}
#[test]
fn error_log_is_capped() {
    let dir = std::env::temp_dir().join(format!("glass-errlog-{}", std::process::id()));
    std::fs::create_dir(&dir).expect("temp dir");
    let log = dir.join("v2-errors.txt");
    std::fs::write(&log, "small").expect("write");
    cap_log(&log);
    assert!(log.exists(), "a small log stays");
    std::fs::write(&log, vec![b'x'; 65537]).expect("write");
    cap_log(&log);
    assert!(!log.exists(), "a big log moves aside");
    assert!(dir.join("v2-errors.old").exists());
    std::fs::remove_dir_all(dir).expect("cleanup");
}
/// The fixed option name an error line starts with; anything else stays out of the log.
fn op(args: &[String]) -> &str {
    args.first()
        .map(String::as_str)
        .filter(|s| {
            matches!(
                *s,
                "--shell"
                    | "--shell-after"
                    | "--hud-preview"
                    | "--read-icons"
                    | "--ai-ask"
                    | "--games"
                    | "--settings"
                    | "--desktop-preview"
                    | "--about"
                    | "--whats-new"
                    | "--mission-proof"
                    | "--mission-preview"
                    | "--mission-budget"
                    | "--mission"
                    | "--apps"
                    | "--spotlight"
                    | "--apps-budget"
                    | "--apps-reopen"
                    | "--apps-preview"
                    | "--apps-proof"
                    | "--spotlight-proof"
                    | "--spotlight-budget"
                    | "--phase6-memory"
                    | "--force-proof"
                    | "--force-preview"
                    | "--spotlight-preview"
                    | "--shell-bar"
                    | "--shell-dock"
                    | "--shell-screens"
                    | "--shell-desktop"
                    | "--shell-center"
                    | "--shell-menu"
                    | "--shell-stacks"
                    | "--shell-keys"
                    | "--shell-hud"
                    | "--shell-corners"
                    | "--shell-windows"
                    | "--key-spotlight"
                    | "--key-apps"
                    | "--key-mission"
                    | "--key-force-quit"
                    | "--key-control"
                    | "--key-center"
                    | "--key-grab"
                    | "--key-pin"
                    | "--key-prompter"
                    | "--key-pill"
                    | "--dictate"
                    | "--sharpen"
                    | "--scroll-shot"
                    | "--prompter"
                    | "--prompter-edit"
                    | "--wall-subject"
            )
        })
        .unwrap_or("run")
}
/// Not the end of the bar: why it went or was rebuilt, or what it skipped (with the code of the
/// call that failed), in fixed words.
#[derive(Debug)]
struct Note(&'static str, Option<i32>);
impl std::fmt::Display for Note {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.0)
    }
}
impl std::error::Error for Note {}
#[derive(Debug)]
struct HudEnded(Option<i32>);
impl std::fmt::Display for HudEnded {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("hud ended")
    }
}
impl std::error::Error for HudEnded {}
fn log_error(args: &[String], e: &(dyn std::error::Error + 'static)) {
    use std::io::Write;
    // None: the same line was written under a minute ago.
    let Some(line) = glass_sys::error_log::line(op(args), e, &reason(e)) else {
        return;
    };
    cap_log(std::path::Path::new(report(args)));
    if let Ok(mut f) = std::fs::OpenOptions::new()
        .append(true)
        .create(true)
        .open(report(args))
    {
        let _ = writeln!(f, "{} {line}", glass_sys::error_log::stamp());
    }
}
#[test]
fn every_error_line_has_its_date_and_time() {
    for (source, writer) in [
        (include_str!("main.rs"), concat!("\nfn log_", "error(")),
        (
            include_str!("mission/screens.rs"),
            concat!("\nfn swi", "tch("),
        ),
    ] {
        let body = &source[source.find(writer).expect(writer)..];
        let body = &body[..body.find("\n}").expect("end")];
        assert!(body.contains("error_log::stamp()"), "{writer}");
    }
}
fn main() -> std::process::ExitCode {
    let args: Vec<_> = std::env::args_os()
        .skip(1)
        .map(|v| v.to_string_lossy().into_owned())
        .collect();
    match run(&args) {
        Ok(()) => std::process::ExitCode::SUCCESS,
        Err(e) => {
            log_error(&args, e.as_ref());
            std::process::ExitCode::FAILURE
        }
    }
}
#[test]
fn an_error_line_names_its_process_and_the_hud_exit_code() {
    for name in [
        "--hud-preview",
        "--games",
        "--settings",
        "--desktop-preview",
        "--shell",
        "--ai-ask",
    ] {
        assert_eq!(op(&[name.into()]), name);
    }
    assert_eq!(op(&["anything private".into()]), "run");
    assert_eq!(
        reason(&HudEnded(Some(101))),
        "HUD process ended with code 0x00000065"
    );
    let why = "bar hidden: screen capture";
    assert_eq!(reason(&Note(why, None)), why);
    assert_eq!(
        reason(&Note("skipped: tint", Some(0x80070057_u32 as i32))),
        "skipped: tint HRESULT 0x80070057"
    );
    // The repeat gate is the writer's.
    assert!(include_str!("main.rs").contains(concat!("glass_sys::error_log::", "line(")));
}
#[test]
fn safe_failure() {
    assert_eq!(
        reason(&std::io::Error::other("private diagnostic")),
        "system or output failure"
    );
    assert_eq!(
        report(&["--perf".into(), "--stress".into()]),
        "v2-stress.txt"
    );
}
fn hardware() -> Result<()> {
    use glass_sys::{desktop, status::*};
    use std::io::Write;
    let mut f = std::fs::File::create("v2-hardware.txt")?;
    let _worker = Worker::new()?;
    let p = power().ok();
    let flag = |b: Option<bool>| b.map(i32::from).unwrap_or(-1);
    let level = |v: Option<f32>| v.map(|n| (100. * n).round() as i32).unwrap_or(-1);
    let panel = panel_brightness();
    writeln!(
        f,
        "panel_status={}",
        match &panel {
            Ok(Some(_)) => 0,
            Ok(None) => 1,
            Err(e) => e.code().0,
        }
    )?;
    let audio = audio().ok();
    let wlan = wireless().ok();
    writeln!(
        f,
        "ac={} battery_pct={} brightness_pct={} volume_pct={} muted={} audio_sessions={}",
        flag(p.as_ref().and_then(|v| v.ac)),
        p.and_then(|v| v.percent).map(i32::from).unwrap_or(-1),
        level(
            panel
                .ok()
                .flatten()
                .or_else(|| external_brightness().ok().flatten())
        ),
        level(audio.as_ref().map(|a| a.master)),
        flag(audio.as_ref().map(|a| a.muted)),
        audio.map(|a| a.apps.len() as i32).unwrap_or(-1)
    )?;
    writeln!(
        f,
        "wifi={} bluetooth={} media_available={} listener_allowed={} windows={} taskbar={} END",
        flag(wlan.map(|p| p.is_some_and(|v| v.wlan))),
        flag(bluetooth().ok().flatten()),
        i32::from(media().is_ok()),
        flag(listener().ok().map(|l| l.is_some())),
        desktop::windows()
            .map(|items| items.len() as i32)
            .unwrap_or(-1),
        i32::from(desktop::taskbar().is_some())
    )?;
    Ok(())
}

/// Pump the owning STA so capture and compositor commits continue during a probe.
fn wait_fixture(ms: u64) -> Result<()> {
    use std::time::{Duration, Instant};
    let end = Instant::now() + Duration::from_millis(ms);
    loop {
        glass_ui::Input::pump(&mut [])?;
        let left = end.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return Ok(());
        }
        glass_ui::Input::wait_events(None, &[], left)?;
    }
}

/// Hidden fixtures only: the bar, Dock and Apps budgets on their own STAs in
/// one process, to measure what a single-process shell saves. Numbers only.
/// Hidden whole-shell memory: bar and Dock fixtures on their own threads,
/// then the three screens retained (phase6-memory.txt, now including bar and
/// Dock), then an Apps open/close run for the active peak. Numeric only.
fn merge_probe(shell: bool) -> Result<()> {
    use std::{io::Write, time::Duration};
    let mut guard = glass_sys::desktop::Fullscreen::default();
    if guard.active(&[])? {
        return Err("fullscreen".into());
    }
    let mut log = std::fs::File::create("merge-probe.txt")?;
    writeln!(log, "base_ws={}", glass_sys::sample()?.private_working_set)?;
    let spawn = |f: fn() -> Result<()>| std::thread::spawn(move || f().is_ok());
    let tasks = if shell {
        vec![
            spawn(churn::bar_idle),
            spawn(|| dock::budget::run(false, true)),
        ]
    } else {
        vec![]
    };
    let mut sample = |log: &mut std::fs::File, label: &str| -> Result<u64> {
        let p = glass_sys::sample()?;
        let alive = tasks.iter().map(|t| u8::from(!t.is_finished()).to_string());
        writeln!(
            log,
            "{label} ws={} commit={} rust_heap={} alive={}",
            p.private_working_set,
            p.private_commit,
            glass_sys::rust_bytes(),
            alive.collect::<Vec<_>>().join("")
        )?;
        if guard.active(&[])? {
            return Err("interrupted".into());
        }
        Ok(p.private_working_set as u64)
    };
    for second in (2..=20).step_by(2) {
        std::thread::sleep(Duration::from_secs(2));
        sample(&mut log, &format!("bar_dock s={second}"))?;
    }
    if shell {
        retained_memory()?;
        sample(&mut log, "after_retained")?;
    }
    let apps = spawn(apps::budget);
    let mut peak = 0;
    while !apps.is_finished() {
        std::thread::sleep(Duration::from_millis(250));
        peak = peak.max(sample(&mut log, "apps_open")?);
    }
    writeln!(
        log,
        "apps_active_peak={peak} apps_ok={}",
        apps.join().unwrap_or(false)
    )?;
    for second in (2..=10).step_by(2) {
        std::thread::sleep(Duration::from_secs(2));
        sample(&mut log, &format!("after_apps s={second}"))?;
    }
    std::process::exit(0)
}
fn ui_probe() -> Result<()> {
    use std::{io::Write, sync::mpsc, time::Duration};
    let mut log = std::fs::File::create("ui-probe.txt")?;
    let ws = || glass_sys::sample().map(|p| p.private_working_set);
    writeln!(log, "start ws={}", ws()?)?;
    let mut holds = vec![];
    for n in 1..=3 {
        let (tx, rx) = mpsc::channel();
        let (stop, wait) = mpsc::channel::<()>();
        holds.push((
            stop,
            std::thread::spawn(move || {
                let ui = glass_ui::Ui::new().map_err(|e| e.to_string());
                let _ = tx.send(ui.is_ok());
                let _ = wait.recv();
                drop(ui);
            }),
        ));
        if !rx.recv()? {
            return Err("ui".into());
        }
        std::thread::sleep(Duration::from_millis(800));
        writeln!(log, "uis={n} ws={}", ws()?)?;
    }
    for n in 1..=3 {
        let (stop, wait) = mpsc::channel::<()>();
        let (tx, rx) = mpsc::channel();
        holds.push((
            stop,
            std::thread::spawn(move || {
                let devices = glass_ui::Ui::probe_devices();
                let _ = tx.send(devices.is_ok());
                let _ = wait.recv();
                drop(devices);
            }),
        ));
        if !rx.recv()? {
            return Err("devices".into());
        }
        std::thread::sleep(Duration::from_millis(800));
        writeln!(log, "uis=3 extra_devices={n} ws={}", ws()?)?;
    }
    for (stop, t) in holds {
        drop(stop);
        let _ = t.join();
    }
    Ok(())
}

fn retained_memory() -> Result<()> {
    use glass_ui::{Kind, Ui};
    use std::{
        io::Write,
        time::{Duration, Instant},
    };
    let mut guard = glass_sys::desktop::Fullscreen::default();
    if guard.active(&[])? {
        return Err("fullscreen".into());
    }
    let mut log = std::fs::File::create("phase6-memory.txt")?;
    let ui = Ui::new_proof()?;
    let dpi = glass_sys::preview::display().percent;
    let mut hosts = vec![];
    let baseline = glass_sys::sample()?.private_working_set;
    writeln!(log, "base_ws={baseline} scale={dpi}")?;
    for (name, make) in [
        (
            "spotlight",
            search::memory_tree as fn(&Ui) -> Result<glass_ui::Node>,
        ),
        ("apps", apps::memory_tree),
        ("mission", mission::memory_tree),
    ] {
        let start = Instant::now();
        let tree = make(&ui)?;
        let host = ui.host(Kind::Panel, &tree, dpi, false)?;
        if host.visible() {
            return Err("unexpected visible host".into());
        }
        let handler = start.elapsed().as_micros();
        let adapter = host.adapter()?;
        hosts.push(host);
        drop(tree);
        wait_fixture(400)?;
        ui.trim_idle();
        let p = glass_sys::sample()?;
        let (local, shared) = glass_sys::gpu_bytes(&adapter)?;
        writeln!(
            log,
            "surface={name} construct_us={handler} private={} delta={} local={local} shared={shared}",
            p.private_working_set,
            p.private_working_set as i64 - baseline as i64
        )?;
    }
    let start = Instant::now();
    let before = glass_sys::sample()?;
    wait_fixture(5000)?;
    let p = glass_sys::sample()?;
    writeln!(
        log,
        "hosts={} rest_us={} cpu_us={} delta={} peak_commit={}",
        hosts.len(),
        start.elapsed().as_micros(),
        (p.cpu - before.cpu).as_micros(),
        p.private_working_set as i64 - baseline as i64,
        p.peak_commit
    )?;
    let adapter = hosts.first().ok_or("no hosts")?.adapter()?;
    for remaining in (0..=hosts.len()).rev() {
        if remaining < hosts.len() {
            drop(hosts.pop());
            ui.trim_idle();
            wait_fixture(500)?;
        }
        let sample = glass_sys::sample()?;
        let (local, shared) = glass_sys::gpu_bytes(&adapter)?;
        writeln!(
            log,
            "retained={remaining} private_ws={} private_commit={} local={local} shared={shared}",
            sample.private_working_set, sample.private_commit
        )?;
    }
    drop(hosts);
    drop(ui);
    std::thread::sleep(Duration::from_millis(500));
    let sample = glass_sys::sample()?;
    let (local, shared) = glass_sys::gpu_bytes(&adapter)?;
    writeln!(
        log,
        "ui_dropped=true private_ws={} private_commit={} local={local} shared={shared}",
        sample.private_working_set, sample.private_commit
    )?;
    if start.elapsed() < Duration::from_secs(5) {
        return Err("short probe".into());
    }
    Ok(())
}

/// Real HWND show and hide, synthetic contents only. Overlay windows pass
/// input through and never activate. This probe does not record the desktop.
fn warm_windows() -> Result<()> {
    use glass_ui::{Kind, Ui, diagnostics as diag};
    use std::{io::Write, time::Instant};
    let mut guard = glass_sys::desktop::Fullscreen::default();
    if guard.active(&[])? {
        return Err("fullscreen".into());
    }
    let mut log = std::fs::File::create("phase6-warm.txt")?;
    let ui = Ui::new_proof()?;
    for (name, make) in [
        (
            "spotlight",
            search::memory_tree as fn(&Ui) -> Result<glass_ui::Node>,
        ),
        ("apps", apps::memory_tree),
        ("mission", mission::memory_tree),
    ] {
        let tree = make(&ui)?;
        let mut host = ui.host(Kind::Overlay, &tree, 0, false)?;
        host.place([24, 84], 24., 0)?;
        wait_fixture(350)?;
        if guard.active(&[])? {
            return Err("interrupted".into());
        }
        host.show_inactive()?;
        wait_fixture(120)?;
        host.park();
        wait_fixture(150)?;
        for cycle in 0..10 {
            if guard.active(&[])? {
                return Err("interrupted".into());
            }
            let (blank, period, _) = diag::refresh_grid()?;
            let tick = diag::clock()?;
            let start = Instant::now();
            host.show_inactive()?;
            let submit = start.elapsed().as_micros();
            glass_ui::flush_frame()?;
            let end = diag::clock()?;
            if !host.visible() {
                return Err("missing window".into());
            }
            let next = period - (tick - blank).rem_euclid(period);
            let refresh = 1 + ((end - tick - next + period / 2).div_euclid(period)).max(0);
            writeln!(
                log,
                "surface={name} cycle={cycle} period_us={} submit_us={submit} flush_us={} refresh={refresh}",
                period / 10,
                (end - tick) / 10
            )?;
            wait_fixture(95)?;
            host.park();
            wait_fixture(120)?;
        }
    }
    Ok(())
}

/// The preview shortcuts are bound to their own HWNDs. Only live surfaces
/// participate in retirement; their route and stop events outlive the host.
/// A closed screen (id 0 Spotlight, 1 Apps, 2 Mission), counted in PARKED
/// from the moment it closes until it opens again or retires.
// The Flag is held only for its Drop, which clears the PARKED bit.
struct Parked(
    std::time::Instant,
    usize,
    #[allow(dead_code)] Flag,
    std::cell::Cell<Option<std::time::Instant>>,
    Option<glass_sys::preview::Surface>,
    std::cell::Cell<bool>,
);
impl Parked {
    fn now(id: usize) -> Self {
        Self(
            std::time::Instant::now(),
            id,
            Flag::set(&PARKED, id),
            Default::default(),
            if glass_sys::preview::in_shell() {
                glass_sys::preview::listen(&format!("release-parked-{id}"))
                    .ok()
                    .flatten()
            } else {
                None
            },
            std::cell::Cell::new(false),
        )
    }
    fn manual_release(&self) -> bool {
        if self.4.as_ref().is_some_and(|s| s.requested()) {
            self.5.set(true);
        }
        self.5.get()
    }
    /// Give graphics memory back to a game at once, or after two minutes of
    /// any other fullscreen window, not for a short fullscreen video.
    fn gaming(&self) -> bool {
        let full = glass_sys::desktop::Fullscreen::default()
            .active(&[])
            .unwrap_or(false);
        let since = full.then(|| self.3.get().unwrap_or_else(std::time::Instant::now));
        self.3.set(since);
        if glass_sys::desktop::game_foreground() {
            FREE_FOR_GAME.load(SEQ)
        } else {
            since.is_some_and(|t| t.elapsed() >= std::time::Duration::from_secs(120))
        }
    }
    /// How long the closed screen keeps its window mounted.
    fn remaining(&self, fixture: bool) -> std::time::Duration {
        if fixture {
            return std::time::Duration::MAX;
        }
        if self.manual_release() {
            return std::time::Duration::ZERO;
        }
        // Only a known battery state retires early; unknown or a failed query counts as AC.
        let ac = !glass_sys::status::power().is_ok_and(|p| p.ac == Some(false));
        // One short grace for a reversal, then release *any* parked tree under
        // pressure. Previously Spotlight and Mission held their full trees for
        // 30 s while Apps waited behind them, even when another screen opened.
        let age = self.0.elapsed();
        let grace = std::time::Duration::from_millis(450);
        if ac && age < grace {
            return grace - age;
        }
        let ws = resident_budget_used().unwrap_or(0);
        let left = Self::left(age, kept());
        if left.is_zero() || self.gaming() || self.evict(ws, LIVE.load(SEQ), PARKED.load(SEQ)) {
            return std::time::Duration::ZERO;
        }
        let poll = std::time::Duration::from_secs(2).min(left);
        if self.1 == 1 && ac {
            poll
        } else {
            Self::limit(age, ac).min(poll)
        }
    }
    fn limit(age: std::time::Duration, ac: bool) -> std::time::Duration {
        std::time::Duration::from_secs(if ac { 30 } else { 0 }).saturating_sub(age)
    }
    /// Until a closed screen of this age is let go by the Memory setting.
    fn left(age: std::time::Duration, keep: Option<std::time::Duration>) -> std::time::Duration {
        keep.map_or(std::time::Duration::MAX, |k| k.saturating_sub(age))
    }
    /// Keep the device warm until opened again. Retire only under memory
    /// pressure (Mission first, Apps last), while a game is fullscreen, or
    /// past the age the Memory setting allows.
    fn wait(self, ui: &glass_ui::Ui, watch: &glass_sys::preview::Surface) -> Result<bool> {
        use glass_ui::Input;
        ui.trim_unmounted();
        let mut guard = glass_sys::desktop::Fullscreen::default();
        loop {
            if watch.stopped() {
                return Ok(false);
            }
            // A failed check (window closed meanwhile) is not a reason to lose the warm state.
            let fullscreen = guard.active(&[]).unwrap_or(false);
            if watch.requested() && !fullscreen && !glass_sys::notifications::sharing() {
                if let Err(e) = ui.resume_device() {
                    // Hand the press to the router, which starts a fresh STA once.
                    watch.again();
                    return Err(e.into());
                }
                return Ok(true);
            }
            let ws = resident_budget_used().unwrap_or(0);
            let keep = kept();
            let left = Self::left(self.0.elapsed(), keep);
            if left.is_zero()
                || self.manual_release()
                || self.gaming()
                || self.evict(ws, LIVE.load(SEQ), PARKED.load(SEQ))
            {
                // Retain CPU data and routes; only the graphics STA goes.
                watch.keep_cache_until(std::time::Instant::now() + cache_grace(ws, keep));
                return Ok(false);
            }
            // Yield to the next parked surface promptly while above the limit.
            let delay = if ws > glass_sys::memory::WS_LIMIT {
                2
            } else {
                15
            };
            let signals = watch.signals();
            let timeout = std::time::Duration::from_secs(delay).min(left);
            if let Some(release) = &self.4 {
                Input::wait_events(
                    None,
                    &[signals[0], signals[1], release.signals()[0]],
                    timeout,
                )?;
            } else {
                Input::wait_events(None, &signals, timeout)?;
            }
            Input::pump(&mut [])?;
        }
    }
    /// Over budget, the first parked screen in Mission, Spotlight, Apps order
    /// retires. The budget is 90 MB at rest, 150 MB while a screen is open.
    fn evict(&self, ws: u64, live: u8, parked: u8) -> bool {
        use glass_sys::memory::{WS_ACTIVE, WS_LIMIT};
        let first = [2, 0, 1].into_iter().find(|i| parked & (1 << i) != 0);
        let limit = if live & !parked != 0 {
            WS_ACTIVE
        } else {
            WS_LIMIT
        };
        first == Some(self.1) && ws > limit
    }
}
// Retain first-page icons for a reversal, not for five minutes under pressure or when the
// Memory setting is Small (keeps less than a minute).
fn cache_grace(ws: u64, keep: Option<std::time::Duration>) -> std::time::Duration {
    let small = keep.is_some_and(|k| k.as_secs() < 60);
    std::time::Duration::from_secs(if small || ws > glass_sys::memory::WS_LIMIT {
        12
    } else {
        300
    })
}
#[test]
fn a_closed_screen_leaves_at_the_age_the_memory_setting_allows() {
    use std::time::Duration;
    let s = Duration::from_secs;
    let keep = |text| glass_sys::memory::keep(text);
    assert_eq!(Parked::left(s(100_000), keep("")), Duration::MAX, "Fast");
    let balanced = keep("memory=balanced");
    assert_eq!(Parked::left(s(590), balanced), s(10), "one exact deadline");
    assert!(Parked::left(s(600), balanced).is_zero());
    assert!(Parked::left(s(31), keep("memory=small")).is_zero());
    // The icons go sooner only with Small.
    assert_eq!(cache_grace(0, balanced), s(300));
    assert_eq!(cache_grace(0, keep("memory=small")), s(12));
    // The supervisor starts the HUD again for its own keys only.
    assert_eq!(hud_keys("memory=small"), hud_keys(""));
}
#[test]
fn manual_release_only_applies_to_the_current_park() {
    let name = format!("release-proof-{}", std::process::id());
    let mut p = Parked::now(0);
    p.4 = glass_sys::preview::listen(&name).expect("listener");
    assert!(!p.manual_release());
    assert!(glass_sys::preview::ask(&name).expect("request"));
    assert!(p.remaining(false).is_zero() && p.manual_release());
    drop(p);
    assert!(!glass_sys::preview::ask(&name).expect("stale"));
    assert!(!Parked::now(0).manual_release());
}
#[test]
fn pressure_releases_parked_icons_after_reversal_window() {
    let limit = glass_sys::memory::WS_LIMIT;
    assert_eq!(cache_grace(limit, None).as_secs(), 300);
    assert_eq!(cache_grace(limit + 1, None).as_secs(), 12);
}
const SEQ: std::sync::atomic::Ordering = std::sync::atomic::Ordering::SeqCst;
#[test]
fn eviction_order_and_budgets() {
    // The supervisor is not running in unit tests.
    HUD_WS.store(24_000_000, SEQ);
    let total = resident_budget_used().expect("resident sample");
    HUD_WS.store(0, SEQ);
    assert!(total >= 24_000_000);
    let p = |id| Parked::now(id);
    let mb = |n: u64| n * 1_000_000;
    // At rest, all three parked: only Mission retires, and only over 90 MB.
    assert!(!p(2).evict(mb(90), 0b111, 0b111));
    assert!(p(2).evict(mb(91), 0b111, 0b111));
    assert!(!p(0).evict(mb(200), 0b111, 0b111));
    assert!(!p(1).evict(mb(200), 0b111, 0b111));
    // Mission gone: Spotlight next, Apps last.
    assert!(p(0).evict(mb(91), 0b011, 0b011));
    assert!(!p(1).evict(mb(91), 0b011, 0b011));
    assert!(p(1).evict(mb(91), 0b010, 0b010));
    // Apps open (live, not parked): the parked ones use the 150 MB budget.
    assert!(!p(2).evict(mb(149), 0b110, 0b100));
    assert!(p(2).evict(mb(151), 0b110, 0b100));
}
#[test]
fn power_policy_and_deadline() {
    use std::time::Duration;
    assert_eq!(Parked::limit(Duration::ZERO, false), Duration::ZERO);
    assert_eq!(
        Parked::limit(Duration::from_secs(29), true),
        Duration::from_secs(1)
    );
    assert!(Parked::limit(Duration::from_secs(30), true).is_zero());
}

#[test]
#[ignore = "Real 200% launcher artwork, aggregate timings and bytes only"]
fn idle_launcher_heap() -> Result<()> {
    use glass_sys::catalog::{self, Update};
    for pass in 0..3 {
        let begin = std::time::Instant::now();
        let mut icons = 0;
        let mut entries = 0;
        for event in catalog::start(128)? {
            match event {
                Update::Paused => return Err("fullscreen".into()),
                Update::Indexed(index) => entries = index.apps().len(),
                Update::Icons(atlas) => icons += atlas.populated.count_ones(),
            }
        }
        assert!(icons > 0 && entries > 0);
        let elapsed = begin.elapsed();
        let before = glass_sys::sample()?;
        let start = std::time::Instant::now();
        glass_sys::memory::release_idle_heap()?;
        if pass == 1 {
            glass_sys::memory::trim_own_pages()?;
        }
        let spent = start.elapsed();
        let after = glass_sys::sample()?;
        println!(
            "pass={pass} entries={entries} icons={icons} atlas_ms={} heap_us={} private_before={} private_after={} commit_before={} commit_after={}",
            elapsed.as_millis(),
            spent.as_micros(),
            before.private_working_set,
            after.private_working_set,
            before.private_commit,
            after.private_commit
        );
    }
    Ok(())
}
