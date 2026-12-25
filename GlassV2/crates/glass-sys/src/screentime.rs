//! Screen Time's recorder: once per pass of the shell's own 2 s loop it adds the app in front to
//! today's totals, and the desktop widget reads them (`widget_data::usage`). No timer, hook or
//! thread of its own. The file holds today's app names and seconds only, never a window title;
//! an exe without a description goes in under its file name. Never logged, never sent, and
//! deleted as soon as the switch is off.
use crate::{app_names, desktop, quick, screen};
use std::{
    path::PathBuf,
    time::{Duration, Instant},
};
use windows::Win32::{
    Foundation::HWND,
    System::SystemInformation::GetTickCount,
    UI::{
        Input::KeyboardAndMouse::{GetLastInputInfo, LASTINPUTINFO},
        WindowsAndMessaging::{GetClassNameW, GetForegroundWindow, GetWindowThreadProcessId},
    },
};

/// V1: five minutes without a key or a click is time away.
const AWAY: Duration = Duration::from_secs(300);
/// A longer gap between two passes is sleep or a stuck loop, not use.
const GAP: Duration = Duration::from_secs(10);
const SAVE: Duration = Duration::from_secs(60);
/// As many as the widget's reader takes.
const KEEP: usize = 30;

#[derive(Default)]
struct Totals {
    day: String,
    apps: Vec<(String, f64)>,
}
impl Totals {
    fn add(&mut self, day: &str, app: &str, step: Duration) {
        if self.day != day {
            *self = Self {
                day: day.into(),
                apps: Vec::new(),
            };
        }
        let secs = step.as_secs_f64();
        match self.apps.iter_mut().find(|a| a.0 == app) {
            Some(a) => a.1 += secs,
            None => self.apps.push((app.into(), secs)),
        }
    }
    /// The widget's line, most used first.
    fn text(&self) -> String {
        let mut apps: Vec<_> = self.apps.iter().collect();
        apps.sort_by(|a, b| b.1.total_cmp(&a.1));
        let rows: String = apps
            .into_iter()
            .take(KEEP)
            .map(|(name, secs)| format!("|{name}*{secs:.0}"))
            .collect();
        format!("screentime={}{rows}\n", self.day)
    }
    /// A saved line, if it is `day`'s.
    fn parse(text: &str, day: &str) -> Self {
        let mut rows = quick::value(text, "screentime")
            .unwrap_or_default()
            .split('|');
        if rows.next() != Some(day) {
            return Self::default();
        }
        let apps = rows
            .take(KEEP)
            .filter_map(|r| {
                let (name, secs) = r.rsplit_once('*')?;
                let secs = secs.parse::<f64>().ok()?;
                (!name.is_empty() && (0.0..=86_400.0).contains(&secs)).then(|| (name.into(), secs))
            })
            .collect();
        Self {
            day: day.into(),
            apps,
        }
    }
}
/// Whether the time since the last pass was use. A controller is no input to Windows, so a game
/// in front counts without the five-minute rule.
fn counts(step: Duration, idle: Duration, game: impl FnOnce() -> bool) -> bool {
    step <= GAP && (idle < AWAY || game())
}
/// A name that cannot break the line it is saved in.
fn clean(name: &str) -> Option<String> {
    let name: String = name
        .chars()
        .filter(|c| !c.is_control() && !matches!(c, '|' | '*'))
        .take(40)
        .collect();
    let name = name.trim();
    (!name.is_empty()).then(|| name.to_owned())
}
fn today() -> String {
    let t = crate::preview::time();
    format!("{:04}-{:02}-{:02}", t.wYear, t.wMonth, t.wDay)
}
fn idle() -> Duration {
    let mut last = LASTINPUTINFO {
        cbSize: size_of::<LASTINPUTINFO>() as u32,
        dwTime: 0,
    };
    // SAFETY: one sized out-struct, then a clock read.
    let ms = unsafe {
        if !GetLastInputInfo(&mut last).as_bool() {
            return Duration::ZERO;
        }
        GetTickCount().wrapping_sub(last.dwTime) as i32
    };
    // (The input's tick can be a little ahead of the clock.)
    Duration::from_millis(ms.max(0) as u64)
}
/// The window in front and its process.
fn front() -> Option<(HWND, u32)> {
    let mut pid = 0;
    // SAFETY: a borrowed foreground handle and a read-only pid query.
    unsafe {
        let w = GetForegroundWindow();
        GetWindowThreadProcessId(w, Some(&mut pid));
        (pid != 0).then_some((w, pid))
    }
}
/// What the window counts as; None: nothing (Glass itself, the lock screen, unreadable).
fn name_of(w: HWND, pid: u32) -> Option<String> {
    let mut class = [0u16; 16];
    // SAFETY: a sized buffer and a borrowed handle.
    let n = unsafe { GetClassNameW(w, &mut class) }.max(0) as usize;
    if matches!(
        String::from_utf16_lossy(&class[..n]).as_str(),
        "Progman" | "WorkerW"
    ) {
        return Some("Desktop".into());
    }
    let exe = desktop::process_file(pid).ok()?;
    let stem = std::path::Path::new(&exe).file_stem()?.to_string_lossy();
    let is = |name: &str| stem.eq_ignore_ascii_case(name);
    if app_names::own_exe(&exe) || is("ModePickerV2") || is("LockApp") {
        return None;
    }
    // Every Store app's window belongs to this one host: the window says which app it is.
    let name = if is("ApplicationFrameHost") {
        app_names::of_app(&desktop::dock::app_id(w)?)?
    } else {
        app_names::of_process(pid).unwrap_or_else(|| stem.into_owned())
    };
    clean(&name)
}

