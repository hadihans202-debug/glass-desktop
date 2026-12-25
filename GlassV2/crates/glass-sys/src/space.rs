//! "Where the space went": how large the folders on C: are, for ModePicker's Cleanup page.
//! Only looks. File names are never kept; folder names stay in memory and go to no log, no
//! settings file and no AI. No file is opened, so no cloud file is downloaded.
//!
//! The page holds one [`Map`] and, while it looks, one [`Scan`]. Dropping the [`Scan`] stops it.
use std::{
    ffi::{OsStr, OsString},
    fs::ReadDir,
    os::windows::fs::MetadataExt,
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicU64, Ordering::Relaxed},
    },
    time::{Duration, Instant},
};
use windows::{
    Win32::{Storage::FileSystem::*, System::Threading::*, UI::Shell::ShellExecuteW},
    core::{HSTRING, w},
};

/// The one drive that is looked at.
pub const ROOT: &str = r"C:\";
/// Folder names are kept this many levels down; below that only their sizes count.
const NAMES: usize = 3;
/// The biggest folders kept in each folder; the rest are one "Other".
const KEPT: usize = 12;
/// Folder blocks on the page, before "Other", "Files here" and the grey one.
const SHOWN: usize = 8;
/// Folders inside folders, at most.
const DEEP: usize = 64;
/// A finished look is kept this long.
const LIFE: Duration = Duration::from_secs(600);

#[derive(Clone, Default, PartialEq, Eq)]
pub struct Folder {
    pub name: OsString,
    /// Everything in it, however deep. "About": a file with two names counts twice.
    pub size: u64,
    /// The biggest first.
    pub kids: Vec<Folder>,
    /// Smaller folders that are not in `kids`.
    pub other: u64,
    /// Loose files.
    pub files: u64,
    /// Its folders were only counted: going in means a look at this folder alone.
    pub closed: bool,
}
/// No name may land in a log through `{:?}`.
impl std::fmt::Debug for Folder {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Folder({} kids)", self.kids.len())
    }
}

/// Windows' own folder and hidden system things (page file, Recycle Bin) go to the grey block.
fn left_out(bits: u32) -> bool {
    let both = FILE_ATTRIBUTE_HIDDEN.0 | FILE_ATTRIBUTE_SYSTEM.0;
    bits & both == both
}
/// Every size under `root`; `None` once `stop` says so. What cannot be read is left out.
/// `so_far` hears the running total. `skip` is never opened.
fn look(
    root: &Path,
    skip: Option<&Path>,
    stop: &mut dyn FnMut() -> bool,
    so_far: &mut dyn FnMut(u64),
) -> Option<Folder> {
    let open = |path: &Path, name: &OsStr| -> Option<(ReadDir, Folder)> {
        let folder = Folder {
            name: name.to_owned(),
            ..Default::default()
        };
        Some((path.read_dir().ok()?, folder))
    };
    let mut total = 0;
    let mut seen = 0u32;
    // Our own stack: no recursion, however deep the folders go.
    let mut stack = vec![open(root, root.file_name().unwrap_or_default())?];
    loop {
        // Folders of a million files get asked in between too.
        if seen.is_multiple_of(256) && stop() {
            return None;
        }
        seen = seen.wrapping_add(1);
        let depth = stack.len();
        let (left, here) = stack.last_mut()?;
        // A folder that fails half way ends there.
        let Some(Ok(entry)) = left.next() else {
            let (_, mut done) = stack.pop()?;
            done.kids.sort_by_key(|k| std::cmp::Reverse(k.size));
            let rest = done.kids.split_off(done.kids.len().min(KEPT));
            done.other += rest.iter().map(|k| k.size).sum::<u64>();
            let Some((_, up)) = stack.last_mut() else {
                return Some(done);
            };
            up.size += done.size;
            // `depth - 1` levels under the root.
            if depth - 1 <= NAMES {
                up.kids.push(done);
            } else if done.size > 0 {
                up.closed = true;
            }
            so_far(total);
            continue;
        };
        // Both come from the listing itself, without opening the file.
        let (Ok(kind), Ok(meta)) = (entry.file_type(), entry.metadata()) else {
            continue;
        };
        let bits = meta.file_attributes();
        // Junctions and links lead elsewhere. OneDrive's own marks are not links.
        if kind.is_symlink() || left_out(bits) {
            continue;
        }
        if !kind.is_dir() {
            let cloud = FILE_ATTRIBUTE_OFFLINE.0
                | FILE_ATTRIBUTE_RECALL_ON_OPEN.0
                | FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS.0;
            if bits & cloud == 0 {
                here.files += meta.len();
                here.size += meta.len();
                total += meta.len();
            }
            continue;
        }
        let path = entry.path();
        // Listing a folder that is only in the cloud would ask for it.
        if bits & FILE_ATTRIBUTE_RECALL_ON_OPEN.0 != 0
            || depth >= DEEP
            || skip.is_some_and(|s| s.as_os_str().eq_ignore_ascii_case(path.as_os_str()))
        {
            continue;
        }
        if let Some(next) = open(&path, &entry.file_name()) {
            if stop() {
                return None;
            }
            stack.push(next);
        }
    }
}

