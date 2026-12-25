//! Epic's downloads and updates for the island, in the shape Steam's have (live/launchers.rs).
//! Two launchers, two signs that bytes move:
//! - New (`%LOCALAPPDATA%\com.epicgames.eglv2`): `installations.jsonl` says "not complete", and
//!   the launcher's log names the download holding its one active slot, with a progress line
//!   every 5 s while it runs. Nothing says how far, so no number is shown.
//! - Old (`Epic\EpicGamesLauncher\Data\Manifests\*.item`): "incomplete" and a staging folder that
//!   grows. A first install shows staged bytes of its size; an update stages only what changed,
//!   so it shows no number.
//!
//! One folder watch each. Sizes and the log are read only while an install is not complete:
//! every 2 s while it runs, rarely when it does not, never in a game. Names go to the island
//! only; nothing here is logged.
use crate::live::Download;
use games::{EpicDownload, EpicSign};
use std::{
    collections::BTreeMap,
    io::{BufRead, BufReader, Seek, SeekFrom},
    path::{Path, PathBuf},
    time::{Duration, Instant},
};
use windows::{
    Win32::{Foundation::HANDLE, Storage::FileSystem::*},
    core::HSTRING,
};

const SETTLE: Duration = Duration::from_secs(2);
const FAST: Duration = Duration::from_secs(2);
const SLOW: Duration = Duration::from_secs(12);
const IDLE: Duration = Duration::from_secs(60);
/// A staging folder that did not grow for this long is paused or broken.
const QUIET: Duration = Duration::from_secs(30);
/// The new launcher says when it pauses and writes of its work to the end (34 s without a line
/// seen while it puts the last files in place): only one that hangs ends here.
const SILENT: Duration = Duration::from_secs(90);
/// The old launcher's last step, moving the staged files out and checking them, as Steam's.
const MOVING: Duration = Duration::from_secs(180);
const LONG_QUIET: Duration = Duration::from_secs(600);
const KEEP_DONE: Duration = Duration::from_secs(8);
/// Both launchers' program.
pub const LAUNCHER: &str = "EpicGamesLauncher.exe";

/// The launcher's own window, for a click on its pill; nothing over a game, nor from a test.
pub fn open_launcher() -> bool {
    !cfg!(test)
        && !crate::desktop::game_holds_screen()
        && !crate::desktop::game_foreground()
        && crate::search::execute("com.epicgames.launcher://")
}

/// A folder's own files, not the folders under it.
struct Watch(HANDLE);
impl Watch {
    fn new(dir: &Path) -> Option<Self> {
        let filter = FILE_NOTIFY_CHANGE_FILE_NAME | FILE_NOTIFY_CHANGE_LAST_WRITE;
        // SAFETY: a terminated path; the handle is owned by the result.
        unsafe { FindFirstChangeNotificationW(&HSTRING::from(dir), false, filter) }
            .ok()
            .map(Self)
    }
    fn arm(&self) -> bool {
        // SAFETY: our own open change handle.
        unsafe { FindNextChangeNotification(self.0) }.is_ok()
    }
}
impl Drop for Watch {
    fn drop(&mut self) {
        // SAFETY: sole owner of the handle.
        let _ = unsafe { FindCloseChangeNotification(self.0) };
    }
}

