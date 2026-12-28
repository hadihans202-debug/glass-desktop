//! Browser downloads (V1 Downloads.cs, browser part): Chrome/Edge `.crdownload` and Firefox
//! `.part` files in the Downloads folder. A directory watch (names only) notices them; while
//! one is in progress its size is read every 2 s (V1's fast rate), a stalled one every 12 s.
//! Steam's are in launchers.rs, Epic's in ../epic.rs. Store and FDM downloads are not read
//! (shortcut: port the V1 parsers in Downloads.cs if the owner wants them).
//! Which browser holds a partial file is asked of Windows' Restart Manager (a list of the
//! processes using it; nothing is ever shut down), so the Dock shows its bar under that one only.
use super::Download;
use std::{
    collections::HashMap,
    os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle},
    path::{Path, PathBuf},
    time::{Duration, Instant, SystemTime},
};
use windows::{
    Win32::{
        Foundation::*,
        Storage::FileSystem::*,
        System::{
            Com::CoTaskMemFree,
            IO::*,
            Threading::{CreateEventW, ResetEvent},
        },
        UI::Shell::*,
    },
    core::HSTRING,
};

const FAST: Duration = Duration::from_secs(2);
const SLOW: Duration = Duration::from_secs(12);
/// The look-up rate for a download nobody has written to for ten minutes (paused).
const IDLE: Duration = Duration::from_secs(60);
const STALL: Duration = Duration::from_secs(30);
/// A file that has not grown for this long shows no speed (it stays listed until `STALL`).
const RESTS: Duration = Duration::from_secs(4);
pub(super) const KEEP_DONE: Duration = Duration::from_secs(8);
/// A partial file nobody writes: looked at rarely after this, given up after a day.
const QUIET: Duration = Duration::from_secs(600);
const ABANDONED: Duration = Duration::from_secs(86_400);

pub(super) fn partial(path: &str) -> bool {
    let l = path.to_ascii_lowercase();
    l.ends_with(".crdownload") || l.ends_with(".part")
}
/// "a.zip.crdownload" -> "a.zip"
pub(super) fn final_name(part: &str) -> &str {
    part.rfind('.').map_or(part, |i| &part[..i])
}
fn file_name(path: &str) -> String {
    path.rsplit(['\\', '/']).next().unwrap_or(path).into()
}
/// Chromium can allocate a random staging file before it knows the final name.
/// Only replace its generated label, never the lookup key or a completed filename.
fn pending_name(path: &str) -> String {
    let name = file_name(final_name(path));
    if path.to_ascii_lowercase().ends_with(".crdownload")
        && name.split_once(' ').is_some_and(|(prefix, id)| {
            prefix.eq_ignore_ascii_case("unconfirmed")
                && !id.is_empty()
                && id.bytes().all(|ch| ch.is_ascii_digit())
        })
    {
        return "Downloading…".into();
    }
    name
}
/// V1 Downloads.Size: "1.5 KB", "120 MB".
pub fn size(bytes: f64) -> String {
    const UNITS: [&str; 5] = ["B", "KB", "MB", "GB", "TB"];
    let (mut b, mut k) = (bytes, 0);
    while b >= 1000. && k < UNITS.len() - 1 {
        b /= 1024.;
        k += 1
    }
    let n = if b >= 100. || k == 0 {
        format!("{b:.0}")
    } else {
        let s = format!("{b:.1}");
        s.strip_suffix(".0").map_or(s.clone(), String::from)
    };
    format!("{n} {}", UNITS[k])
}
/// V1 Downloads.Eta.
pub fn eta(t: Duration) -> String {
    let s = t.as_secs_f64();
    if s < 60. {
        "less than a minute left".into()
    } else if s < 3600. {
        format!("{} min left", (s / 60.).ceil() as u64)
    } else {
        format!(
            "{} h {} min left",
            t.as_secs() / 3600,
            t.as_secs() % 3600 / 60
        )
    }
}