/// What a running look says. The number is the [`Scan::id`] it belongs to.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Said {
    /// Bytes counted, about once a second.
    SoFar(u64),
    Done(Folder),
    /// A game started, or the folder is gone.
    Stopped,
}
/// A look in the background, at the lowest priority for processor and disk. Drop it to stop it:
/// keep it in the panel, so closing the panel or changing the page is enough.
pub struct Scan {
    pub id: u64,
    stop: Arc<AtomicBool>,
}
impl Drop for Scan {
    fn drop(&mut self) {
        self.stop.store(true, Relaxed);
    }
}
impl Scan {
    /// `say` runs on the worker's thread: put the word in the page's channel and wake it.
    /// After a drop it stays silent.
    pub fn start(folder: PathBuf, say: impl Fn(u64, Said) + Send + 'static) -> Option<Self> {
        static LAST: AtomicU64 = AtomicU64::new(0);
        let id = LAST.fetch_add(1, Relaxed) + 1;
        let stop = Arc::new(AtomicBool::new(false));
        let gone = stop.clone();
        std::thread::Builder::new()
            .name("space".into())
            .spawn(move || {
                // SAFETY: only this thread's own priority; it ends with the thread.
                let _ =
                    unsafe { SetThreadPriority(GetCurrentThread(), THREAD_MODE_BACKGROUND_BEGIN) };
                let windows = std::env::var_os("SystemRoot").map(PathBuf::from);
                let (mut asked, mut told) = (Instant::now(), Instant::now());
                let mut game = game();
                let done = look(
                    &folder,
                    windows.as_deref(),
                    &mut || {
                        if asked.elapsed() >= Duration::from_millis(500) {
                            (asked, game) = (Instant::now(), self::game());
                        }
                        game || gone.load(Relaxed)
                    },
                    &mut |bytes| {
                        if told.elapsed() >= Duration::from_secs(1) {
                            told = Instant::now();
                            say(id, Said::SoFar(bytes));
                        }
                    },
                );
                if !gone.load(Relaxed) {
                    say(id, done.map_or(Said::Stopped, Said::Done));
                }
            })
            .ok()?;
        Some(Self { id, stop })
    }
}
fn game() -> bool {
    let manual = crate::desktop::owner_games();
    crate::desktop::Fullscreen::default()
        .active(&manual)
        .unwrap_or(false)
        || crate::desktop::game_foreground_with(&manual)
}

