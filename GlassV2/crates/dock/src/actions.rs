use super::*;
use glass_sys::desktop::dock::{self, AppWindow, Command, jump};
use std::time::Instant;
const RETRY: Duration = Duration::from_millis(300);
struct Retry {
    window: AppWindow,
    at: Instant,
    step: u8,
}
/// What an open menu was about, kept until a row is picked.
pub(super) struct Ask {
    pub slot: usize,
    /// "Colour and symbol" is up instead of the rows: the folder's look, and its usual symbol.
    pub look: Option<(Worn, char)>,
    /// The app has sound: what "Mute" and the volume act on.
    pub sound: Option<sound::Own>,
    trash: bool,
    windows: Vec<AppWindow>,
    targets: Vec<menu::Target>,
    jump: Vec<jump::JumpItem>,
}
#[derive(Default)]
pub(super) struct Actions {
    warm: Option<(usize, Instant)>,
    flight: Option<dock::Flight>,
    pending: HashMap<u32, Retry>,
    recent: HashMap<usize, Instant>,
}
/// What "Run as administrator" may start: only an absolute exe the window itself named.
fn admin_target(key: Option<&Identity>) -> Option<&std::path::Path> {
    match key? {
        Identity::Exe(path) => Some(std::path::Path::new(path)),
        _ => None,
    }
    .filter(|p| p.is_absolute() && p.extension().is_some_and(|s| s.eq_ignore_ascii_case("exe")))
}
#[test]
fn admin_is_offered_only_for_absolute_exe_identities() {
    let exe = Identity::Exe(r"C:\x\A.EXE".into());
    assert_eq!(
        admin_target(Some(&exe)),
        Some(std::path::Path::new(r"C:\x\A.EXE"))
    );
    for other in [
        Identity::Exe("a.exe".into()),
        Identity::Exe(r"x\a.exe".into()),
        Identity::Exe(r"C:\x\a.lnk".into()),
        Identity::Exe(r"C:\x".into()),
        Identity::App(r"c:\x\a.exe".into()),
    ] {
        assert!(admin_target(Some(&other)).is_none());
    }
    assert!(admin_target(None).is_none());
}
fn single_instance(path: &str) -> bool {
    matches!(
        path.rsplit('\\')
            .next()
            .unwrap_or("")
            .to_ascii_lowercase()
            .as_str(),
        "discord.exe"
            | "slack.exe"
            | "spotify.exe"
            | "steam.exe"
            | "telegram.exe"
            | "teams.exe"
            | "ms-teams.exe"
            | "whatsapp.exe"
    )
}
impl Retry {
    fn next(
        &mut self,
        now: Instant,
        hidden: impl FnOnce() -> bool,
        restore: impl FnOnce() -> bool,
        relaunch: impl FnOnce(),
    ) -> Option<Duration> {
        if now < self.at {
            return Some(self.at - now);
        }
        if self.step >= 2 || !hidden() {
            return None;
        }
        if self.step == 0 {
            if !restore() {
                return None;
            }
            self.at = now + RETRY;
        } else {
            if single_instance(&self.window.path) {
                relaunch()
            }
            self.at = now + Duration::from_secs(2);
        }
        self.step += 1;
        Some(self.at - now)
    }
}
/// A Store app's exe under WindowsApps may refuse to start by path: start it by its app id.
fn relaunch_target(path: &str, app_id: Option<String>) -> Identity {
    match app_id {
        Some(id) if path.to_ascii_lowercase().contains("\\windowsapps\\") => Identity::App(id),
        _ => Identity::Exe(path.into()),
    }
}
fn relaunch(window: &AppWindow) -> bool {
    let id = glass_sys::app_names::app_id(window.pid);
    dock::launch(&relaunch_target(&window.path, id)).is_ok()
}
#[test]
fn a_store_app_is_started_again_by_its_app_id() {
    let store = r"C:\Program Files\WindowsApps\Vendor.Music_1.0_x64__abc\Spotify.exe";
    let id = || Some("Vendor.Music_abc!App".to_owned());
    assert!(relaunch_target(store, id()) == Identity::App("Vendor.Music_abc!App".into()));
    assert!(relaunch_target(store, None) == Identity::Exe(store.into()));
    let plain = r"C:\Apps\Spotify.exe";
    assert!(relaunch_target(plain, id()) == Identity::Exe(plain.into()));
    // Both relaunch places go through it.
    let source = include_str!("actions.rs");
    assert!(source.contains(concat!("&& relaunch", "(w)")));
    assert!(source.contains(concat!("relaunch", "(&window);")));
}
#[test]
fn the_trash_tile_has_its_own_menu() {
    let source = include_str!("actions.rs");
    for call in [
        concat!("menu::trash_", "rows("),
        concat!("dock::empty_", "trash()"),
    ] {
        assert!(source.contains(call), "{call}");
    }
}
fn cycle(windows: &[AppWindow]) -> Option<(&AppWindow, Command)> {
    let mut visible: Vec<_> = windows.iter().filter(|w| !w.tucked).collect();
    visible.sort_by_key(|w| w.id);
    if let Some(i) = visible.iter().position(|w| w.foreground) {
        return Some((
            visible[(i + 1) % visible.len()],
            if visible.len() == 1 && !visible[0].minimized {
                Command::Minimize
            } else {
                Command::Restore
            },
        ));
    }
    windows
        .iter()
        .find(|w| !w.tucked)
        .or_else(|| windows.first())
        .map(|w| (w, Command::Restore))
}
/// The AppID for an app's jump list: a window's own, else Start's (V1 `Jump`).
fn jump_id<'a>(key: &'a Identity, windows: &'a [AppWindow]) -> Option<&'a str> {
    windows
        .iter()
        .find_map(|w| w.aumid.as_deref().filter(|a| !a.is_empty()))
        .or(match key {
            Identity::App(id) => Some(id.as_str()),
            Identity::Exe(_) => None,
        })
}
/// The program behind an app tile, if known.
pub(super) fn program<'a>(key: &'a Identity, windows: &'a [AppWindow]) -> Option<&'a str> {
    windows.first().map(|w| w.path.as_str()).or(match key {
        Identity::Exe(p) => Some(p.as_str()),
        Identity::App(_) => None,
    })
}
/// Hide (V1): every shown window minimises; the front one through the genie.
fn hide(windows: &[AppWindow]) -> Option<&AppWindow> {
    let shown: Vec<_> = windows
        .iter()
        .filter(|w| !w.minimized && !w.tucked)
        .collect();
    let front = shown.iter().position(|w| w.foreground).unwrap_or(0);
    for (i, w) in shown.iter().enumerate() {
        if i != front {
            let _ = w.perform(Command::Minimize);
        }
    }
    shown.get(front).copied()
}
fn settled(
    warm: &mut Option<(usize, Instant)>,
    hover: Option<usize>,
    now: Instant,
) -> (Option<usize>, Duration) {
    let Some((id, deadline)) = *warm else {
        return (None, Duration::MAX);
    };
    if Some(id) != hover {
        *warm = None;
        return (None, Duration::MAX);
    }
    if now < deadline {
        return (None, deadline - now);
    }
    *warm = None;
    (Some(id), Duration::MAX)
}
#[test]
fn sweep_skips_jump_lists_until_settled() {
    let now = Instant::now();
    let mut warm = Some((1, now + Duration::from_millis(140)));
    assert_eq!(settled(&mut warm, Some(1), now).0, None);
    assert_eq!(settled(&mut warm, Some(2), now).0, None);
    assert!(warm.is_none());
    warm = Some((2, now));
    assert_eq!(settled(&mut warm, Some(2), now).0, Some(2));
    assert_eq!(settled(&mut warm, Some(2), now).0, None);
}
impl Actions {
    pub fn hover(&mut self, id: Option<usize>, now: Instant) {
        self.warm = id.map(|v| (v, now + Duration::from_millis(140)));
    }
    pub fn warm_due(&mut self, scene: &Scene, now: Instant) -> Duration {
        let hover = scene
            .fx
            .hover
            .filter(|_| !scene.away && scene.fx.pressed.is_none());
        let (id, wait) = settled(&mut self.warm, hover, now);
        if let Some(id) = id {
            self.prefetch(scene, id)
        }
        wait
    }
    /// Start reading an app's jump list on hover, so the right-click finds it ready (V1).
    pub fn prefetch(&self, scene: &Scene, id: usize) {
        if let Some(slot) = scene.slots.iter().find(|s| s.id == id)
            && let Key::App(key) = &slot.item.key
        {
            let w = &slot.item.windows;
            let _ = jump::get(jump_id(key, w), program(key, w), Duration::ZERO);
        }
    }
    /// The right-click menu of a tile: its rows, and what the pick will need.
    pub fn menu(&mut self, scene: &Scene, id: usize) -> Option<(Ask, Vec<menu::Row>)> {
        use glass_core::dock::{FIXED, Fixed};
        let slot = scene.slots.iter().find(|s| s.id == id)?;
        let shown = FIXED.map(|f| scene.slots.iter().any(|s| s.item.key == Key::Fixed(f)));
        let mut ask = Ask {
            slot: id,
            look: None,
            sound: None,
            trash: slot.item.key == Key::Fixed(Fixed::Trash),
            windows: Vec::new(),
            targets: Vec::new(),
            jump: Vec::new(),
        };
        if ask.trash {
            return Some((ask, menu::trash_rows(shown)));
        }
        let windows = &slot.item.windows;
        let key = match &slot.item.key {
            Key::App(key) => Some(key),
            _ => None,
        };
        let exe = key.and_then(|k| program(k, windows));
        // Use the hover-prefetched list (or its last good snapshot).
        // A cold read completes in the background for the next opening.
        ask.jump = key
            .and_then(|k| jump::get(jump_id(k, windows), exe, Duration::ZERO))
            .unwrap_or_default();
        // Chrome's own "New window" task beats starting the program again (V1).
        let own_new = !windows.is_empty()
            && ask
                .jump
                .iter()
                .any(|j| j.task && j.name.to_lowercase().contains("new window"));
        // A window that has gone since the snapshot has no title and no rows.
        for w in windows {
            if let Some(title) = w.title().or_else(|| w.tucked.then(|| slot.name.clone())) {
                ask.windows.push(w.clone());
                ask.targets.push((title, w.minimized || w.tucked, w.tucked));
            }
        }
        // Use the executable identity, never a Store app's frame host.
        let app = key.map(|_| dock::AppMenu {
            admin: admin_target(key).is_some(),
            jump: &ask.jump,
            open: if own_new {
                ""
            } else if windows.is_empty() {
                "Open"
            } else {
                "New Window"
            },
            keep: Some(slot.item.pinned),
            reveal: exe.is_some(),
        });
        let mut rows = menu::rows(app.as_ref(), &ask.targets, shown);
        let blocked: Vec<bool> = (ask.windows.iter())
            .map(|w| !dock::may_control(w.pid))
            .collect();
        menu::grey(&mut rows, &blocked);
        if folder::identity(&slot.item.key).is_some() {
            rows.splice(0..0, menu::folder_rows());
        }
        Some((ask, rows))
    }
    /// A row of that menu was picked.
    pub fn choose(
        &mut self,
        scene: &mut Scene,
        ask: Ask,
        row: usize,
        games: &[String],
        toggle: &mpsc::Sender<glass_core::dock::Fixed>,
        edit: &mpsc::Sender<motion::Edit>,
    ) -> Result<()> {
        use glass_core::dock::FIXED;
        let id = ask.slot;
        let Some(slot) = scene.slots.iter().find(|s| s.id == id) else {
            return Ok(());
        };
        if Fullscreen::default().active(games)? {
            return Ok(());
        }
        if ask.trash {
            match menu::trash_choice(row) {
                Some(dock::TrashChoice::Open) => dock::open_trash()?,
                Some(dock::TrashChoice::Empty) => dock::empty_trash(),
                Some(dock::TrashChoice::Fixed(i)) => toggle.send(FIXED[i])?,
                None => {}
            }
            return Ok(());
        }
        let windows = &ask.windows;
        let key = match &slot.item.key {
            Key::App(key) => Some(key),
            _ => None,
        };
        let exe = key.and_then(|k| program(k, &slot.item.windows));
        use dock::Choice;
        let selected = match menu::choice(row, &ask.targets) {
            Some(Choice::Fixed(i)) => {
                toggle.send(FIXED[i])?;
                return Ok(());
            }
            Some(Choice::Action(i, cmd)) => windows.get(i).map(|w| (w, cmd)),
            Some(Choice::Jump(i)) => {
                if let Some(j) = ask.jump.get(i) {
                    jump::run(j.clone())
                }
                return Ok(());
            }
            Some(Choice::Open) => {
                if let Some(k) = key {
                    dock::launch(k)?;
                    if windows.is_empty() {
                        scene.fx.start(id);
                        self.recent.insert(id, Instant::now());
                    }
                }
                return Ok(());
            }
            Some(Choice::Hide) => match hide(windows) {
                Some(w) => Some((w, Command::Minimize)),
                None => return Ok(()),
            },
            Some(Choice::Quit) => {
                // Each window asks to save, like closing it (V1).
                glass_sys::mission::force::close_off_thread(windows.clone());
                return Ok(());
            }
            Some(Choice::Keep) => {
                let key = slot.item.key.clone();
                let change = if slot.item.pinned {
                    motion::Edit::Unpin(key)
                } else {
                    let after = scene.slots.iter().rev().find(|s| motion::movable(s));
                    motion::Edit::Pin(key, after.map(|s| s.item.key.clone()))
                };
                let _ = edit.send(change);
                return Ok(());
            }
            Some(Choice::Reveal) => {
                if let Some(p) = exe {
                    glass_sys::search::reveal(std::path::Path::new(p));
                }
                return Ok(());
            }
            Some(Choice::Admin) => {
                if let Some(path) = admin_target(key)
                    && !glass_sys::app_actions::run_as_admin(path)
                {
                    glass_sys::app_actions::admin_notice(true);
                }
                return Ok(());
            }
            Some(Choice::ForceQuit) => {
                // Force Quit opens already asking about this app; with no window, the plain list.
                if windows.is_empty() {
                    glass_sys::preview::launch_surface("force-quit")?;
                } else {
                    glass_sys::mission::force::ask_end(windows)?;
                }
                return Ok(());
            }
            None => return Ok(()),
        };
        let pinned = slot.item.pinned;
        let target = key.cloned();
        self.perform(scene, id, selected, target.filter(|_| pinned))
    }
    pub fn handle(&mut self, scene: &mut Scene, id: usize, games: &[String]) -> Result<()> {
        let Some(slot) = scene.slots.iter().find(|s| s.id == id) else {
            return Ok(());
        };
        if let Key::Fixed(f) = slot.item.key {
            use glass_core::dock::Fixed;
            if f != Fixed::Downloads && Fullscreen::default().active(games)? {
                return Ok(());
            }
            match f {
                Fixed::Apps => return Ok(glass_sys::preview::launch_surface("apps")?),
                Fixed::Mission => return Ok(glass_sys::preview::launch_surface("mission")?),
                // `GlassV2.exe --games --live`, one at a time
                Fixed::Games => return Ok(glass_sys::preview::launch_surface("games")?),
                // The bar opens it (it listens on `preview::listen("control")`).
                Fixed::Control => {
                    glass_sys::preview::ask("control")?;
                    return Ok(());
                }
                Fixed::Trash => return Ok(glass_sys::desktop::dock::open_trash()?),
                Fixed::Downloads => {}
            }
        }
        let windows = &slot.item.windows.clone();
        let pin = match &slot.item.key {
            Key::App(pin) if slot.item.pinned => Some(pin.clone()),
            _ => None,
        };
        let candidate = match &pin {
            Some(Identity::Exe(path)) if windows.is_empty() => dock::pin_window(path)?,
            _ => None,
        };
        let selected = cycle(windows).or_else(|| candidate.as_ref().map(|w| (w, Command::Restore)));
        self.perform(scene, id, selected, pin)
    }
    /// Does `cmd` to the window; with none, starts the pinned app.
    fn perform(
        &mut self,
        scene: &mut Scene,
        id: usize,
        selected: Option<(&AppWindow, Command)>,
        pin: Option<Identity>,
    ) -> Result<()> {
        let Some((w, cmd)) = selected else {
            self.recent
                .retain(|_, t| t.elapsed() < Duration::from_secs(2));
            if let Some(target) = &pin
                && !self.recent.contains_key(&id)
            {
                dock::launch(target)?;
                scene.fx.start(id);
                self.recent.insert(id, Instant::now());
            }
            return Ok(());
        };
        if w.tucked && cmd == Command::Restore {
            if self.pending.contains_key(&w.pid) || !w.hidden()? {
                return Ok(());
            }
            // Shown from outside, a tray-hidden Discord/Slack/Spotify keeps dead buttons: start
            // it again so its own single-instance code shows the window (V1 L39).
            if single_instance(&w.path) && relaunch(w) {
                scene.fx.start(id);
                return Ok(());
            }
            w.perform(cmd)?;
            // Pinned or not, bounce until the tray-hidden window shows again.
            scene.fx.start(id);
            self.pending.insert(
                w.pid,
                Retry {
                    window: w.clone(),
                    at: Instant::now() + RETRY,
                    step: 0,
                },
            );
        } else {
            if let Some(previous) = &mut self.flight {
                if !previous.matches(w) {
                    let _ = previous.finish();
                    self.flight = None;
                } else if cmd == Command::Close {
                    self.flight = None;
                }
            }
            if scene.animate
                && (cmd == Command::Minimize || cmd == Command::Restore && w.minimized)
                && let Some(rect) = scene.targets.get(&id)
            {
                let restore = cmd == Command::Restore;
                if !self.flight.as_mut().is_some_and(|f| f.reverse(w, restore)) {
                    self.flight = None;
                    self.flight = Self::fly(scene, w, *rect, restore);
                }
                if restore && self.flight.is_some() {
                    return Ok(());
                }
            }
            if cmd == Command::Close {
                glass_sys::mission::force::close_off_thread(vec![w.clone()]);
            } else if let Err(e) = w.perform(cmd) {
                self.flight = None;
                return Err(e.into());
            }
        }
        Ok(())
    }
    /// Windows minimised by their own button, Win+D and the like: Windows plays those. With its
    /// animation off they fly to their icon too (V1 `OnMinimize`). One at a time: as in V1 the
    /// next window ends the flight before it (it has gone already), a flight of the same window
    /// (the Dock's own click) goes on.
    pub fn went_down(&mut self, scene: &Scene, down: &[isize]) {
        let flight = &self.flight;
        let flying = |w: &AppWindow| flight.as_ref().is_some_and(|f| f.matches(w));
        if scene.animate
            && let Some((w, id)) = tile_of(&scene.slots, down, flying)
            && let Some(rect) = scene.targets.get(&id)
            && dock::glass_flies(false, dock::windows_animates())
        {
            // (its drop finishes it: a restore still brings its window back)
            self.flight = None;
            self.flight = Self::fly(scene, w, *rect, false);
        }
    }
    fn fly(scene: &Scene, w: &AppWindow, icon: [i32; 4], restore: bool) -> Option<dock::Flight> {
        let own = Some(scene.host.hwnd());
        match scene.dive {
            Some(side) => dock::Flight::dive(w, icon, restore, own, side),
            None => dock::Flight::start(w, icon, restore, own),
        }
        .ok()
    }
    pub fn flying(&self) -> bool {
        self.flight.is_some()
    }
    /// Under a picker (B148): a window on its way down flies on. One coming back lands at once,
    /// as its last steps read the screen and raise a window. Nothing else is started.
    pub fn fly_on(&mut self) {
        if let Some(flight) = &mut self.flight
            && (flight.restores() || !flight.update().unwrap_or(false))
        {
            self.flight = None;
        }
    }
    pub fn tick(&mut self, scene: &Scene) -> Duration {
        let now = Instant::now();
        let mut wait = Duration::from_secs(86400);
        if let Some(flight) = &mut self.flight {
            if flight.update().unwrap_or(false) {
                wait = Duration::ZERO
            } else {
                self.flight = None;
                // One more pass now: the slots kept back during the flight wait for it.
                wait = Duration::ZERO;
            }
        }
        self.pending.retain(|pid, r| {
            if scene
                .slots
                .iter()
                .flat_map(|s| &s.item.windows)
                .any(|w| w.pid == *pid && !w.tucked)
            {
                return false;
            }
            let window = r.window.clone();
            if let Some(delay) = r.next(
                now,
                || window.hidden().unwrap_or(false),
                || window.perform(Command::Restore).is_ok(),
                || {
                    relaunch(&window);
                },
            ) {
                wait = wait.min(delay);
                true
            } else {
                false
            }
        });
        wait
    }
}
/// The first of these windows that has a tile and is not `flying` yet, and that tile.
fn tile_of<'a>(
    slots: &'a [Slot],
    down: &[isize],
    flying: impl Fn(&AppWindow) -> bool,
) -> Option<(&'a AppWindow, usize)> {
    down.iter().find_map(|h| {
        slots.iter().find_map(|s| {
            let mut windows = s.item.windows.iter();
            let w = windows.find(|w| w.id == *h && !w.tucked && !flying(w))?;
            Some((w, s.id))
        })
    })
}
#[test]
fn a_window_minimised_by_its_own_button_finds_its_tile() {
    let window = |id| AppWindow {
        id,
        pid: 1,
        path: String::new(),
        aumid: None,
        minimized: false,
        foreground: false,
        tucked: id == 9,
    };
    let slot = |windows| Item {
        key: Key::App(Identity::Exe(r"C:\x\a.exe".into())),
        pinned: false,
        windows,
    };
    let slots = Cache::default().slots(
        vec![
            slot(vec![window(1), window(2)]),
            slot(vec![window(3), window(9)]),
        ],
        &HashMap::new(),
    );
    let next =
        |down: &[isize], up: isize| tile_of(&slots, down, |w| w.id == up).map(|(w, id)| (w.id, id));
    let found = |down: &[isize]| next(down, 0);
    assert_eq!(found(&[2]), Some((2, slots[0].id)));
    assert_eq!(
        found(&[7, 3, 1]),
        Some((3, slots[1].id)),
        "no tile: the next"
    );
    assert_eq!(found(&[9]), None, "hidden in the tray");
    // The second of two in a row flies as well, the one already in flight goes on.
    assert_eq!(next(&[3], 1), Some((3, slots[1].id)));
    assert_eq!(next(&[1, 3], 1), Some((3, slots[1].id)));
    assert_eq!(next(&[1], 1), None);
    // The loop hands every minimise over; it flies only where Windows plays nothing.
    let source = include_str!("lib.rs");
    assert!(source.contains(concat!("actions.went_", "down(s, &down)")));
    assert!(source.contains(concat!("own.then(", "MinimiseWatch::start)")));
    let source = include_str!("actions.rs");
    assert!(source.contains(concat!("glass_flies(false, dock::", "windows_animates())")));
}
#[test]
fn stable_cycle() {
    let make = |id| AppWindow {
        id,
        pid: 1,
        path: String::new(),
        aumid: None,
        minimized: false,
        foreground: id == 2,
        tucked: false,
    };
    let mut windows = [make(2), make(1), make(3)];
    assert_eq!(cycle(&windows).map(|v| v.0.id), Some(3));
    windows.swap(2, 1);
    assert_eq!(cycle(&windows).map(|v| v.0.id), Some(3));
    assert!(cycle(&windows[..1]).is_some_and(|v| v.1 == Command::Minimize));
    assert!(!single_instance("fixture.exe"));
}
#[test]
fn deadline_and_duplicate_guard() {
    for (file, allowed) in [
        ("fixture.exe", false),
        ("discord.exe", true),
        ("steam.exe", true),
        ("telegram.exe", true),
        ("ms-teams.exe", true),
    ] {
        assert!(cycle(&[]).is_none());
        let now = Instant::now();
        let w = AppWindow {
            id: 1,
            pid: 2,
            path: file.into(),
            aumid: None,
            minimized: true,
            foreground: false,
            tucked: true,
        };
        let mut retry = Retry {
            window: w,
            at: now + RETRY,
            step: 0,
        };
        let (mut attempts, mut launches) = (0, 0);
        for t in [299, 300, 301, 599, 600, 601, 2599, 2600] {
            let result = retry.next(
                now + Duration::from_millis(t),
                || true,
                || {
                    attempts += 1;
                    true
                },
                || launches += 1,
            );
            assert_eq!(result.is_some(), t < 2600);
        }
        assert_eq!((attempts, launches), (1, i32::from(allowed)));
        retry.step = 0;
        assert!(
            retry
                .next(
                    now + Duration::from_secs(3),
                    || false,
                    || panic!(),
                    || panic!()
                )
                .is_none()
        )
    }
}