/// The new launcher's newest log, read on from where the last look ended.
struct Log {
    path: PathBuf,
    at: u64,
    slot: Option<String>,
}
/// What a look at the log found.
#[derive(Default)]
struct News {
    /// A line about the work on the download in the slot.
    moved: bool,
    /// A download left the slot: finished, paused or failed.
    left: bool,
}
impl Log {
    fn newest(dir: &Path) -> Option<PathBuf> {
        std::fs::read_dir(dir)
            .ok()?
            .flatten()
            .map(|e| e.path())
            .filter(|p| p.extension().is_some_and(|x| x.eq_ignore_ascii_case("log")))
            // Not the listing's time: Windows leaves that old while the file is open.
            .filter_map(|p| Some((std::fs::metadata(&p).ok()?.modified().ok()?, p)))
            .max()
            .map(|(_, p)| p)
    }
    fn read(&mut self) -> std::io::Result<News> {
        let mut file = std::fs::File::open(&self.path)?;
        file.seek(SeekFrom::Start(self.at))?;
        self.take(BufReader::new(file))
    }
    /// The lines from `at` on.
    fn take(&mut self, mut file: impl BufRead) -> std::io::Result<News> {
        let mut news = News::default();
        let mut line = Vec::new();
        loop {
            line.clear();
            let n = file.read_until(b'\n', &mut line)?;
            // A line still being written is read next time.
            if line.last() != Some(&b'\n') {
                return Ok(news);
            }
            self.at += n as u64;
            let line = String::from_utf8_lossy(&line);
            let Some((_, line)) = line.split_once("category=Download.") else {
                continue;
            };
            // Not RowsServed and the like: those are written with nothing downloading.
            if ["AssemblyProgress", "InPlace", "GatedTempStages"]
                .iter()
                .any(|w| line.starts_with(w))
            {
                news.moved |= self.slot.is_some();
            } else if let Some(rest) = line.strip_prefix("Queue.SlotClaimed ") {
                self.slot = rest
                    .split_once("download_key=")
                    .and_then(|(_, key)| key.split_whitespace().next())
                    .map(str::to_owned);
                news.moved = false;
            } else if line.starts_with("Queue.SlotLeft") {
                self.slot = None;
                news = News {
                    moved: false,
                    left: true,
                };
            }
        }
    }
}

/// Bytes in a folder and the folders under it; None: no such folder.
fn bytes(folder: &Path) -> Option<u64> {
    let mut sum = 0;
    let mut open = vec![std::fs::read_dir(folder).ok()?];
    while let Some(entries) = open.pop() {
        for entry in entries.flatten() {
            // Links are neither, so nothing outside is walked.
            match entry.file_type() {
                Ok(t) if t.is_dir() => open.extend(std::fs::read_dir(entry.path())),
                // Not the listing's size: Windows leaves that old while the file is open.
                Ok(t) if t.is_file() => {
                    sum += std::fs::metadata(entry.path()).map_or(0, |m| m.len());
                }
                _ => {}
            }
        }
    }
    Some(sum)
}

struct Row {
    from: EpicDownload,
    d: Download,
    /// Staged bytes at the last look, and when that was.
    staged: Option<(u64, Instant)>,
    /// Its staged files are being moved out: the last step.
    moving: bool,
    /// When it was last seen to move. None: it is not running.
    alive: Option<Instant>,
    /// It ran while Glass looked, so its end is news.
    ran: bool,
    /// When its launcher last wrote about it.
    told: Instant,
    ended: Option<Instant>,
}
impl Row {
    fn new(from: EpicDownload, now: Instant) -> Self {
        let first = matches!(&from.sign, EpicSign::Staging { exe, .. } if !exe.exists());
        Self {
            d: Download {
                key: format!("epic:{}", from.id),
                name: from.name.clone(),
                source: "Epic",
                done: 0,
                total: if first { from.total } else { 0 },
                speed: 0.,
                finished: false,
            },
            from,
            staged: None,
            moving: false,
            alive: None,
            ran: false,
            told: now,
            ended: None,
        }
    }
    fn moved(&mut self, now: Instant) {
        self.alive = Some(now);
        self.ran = true;
    }
    fn measure(&mut self, staged: Option<u64>, now: Instant) {
        let size = staged.unwrap_or(0);
        if let Some((before, _)) = self.staged
            && size < before
        {
            // (Before the install has begun to stage anything there is nothing to move.)
            self.moving |= self.ran;
            self.d.speed = 0.;
            if self.ran {
                self.moved(now);
            }
        } else if let Some((before, at)) = self.staged
            && size > before
        {
            self.moving = false;
            let speed = (size - before) as f64 / (now - at).as_secs_f64().max(0.5);
            self.d.speed = if self.d.speed > 0. {
                self.d.speed * 0.6 + speed * 0.4
            } else {
                speed
            };
            self.moved(now);
        }
        self.staged = staged.map(|size| (size, now));
        // Its last step moves the files out of the staging folder: no step back.
        self.d.done = self.d.done.max(size);
        if self.d.done > self.d.total {
            self.d.total = 0;
        }
    }
    fn running(&self, now: Instant) -> bool {
        let limit = match self.from.sign {
            EpicSign::Staging { .. }
                if self.moving || self.d.total > 0 && self.d.done >= self.d.total =>
            {
                MOVING
            }
            EpicSign::Staging { .. } => QUIET,
            EpicSign::Slot(_) => SILENT,
        };
        self.ended.is_none() && self.alive.is_some_and(|t| now - t < limit)
    }
    /// When to look again.
    fn next(&self, now: Instant) -> Instant {
        if let Some(ended) = self.ended {
            // Past the deadline, not on it: "Done" is kept through its 8th second.
            return ended + KEEP_DONE + Duration::from_millis(1);
        }
        let quiet = now - self.alive.map_or(self.told, |t| t.max(self.told));
        now + if self.running(now) || quiet < QUIET {
            FAST
        } else if quiet < LONG_QUIET {
            SLOW
        } else {
            IDLE
        }
    }
}