/// One block of the picture and one row of the list.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Block {
    /// The number for [`Map::enter`]; the only kind that can be tapped.
    Folder(usize),
    Other,
    Files,
    /// The grey one, on the first page only.
    Rest,
}
impl Block {
    /// `None` for a folder: that is [`Map::name`].
    pub fn label(self) -> Option<&'static str> {
        match self {
            Self::Folder(_) => None,
            Self::Other => Some("Other folders"),
            Self::Files => Some("Files here"),
            Self::Rest => Some("Everything else (Windows, system, Recycle Bin, not readable)"),
        }
    }
}
/// What the page shows and where the owner is in it. Places are numbers, never names, so an action
/// that is printed somewhere tells nothing.
#[derive(Clone, Debug, Default)]
pub struct Map {
    top: Option<Folder>,
    /// Taken space on the drive when the look ended.
    used: u64,
    at: Vec<usize>,
    read: Option<Instant>,
    /// The running look, and its bytes so far.
    pub looking: Option<(u64, u64)>,
}
impl Map {
    /// Opening the page: the folder to look at, or `None` when the last look is still good.
    pub fn open(&mut self) -> Option<PathBuf> {
        if self.top.is_some() && self.read.is_some_and(|at| at.elapsed() < LIFE) {
            // A look inside this folder was stopped: again.
            let closed = self.here().is_some_and(|f| f.closed);
            return closed.then(|| self.path());
        }
        *self = Self::default();
        Some(ROOT.into())
    }
    /// A look began. Anything an older one still says is ignored from here on.
    pub fn started(&mut self, scan: &Scan) {
        self.looking = Some((scan.id, 0));
    }
    /// The page closed or its [`Scan`] was dropped.
    pub fn stopped(&mut self) {
        self.looking = None;
    }
    /// Takes a word from a look; true = draw again.
    pub fn hear(&mut self, id: u64, said: Said) -> bool {
        let Some((current, bytes)) = &mut self.looking else {
            return false;
        };
        if *current != id {
            return false;
        }
        match said {
            Said::SoFar(now) => *bytes = now,
            Said::Stopped => self.looking = None,
            Said::Done(folder) => {
                self.looking = None;
                self.take(folder);
            }
        }
        true
    }
    fn take(&mut self, folder: Folder) {
        if self.top.is_none() {
            self.used = used().unwrap_or(folder.size);
            self.read = Some(Instant::now());
            self.top = Some(folder);
        } else if let Some(here) = self.here_mut() {
            // One folder looked at alone: its insides, now with names. The size stays as shown, so
            // the pages above still add up.
            let name = std::mem::take(&mut here.name);
            *here = Folder {
                name,
                size: here.size,
                closed: false,
                ..folder
            };
        }
    }
    /// For pictures and tests: how full this PC's drive is must not shape them.
    pub fn set_used(&mut self, used: u64) {
        self.used = used;
    }
    fn here_mut(&mut self) -> Option<&mut Folder> {
        self.at
            .iter()
            .try_fold(self.top.as_mut()?, |f, &i| f.kids.get_mut(i))
    }
    /// The folder on the page; `None` before the first look ended.
    pub fn here(&self) -> Option<&Folder> {
        self.at
            .iter()
            .try_fold(self.top.as_ref()?, |f, &i| f.kids.get(i))
    }
    /// For drawing only.
    pub fn name(&self, folder: usize) -> String {
        self.here()
            .and_then(|h| h.kids.get(folder))
            .map_or_else(String::new, |k| k.name.to_string_lossy().into_owned())
    }
    /// The page's title.
    pub fn title(&self) -> String {
        match self.here() {
            Some(h) if !self.at.is_empty() => h.name.to_string_lossy().into_owned(),
            _ => "C:".into(),
        }
    }
    /// Is there a page above?
    pub fn inside(&self) -> bool {
        !self.at.is_empty()
    }
    /// Pages above this one.
    pub fn depth(&self) -> usize {
        self.at.len()
    }
    /// The blocks with their sizes: folders from the biggest, then the rest.
    pub fn blocks(&self) -> Vec<(Block, u64)> {
        let Some(here) = self.here() else {
            return Vec::new();
        };
        let (big, small) = here.kids.split_at(here.kids.len().min(SHOWN));
        let folders = big.iter().map(|k| k.size).enumerate();
        let mut all: Vec<_> = folders.map(|(i, n)| (Block::Folder(i), n)).collect();
        let other = here.other + small.iter().map(|k| k.size).sum::<u64>();
        all.push((Block::Other, other));
        all.push((Block::Files, here.files));
        if !self.inside() {
            // Double names and packed files can make the count larger than the drive says.
            all.push((Block::Rest, self.used.saturating_sub(here.size)));
        }
        all.retain(|b| b.1 > 0);
        all
    }
    /// Into a folder. `Some` = it has to be looked at first: start a [`Scan`] of it.
    pub fn enter(&mut self, folder: usize) -> Option<PathBuf> {
        let closed = self.here()?.kids.get(folder)?.closed;
        self.at.push(folder);
        self.looking = None;
        closed.then(|| self.path())
    }
    /// One page up; a look that was running for the page below must be dropped.
    pub fn up(&mut self) {
        self.at.pop();
        self.looking = None;
    }
    fn path(&self) -> PathBuf {
        let mut path = PathBuf::from(ROOT);
        let mut here = self.top.as_ref();
        for &i in &self.at {
            here = here.and_then(|f| f.kids.get(i));
            path.extend(here.map(|f| &f.name));
        }
        path
    }
    /// "Open this folder" in Explorer. False when it is no longer a folder.
    pub fn show(&self) -> bool {
        show(&self.path())
    }
}
fn show(folder: &Path) -> bool {
    if !folder.is_dir() || cfg!(test) {
        return folder.is_dir();
    }
    // With the "\" at the end nothing beside it (x.exe next to the folder x) can be meant.
    let mut place = folder.as_os_str().to_owned();
    if !place.as_encoded_bytes().ends_with(b"\\") {
        place.push("\\");
    }
    // SAFETY: terminated strings for the call; "explore" only opens a folder window.
    let opened = unsafe {
        ShellExecuteW(
            None,
            w!("explore"),
            &HSTRING::from(place),
            None,
            None,
            windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL,
        )
    };
    opened.0 as usize > 32
}
/// Taken space on C:.
fn used() -> Option<u64> {
    let (mut all, mut free) = (0, 0);
    // SAFETY: a terminated path and two writable numbers for the call.
    unsafe { GetDiskFreeSpaceExW(w!(r"C:\"), None, Some(&mut all), Some(&mut free)) }.ok()?;
    Some(all.saturating_sub(free))
}

/// Tiles `area` (x, y, w, h) with one block per size, in order: the list is cut where its halves
/// are most alike, along the longer side. Draw each a little smaller for the gaps.
pub fn treemap(sizes: &[u64], area: [u32; 4]) -> Vec<[u32; 4]> {
    let [x, y, w, h] = area;
    match sizes {
        [] => return Vec::new(),
        [_] => return vec![area],
        _ => {}
    }
    let sum = |s: &[u64]| s.iter().map(|v| u128::from(*v)).sum::<u128>();
    let all = sum(sizes);
    let mut cut = 1;
    for i in 2..sizes.len() {
        if (2 * sum(&sizes[..i])).abs_diff(all) < (2 * sum(&sizes[..cut])).abs_diff(all) {
            cut = i;
        }
    }
    let (first, last) = sizes.split_at(cut);
    let part = |side: u32| match all {
        0 => side / 2,
        _ => ((u128::from(side) * sum(first) + all / 2) / all) as u32,
    };
    let (a, b) = if w >= h {
        let p = part(w);
        ([x, y, p, h], [x + p, y, w - p, h])
    } else {
        let p = part(h);
        ([x, y, w, p], [x, y + p, w, h - p])
    };
    let mut all = treemap(first, a);
    all.extend(treemap(last, b));
    all
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A fresh folder per test, removed at the end.
    struct Dir(PathBuf);
    impl Dir {
        fn new(tag: &str) -> Self {
            let dir = std::env::temp_dir().join(format!("glass-{tag}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).expect("temp folder");
            Self(dir)
        }
    }
    impl Drop for Dir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn put(dir: &Path, file: &str, bytes: usize) {
        let path = dir.join(file);
        std::fs::create_dir_all(path.parent().expect("folder")).expect("folder");
        std::fs::write(path, vec![0; bytes]).expect("file");
    }
    fn all(root: &Path) -> Folder {
        look(root, None, &mut || false, &mut |_| {}).expect("look")
    }
    fn mark(path: &Path, bits: FILE_FLAGS_AND_ATTRIBUTES) {
        // SAFETY: a terminated path of the test's own.
        unsafe { SetFileAttributesW(&HSTRING::from(path), bits) }.expect("mark");
    }
    #[test]
    fn sizes_add_up_and_names_stop_after_three_levels() {
        let d = Dir::new("space");
        put(&d.0, "loose.bin", 7);
        put(&d.0, r"a\b\c\d\e\deep.bin", 100);
        put(&d.0, r"a\b\c\here.bin", 5);
        put(&d.0, r"z\one.bin", 50);
        let top = all(&d.0);
        assert_eq!((top.size, top.files, top.other), (162, 7, 0));
        assert_eq!(top.kids[0].name, "a", "the biggest first");
        let c = &top.kids[0].kids[0].kids[0];
        assert_eq!(
            (c.name.as_os_str(), c.size, c.files),
            (OsStr::new("c"), 105, 5)
        );
        assert!(c.kids.is_empty() && c.closed);
        assert!(!top.kids[1].closed && !top.closed);
        assert_eq!(format!("{top:?}"), "Folder(2 kids)");
    }
    #[test]
    fn small_folders_become_other() {
        let d = Dir::new("space-many");
        for i in 0..15 {
            put(&d.0, &format!(r"{i}\x.bin"), 100 - i);
        }
        let top = all(&d.0);
        assert_eq!((top.kids.len(), top.other), (KEPT, 88 + 87 + 86));
        let map = Map {
            used: 10,
            top: Some(top.clone()),
            ..Default::default()
        };
        let blocks = map.blocks();
        assert_eq!(
            blocks.len(),
            SHOWN + 1,
            "no files, and no grey one below zero"
        );
        assert_eq!(blocks.iter().map(|b| b.1).sum::<u64>(), top.size);
    }
    #[test]
    fn links_system_things_and_the_left_out_folder_are_not_counted() {
        let d = Dir::new("space-links");
        put(&d.0, r"real\x.bin", 10);
        put(&d.0, r"bin\x.bin", 1000);
        put(&d.0, r"windows\x.bin", 1000);
        put(&d.0, "pagefile.sys", 1000);
        put(&d.0, "cloud.bin", 1000);
        let hidden = FILE_ATTRIBUTE_HIDDEN | FILE_ATTRIBUTE_SYSTEM;
        mark(&d.0.join("bin"), hidden);
        mark(&d.0.join("pagefile.sys"), hidden);
        mark(&d.0.join("cloud.bin"), FILE_ATTRIBUTE_OFFLINE);
        let made = std::process::Command::new("cmd")
            .args(["/c", "mklink", "/J"])
            .args([d.0.join("again"), d.0.join("real")])
            .output()
            .expect("junction");
        assert!(made.status.success());
        let skip = d.0.join("WINDOWS");
        let top = look(&d.0, Some(&skip), &mut || false, &mut |_| {}).expect("look");
        assert_eq!((top.size, top.kids.len()), (10, 1));
    }
    #[test]
    fn a_look_stops_and_an_old_one_is_not_heard() {
        let d = Dir::new("space-stop");
        put(&d.0, r"a\x.bin", 10);
        assert!(look(&d.0, None, &mut || true, &mut |_| {}).is_none());
        assert!(look(&d.0.join("gone"), None, &mut || false, &mut |_| {}).is_none());
        let scan = |id| Scan {
            id,
            stop: Default::default(),
        };
        let mut map = Map::default();
        assert_eq!(map.open(), Some(ROOT.into()));
        map.started(&scan(1));
        map.started(&scan(2));
        assert!(!map.hear(1, Said::Done(all(&d.0))) && map.here().is_none());
        assert!(map.hear(2, Said::SoFar(5)) && map.looking == Some((2, 5)));
        assert!(map.hear(2, Said::Stopped) && map.looking.is_none());
        assert!(!map.hear(2, Said::Done(all(&d.0))));
        let ended = scan(3);
        let stop = ended.stop.clone();
        drop(ended);
        assert!(stop.load(Relaxed), "dropping it is what stops it");
    }
    #[test]
    fn a_real_look_says_when_it_is_done() {
        let d = Dir::new("space-run");
        put(&d.0, r"a\x.bin", 10);
        let (to, from) = std::sync::mpsc::channel();
        let scan = Scan::start(d.0.clone(), move |id, said| {
            let _ = to.send((id, said));
        })
        .expect("thread");
        let (id, said) = from.recv_timeout(Duration::from_secs(30)).expect("word");
        assert_eq!(id, scan.id);
        // `Stopped` only while a game holds this PC's screen.
        assert!(matches!(said, Said::Done(f) if f.size == 10) || game());
    }
    #[test]
    fn going_in_and_up_and_looking_deeper() {
        let kid = |name: &str, size, closed, kids| Folder {
            name: name.into(),
            size,
            closed,
            kids,
            ..Default::default()
        };
        let mut map = Map {
            looking: Some((1, 0)),
            ..Default::default()
        };
        let top = kid(
            "",
            30,
            false,
            vec![kid("a", 20, false, vec![kid("b", 20, true, vec![])])],
        );
        assert!(map.hear(1, Said::Done(top)));
        assert_eq!(map.open(), None, "still good");
        assert_eq!((map.title(), map.name(0)), ("C:".into(), "a".into()));
        assert_eq!(map.enter(0), None);
        assert_eq!(map.enter(0), Some(r"C:\a\b".into()), "only counted so far");
        assert!(map.blocks().is_empty());
        assert_eq!(map.depth(), 2);
        // The page closed before that look ended: the next visit looks again.
        assert_eq!(map.open(), Some(r"C:\a\b".into()));
        map.looking = Some((2, 0));
        let b = kid("b", 21, false, vec![kid("c", 21, false, vec![])]);
        assert!(map.hear(2, Said::Done(b)));
        assert_eq!(map.blocks(), [(Block::Folder(0), 21)]);
        assert_eq!(map.enter(5), None);
        assert_eq!(map.title(), "b", "no such folder: stays");
        map.up();
        assert!(map.inside() && map.title() == "a");
        assert_eq!(map.blocks(), [(Block::Folder(0), 20)], "still adds up");
        map.up();
        map.up();
        assert!(!map.inside());
        map.read = Instant::now().checked_sub(LIFE);
        assert_eq!(map.open(), Some(ROOT.into()), "too old");
    }
    #[test]
    fn a_file_is_not_opened_as_a_folder() {
        let d = Dir::new("space-open");
        put(&d.0, r"a,b\x", 1);
        assert!(show(&d.0.join("a,b")));
        assert!(!show(&d.0.join(r"a,b\x")) && !show(&d.0.join("gone")));
    }
    #[test]
    fn blocks_tile_the_room_and_bigger_is_bigger() {
        let room = [14, 100, 392, 180];
        let sizes = [900u64, 500, 300, 200, 100, 50, 40, 10];
        let tiles = treemap(&sizes, room);
        let area = |r: &[u32; 4]| u64::from(r[2]) * u64::from(r[3]);
        assert_eq!(tiles.len(), sizes.len());
        assert_eq!(tiles.iter().map(area).sum::<u64>(), 392 * 180);
        for (i, a) in tiles.iter().enumerate() {
            assert!(a[0] >= 14 && a[1] >= 100);
            assert!(a[0] + a[2] <= 14 + 392 && a[1] + a[3] <= 100 + 180);
            for b in &tiles[i + 1..] {
                let apart = a[0] + a[2] <= b[0]
                    || b[0] + b[2] <= a[0]
                    || a[1] + a[3] <= b[1]
                    || b[1] + b[3] <= a[1];
                assert!(apart, "{a:?} {b:?}");
                assert!(area(a) + 200 >= area(b), "{a:?} {b:?}");
            }
        }
        assert!(treemap(&[], room).is_empty());
        assert_eq!(treemap(&[0, 0], room).len(), 2);
        assert_eq!(treemap(&[5], room), [room]);
    }
}
