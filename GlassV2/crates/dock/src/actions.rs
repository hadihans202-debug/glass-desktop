use super::*;
use glass_sys::desktop::dock::{self, AppWindow, Command, jump};
use std::time::Instant;
const RETRY: Duration = Duration::from_millis(300);
struct Retry {
    window: AppWindow,
    at: Instant,
    step: u8,
}
#[derive(Default)]
pub(super) struct Actions {
    warm: Option<(usize, Instant)>,
    flight: Option<dock::Flight>,
    pending: HashMap<u32, Retry>,
    recent: HashMap<usize, Instant>,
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
fn program<'a>(key: &'a Identity, windows: &'a [AppWindow]) -> Option<&'a str> {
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
    pub fn handle(
        &mut self,
        scene: &mut Scene,
        id: usize,
        menu: bool,
        games: &[String],
        toggle: &mpsc::Sender<glass_core::dock::Fixed>,
        edit: &mpsc::Sender<motion::Edit>,
    ) -> Result<()> {
        let Some(slot) = scene.slots.iter().find(|s| s.id == id) else {
            return Ok(());
        };
        if !menu && let Key::Fixed(f) = slot.item.key {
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
        let windows = &slot.item.windows;
        let candidate = if !menu
            && slot.item.pinned
            && let Key::App(pin) = &slot.item.key
        {
            if windows.is_empty()
                && let Identity::Exe(path) = pin
            {
                dock::pin_window(path)?
            } else {
                None
            }
        } else {
            None
        };
        let selected = if menu {
            use glass_core::dock::FIXED;
            // A modal menu stops frame ticks. Never leave the animation preference suspended.
            if let Some(mut flight) = self.flight.take() {
                let _ = flight.finish();
            }
            let shown = FIXED.map(|f| scene.slots.iter().any(|s| s.item.key == Key::Fixed(f)));
            let key = match &slot.item.key {
                Key::App(key) => Some(key),
                _ => None,
            };
            let exe = key.and_then(|k| program(k, windows));
            // Use the hover-prefetched list (or its last good snapshot).
            // A cold read completes in the background for the next opening.
            let wait = Duration::ZERO;
            let list = key
                .and_then(|k| jump::get(jump_id(k, windows), exe, wait))
                .unwrap_or_default();
            // Chrome's own "New window" task beats starting the program again (V1).
            let own_new = list
                .iter()
                .position(|j| j.task && j.name.to_lowercase().contains("new window"))
                .filter(|_| !windows.is_empty());
            // Use the executable identity, never a Store app's frame host.
            let admin = key
                .and_then(|k| match k {
                    Identity::Exe(path) => Some(std::path::Path::new(path)),
                    _ => None,
                })
                .filter(|p| {
                    p.is_absolute() && p.extension().is_some_and(|s| s.eq_ignore_ascii_case("exe"))
                });
            let app = key.map(|_| dock::AppMenu {
                admin: admin.is_some(),
                jump: &list,
                open: if own_new.is_some() {
                    ""
                } else if windows.is_empty() {
                    "Open"
                } else {
                    "New Window"
                },
                keep: Some(slot.item.pinned),
                reveal: exe.is_some(),
            });
            let choice = dock::context(scene.host.hwnd(), windows, shown, app.as_ref())?;
            if Fullscreen::default().active(games)? {
                return Ok(());
            }
            use dock::Choice;
            match choice {
                Some(Choice::Fixed(i)) => {
                    toggle.send(FIXED[i])?;
                    return Ok(());
                }
                Some(Choice::Action(i, cmd)) => windows.get(i).map(|w| (w, cmd)),
                Some(Choice::Jump(i)) => {
                    if let Some(j) = list.get(i) {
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
                    for w in windows {
                        let _ = w.perform(Command::Close);
                    }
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
                    if let Some(path) = admin
                        && !glass_sys::app_actions::run_as_admin(path)
                    {
                        glass_sys::app_actions::admin_notice(true);
                    }
                    return Ok(());
                }
                Some(Choice::ForceQuit) => {
                    return Ok(glass_sys::preview::launch_surface("force-quit")?);
                }
                None => return Ok(()),
            }
        } else {
            cycle(windows).or_else(|| candidate.as_ref().map(|w| (w, Command::Restore)))
        };
        let Some((w, cmd)) = selected else {
            self.recent
                .retain(|_, t| t.elapsed() < Duration::from_secs(2));
            if let Key::App(target) = &slot.item.key
                && slot.item.pinned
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
            if single_instance(&w.path) && dock::launch(&Identity::Exe(w.path.clone())).is_ok() {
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
                    self.flight = dock::Flight::start(w, *rect, restore).ok();
                }
                if restore && self.flight.is_some() {
                    return Ok(());
                }
            }
            if let Err(e) = w.perform(cmd) {
                self.flight = None;
                return Err(e.into());
            }
        }
        Ok(())
    }
    pub fn flying(&self) -> bool {
        self.flight.is_some()
    }
    pub fn tick(&mut self, scene: &Scene) -> Duration {
        let now = Instant::now();
        let mut wait = Duration::from_secs(86400);
        if let Some(flight) = &mut self.flight {
            if flight.update().unwrap_or(false) {
                wait = Duration::ZERO
            } else {
                self.flight = None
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
                    let _ = dock::launch(&Identity::Exe(window.path.clone()));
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