/// The old launcher's manifests and the new launcher's folder.
pub fn folders() -> (PathBuf, PathBuf) {
    let base = |name: &str| {
        std::env::var_os(name)
            .map(PathBuf::from)
            .unwrap_or_default()
    };
    (
        base("ProgramData").join(r"Epic\EpicGamesLauncher\Data\Manifests"),
        base("LOCALAPPDATA").join("com.epicgames.eglv2"),
    )
}

#[derive(Default)]
pub struct Epic {
    old: PathBuf,
    new: PathBuf,
    watches: Vec<Watch>,
    rows: BTreeMap<String, Row>,
    /// Which install each `.item` file was about.
    items: BTreeMap<PathBuf, String>,
    log: Option<Log>,
    /// The launchers' lists are to be read.
    next: Option<Instant>,
    /// The next look at what is not complete.
    look: Option<Instant>,
    held: bool,
}
impl Epic {
    /// Watches those folders and reads them at once (a download may already be running).
    /// shortcut: a launcher installed later shows after a restart, as a new Steam library does.
    pub fn open((old, new): (PathBuf, PathBuf), now: Instant) -> Self {
        let watches: Vec<_> = [&old, &new]
            .into_iter()
            .filter_map(|d| Watch::new(d))
            .collect();
        Self {
            next: (!watches.is_empty()).then_some(now),
            old,
            new,
            watches,
            ..Default::default()
        }
    }
    pub fn handles(&self) -> impl Iterator<Item = HANDLE> {
        self.watches.iter().map(|w| w.0)
    }
    /// The wait woke on `handles()[index]`: arm it again and read soon.
    pub fn woke(&mut self, index: usize, now: Instant) {
        // A folder that is gone cannot be armed: without this its handle would wake for ever.
        if self.watches.get(index).is_some_and(|w| !w.arm()) {
            self.watches.remove(index);
        }
        self.next.get_or_insert(now + SETTLE);
    }
    /// A game holds the screen: nothing is read and no timer runs; one read when it is gone.
    pub fn hold(&mut self, held: bool, now: Instant) {
        if self.held && !held {
            if !self.watches.is_empty() {
                self.next = Some(now);
            }
            // What moved during the game says nothing about now.
            self.look = None;
            self.log = None;
            for row in self.rows.values_mut() {
                row.staged = None;
            }
        }
        self.held = held;
    }
    pub fn due(&self) -> Option<Instant> {
        if self.held {
            return None;
        }
        [self.next, self.look].into_iter().flatten().min()
    }
    /// The list to show, if a read is due. `running`: whether [`LAUNCHER`] is up; asked only
    /// while something would be shown as running.
    pub fn read(&mut self, now: Instant, running: impl FnOnce() -> bool) -> Option<Vec<Download>> {
        if self.due().is_none_or(|due| due > now) {
            return None;
        }
        if self.next.is_some_and(|t| t <= now) {
            self.next = None;
            self.load(now);
        }
        if self.sample(now) {
            // It left the slot: finished or paused, its list says which.
            self.load(now);
        }
        self.rows
            .retain(|_, r| r.ended.is_none_or(|t| now - t <= KEEP_DONE));
        // Closed or killed: what it left "not complete" does not run.
        if self.rows.values().any(|r| r.running(now)) && !running() {
            for row in self.rows.values_mut() {
                row.alive = None;
            }
        }
        self.look = self.rows.values().map(|r| r.next(now)).min();
        Some(
            self.rows
                .values()
                .filter(|r| r.d.finished || r.running(now))
                .map(|r| r.d.clone())
                .collect(),
        )
    }
    /// What the launchers say now.
    fn load(&mut self, now: Instant) {
        let mut found = BTreeMap::new();
        let mut unread = Vec::new();
        for entry in std::fs::read_dir(&self.old).into_iter().flatten().flatten() {
            let path = entry.path();
            if !path
                .extension()
                .is_some_and(|x| x.eq_ignore_ascii_case("item"))
            {
                continue;
            }
            let text = std::fs::read_to_string(&path).ok();
            if let Some(d) = text.and_then(|t| games::epic_download(&t)) {
                self.items.insert(path, d.id.clone());
                found.insert(d.id.clone(), d);
            } else if let Some(id) = self.items.get(&path) {
                // Being written: what it was about is still there, and its next write wakes us.
                unread.push(id.clone());
            }
        }
        match std::fs::read_to_string(self.new.join("installations.jsonl")) {
            Ok(text) => {
                found.extend(
                    games::epic_downloads(&text)
                        .into_iter()
                        .map(|d| (d.id.clone(), d)),
                );
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            // Being written: its own close wakes the watch again.
            Err(_) => return,
        }
        // Cancelled or removed.
        self.rows
            .retain(|id, _| found.contains_key(id) || unread.contains(id));
        self.items
            .retain(|_, id| found.contains_key(id) || unread.contains(id));
        for (id, d) in found {
            if !d.complete {
                let row = self
                    .rows
                    .entry(id)
                    .or_insert_with(|| Row::new(d.clone(), now));
                if row.ended.is_some() {
                    *row = Row::new(d, now);
                } else {
                    row.told = now;
                    row.from = d;
                }
            } else if let Some(row) = self.rows.get_mut(&id)
                && row.ended.is_none()
            {
                // An update that was cancelled is complete again, at its old version.
                let arrived = row.from.version.is_none() || row.from.version == d.version;
                if row.ran && arrived {
                    row.d.finished = true;
                    row.d.done = row.d.total;
                    row.d.speed = 0.;
                    row.ended = Some(now);
                } else {
                    self.rows.remove(&id);
                }
            }
        }
    }
    /// Looks whether what is not complete moves. True: a download left the launcher's slot.
    fn sample(&mut self, now: Instant) -> bool {
        let slot = |r: &Row| r.ended.is_none() && matches!(r.from.sign, EpicSign::Slot(_));
        let mut news = News::default();
        if !self.rows.values().any(slot) {
            self.log = None;
        } else if let Some(path) = Log::newest(&self.new.join("logs")) {
            let known = self.log.as_ref().is_some_and(|l| l.path == path);
            if !known {
                self.log = Some(Log {
                    path,
                    at: 0,
                    slot: None,
                });
            }
            if let Some(log) = &mut self.log {
                news = log.read().unwrap_or_default();
            }
            // The first look at a log is about the past.
            news.moved &= known;
            news.left &= known;
        }
        let active = self.log.as_ref().and_then(|l| l.slot.as_deref());
        for row in self.rows.values_mut().filter(|r| r.ended.is_none()) {
            match &row.from.sign {
                EpicSign::Staging { folder, .. } => {
                    let staged = bytes(folder);
                    row.measure(staged, now);
                }
                EpicSign::Slot(name) if active != Some(name) => row.alive = None,
                EpicSign::Slot(_) if news.moved => row.moved(now),
                EpicSign::Slot(_) => {}
            }
        }
        news.left
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    /// Made-up launcher folders in the temp folder; never the real ones.
    struct Fake(PathBuf);
    impl Fake {
        fn new(name: &str) -> Self {
            let dir =
                std::env::temp_dir().join(format!("glass-epic-{name}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            for sub in ["old", r"new\logs", r"game\.egstore\bps"] {
                std::fs::create_dir_all(dir.join(sub)).expect("temp folder");
            }
            Self(dir)
        }
        fn open(&self, now: Instant) -> Epic {
            Epic::open((self.0.join("old"), self.0.join("new")), now)
        }
        fn write(&self, name: &str, text: impl AsRef<[u8]>) {
            std::fs::write(self.0.join(name), text).expect("write");
        }
        fn item(&self, incomplete: bool) {
            let json = serde_json::json!({
                "AppName": "Seven", "DisplayName": "Seven", "InstallSize": 1000,
                "InstallLocation": self.0.join("game"),
                "StagingLocation": self.0.join(r"game\.egstore\bps"),
                "LaunchExecutable": "seven.exe", "bIsIncompleteInstall": incomplete,
            });
            self.write(r"old\1.item", json.to_string());
        }
        fn stage(&self, bytes: usize) {
            self.write(r"game\.egstore\bps\part", vec![0; bytes]);
        }
        fn line(app: &str, complete: bool, version: &str) -> String {
            let version_field = if complete {
                "version"
            } else {
                "pendingVersion"
            };
            format!(
                "{{\"installationId\":\"{app}\",\"complete\":{complete},\"dir\":\"C:\\\\G\\\\{app}\",\"namespace\":\"n\",\"itemId\":\"i\",\"artifactId\":\"{app}\",\"{version_field}\":\"{version}\"}}\n"
            )
        }
        fn log(&self, text: &str) {
            std::fs::File::options()
                .create(true)
                .append(true)
                .open(self.0.join(r"new\logs\a.log"))
                .and_then(|mut f| f.write_all(text.as_bytes()))
                .expect("log");
        }
    }
    impl Drop for Fake {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }
    impl Epic {
        /// With the launcher up.
        fn look(&mut self, now: Instant) -> Option<Vec<Download>> {
            self.read(now, || true)
        }
    }
    fn claimed(app: &str) -> String {
        format!("t DEBUG q: category=Download.Queue.SlotClaimed download_key=game:n:i:{app}\n")
    }
    const PROGRESS: &str = "t DEBUG a: progress category=Download.AssemblyProgress file_count=1\n";
    const LEFT: &str = "t DEBUG q: category=Download.Queue.SlotLeft download_key=game:n:i:Seven\n";
    fn s(n: u64) -> Duration {
        Duration::from_secs(n)
    }
    /// A folder changed: what its wake does, and the read 2 s later.
    fn after(e: &mut Epic, at: Instant) -> Vec<Download> {
        e.woke(0, at);
        e.look(at + SETTLE).expect("a read")
    }

    #[test]
    fn a_fresh_install_shows_its_share_then_done_then_leaves() {
        let f = Fake::new("fresh");
        f.item(true);
        f.stage(100);
        let t = Instant::now();
        let mut e = f.open(t);
        assert!(
            e.look(t).expect("first look").is_empty(),
            "one look proves nothing"
        );
        assert_eq!(e.due(), Some(t + FAST));
        assert!(e.look(t + s(1)).is_none(), "not before 2 s");
        f.stage(500);
        let rows = e.look(t + s(2)).expect("second look");
        assert_eq!(rows.len(), 1);
        assert!(rows[0].key == "epic:Seven" && rows[0].name == "Seven");
        assert!(rows[0].source == "Epic" && !rows[0].finished);
        assert_eq!((rows[0].done, rows[0].total), (500, 1000));
        assert!((rows[0].speed - 200.).abs() < 1., "{}", rows[0].speed);
        // The last step empties the staging folder: no step back, still there.
        f.stage(0);
        assert_eq!(e.look(t + s(4)).expect("look")[0].done, 500);
        // It then checks them for two minutes and nothing grows.
        let rows = e.look(t + s(124)).expect("look");
        assert!(rows.len() == 1 && !rows[0].finished, "the last step");
        f.item(false);
        let rows = after(&mut e, t + s(126));
        assert!(rows[0].finished && rows[0].done == 1000);
        assert!(e.look(t + s(136)).is_none(), "Done stays 8 s");
        let gone = e.due().expect("Done leaves");
        assert!(e.look(gone).expect("expiry").is_empty());
        assert_eq!(e.due(), None, "nothing not complete: no timer");
    }
    #[test]
    fn an_update_in_a_staging_folder_shows_no_number() {
        let f = Fake::new("update");
        f.write(r"game\seven.exe", "");
        f.item(true);
        f.stage(100);
        let t = Instant::now();
        let mut e = f.open(t);
        e.look(t);
        f.stage(500);
        let rows = e.look(t + s(2)).expect("look");
        assert_eq!((rows.len(), rows[0].fraction()), (1, None));
        // A first install that stages more than its size has no honest share either.
        std::fs::remove_file(f.0.join(r"game\seven.exe")).expect("remove");
        let mut e = f.open(t);
        e.look(t);
        f.stage(1500);
        assert_eq!(e.look(t + s(2)).expect("look")[0].fraction(), None);
    }
    #[test]
    fn a_paused_install_leaves_is_looked_at_rarely_and_returns() {
        let f = Fake::new("paused");
        f.item(true);
        f.stage(100);
        let t = Instant::now();
        let mut e = f.open(t);
        // Never grows: never shown, and soon looked at rarely.
        for n in 0..15 {
            assert!(e.look(t + s(n * 2)).expect("look").is_empty());
        }
        assert!(e.look(t + s(30)).expect("look").is_empty());
        assert_eq!(e.due(), Some(t + s(30) + SLOW));
        f.stage(200);
        assert_eq!(e.look(t + s(42)).expect("look").len(), 1);
        assert!(e.look(t + s(72)).expect("look").is_empty(), "paused");
        assert!(e.look(t + s(900)).expect("look").is_empty());
        assert_eq!(e.due(), Some(t + s(900) + IDLE));
        f.stage(300);
        assert_eq!(e.look(t + s(960)).expect("look").len(), 1);
        std::fs::remove_file(f.0.join(r"old\1.item")).expect("cancelled");
        assert!(after(&mut e, t + s(961)).is_empty(), "cancelled");
        assert_eq!(e.due(), None);
    }
    #[test]
    fn the_new_launchers_update_runs_only_while_its_log_moves() {
        let f = Fake::new("slot");
        let list = r"new\installations.jsonl";
        // Both are not complete; only one holds the slot.
        let both = Fake::line("Eight", false, "2") + &Fake::line("Seven", false, "2");
        f.write(list, &both);
        f.log(&(claimed("Seven") + PROGRESS));
        let t = Instant::now();
        let mut e = f.open(t);
        assert!(e.look(t).expect("look").is_empty(), "lines from the past");
        assert!(e.look(t + s(2)).expect("look").is_empty(), "no new line");
        // Half a line counts once it is whole.
        let (a, b) = PROGRESS.split_at(PROGRESS.len() - 3);
        f.log(a);
        assert!(e.look(t + s(4)).expect("look").is_empty());
        f.log(b);
        let rows = e.look(t + s(6)).expect("look");
        assert_eq!(rows.len(), 1);
        assert!(rows[0].key == "epic:Seven" && rows[0].source == "Epic");
        assert_eq!((rows[0].fraction(), rows[0].done), (None, 0));
        // A long last step: no progress lines, but lines about the files put in place.
        let mut at = 6;
        for word in ["InPlaceWaitSummary", "GatedTempStages", "InPlaceSwapBatch"].repeat(3) {
            f.log(&format!("t DEBUG a: x category=Download.{word} n=1\n"));
            at += 40;
            assert_eq!(e.look(t + s(at)).expect("look").len(), 1, "{word}");
        }
        assert!(at > 180);
        // Lines it writes with nothing downloading say nothing.
        f.log("t DEBUG a: x category=Download.RowsServed count=0\n");
        let quiet = t + s(at) + SILENT;
        assert!(e.look(quiet).expect("look").is_empty(), "it hangs");
        let t = quiet - s(138);
        f.log(PROGRESS);
        assert_eq!(e.look(t + s(150)).expect("look").len(), 1);
        // Paused: gone at once.
        f.log(LEFT);
        assert!(e.look(t + s(152)).expect("look").is_empty());
        f.log(&(claimed("Seven") + PROGRESS));
        assert_eq!(e.look(t + s(154)).expect("look").len(), 1);
        // Finished: the log says so and the list is read in the same look.
        f.write(list, both + &Fake::line("Seven", true, "2"));
        f.log(&(PROGRESS.to_owned() + LEFT));
        let rows = e.look(t + s(156)).expect("look");
        assert!(rows.len() == 1 && rows[0].finished);
    }
    #[test]
    fn a_cancelled_update_is_not_done_and_a_crashed_launcher_lets_go() {
        let f = Fake::new("cancel");
        let list = r"new\installations.jsonl";
        let busy = Fake::line("Seven", false, "2");
        f.write(list, &busy);
        f.log(&claimed("Seven"));
        let t = Instant::now();
        let mut e = f.open(t);
        e.look(t);
        f.log(PROGRESS);
        assert_eq!(e.look(t + s(2)).expect("look").len(), 1);
        // Killed: its log stops with the slot still held. Gone at the next look, 2 s later.
        assert_eq!(e.due(), Some(t + s(4)));
        let gone = e.read(t + s(4), || false).expect("look");
        assert!(gone.is_empty(), "killed");
        assert!(e.look(t + s(6)).expect("look").is_empty(), "and stays away");
        f.log(PROGRESS);
        assert_eq!(e.look(t + s(400)).expect("look").len(), 1);
        // The launcher started again: a new log, where nothing holds the slot.
        let later = std::time::SystemTime::now() + s(60);
        f.write(r"new\logs\b.log", "");
        std::fs::File::options()
            .write(true)
            .open(f.0.join(r"new\logs\b.log"))
            .and_then(|file| file.set_modified(later))
            .expect("time");
        assert!(e.look(t + s(402)).expect("look").is_empty(), "restarted");
        f.write(list, busy + &Fake::line("Seven", true, "1"));
        assert!(
            after(&mut e, t + s(403)).is_empty(),
            "back at the old version"
        );
        assert_eq!(e.due(), None);
    }
    #[test]
    fn an_item_that_is_being_written_is_not_cancelled() {
        let f = Fake::new("torn");
        f.item(true);
        f.stage(100);
        let t = Instant::now();
        let mut e = f.open(t);
        e.look(t);
        f.stage(200);
        assert_eq!(e.look(t + s(2)).expect("look").len(), 1);
        f.write(r"old\1.item", "{\"AppName\":\"Sev");
        assert_eq!(after(&mut e, t + s(3)).len(), 1, "half a file");
        f.item(false);
        assert!(after(&mut e, t + s(7))[0].finished, "its end is news");
        // One that is gone is cancelled, whatever else cannot be read.
        f.item(true);
        f.write(r"old\2.item", "{");
        assert!(after(&mut e, t + s(20)).is_empty());
        std::fs::remove_file(f.0.join(r"old\1.item")).expect("cancelled");
        after(&mut e, t + s(23));
        assert!(e.rows.is_empty() && e.items.is_empty() && e.due().is_none());
    }
    #[test]
    fn no_launcher_and_junk_show_nothing_and_never_poll() {
        let t = Instant::now();
        let nowhere = std::env::temp_dir().join("glass-epic-not-there");
        let mut e = Epic::open((nowhere.clone(), nowhere), t);
        assert!(e.handles().next().is_none() && e.due().is_none() && e.look(t).is_none());
        let f = Fake::new("junk");
        f.write(r"old\1.item", "{\"AppName\":");
        f.write(r"old\2.item", [0xff, 0xfe, 0]);
        f.write(r"old\3.item", "[]");
        f.write(
            r"new\installations.jsonl",
            "{\nnull\n{\"complete\":false}\n",
        );
        let mut e = f.open(t);
        assert!(e.look(t).expect("look").is_empty());
        assert_eq!(e.due(), None);
        // A finished install that never ran here: no Done, no timer.
        f.item(true);
        assert!(after(&mut e, t).is_empty());
        f.item(false);
        assert!(after(&mut e, t + s(4)).is_empty());
        assert_eq!(e.due(), None);
    }
    #[test]
    fn a_game_holding_the_screen_means_no_look_and_no_timer() {
        let f = Fake::new("game");
        f.item(true);
        f.stage(100);
        let t = Instant::now();
        let mut e = f.open(t);
        e.look(t);
        e.hold(true, t);
        e.woke(0, t);
        assert!(e.due().is_none() && e.look(t + s(600)).is_none());
        f.stage(200);
        let back = t + s(700);
        e.hold(false, back);
        assert_eq!(e.due(), Some(back), "read once on release");
        // It grew during the game: that does not say it runs now.
        assert!(e.look(back).expect("look").is_empty());
        f.stage(300);
        assert_eq!(e.look(back + s(2)).expect("look").len(), 1);
    }
    /// The new launcher's log is read from its start again: what it wrote during the game is
    /// the past.
    #[test]
    fn what_the_log_said_during_a_game_is_no_news() {
        let f = Fake::new("game-log");
        f.write(r"new\installations.jsonl", Fake::line("Seven", false, "2"));
        f.log(&claimed("Seven"));
        let t = Instant::now();
        let mut e = f.open(t);
        e.look(t);
        f.log(PROGRESS);
        assert_eq!(e.look(t + s(2)).expect("look").len(), 1);
        e.hold(true, t + s(3));
        f.log(PROGRESS);
        let back = t + s(700);
        e.hold(false, back);
        assert!(e.look(back).expect("look").is_empty(), "the past");
        assert!(e.look(back + s(2)).expect("look").is_empty(), "no new line");
        f.log(PROGRESS);
        assert_eq!(e.look(back + s(4)).expect("look").len(), 1);
    }
    #[test]
    fn windows_reports_a_change_and_a_folder_that_is_gone_goes_quiet() {
        use windows::Win32::{Foundation::WAIT_OBJECT_0, System::Threading::WaitForSingleObject};
        let f = Fake::new("watch");
        f.item(true);
        let t = Instant::now();
        let mut e = f.open(t);
        assert_eq!(e.handles().count(), 2);
        e.look(t);
        // SAFETY: the watch holds the handle for this bounded wait.
        let fired = |e: &Epic, ms| unsafe {
            WaitForSingleObject(e.handles().next().expect("watch"), ms) == WAIT_OBJECT_0
        };
        for _ in 0..2 {
            f.item(false);
            assert!(fired(&e, 2000));
            // One write can report twice.
            while fired(&e, 100) {
                e.woke(0, t);
            }
        }
        assert_eq!(e.next, Some(t + SETTLE));
        std::fs::remove_dir_all(f.0.join("old")).expect("launcher removed");
        for _ in 0..10 {
            if e.handles().count() == 2 && fired(&e, 200) {
                e.woke(0, t);
            }
        }
        assert!(
            e.handles().count() == 1 || !fired(&e, 200),
            "no endless wake"
        );
    }
    /// Run by hand: this PC's own launcher logs through the reader; prints counts only.
    #[test]
    #[ignore = "reads the real Epic launcher's logs"]
    fn real_epic_logs() {
        let logs = folders().1.join("logs");
        let (mut updates, mut moved) = (0, 0);
        for entry in std::fs::read_dir(logs).expect("new launcher").flatten() {
            let text = std::fs::read(entry.path()).expect("log");
            let mut log = Log {
                path: entry.path(),
                at: 0,
                slot: None,
            };
            // As the launcher wrote it: a piece at a time.
            for end in (0..text.len()).step_by(64 * 1024).chain([text.len()]) {
                let news = log
                    .take(&text[(log.at as usize).min(end)..end])
                    .expect("read");
                updates += u32::from(news.left);
                moved += u32::from(news.moved);
            }
            assert!(log.slot.is_none(), "nothing downloads now");
        }
        println!("updates {updates}, looks that moved {moved}");
        assert!(updates > 0 && moved > updates);
    }
}
