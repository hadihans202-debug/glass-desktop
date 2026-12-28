//! "Calm" a background app (owner's pick, 2026-12-25): Windows' efficiency mode for it and what it
//! starts, until it is undone, the app ends or ModePicker ends. Kept in memory; the file holds
//! only numbers (pid, start, how it ran), so a crash can be put right at the next start.
use super::os::{self, Gate};
use crate::stats::{self, Apps};
use glass_sys::calm::Power;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

/// Starts other programs, which take its low priority with them: a game must never get that.
const LAUNCHERS: &[&str] = &[
    r"\steam\",
    r"\epic games\",
    r"\riot games\",
    r"\battle.net\",
    r"\ubisoft game launcher\",
    r"\gog galaxy\",
    r"\electronic arts\",
    r"\rockstar games\",
];
const GAMES: &[&str] = &[
    r"\steamapps\",
    r"\xboxgames\",
    r"\games\",
    r"\ea games\",
    r"\gog games\",
];
/// Security programs, and sound programs that would stutter.
const SPARED: &[&str] = &[
    "defender",
    "msmpeng",
    "securityhealth",
    "smartscreen",
    "malwarebytes",
    "mbam",
    "avast",
    "avg",
    "avira",
    "norton",
    "mcafee",
    "bitdefender",
    "kaspersky",
    "eset",
    "sophos",
    "crowdstrike",
    "sentinelone",
    "webroot",
    "f-secure",
    "trend micro",
    "panda security",
    "voicemeeter",
    "equalizerapo",
    "spotify",
];

/// Whose turn it never is, besides the fixed rules.
#[derive(Clone, Debug, Default)]
pub struct Never {
    /// The app in front (exe name, no ".exe").
    pub front: String,
    /// Our own folder.
    pub ours: Option<PathBuf>,
    /// The owner's hand-added games (paths).
    pub games: Vec<String>,
}
impl Never {
    pub fn now(front: String) -> Self {
        Self {
            front,
            ours: std::env::current_exe()
                .ok()
                .and_then(|p| Some(p.parent()?.to_owned())),
            games: glass_sys::desktop::owner_games(),
        }
    }
    /// A program that may be calmed. One whose file can't be read may not.
    pub fn allows(&self, exe: &Path) -> bool {
        let path = exe.to_string_lossy().to_lowercase();
        let Some(name) = exe.file_stem().map(|n| n.to_string_lossy().to_lowercase()) else {
            return false;
        };
        let inside = |list: &[&str]| list.iter().any(|d| path.contains(d));
        // "avg" and "eset" are whole words of a path, not letters inside another word.
        let words = |w: &&str| {
            path.match_indices(*w).any(|(i, _)| {
                let edge = |c: Option<char>| c.is_none_or(|c| !c.is_alphabetic());
                w.len() > 5
                    || edge(path[..i].chars().next_back())
                        && edge(path[i + w.len()..].chars().next())
            })
        };
        !(path.contains(r":\windows\")
            || stats::is_protected(&name)
            || name == self.front.to_lowercase()
            || name.starts_with("glassv2")
            || name.starts_with("modepicker")
            || self.ours.is_some() && exe.parent() == self.ours.as_deref()
            || inside(LAUNCHERS)
            || inside(GAMES)
            || inside(super::GAME_FOLDERS)
            || self.games.iter().any(|g| g.eq_ignore_ascii_case(&path))
            || SPARED.iter().any(words))
    }
}

/// The exe names (lowercase) in a measured list that get a Calm button.
pub fn offered(apps: &Apps, never: &Never) -> Vec<String> {
    let all = apps.cpu.iter().chain(&apps.memory);
    let mut out: Vec<String> = all
        .chain(apps.gpu.iter().flatten())
        .chain(&apps.open)
        .filter(|h| h.endable() && !h.label.trim().is_empty())
        .filter(|h| h.path.as_deref().is_some_and(|p| never.allows(p)))
        .map(|h| h.name.to_lowercase())
        .collect();
    out.sort();
    out.dedup();
    out
}

/// What the book asks of Windows; the tests answer from a list.
pub trait Os {
    /// (pid, parent) of every process.
    fn processes(&self) -> Vec<(u32, u32)>;
    /// The processes that have a window of their own.
    fn windowed(&self) -> Vec<u32>;
    fn path(&self, pid: u32) -> PathBuf;
    /// When it started, and how it runs.
    fn read(&self, pid: u32) -> Option<(u64, Power)>;
    fn write(&self, pid: u32, started: u64, p: Power) -> bool;
    /// Now, on the clock of `read`.
    fn now(&self) -> u64;
    /// Keeps the crash record.
    fn save(&self, text: &str) -> bool;
}
pub struct Live(pub Gate);
impl Os for Live {
    fn processes(&self) -> Vec<(u32, u32)> {
        super::live::parents()
    }
    fn windowed(&self) -> Vec<u32> {
        let windows = glass_sys::desktop::windows().unwrap_or_default();
        windows.iter().map(|w| w.pid).collect()
    }
    fn path(&self, pid: u32) -> PathBuf {
        super::live::path_of(pid)
    }
    fn read(&self, pid: u32) -> Option<(u64, Power)> {
        glass_sys::calm::read(pid)
    }
    fn write(&self, pid: u32, started: u64, p: Power) -> bool {
        self.0.allow() && glass_sys::calm::write(pid, started, p)
    }
    fn now(&self) -> u64 {
        // FILETIME counts from 1601.
        std::time::SystemTime::UNIX_EPOCH
            .elapsed()
            .map_or(0, |d| d.as_nanos() as u64 / 100 + 116_444_736_000_000_000)
    }
    fn save(&self, text: &str) -> bool {
        record().is_some_and(|p| os::save_atomic(self.0, &p, text))
    }
}
/// `%LOCALAPPDATA%\GlassV2\ModePicker\calm.txt`: numbers only.
pub fn record() -> Option<PathBuf> {
    Some(stats::default_store()?.with_file_name("calm.txt"))
}

/// One calmed process: how it ran before, and since when it is calm.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Was {
    pid: u32,
    started: u64,
    since: u64,
    power: Power,
}