fn file() -> Option<PathBuf> {
    Some(PathBuf::from(std::env::var_os("LOCALAPPDATA")?).join(r"GlassV2\screentime.txt"))
}
/// Today's saved line for the widget; empty when there is none.
pub fn text() -> String {
    file()
        .and_then(|p| std::fs::read_to_string(p).ok())
        .unwrap_or_default()
}

/// Lives as long as the shell's loop; [`Self::step`] once per pass. Saves when dropped.
pub struct Recorder {
    path: Option<PathBuf>,
    totals: Totals,
    /// The window last named and what it counts as.
    seen: Option<(isize, u32, Option<String>)>,
    at: Option<Instant>,
    saved: Instant,
    dirty: bool,
    off: bool,
    /// Start's app names need COM on this thread.
    _com: Option<crate::status::Worker>,
}
impl Recorder {
    pub fn new() -> Self {
        Self::open(file())
    }
    fn open(path: Option<PathBuf>) -> Self {
        let text = path
            .as_ref()
            .and_then(|p| std::fs::read_to_string(p).ok())
            .unwrap_or_default();
        Self {
            path,
            totals: Totals::parse(&text, &today()),
            seen: None,
            at: None,
            saved: Instant::now(),
            dirty: false,
            off: false,
            _com: crate::status::Worker::new().ok(),
        }
    }
    /// One pass of the loop, with the settings text it has already read.
    pub fn step(&mut self, settings: &str) {
        let now = Instant::now();
        let gap = self.at.replace(now).map(|t| now - t);
        if self.switched_off(settings) || screen::off() {
            return;
        }
        if let Some(gap) = gap
            && counts(gap, idle(), desktop::game_foreground)
            && let Some(app) = self.app()
        {
            self.totals.add(&today(), &app, gap);
            self.dirty = true;
        }
        if self.dirty && now.duration_since(self.saved) >= SAVE {
            self.saved = now;
            self.save();
        }
    }
    /// The switch is off: today's names and times go, from the disk too.
    fn switched_off(&mut self, settings: &str) -> bool {
        let off = matches!(
            quick::value(settings, "screen_time"),
            Some("0" | "false" | "off")
        );
        if off && !self.off {
            self.totals = Totals::default();
            self.dirty = false;
            if let Some(p) = &self.path {
                let _ = std::fs::remove_file(p);
            }
        }
        self.off = off;
        off
    }
    /// Named once per window: one process hosts every Store app's window.
    fn app(&mut self) -> Option<String> {
        let (w, pid) = front()?;
        let key = (w.0 as isize, pid);
        if let Some((hwnd, was, name)) = &self.seen
            && (*hwnd, *was) == key
        {
            return name.clone();
        }
        let name = name_of(w, pid);
        self.seen = Some((key.0, key.1, name.clone()));
        name
    }
    fn save(&mut self) {
        let Some(path) = &self.path else { return };
        let temp = path.with_extension("tmp");
        if std::fs::write(&temp, self.totals.text())
            .and_then(|_| std::fs::rename(&temp, path))
            .is_ok()
        {
            self.dirty = false;
        }
    }
}
impl Default for Recorder {
    fn default() -> Self {
        Self::new()
    }
}
impl Drop for Recorder {
    fn drop(&mut self) {
        if self.dirty {
            self.save();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    const DAY: &str = "2026-02-03";
    fn secs(n: u64) -> Duration {
        Duration::from_secs(n)
    }
    #[test]
    fn only_real_use_counts() {
        let never = || panic!("asked only when no key was touched for long");
        assert!(counts(secs(2), secs(0), never));
        assert!(counts(secs(2), secs(299), never));
        assert!(!counts(secs(2), secs(301), || false), "walked away");
        assert!(counts(secs(2), secs(3600), || true), "a controller game");
        assert!(!counts(secs(7200), secs(0), never), "slept");
    }
    #[test]
    fn a_new_day_starts_empty_and_a_saved_day_goes_on() {
        let mut t = Totals::default();
        t.add(DAY, "One", secs(60));
        t.add(DAY, "Two", secs(2));
        t.add(DAY, "One", secs(2));
        assert_eq!(t.text(), "screentime=2026-02-03|One*62|Two*2\n");
        let mut again = Totals::parse(&t.text(), DAY);
        again.add(DAY, "Two", secs(100));
        assert_eq!(again.text(), "screentime=2026-02-03|Two*102|One*62\n");
        assert!(Totals::parse(&t.text(), "2026-02-04").apps.is_empty());
        t.add("2026-02-04", "Three", secs(5));
        assert_eq!(t.text(), "screentime=2026-02-04|Three*5\n");
        for i in 0..31 {
            t.add("2026-02-04", &format!("App {i}"), secs(10 + i));
        }
        let text = t.text();
        assert_eq!(text.matches('|').count(), KEEP);
        assert!(!text.contains("Three") && !text.contains("App 0*"));
    }
    #[test]
    fn names_cannot_break_the_line() {
        assert_eq!(clean("a|b*c\r\nd").as_deref(), Some("abcd"));
        assert_eq!(clean(" |\n"), None);
        assert_eq!(clean(&"x".repeat(90)).map(|n| n.len()), Some(40));
    }
    #[test]
    fn switching_off_deletes_the_file_and_a_drop_saves() -> std::io::Result<()> {
        let dir = std::env::temp_dir().join(format!("glass-screentime-{}", std::process::id()));
        std::fs::create_dir_all(&dir)?;
        let path = dir.join("screentime.txt");
        let mut r = Recorder::open(Some(path.clone()));
        r.totals.add(&today(), "One", secs(9));
        r.dirty = true;
        drop(r);
        assert!(std::fs::read_to_string(&path)?.contains("|One*9"));
        let mut r = Recorder::open(Some(path.clone()));
        assert_eq!(r.totals.apps, [("One".to_owned(), 9.)]);
        assert!(!r.switched_off("screen_time=1") && path.exists());
        assert!(r.switched_off("screen_time=0") && !path.exists());
        assert!(r.totals.apps.is_empty());
        drop(r);
        assert!(!path.exists(), "nothing comes back");
        std::fs::remove_dir_all(&dir)
    }
}