#[derive(Clone)]
pub(super) struct Item {
    /// Its own number in this process: the file's name changes while it is downloaded.
    id: u64,
    pub(super) d: Download,
    pub(super) alive: Instant,
    moved: Option<Instant>,
    pub(super) ended: Option<Instant>,
    stamp: Option<SystemTime>,
    /// The browser that holds the partial file, and how often that was asked.
    program: Option<&'static str>,
    asked: u8,
}
impl Item {
    pub(super) fn new(part: &str, now: Instant) -> Self {
        static MADE: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        Self {
            id: MADE.fetch_add(1, std::sync::atomic::Ordering::Relaxed),
            d: Download {
                key: part.into(),
                name: pending_name(part),
                source: if part.to_ascii_lowercase().ends_with(".part") {
                    "Firefox"
                } else {
                    "Browser"
                },
                done: 0,
                total: 0,
                speed: 0.,
                finished: false,
            },
            alive: now,
            moved: None,
            ended: None,
            stamp: None,
            program: None,
            asked: 0,
        }
    }
    /// The bytes so far: speed (smoothed) from the growth since the last change.
    pub(super) fn sample(&mut self, done: u64, now: Instant) {
        if let Some(moved) = self.moved
            && done > self.d.done
        {
            let dt = (now - moved).as_secs_f64().max(0.5);
            let inst = (done - self.d.done) as f64 / dt;
            self.d.speed = if self.d.speed > 0. {
                self.d.speed * 0.6 + inst * 0.4
            } else {
                inst
            };
            self.alive = now;
        }
        if self.moved.is_none() || done != self.d.done {
            self.d.done = done;
            self.moved = Some(now);
        }
        if self.moved.is_some_and(|m| now - m > STALL) {
            self.d.speed = 0.
        }
    }
    fn finish(&mut self, path: &str, total: Option<u64>, now: Instant) {
        self.d.finished = true;
        self.d.key = path.into();
        self.d.name = file_name(path);
        self.d.speed = 0.;
        self.ended = Some(now);
        if let Some(t) = total {
            self.d.total = t
        }
        if self.d.total > 0 {
            self.d.done = self.d.total
        }
    }
    fn visible(&self, now: Instant) -> bool {
        self.d.finished || now - self.alive < STALL
    }
}

/// What the browser did to a file name (from the directory watch).
#[derive(Debug, PartialEq)]
pub(super) enum Change {
    Added(String),
    Renamed(String, String),
}
impl Change {
    /// A download began, got its name or ended.
    fn partial(&self) -> bool {
        match self {
            Self::Added(p) => partial(p),
            Self::Renamed(old, new) => partial(old) || partial(new),
        }
    }
}