/// Every calmed app by exe name (lowercase). The empty name: left calm by a run that crashed.
#[derive(Debug, Default)]
pub struct Book {
    apps: BTreeMap<String, Vec<Was>>,
    closed: bool,
}
impl Book {
    /// The apps that are calm now.
    pub fn names(&self) -> Vec<String> {
        let names = self.apps.keys();
        names.filter(|n| !n.is_empty()).cloned().collect()
    }

    /// Calms every process of an app and what they started. False: Windows let none be changed.
    pub fn calm(&mut self, os: &impl Os, never: &Never, name: &str, roots: &[u32]) -> bool {
        let name = name.to_lowercase();
        if self.closed || self.apps.contains_key(&name) {
            // A second click must not remember the calm state as the old one.
            return !self.closed;
        }
        let since = os.now();
        let mut list: Vec<Was> = Vec::new();
        for pid in self.members(os, never, &name, roots) {
            if let Some((started, power)) = os.read(pid) {
                list.push(Was {
                    pid,
                    started,
                    since,
                    power,
                });
            }
        }
        if list.is_empty() {
            // Calm already, as a part of another app: nothing was refused.
            return !roots.is_empty() && roots.iter().all(|r| self.has(*r));
        }
        self.apps.insert(name.clone(), list.clone());
        // On disk first: a change nobody could put back after a crash is not made.
        if !os.save(&self.text()) {
            self.apps.remove(&name);
            return false;
        }
        list.retain(|w| os.write(w.pid, w.started, w.power.calmed()));
        let ok = !list.is_empty();
        if ok {
            self.apps.insert(name, list);
        } else {
            self.apps.remove(&name);
        }
        os.save(&self.text());
        ok
    }

    /// False when Calm would change nothing: all of it is calm already, or helps the app in front.
    pub fn can_calm(&self, os: &impl Os, never: &Never, name: &str, roots: &[u32]) -> bool {
        !self
            .members(os, never, &name.to_lowercase(), roots)
            .is_empty()
    }

