//! Presenter mode: pop-ups, desktop widgets and the island's private words stay away while others
//! see the screen. One flag every part of the shell reads; it changes no setting, so switching
//! it off (or a crash) leaves everything as it was. The parts share this process.
use std::{
    path::PathBuf,
    sync::{
        Mutex, MutexGuard,
        atomic::{AtomicU8, Ordering},
    },
};
use windows::Win32::{
    Devices::Display::{
        DISPLAYCONFIG_MODE_INFO, DISPLAYCONFIG_PATH_INFO, DISPLAYCONFIG_TOPOLOGY_CLONE,
        DISPLAYCONFIG_TOPOLOGY_ID, GetDisplayConfigBufferSizes, QDC_DATABASE_CURRENT,
        QueryDisplayConfig,
    },
    Foundation::ERROR_INSUFFICIENT_BUFFER,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    Off,
    /// His own tap on the tile.
    Manual,
    /// The screen is mirrored.
    Auto,
}
/// A forgotten switch, or one left by a crash, hides nothing for longer (seconds).
const LIMIT: i64 = 4 * 3600;
static MODE: AtomicU8 = AtomicU8::new(0);
struct Saved {
    since: i64,
    /// Only the shell has one: a preview or a test writes nothing.
    file: Option<PathBuf>,
}
static SAVED: Mutex<Saved> = Mutex::new(Saved {
    since: 0,
    file: None,
});
fn saved() -> MutexGuard<'static, Saved> {
    SAVED.lock().unwrap_or_else(|e| e.into_inner())
}
fn seconds() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs() as i64)
}

pub fn mode() -> Mode {
    match MODE.load(Ordering::Acquire) {
        1 => Mode::Manual,
        2 => Mode::Auto,
        _ => Mode::Off,
    }
}
/// One atomic read: ask on any pass.
pub fn active() -> bool {
    mode() != Mode::Off
}
pub fn set(mode: Mode) {
    put(mode, seconds());
    // The Notification Center's loop hides or brings back banners and widgets at once.
    let _ = crate::preview::ask("presenter");
}
fn put(mode: Mode, now: i64) {
    let mut s = saved();
    s.since = now;
    MODE.store(mode as u8, Ordering::Release);
    let Some(file) = &s.file else { return };
    let word = match mode {
        Mode::Off => {
            let _ = std::fs::remove_file(file);
            return;
        }
        Mode::Manual => "manual",
        Mode::Auto => "auto",
    };
    let temp = file.with_extension("tmp");
    let _ =
        std::fs::write(&temp, format!("{word} {now}")).and_then(|_| std::fs::rename(&temp, file));
}
/// At shell start: goes on where a restart or a crash left it, if that was not long ago.
pub fn load() {
    let Some(dir) = std::env::var_os("LOCALAPPDATA") else {
        return;
    };
    load_from(PathBuf::from(dir).join(r"GlassV2\presenting"), seconds());
    if active() {
        let _ = crate::preview::ask("presenter");
    }
}
fn load_from(file: PathBuf, now: i64) {
    let found = std::fs::read_to_string(&file)
        .ok()
        .and_then(|t| parse(&t, now));
    if found.is_none() {
        let _ = std::fs::remove_file(&file);
    }
    let (mode, since) = found.unwrap_or((Mode::Off, 0));
    *saved() = Saved {
        since,
        file: Some(file),
    };
    MODE.store(mode as u8, Ordering::Release);
}
fn parse(text: &str, now: i64) -> Option<(Mode, i64)> {
    let (word, since) = text.trim().split_once(' ')?;
    let mode = match word {
        "manual" => Mode::Manual,
        "auto" => Mode::Auto,
        _ => return None,
    };
    let since = since.parse::<i64>().ok()?;
    (0..LIMIT)
        .contains(&now.checked_sub(since)?)
        .then_some((mode, since))
}
/// Ends a tap forgotten for hours. Asked by loops that wake at least once a minute anyway.
pub fn expire() {
    if mode() == Mode::Manual && saved().since.saturating_add(LIMIT) <= seconds() {
        set(Mode::Off);
    }
}