#[derive(Default)]
pub(super) struct State {
    items: HashMap<String, Item>,
}
impl State {
    pub(super) fn apply(&mut self, c: Change, now: Instant, size: impl Fn(&str) -> Option<u64>) {
        match c {
            Change::Added(p) if partial(&p) => {
                self.items
                    .entry(p.clone())
                    .or_insert_with(|| Item::new(&p, now));
            }
            Change::Added(_) => {}
            // Browsers finish by renaming the partial file to its real name.
            Change::Renamed(old, new) => {
                let (was, is) = (partial(&old), partial(&new));
                if !was && !is {
                    return;
                }
                let mut i = self
                    .items
                    .remove(&old)
                    .unwrap_or_else(|| Item::new(if was { &old } else { &new }, now));
                if is {
                    i.d.key = new.clone();
                    i.d.name = pending_name(&new);
                    i.alive = now;
                } else {
                    i.finish(&new, size(&new), now)
                }
                self.items.insert(i.d.key.clone(), i);
            }
        }
    }
    /// Sizes of the partial files; a file gone without a rename we saw finished if its real
    /// file is there, else it was cancelled.
    pub(super) fn sample(
        &mut self,
        now: Instant,
        stat: impl Fn(&str) -> Option<(u64, SystemTime)>,
        exists: impl Fn(&str) -> bool,
    ) {
        let keys: Vec<String> = self
            .items
            .iter()
            .filter(|(_, i)| !i.d.finished)
            .map(|(k, _)| k.clone())
            .collect();
        for k in keys {
            let Some(mut i) = self.items.remove(&k) else {
                continue;
            };
            if let Some((len, stamp)) = stat(&k) {
                i.sample(len, now);
                // Here, not in `Item::sample`: Steam's reports come further apart.
                if i.moved.is_some_and(|m| now - m >= RESTS) {
                    i.d.speed = 0.;
                }
                if i.stamp != Some(stamp) {
                    if i.stamp.is_some() {
                        i.alive = now
                    }
                    i.stamp = Some(stamp)
                }
            } else {
                let real = final_name(&k).to_string();
                if exists(&real) && now - i.alive < STALL {
                    i.finish(&real, None, now)
                } else {
                    continue;
                }
            }
            self.items.insert(i.d.key.clone(), i);
        }
        // Done and shown; or a partial file nobody is writing (an abandoned download).
        self.items.retain(|_, i| match i.ended {
            Some(t) => now - t <= KEEP_DONE,
            None => now - i.alive <= ABANDONED,
        });
    }
    /// Asks who holds each running download that nobody is known to hold: on its first read,
    /// and twice more if that found none.
    fn find_owners(&mut self, owner: impl Fn(&str) -> Option<&'static str>) {
        let unknown = self
            .items
            .values_mut()
            .filter(|i| !i.d.finished && i.program.is_none() && i.asked < 3);
        for i in unknown {
            i.asked += 1;
            i.program = owner(&i.d.key);
        }
    }
    pub(super) fn program(&self, key: &str) -> Option<&'static str> {
        self.items.get(key)?.program
    }
    /// Finished ones first (newest first), then the biggest.
    pub(super) fn list(&self, now: Instant) -> Vec<Download> {
        let mut v: Vec<&Item> = self.items.values().filter(|i| i.visible(now)).collect();
        v.sort_by_key(|i| {
            (
                std::cmp::Reverse(i.d.finished),
                std::cmp::Reverse(i.ended),
                std::cmp::Reverse(i.d.total.max(i.d.done)),
            )
        });
        v.into_iter().map(|i| i.d.clone()).collect()
    }
    /// Each download `list` shows: its number, and whether it has finished (when_done.rs).
    pub(super) fn work(&self, now: Instant) -> Vec<(u64, bool)> {
        let shown = self.items.values().filter(|i| i.visible(now));
        let mut v: Vec<_> = shown.map(|i| (i.id, i.d.finished)).collect();
        v.sort_unstable();
        v
    }
    /// Partial files that are known but hidden: paused less than ten minutes ago.
    pub(super) fn quiet(&self, now: Instant) -> Vec<u64> {
        let hidden = self
            .items
            .values()
            .filter(|i| !i.d.finished && !i.visible(now) && now - i.alive <= QUIET);
        let mut v: Vec<_> = hidden.map(|i| i.id).collect();
        v.sort_unstable();
        v
    }
    pub(super) fn wait(&self, now: Instant) -> Option<Duration> {
        if self.items.values().any(|i| i.visible(now)) {
            Some(FAST)
        } else if self.items.values().any(|i| now - i.alive <= QUIET) {
            Some(SLOW)
        } else if !self.items.is_empty() {
            Some(IDLE)
        } else {
            None
        }
    }
}

fn known_downloads() -> Option<PathBuf> {
    // SAFETY: the shell returns a terminated string allocated by COM, freed here.
    unsafe {
        let p = SHGetKnownFolderPath(&FOLDERID_Downloads, KF_FLAG_DEFAULT, None).ok()?;
        let path = p.to_string();
        CoTaskMemFree(Some(p.0.cast()));
        path.ok().map(PathBuf::from)
    }
}