    /// The processes a Calm of `name` would change.
    fn members(&self, os: &impl Os, never: &Never, name: &str, roots: &[u32]) -> Vec<u32> {
        let all = os.processes();
        let folder = |pid: u32| os.path(pid).parent().map(Path::to_owned);
        let homes: Vec<_> = roots.iter().filter_map(|r| folder(*r)).collect();
        let windowed = os.windowed();
        let below: Vec<u32> = roots.iter().flat_map(|r| tree(os, &all, *r)).collect();
        // A program from elsewhere with a window of its own (a browser opened from a chat before
        // the click) is an app of its own, with everything it started.
        let other: Vec<u32> = (below.iter())
            .filter(|&&pid| {
                !roots.contains(&pid)
                    && windowed.contains(&pid)
                    && !(os.path(pid).file_stem()).is_some_and(|n| n.eq_ignore_ascii_case(name))
                    && !folder(pid).is_some_and(|f| homes.contains(&f))
            })
            .flat_map(|&pid| tree(os, &all, pid))
            .collect();
        let mut out = Vec::new();
        for pid in below {
            if !(self.has(pid)
                || out.contains(&pid)
                || other.contains(&pid)
                || !never.allows(&os.path(pid))
                || under(os, &all, pid, &never.front))
            {
                out.push(pid);
            }
        }
        out
    }

    /// Forgets processes that ended and calms what the calmed apps started since.
    pub fn look(&mut self, os: &impl Os, never: &Never) {
        if self.apps.is_empty() {
            return;
        }
        let before = self.text();
        let new = self.follow(os, never);
        let text = self.text();
        if text != before && os.save(&text) {
            for w in new {
                os.write(w.pid, w.started, w.power.calmed());
            }
        }
    }

    /// Puts an app back exactly as it was. False: something still runs calm.
    pub fn undo(&mut self, os: &impl Os, never: &Never, name: &str) -> bool {
        self.follow(os, never);
        let name = name.to_lowercase();
        if let Some(list) = self.apps.get_mut(&name) {
            list.retain(|w| !put_back(os, w));
            if list.is_empty() {
                self.apps.remove(&name);
            }
        }
        os.save(&self.text());
        !self.apps.contains_key(&name)
    }
    /// ModePicker ends: everything goes back, and nothing is calmed after.
    pub fn close(&mut self, os: &impl Os, never: &Never) {
        self.closed = true;
        if self.apps.is_empty() {
            return;
        }
        self.follow(os, never);
        self.apps.retain(|_, list| {
            list.retain(|w| !put_back(os, w));
            !list.is_empty()
        });
        os.save(&self.text());
    }

    fn has(&self, pid: u32) -> bool {
        self.apps.values().flatten().any(|w| w.pid == pid)
    }
    /// Brings every list up to date; returns the processes that are new in them.
    fn follow(&mut self, os: &impl Os, never: &Never) -> Vec<Was> {
        if self.apps.is_empty() {
            return Vec::new();
        }
        let all = os.processes();
        let alive = |w: &Was| os.read(w.pid).is_some_and(|r| r.0 == w.started);
        let folder = |pid: u32| os.path(pid).parent().map(Path::to_owned);
        let mut new = Vec::new();
        for name in self.apps.keys().cloned().collect::<Vec<_>>() {
            let members = self.apps[&name].clone();
            let homes: Vec<_> = (members.iter().filter(|w| alive(w)))
                .filter_map(|w| folder(w.pid))
                .collect();
            for root in members {
                // One that ended (an app that restarted itself) still names its children.
                let below = if alive(&root) {
                    tree(os, &all, root.pid)
                } else {
                    let children = all.iter().filter(|p| p.1 == root.pid);
                    children.flat_map(|p| tree(os, &all, p.0)).collect()
                };
                for pid in below {
                    let Some((started, mut power)) = os.read(pid).filter(|_| !self.has(pid)) else {
                        continue;
                    };
                    if started < root.since && !alive(&root) {
                        continue;
                    }
                    // Windows hands the low priority down, not the power mode: this one never
                    // asked for it.
                    let handed = started >= root.since && power.idle() && !power.eco();
                    if handed {
                        power.class = Power::NORMAL.class;
                    }
                    // Calmed too only if it is a part of this app: a browser that was opened
                    // from it is an app of its own.
                    let path = os.path(pid);
                    let part = path
                        .file_stem()
                        .is_some_and(|n| n.eq_ignore_ascii_case(&name))
                        || folder(pid).is_some_and(|f| homes.contains(&f));
                    if part && never.allows(&path) {
                        let w = Was {
                            pid,
                            started,
                            power,
                            ..root
                        };
                        new.push(w);
                        self.apps.entry(name.clone()).or_default().push(w);
                    } else if handed {
                        os.write(pid, started, power);
                    }
                }
            }
        }
        self.apps.retain(|_, list| {
            list.retain(alive);
            !list.is_empty()
        });
        new
    }