/// Windows shows the same picture on two screens (Win+P, Duplicate). None: it did not say.
pub fn mirrored() -> Option<bool> {
    let (mut paths, mut modes) = (vec![], vec![]);
    // A screen may come between the two calls: ask again.
    for _ in 0..3 {
        let (mut p, mut m) = (0, 0);
        let mut topology = DISPLAYCONFIG_TOPOLOGY_ID::default();
        // SAFETY: both calls get the lengths of the arrays they fill; the database query needs
        // the topology pointer.
        let result = unsafe {
            GetDisplayConfigBufferSizes(QDC_DATABASE_CURRENT, &mut p, &mut m)
                .ok()
                .ok()?;
            paths.resize(p as usize, DISPLAYCONFIG_PATH_INFO::default());
            modes.resize(m as usize, DISPLAYCONFIG_MODE_INFO::default());
            QueryDisplayConfig(
                QDC_DATABASE_CURRENT,
                &mut p,
                paths.as_mut_ptr(),
                &mut m,
                modes.as_mut_ptr(),
                Some(&mut topology),
            )
        };
        if result.is_ok() {
            return Some(topology == DISPLAYCONFIG_TOPOLOGY_CLONE);
        }
        if result != ERROR_INSUFFICIENT_BUFFER {
            return None;
        }
    }
    None
}
/// Turns the mode on when the screen becomes mirrored and off when that ends. Only a change of
/// the mirroring itself acts: a new refresh rate or scale never undoes his own tap.
#[derive(Default)]
pub struct Follow {
    seen: Option<(u64, bool)>,
    mirrored: Option<bool>,
}
impl Follow {
    /// `generation`: the display changes so far; `wanted`: the switch. Gives the mode to set.
    pub fn step(
        &mut self,
        generation: u64,
        wanted: bool,
        mode: Mode,
        mirrored: impl FnOnce() -> Option<bool>,
    ) -> Option<Mode> {
        let key = (generation, wanted);
        if self.seen.replace(key) == Some(key) {
            return None;
        }
        if !wanted {
            self.mirrored = None;
            return (mode == Mode::Auto).then_some(Mode::Off);
        }
        let now = mirrored()?;
        let before = self.mirrored.replace(now);
        match (now, mode) {
            (true, Mode::Off) if before != Some(true) => Some(Mode::Auto),
            (false, Mode::Auto) => Some(Mode::Off),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn it_survives_a_restart_for_four_hours_and_no_longer() -> std::io::Result<()> {
        let dir = std::env::temp_dir().join(format!("glass-presenter-{}", std::process::id()));
        std::fs::create_dir_all(&dir)?;
        let file = dir.join("presenting");
        let now = seconds();
        load_from(file.clone(), now);
        assert!(!active());
        put(Mode::Manual, now);
        MODE.store(0, Ordering::Release);
        load_from(file.clone(), now + LIMIT - 1);
        assert_eq!(mode(), Mode::Manual);
        load_from(file.clone(), now + LIMIT);
        assert!(!active() && !file.exists(), "left by a crash long ago");
        // Forgotten while the same shell runs (a laptop that only sleeps).
        put(Mode::Manual, now - LIMIT);
        expire();
        assert!(!active() && !file.exists());
        // A screen still mirrored is no forgotten switch.
        put(Mode::Auto, now - LIMIT);
        expire();
        assert_eq!(mode(), Mode::Auto);
        put(Mode::Off, now);
        assert!(!active() && !file.exists());
        for bad in [
            "",
            "manual",
            "manual x",
            "on 5",
            "manual -9223372036854775808",
        ] {
            assert_eq!(parse(bad, now), None, "{bad}");
        }
        assert_eq!(parse(&format!("manual {}", now + 60), now), None);
        *saved() = Saved {
            since: 0,
            file: None,
        };
        std::fs::remove_dir_all(&dir)
    }
    #[test]
    fn only_a_change_of_the_mirroring_acts() {
        use Mode::*;
        let mut a = Follow::default();
        let same = || panic!("asked without a display change");
        assert_eq!(a.step(1, true, Off, || Some(false)), None);
        assert_eq!(a.step(1, true, Off, same), None);
        assert_eq!(a.step(2, true, Off, || Some(true)), Some(Auto));
        // He turns it off while mirrored; a new refresh rate does not turn it on again.
        assert_eq!(a.step(3, true, Off, || Some(true)), None);
        assert_eq!(a.step(4, true, Off, || Some(false)), None);
        assert_eq!(a.step(5, true, Off, || Some(true)), Some(Auto));
        assert_eq!(a.step(6, true, Auto, || None), None, "Windows did not say");
        assert_eq!(a.step(7, true, Auto, || Some(false)), Some(Off));
        // His own tap is his to end.
        assert_eq!(a.step(8, true, Manual, || Some(true)), None);
        assert_eq!(a.step(9, true, Manual, || Some(false)), None);
        // The switch: off ends an automatic one, on acts at once.
        assert_eq!(a.step(9, false, Auto, same), Some(Off));
        assert_eq!(a.step(9, false, Off, same), None);
        assert_eq!(a.step(9, true, Off, || Some(true)), Some(Auto));
        // Already mirrored when the shell starts.
        assert_eq!(
            Follow::default().step(0, true, Off, || Some(true)),
            Some(Auto)
        );
    }
}