/// An overlapped ReadDirectoryChangesW on one folder.
pub(super) struct Watch {
    dir: PathBuf,
    subtree: bool,
    filter: FILE_NOTIFY_CHANGE,
    handle: OwnedHandle,
    pub(super) event: OwnedHandle,
    overlapped: Box<OVERLAPPED>,
    buffer: Box<[u32; 4096]>,
}
impl Watch {
    /// The Downloads folder: the whole tree, names only.
    fn new(dir: PathBuf) -> Option<Self> {
        Self::with(dir, true, FILE_NOTIFY_CHANGE_FILE_NAME)
    }
    pub(super) fn with(dir: PathBuf, subtree: bool, filter: FILE_NOTIFY_CHANGE) -> Option<Self> {
        // SAFETY: an owned directory handle and an owned manual-reset event.
        let (handle, event) = unsafe {
            let h = CreateFileW(
                &HSTRING::from(dir.as_path()),
                FILE_LIST_DIRECTORY.0,
                FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
                None,
                OPEN_EXISTING,
                FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OVERLAPPED,
                None,
            )
            .ok()?;
            let handle = OwnedHandle::from_raw_handle(h.0);
            let e = CreateEventW(None, true, false, None).ok()?;
            (handle, OwnedHandle::from_raw_handle(e.0))
        };
        let mut w = Self {
            dir,
            subtree,
            filter,
            handle,
            event,
            overlapped: Box::default(),
            buffer: Box::new([0; 4096]),
        };
        w.arm().then_some(w)
    }
    fn arm(&mut self) -> bool {
        // SAFETY: our own manual-reset event.
        unsafe {
            let _ = ResetEvent(HANDLE(self.event.as_raw_handle()));
        }
        *self.overlapped = OVERLAPPED {
            hEvent: HANDLE(self.event.as_raw_handle()),
            ..Default::default()
        };
        // SAFETY: the buffer and OVERLAPPED are boxed and outlive the request (cancelled in Drop).
        unsafe {
            ReadDirectoryChangesW(
                HANDLE(self.handle.as_raw_handle()),
                self.buffer.as_mut_ptr().cast(),
                (self.buffer.len() * 4) as u32,
                self.subtree,
                self.filter,
                None,
                Some(&mut *self.overlapped),
                None,
            )
            .is_ok()
        }
    }
    pub(super) fn take(&mut self) -> Vec<Change> {
        let mut got = 0u32;
        // SAFETY: the request armed on this handle; no wait (the event already fired).
        let ok = unsafe {
            GetOverlappedResult(
                HANDLE(self.handle.as_raw_handle()),
                &*self.overlapped,
                &mut got,
                false,
            )
            .is_ok()
        };
        let mut out = vec![];
        if ok {
            // SAFETY: the system wrote `got` bytes of FILE_NOTIFY_INFORMATION records.
            let bytes = unsafe {
                std::slice::from_raw_parts(self.buffer.as_ptr().cast::<u8>(), got as usize)
            };
            out = parse(bytes, &self.dir);
        }
        self.arm();
        out
    }
}
impl Drop for Watch {
    fn drop(&mut self) {
        // SAFETY: cancel our own request and wait for it before the buffer is freed.
        unsafe {
            let h = HANDLE(self.handle.as_raw_handle());
            if CancelIoEx(h, Some(&*self.overlapped)).is_ok() {
                let mut n = 0;
                let _ = GetOverlappedResult(h, &*self.overlapped, &mut n, true);
            }
        }
    }
}
/// FILE_NOTIFY_INFORMATION records -> added / renamed full paths.
pub(super) fn parse(bytes: &[u8], dir: &Path) -> Vec<Change> {
    let mut out = vec![];
    let mut at = 0usize;
    let mut old: Option<String> = None;
    let u32_at = |i: usize| {
        bytes
            .get(i..i + 4)
            .map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
    };
    while let (Some(next), Some(action), Some(len)) = (u32_at(at), u32_at(at + 4), u32_at(at + 8)) {
        let Some(raw) = bytes.get(at + 12..at + 12 + len as usize) else {
            break;
        };
        let wide: Vec<u16> = raw
            .as_chunks::<2>()
            .0
            .iter()
            .map(|&c| u16::from_le_bytes(c))
            .collect();
        let path = dir
            .join(String::from_utf16_lossy(&wide))
            .to_string_lossy()
            .into_owned();
        match FILE_ACTION(action) {
            FILE_ACTION_ADDED => out.push(Change::Added(path)),
            FILE_ACTION_RENAMED_OLD_NAME => old = Some(path),
            FILE_ACTION_RENAMED_NEW_NAME => {
                if let Some(o) = old.take() {
                    out.push(Change::Renamed(o, path))
                }
            }
            _ => {}
        }
        if next == 0 {
            break;
        }
        at += next as usize;
    }
    out
}