    /// The crash record: a line of numbers for each process.
    fn text(&self) -> String {
        let all = self.apps.values().flatten();
        all.map(|w| {
            let p = w.power;
            format!(
                "{} {} {} {} {} {}\n",
                w.pid, w.started, w.since, p.class, p.control, p.state
            )
        })
        .collect()
    }
    /// What a run that did not end properly left calm.
    pub fn left(text: &str) -> Self {
        let list: Vec<Was> = text
            .lines()
            .filter_map(|l| {
                let n: Vec<u64> = l
                    .split(' ')
                    .map(str::parse)
                    .collect::<Result<_, _>>()
                    .ok()?;
                let [pid, started, since, class, control, state] = n[..] else {
                    return None;
                };
                let small = |v: u64| u32::try_from(v).ok();
                Some(Was {
                    pid: small(pid)?,
                    started,
                    since,
                    power: Power {
                        class: small(class)?,
                        control: small(control)?,
                        state: small(state)?,
                    },
                })
            })
            .collect();
        Self {
            apps: (!list.is_empty())
                .then(|| (String::new(), list))
                .into_iter()
                .collect(),
            closed: false,
        }
    }
}
/// `pid` is, or was started by, a program called `front` (the helpers that draw the app in front).
/// The desktop's own shell started nearly everything, so it names nothing.
fn under(os: &impl Os, all: &[(u32, u32)], pid: u32, front: &str) -> bool {
    if front.is_empty() || front.eq_ignore_ascii_case("explorer") {
        return false;
    }
    let mut at = pid;
    // (bounded: reused numbers could close a circle)
    for _ in 0..16 {
        let stem = os.path(at);
        if stem
            .file_stem()
            .is_some_and(|n| n.eq_ignore_ascii_case(front))
        {
            return true;
        }
        let born = |p: u32| os.read(p).map(|r| r.0);
        let up = all.iter().find(|p| p.0 == at).map(|p| p.1);
        match up.filter(|&up| born(up).zip(born(at)).is_some_and(|(p, c)| p <= c)) {
            Some(up) => at = up,
            None => break,
        }
    }
    false
}
fn tree(os: &impl Os, all: &[(u32, u32)], root: u32) -> Vec<u32> {
    let mut t = super::v2::tree(all, root, |pid| os.read(pid).map(|r| r.0));
    // Parents first: the list starts with the app itself.
    t.reverse();
    t
}
/// What we changed goes back; what the app changed itself since then stays. True: nothing of
/// ours is left on it (or it has ended).
fn put_back(os: &impl Os, w: &Was) -> bool {
    let Some((started, now)) = os.read(w.pid) else {
        return true;
    };
    if started != w.started {
        return true;
    }
    let mut p = now;
    if now.idle() {
        p.class = w.power.class;
    }
    if now.eco() {
        (p.control, p.state) = (w.power.control, w.power.state);
    }
    p == now || os.write(w.pid, started, p) || os.read(w.pid).is_none()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::stats::Hog;
    use std::cell::{Cell, RefCell};

    const ABOVE: Power = Power {
        class: 0x8000,
        control: 4,
        state: 4,
    };
    #[derive(Clone)]
    struct P {
        parent: u32,
        path: String,
        started: u64,
        power: Power,
        locked: bool,
    }
    #[derive(Default)]
    struct Fake {
        list: RefCell<BTreeMap<u32, P>>,
        clock: Cell<u64>,
        file: RefCell<String>,
        full: Cell<bool>,
        windows: RefCell<Vec<u32>>,
    }
    impl Fake {
        fn start(&self, pid: u32, parent: u32, path: &str, power: Power) {
            self.clock.set(self.clock.get() + 1);
            let p = P {
                parent,
                path: path.into(),
                started: self.clock.get(),
                power,
                locked: false,
            };
            self.list.borrow_mut().insert(pid, p);
        }
        fn power(&self, pid: u32) -> Power {
            self.list.borrow()[&pid].power
        }
        fn with(&self, pid: u32, f: impl FnOnce(&mut P)) {
            f(self.list.borrow_mut().get_mut(&pid).expect("runs"));
        }
    }
    impl Os for Fake {
        fn processes(&self) -> Vec<(u32, u32)> {
            let l = self.list.borrow();
            l.iter().map(|(pid, p)| (*pid, p.parent)).collect()
        }
        fn windowed(&self) -> Vec<u32> {
            self.windows.borrow().clone()
        }
        fn path(&self, pid: u32) -> PathBuf {
            let l = self.list.borrow();
            l.get(&pid).map(|p| (&p.path).into()).unwrap_or_default()
        }
        fn read(&self, pid: u32) -> Option<(u64, Power)> {
            self.list.borrow().get(&pid).map(|p| (p.started, p.power))
        }
        fn write(&self, pid: u32, started: u64, power: Power) -> bool {
            let mut l = self.list.borrow_mut();
            let p = l.get_mut(&pid).filter(|p| p.started == started);
            p.filter(|p| !p.locked)
                .map(|p| {
                    assert!(
                        !power.calm() || self.file.borrow().contains(&format!("{pid} {started} ")),
                        "calmed before it was written down"
                    );
                    p.power = power;
                })
                .is_some()
        }
        fn now(&self) -> u64 {
            self.clock.set(self.clock.get() + 1);
            self.clock.get()
        }
        fn save(&self, text: &str) -> bool {
            if !self.full.get() {
                *self.file.borrow_mut() = text.into();
            }
            !self.full.get()
        }
    }
    const CHAT: &str = r"C:\Apps\Chat\Chat.exe";
    /// Chat (10) with a helper (11) that asked for efficiency mode itself, and Notes (20).
    fn desk() -> Fake {
        let f = Fake::default();
        f.start(10, 1, CHAT, ABOVE);
        f.start(11, 10, CHAT, Power::NORMAL.calmed());
        f.start(20, 1, r"C:\Apps\Notes.exe", Power::NORMAL);
        f
    }

    #[test]
    fn only_background_apps_of_his_own_are_offered() {
        let never = Never {
            front: "Editor".into(),
            ours: Some(r"C:\Program Files\G14 Tools".into()),
            games: vec![r"D:\Mine\Kart.exe".into()],
        };
        let yes = [
            CHAT,
            r"C:\Program Files\WindowsApps\Talk_1\Talk.exe",
            r"C:\Apps\Average\Avgust.exe",
            r"C:\Apps\Reset\reset.exe",
        ];
        let no = [
            r"C:\Apps\Editor.exe",
            r"C:\Windows\System32\cmd.exe",
            r"C:\Apps\GHelper.exe",
            r"C:\Elsewhere\GlassV2.exe",
            r"C:\Elsewhere\GlassV2Friday.exe",
            r"C:\Elsewhere\ModePickerV2.exe",
            r"C:\Program Files\G14 Tools\helper.exe",
            r"D:\Mine\Kart.exe",
            r"D:\SteamLibrary\steamapps\common\Race\race.exe",
            r"C:\XboxGames\Fly\fly.exe",
            r"C:\Program Files (x86)\Steam\steam.exe",
            r"C:\Program Files\Epic Games\Launcher\Portal\EpicGamesLauncher.exe",
            r"C:\Program Files\Windows Defender\MSASCuiL.exe",
            r"C:\Program Files\AVG\Antivirus\AVGUI.exe",
            r"C:\Program Files\ESET\egui.exe",
            r"C:\Apps\Spotify\Spotify.exe",
            "",
        ];
        for p in yes {
            assert!(never.allows(Path::new(p)), "{p}");
        }
        for p in no {
            assert!(!never.allows(Path::new(p)), "{p}");
        }
        let hog = |name: &str, label: &str, path: Option<&str>, mine: bool| Hog {
            name: name.into(),
            label: label.into(),
            path: path.map(Into::into),
            background: mine,
            ..Hog::default()
        };
        let a = Apps {
            cpu: vec![
                hog("Chat", "Chat", Some(CHAT), true),
                hog("Editor", "Editor", Some(r"C:\Apps\Editor.exe"), true),
                hog("Svc", "Service", Some(r"C:\Apps\Svc.exe"), false),
                hog("Blank", " ", Some(r"C:\Apps\Blank.exe"), true),
                hog("Hidden", "Hidden", None, true),
            ],
            memory: vec![hog("chat", "Chat", Some(CHAT), true)],
            open: vec![hog("Quiet", "Quiet", Some(r"C:\Apps\Quiet.exe"), true)],
            ..Apps::default()
        };
        assert_eq!(offered(&a, &never), ["chat", "quiet"]);
    }

    #[test]
    fn calm_and_undo_go_back_to_exactly_what_it_was() {
        let (f, never) = (desk(), Never::default());
        let mut b = Book::default();
        let before = [10, 11, 20].map(|p| f.power(p));
        assert!(b.calm(&f, &never, "Chat", &[10, 11]));
        assert_eq!(b.names(), ["chat"]);
        assert_eq!(f.power(10), ABOVE.calmed());
        assert!(f.power(10).calm() && f.power(11).calm() && !f.power(20).calm());
        assert!(b.calm(&f, &never, "CHAT", &[10]), "a second click");
        assert!(b.undo(&f, &never, "Chat"));
        assert_eq!([10, 11, 20].map(|p| f.power(p)), before);
        assert!(b.names().is_empty() && f.file.borrow().is_empty());
    }

    #[test]
    fn what_it_starts_later_is_calmed_and_put_back_too() {
        let (f, never) = (desk(), Never::default());
        let mut b = Book::default();
        assert!(b.calm(&f, &never, "Chat", &[10]));
        let handed = Power {
            class: ABOVE.calmed().class,
            ..Power::NORMAL
        };
        f.start(12, 10, CHAT, handed);
        f.start(13, 12, CHAT, Power::NORMAL);
        f.start(14, 10, r"D:\Games\Race.exe", handed);
        b.look(&f, &never);
        assert!(f.power(12).calm() && f.power(13).calm());
        assert_eq!(f.power(14), Power::NORMAL, "a game it started runs freely");
        // Not looked at in between: undo finds it as well.
        f.start(15, 11, CHAT, handed);
        assert!(b.undo(&f, &never, "Chat"));
        for pid in [12, 13, 14, 15] {
            assert_eq!(f.power(pid), Power::NORMAL, "{pid}");
        }
        assert_eq!(f.power(10), ABOVE);
    }

    #[test]
    fn a_restarted_app_stays_in_the_book_and_another_program_runs_freely() {
        let (f, never) = (desk(), Never::default());
        let mut b = Book::default();
        assert!(b.calm(&f, &never, "Chat", &[10]));
        let handed = Power {
            class: ABOVE.calmed().class,
            ..Power::NORMAL
        };
        // A browser opened from it.
        f.start(30, 10, r"C:\Web\browser.exe", handed);
        // It restarts itself: the new one starts, the old ones end.
        f.start(12, 10, CHAT, handed);
        f.list.borrow_mut().remove(&10);
        f.list.borrow_mut().remove(&11);
        b.look(&f, &never);
        assert_eq!(f.power(30), Power::NORMAL);
        assert!(f.power(12).calm() && b.names() == ["chat"]);
        assert!(b.undo(&f, &never, "Chat"));
        assert_eq!(f.power(12), Power::NORMAL);
    }

    #[test]
    fn the_front_apps_helpers_are_left_alone_and_a_part_of_a_calm_app_is_calm() {
        let f = desk();
        f.start(40, 1, r"C:\Apps\Talk\Talk.exe", Power::NORMAL);
        f.start(41, 40, r"C:\Apps\Web\webview.exe", Power::NORMAL);
        let front = Never {
            front: "Talk".into(),
            ..Never::default()
        };
        let mut b = Book::default();
        assert!(!b.calm(&f, &front, "webview", &[41]));
        assert_eq!(f.power(41), Power::NORMAL);
        // Neither the helper of the app in front nor one of a calm app is offered a button.
        assert!(!b.can_calm(&f, &front, "webview", &[41]));
        assert!(b.can_calm(&f, &Never::default(), "webview", &[41]));
        assert!(b.calm(&f, &Never::default(), "Talk", &[40]));
        assert!(!b.can_calm(&f, &Never::default(), "webview", &[41]));
        assert!(
            b.calm(&f, &Never::default(), "webview", &[41]),
            "calm already"
        );
    }

    #[test]
    fn a_browser_opened_from_it_before_the_click_is_not_calmed() {
        let (f, never) = (desk(), Never::default());
        f.start(30, 10, r"C:\Web\browser.exe", Power::NORMAL);
        f.start(31, 30, r"C:\Web\browser.exe", Power::NORMAL);
        f.start(32, 10, r"C:\Web\view\webview.exe", Power::NORMAL);
        *f.windows.borrow_mut() = vec![10, 30];
        let mut b = Book::default();
        assert!(b.calm(&f, &never, "Chat", &[10]));
        assert_eq!([30, 31].map(|p| f.power(p)), [Power::NORMAL; 2]);
        assert!(
            f.power(32).calm(),
            "a helper without a window is a part of it"
        );
    }

    #[test]
    fn it_ends_with_the_app_and_never_touches_a_reused_number() {
        let (f, never) = (desk(), Never::default());
        let mut b = Book::default();
        assert!(b.calm(&f, &never, "Chat", &[10]));
        f.list.borrow_mut().clear();
        f.start(10, 1, r"C:\Apps\Other.exe", Power::NORMAL.calmed());
        b.look(&f, &never);
        assert!(b.names().is_empty() && f.file.borrow().is_empty());
        b.close(&f, &never);
        assert!(f.power(10).calm(), "not ours to change");
    }

    #[test]
    fn everything_goes_back_when_modepicker_ends() {
        let (f, never) = (desk(), Never::default());
        let mut b = Book::default();
        let before = [10, 11, 20].map(|p| f.power(p));
        assert!(b.calm(&f, &never, "Chat", &[10]) && b.calm(&f, &never, "Notes", &[20]));
        b.close(&f, &never);
        assert_eq!([10, 11, 20].map(|p| f.power(p)), before);
        assert!(b.names().is_empty() && f.file.borrow().is_empty());
        assert!(!b.calm(&f, &never, "Chat", &[10]), "a click that came late");
        assert_eq!(f.power(10), ABOVE);
    }

    #[test]
    fn a_crash_is_put_right_at_the_next_start_from_numbers_only() {
        let (f, never) = (desk(), Never::default());
        let before = [10, 11, 20].map(|p| f.power(p));
        let mut b = Book::default();
        assert!(b.calm(&f, &never, "Chat", &[10]) && b.calm(&f, &never, "Notes", &[20]));
        drop(b);
        let text = f.file.borrow().clone();
        assert!(
            text.chars()
                .all(|c| c.is_ascii_digit() || " \n".contains(c)),
            "{text}"
        );
        let mut b = Book::left(&text);
        assert!(b.names().is_empty(), "nothing to show");
        assert!(b.undo(&f, &never, ""));
        assert_eq!([10, 11, 20].map(|p| f.power(p)), before);
        assert!(f.file.borrow().is_empty());
        assert!(Book::left("1 2 three\n4 5\n").apps.is_empty());
    }

    #[test]
    fn nothing_changes_that_could_not_be_put_back() {
        let (f, never) = (desk(), Never::default());
        let mut b = Book::default();
        // No room for the record: no change.
        f.full.set(true);
        assert!(!b.calm(&f, &never, "Notes", &[20]) && b.names().is_empty());
        assert_eq!(f.power(20), Power::NORMAL);
        f.full.set(false);
        // Windows refuses (it runs as admin).
        f.with(20, |p| p.locked = true);
        assert!(!b.calm(&f, &never, "Notes", &[20]) && b.names().is_empty());
        assert!(f.file.borrow().is_empty());
        // An undo that fails keeps the app in the list.
        assert!(b.calm(&f, &never, "Chat", &[10]));
        f.with(10, |p| p.locked = true);
        assert!(!b.undo(&f, &never, "Chat"));
        assert_eq!(b.names(), ["chat"]);
        f.with(10, |p| p.locked = false);
        assert!(b.undo(&f, &never, "Chat"));
        assert_eq!(f.power(10), ABOVE);
    }

    #[test]
    fn what_the_app_changed_itself_since_stays() {
        let (f, never) = (desk(), Never::default());
        let mut b = Book::default();
        assert!(b.calm(&f, &never, "Chat", &[10]));
        // A browser speeds up the helper its window needs now.
        f.with(11, |p| p.power = Power::NORMAL);
        assert!(b.undo(&f, &never, "Chat"));
        assert_eq!(f.power(11), Power::NORMAL);
    }
}