/// The browsers downloads are read from, by their program's name.
const BROWSERS: [&str; 9] = [
    "chrome", "msedge", "brave", "opera", "vivaldi", "arc", "chromium", "thorium", "firefox",
];
/// The programs a download mark's `source` stands for: one browser when Windows told which, else
/// every one of its kind. Empty for Steam and Epic.
pub fn browsers(source: &str) -> &'static [&'static str] {
    match source {
        "Browser" => &BROWSERS[..8],
        "Firefox" => &BROWSERS[8..],
        one => match BROWSERS.iter().position(|b| *b == one) {
            Some(i) => &BROWSERS[i..=i],
            None => &[],
        },
    }
}
fn browser(exe: &str) -> Option<&'static str> {
    let stem = Path::new(exe).file_stem()?.to_str()?;
    BROWSERS.into_iter().find(|b| stem.eq_ignore_ascii_case(b))
}
/// The processes that have `file` open (Restart Manager). Only asked, never shut down.
fn holders(file: &str) -> Vec<u32> {
    use windows::{
        Win32::System::RestartManager::*,
        core::{PCWSTR, PWSTR},
    };
    let mut session = 0;
    let mut key = [0u16; CCH_RM_SESSION_KEY as usize + 1];
    // SAFETY: the session is ended before return; the name and the buffers outlive each call.
    unsafe {
        if RmStartSession(&mut session, None, PWSTR(key.as_mut_ptr())) != ERROR_SUCCESS {
            return Vec::new();
        }
        let name = HSTRING::from(file);
        let files = [PCWSTR(name.as_ptr())];
        let mut found = Vec::new();
        if RmRegisterResources(session, Some(&files), None, None) == ERROR_SUCCESS {
            let mut apps = [RM_PROCESS_INFO::default(); 16];
            let (mut needed, mut count, mut reasons) = (0, apps.len() as u32, 0);
            let listed = RmGetList(
                session,
                &mut needed,
                &mut count,
                Some(apps.as_mut_ptr()),
                &mut reasons,
            );
            if listed == ERROR_SUCCESS {
                found = apps[..(count as usize).min(apps.len())]
                    .iter()
                    .map(|a| a.Process.dwProcessId)
                    .collect();
            }
        }
        let _ = RmEndSession(session);
        found
    }
}
/// The browser that holds `file`; an antivirus or anything else reading it is passed over.
fn owner(file: &str) -> Option<&'static str> {
    holders(file)
        .into_iter()
        .find_map(|pid| browser(&crate::desktop::process_file(pid).ok()?))
}

pub(super) struct Downloads {
    watch: Option<Watch>,
    state: State,
    next: Option<Instant>,
}
impl Downloads {
    pub(super) fn new() -> Self {
        let now = Instant::now();
        let mut state = State::default();
        let dir = known_downloads();
        // Already downloading when Glass started: partial files written in the last minute.
        if let Some(entries) = dir.as_ref().and_then(|d| std::fs::read_dir(d).ok()) {
            for e in entries.flatten() {
                let p = e.path().to_string_lossy().into_owned();
                let recent = e
                    .metadata()
                    .and_then(|m| m.modified())
                    .is_ok_and(|t| t.elapsed().is_ok_and(|a| a < Duration::from_secs(60)));
                if partial(&p) && recent {
                    state.apply(Change::Added(p), now, |_| None)
                }
            }
        }
        let next = state.wait(now).map(|_| now);
        Self {
            watch: dir.and_then(Watch::new),
            state,
            next,
        }
    }
    /// The browser a listed download belongs to, when known.
    pub(super) fn program(&self, key: &str) -> Option<&'static str> {
        self.state.program(key)
    }
    pub(super) fn handle(&self) -> Option<HANDLE> {
        self.watch.as_ref().map(|w| HANDLE(w.event.as_raw_handle()))
    }
    pub(super) fn due(&self) -> Option<Instant> {
        self.next
    }
    /// The folder's event fired: takes what changed. True when a download is among it; any other
    /// file (a build, an archive being unpacked) is nothing to anyone here.
    pub(super) fn noticed(&mut self, now: Instant) -> bool {
        let mut mine = false;
        for c in self.watch.as_mut().map(Watch::take).unwrap_or_default() {
            if c.partial() {
                mine = true;
                self.state
                    .apply(c, now, |p| std::fs::metadata(p).ok().map(|m| m.len()))
            }
        }
        mine
    }
    pub(super) fn read(&mut self, now: Instant) -> (Vec<Download>, Vec<(u64, bool)>, Vec<u64>) {
        self.state.sample(
            now,
            |p| {
                let m = std::fs::metadata(p).ok()?;
                Some((m.len(), m.modified().ok()?))
            },
            |p| Path::new(p).is_file(),
        );
        self.state.find_owners(owner);
        self.next = self.state.wait(now).map(|d| now + d);
        (
            self.state.list(now),
            self.state.work(now),
            self.state.quiet(now),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn names_text_and_speed() {
        assert!(partial(r"C:\d\a.zip.crdownload") && partial(r"C:\d\b.iso.part"));
        assert!(!partial(r"C:\d\a.zip"));
        assert_eq!(final_name(r"C:\d\a.zip.crdownload"), r"C:\d\a.zip");
        assert_eq!(size(1536.), "1.5 KB");
        assert_eq!(size(120. * 1048576.), "120 MB");
        assert_eq!(size(512.), "512 B");
        assert_eq!(eta(Duration::from_secs(30)), "less than a minute left");
        assert_eq!(eta(Duration::from_secs(61)), "2 min left");
        assert_eq!(eta(Duration::from_secs(3700)), "1 h 1 min left");
        let t0 = Instant::now();
        let mut i = Item::new(r"C:\d\a.zip.crdownload", t0);
        i.sample(0, t0);
        i.sample(2000, t0 + Duration::from_secs(2));
        assert!((i.d.speed - 1000.).abs() < 1.);
        assert_eq!(i.alive, t0 + Duration::from_secs(2));
    }
    #[test]
    fn windows_reports_staged_chrome_renames() -> std::io::Result<()> {
        use windows::Win32::System::Threading::WaitForSingleObject;
        let dir = std::env::temp_dir().join(format!("glass-download-proof-{}", std::process::id()));
        std::fs::create_dir(&dir)?;
        let mut feed = Downloads {
            watch: Watch::new(dir.clone()),
            state: State::default(),
            next: None,
        };
        let mut first = None;
        let mut expect = |name: &str, finished| {
            let event = feed.handle().expect("directory watch");
            // SAFETY: our watcher holds the event for this bounded wait.
            assert_eq!(unsafe { WaitForSingleObject(event, 2000) }, WAIT_OBJECT_0);
            assert!(feed.noticed(Instant::now()));
            let (rows, work, _) = feed.read(Instant::now());
            assert_eq!(rows.len(), 1);
            assert!(rows[0].name == name && rows[0].finished == finished);
            // The same download through all its names.
            assert_eq!(work[0], (*first.get_or_insert(work[0].0), finished));
        };
        let staged = dir.join("Unconfirmed 4826.crdownload");
        let named = dir.join("sample.zip.crdownload");
        let done = dir.join("sample.zip");
        std::fs::write(&staged, b"proof")?;
        expect("Downloading…", false);
        std::fs::rename(&staged, &named)?;
        expect("sample.zip", false);
        std::fs::rename(&named, &done)?;
        expect("sample.zip", true);
        // Any other file in the folder is no news.
        let other = dir.join("notes.txt");
        std::fs::write(&other, b"proof")?;
        let event = feed.handle().expect("directory watch");
        // SAFETY: as above.
        assert_eq!(unsafe { WaitForSingleObject(event, 2000) }, WAIT_OBJECT_0);
        assert!(!feed.noticed(Instant::now()));
        drop(feed);
        std::fs::remove_file(other)?;
        std::fs::remove_file(done)?;
        std::fs::remove_dir(dir)
    }
    #[test]
    fn a_download_that_rests_shows_no_speed() {
        let t = Instant::now();
        let at = |secs| t + Duration::from_secs(secs);
        let mut st = State::default();
        st.apply(Change::Added(r"C:\d\a.zip.crdownload".into()), t, |_| None);
        let mut speed = |secs, len| {
            st.sample(at(secs), |_| Some((len, SystemTime::UNIX_EPOCH)), |_| false);
            let l = st.list(at(secs));
            assert_eq!(l.len(), 1, "still listed");
            l[0].speed
        };
        speed(0, 0);
        assert!(speed(2, 2_000_000) > 0.);
        assert!(speed(4, 2_000_000) > 0.);
        assert_eq!(speed(6, 2_000_000), 0.);
    }
    #[test]
    fn a_download_paused_for_an_hour_comes_back() {
        let t = Instant::now();
        let at = |secs| t + Duration::from_secs(secs);
        let file = r"C:\d\a.zip.crdownload";
        let written = |len: u64, stamp: u64| {
            move |_: &str| Some((len, SystemTime::UNIX_EPOCH + Duration::from_secs(stamp)))
        };
        let mut st = State::default();
        st.apply(Change::Added(file.into()), t, |_| None);
        st.sample(at(1), written(10, 1), |_| false);
        st.sample(at(3600), written(10, 1), |_| false);
        assert!(st.list(at(3600)).is_empty(), "stalled: hidden");
        assert!(st.work(at(3600)).is_empty(), "and no running work");
        assert_eq!(st.wait(at(3600)), Some(IDLE), "and looked at rarely");
        st.sample(at(3660), written(20, 2), |_| false);
        assert_eq!(st.list(at(3660)).len(), 1);
        // A day without a byte: given up.
        st.sample(at(3660 + 86_401), written(20, 2), |_| false);
        assert_eq!(st.wait(at(3660 + 86_401)), None);
    }
    #[test]
    fn browser_download_lifecycle() {
        let t0 = Instant::now();
        let s = |n| t0 + Duration::from_secs(n);
        let part = r"C:\d\Unconfirmed 1.crdownload".to_string();
        let named = r"C:\d\a.zip.crdownload".to_string();
        let mut st = State::default();
        st.apply(Change::Added(part.clone()), t0, |_| None);
        assert_eq!(st.list(t0)[0].name, "Downloading…");
        assert_eq!(st.list(t0)[0].key, part);
        assert_eq!(
            pending_name("Unconfirmed report.pdf.crdownload"),
            "Unconfirmed report.pdf"
        );
        assert_eq!(pending_name("Unconfirmed 4711.CRDOWNLOAD"), "Downloading…");
        st.apply(Change::Renamed(part, named.clone()), t0, |_| None);
        let stamp = SystemTime::UNIX_EPOCH;
        st.sample(s(2), |_| Some((4000, stamp)), |_| false);
        let l = st.list(s(2));
        assert_eq!((l.len(), l[0].name.as_str(), l[0].done), (1, "a.zip", 4000));
        // Stalls: hidden after 30 s without growth, back once it grows.
        st.sample(s(40), |_| Some((4000, stamp)), |_| false);
        assert!(st.list(s(40)).is_empty() && st.wait(s(40)) == Some(SLOW));
        st.sample(s(42), |_| Some((9000, stamp)), |_| false);
        assert_eq!(st.list(s(42)).len(), 1);
        // Finished by rename: shown "done" with its size for 8 s, then gone.
        st.apply(Change::Renamed(named, r"C:\d\a.zip".into()), s(43), |_| {
            Some(9000)
        });
        let l = st.list(s(43));
        assert!(l[0].finished && l[0].total == 9000 && l[0].name == "a.zip");
        st.sample(s(52), |_| None, |_| true);
        assert!(st.list(s(52)).is_empty() && st.wait(s(52)).is_none());
        // Cancelled: the partial file vanishes with no real file.
        st.apply(Change::Added(r"C:\d\b.iso.part".into()), s(60), |_| None);
        assert_eq!(st.list(s(60))[0].source, "Firefox");
        st.sample(s(62), |_| None, |_| false);
        assert!(st.list(s(62)).is_empty());
    }
    #[test]
    fn the_holder_of_a_file_is_found_and_only_a_browser_counts() {
        let file = std::env::temp_dir().join(format!("glass-holder-{}.part", std::process::id()));
        let held = std::fs::File::create(&file).expect("file");
        let name = file.to_string_lossy().into_owned();
        assert!(holders(&name).contains(&std::process::id()));
        assert_eq!(owner(&name), None, "this test is no browser");
        drop(held);
        std::fs::remove_file(&file).expect("tidy");
        assert_eq!(browser(r"C:\x\MSEdge.exe"), Some("msedge"));
        assert_eq!(browser(r"C:\x\MsMpEng.exe"), None);
        assert_eq!(browsers("msedge"), ["msedge"]);
        assert_eq!(browsers("Browser").len(), 8);
        assert_eq!(browsers("Firefox"), ["firefox"]);
        assert!(browsers("Steam").is_empty());
    }
    #[test]
    fn who_holds_a_download_is_asked_three_times_and_kept_through_its_names() {
        let t = Instant::now();
        let mut st = State::default();
        let part = r"C:\d\Unconfirmed 1.crdownload";
        st.apply(Change::Added(part.into()), t, |_| None);
        let asked = std::cell::Cell::new(0);
        for _ in 0..5 {
            st.find_owners(|_| {
                asked.set(asked.get() + 1);
                None
            });
        }
        assert_eq!(asked.get(), 3);
        let other = r"C:\d\b.zip.crdownload";
        st.apply(Change::Added(other.into()), t, |_| None);
        st.find_owners(|p| (p == other).then_some("msedge"));
        let done = r"C:\d\b.zip";
        st.apply(Change::Renamed(other.into(), done.into()), t, |_| Some(5));
        assert_eq!(st.program(done), Some("msedge"));
        assert_eq!(st.program(part), None);
    }
    #[test]
    fn notify_records() {
        let mut b = vec![];
        let rec = |b: &mut Vec<u8>, last: bool, action: u32, name: &str| {
            let w: Vec<u8> = name.encode_utf16().flat_map(u16::to_le_bytes).collect();
            let len = (12 + w.len()).next_multiple_of(4);
            b.extend((if last { 0 } else { len as u32 }).to_le_bytes());
            b.extend(action.to_le_bytes());
            b.extend((w.len() as u32).to_le_bytes());
            b.extend(&w);
            b.resize(b.len() + len - 12 - w.len(), 0);
        };
        rec(&mut b, false, 1, "x.part");
        rec(&mut b, false, 4, "x.part");
        rec(&mut b, true, 5, "x");
        let d = Path::new(r"C:\d");
        assert_eq!(
            parse(&b, d),
            vec![
                Change::Added(r"C:\d\x.part".into()),
                Change::Renamed(r"C:\d\x.part".into(), r"C:\d\x".into())
            ]
        );
    }
}
