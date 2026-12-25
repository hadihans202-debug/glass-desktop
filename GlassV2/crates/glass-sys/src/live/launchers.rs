//! Steam's downloads and updates (V1 Downloads.cs `Steam`), from each library's
//! `appmanifest_<id>.acf`. One watch per library's `steamapps` folder (not the game folders under
//! it); a change schedules one read 2 s later. Nothing polls: the only other wake is the one
//! deadline that hides a download whose bytes stopped, or clears "Done". Names go to the island
//! only; nothing here is logged.
use super::{
    Download,
    downloads::{Item, KEEP_DONE, Watch},
};
use std::{
    collections::{HashMap, HashSet},
    os::windows::io::AsRawHandle,
    path::PathBuf,
    time::{Duration, Instant, SystemTime},
};
use windows::Win32::{Foundation::HANDLE, Storage::FileSystem::*};

const SETTLE: Duration = Duration::from_secs(2);
/// No byte growth this long hides a download (a queued or stuck update keeps its "busy" flags);
/// long enough for Steam's verify and commit steps.
const STALLED: Duration = Duration::from_secs(180);

/// Where Steam says it is installed.
pub fn steam_root() -> Option<String> {
    use windows::{Win32::System::Registry::*, core::w};
    let mut buf = [0u16; 1024];
    let mut size = (buf.len() * 2) as u32;
    // SAFETY: bounded output buffer and size; string value type requested.
    unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            w!("Software\\Valve\\Steam"),
            w!("SteamPath"),
            RRF_RT_REG_SZ,
            None,
            Some(buf.as_mut_ptr().cast()),
            Some(&mut size),
        )
        .ok()
        .ok()?;
    }
    let n = (size as usize / 2).saturating_sub(1);
    Some(String::from_utf16_lossy(&buf[..n]).replace('/', "\\"))
}

/// Every library's `steamapps` folder.
/// shortcut: read when switched on (shell start); a new Steam library shows after a restart. An
/// open watch can hold up "Safely remove" for a library on a removable drive.
pub(super) fn folders() -> Vec<PathBuf> {
    steam_root()
        .map(|root| games::libraries(root.as_ref()))
        .unwrap_or_default()
        .into_iter()
        .map(|library| library.join("steamapps"))
        .collect()
}

#[derive(Default)]
pub(super) struct Steam {
    watches: Vec<(PathBuf, Watch)>,
    stamps: HashMap<PathBuf, SystemTime>,
    items: HashMap<PathBuf, Item>,
    next: Option<Instant>,
    expiry: Option<Instant>,
    held: bool,
}
impl Steam {
    /// Watches those folders and reads them at once (a download may already be running).
    pub(super) fn open(folders: Vec<PathBuf>, now: Instant) -> Self {
        let watches = folders
            .into_iter()
            // One wait holds 64 handles for the whole worker.
            .take(16)
            .filter_map(|dir| {
                let filter = FILE_NOTIFY_CHANGE_FILE_NAME | FILE_NOTIFY_CHANGE_LAST_WRITE;
                Some((dir.clone(), Watch::with(dir, false, filter)?))
            })
            .collect::<Vec<_>>();
        Self {
            next: (!watches.is_empty()).then_some(now),
            watches,
            ..Default::default()
        }
    }
    pub(super) fn handles(&self) -> impl Iterator<Item = HANDLE> {
        self.watches
            .iter()
            .map(|(_, w)| HANDLE(w.event.as_raw_handle()))
    }
    /// The wait woke on `handles()[index]`: arm it again and read soon.
    pub(super) fn woke(&mut self, index: usize, now: Instant) {
        if let Some((_, watch)) = self.watches.get_mut(index) {
            // What changed does not matter: a rewrite in place is not in the list `take` returns.
            watch.take();
            self.changed(now);
        }
    }
    /// One read 2 s from now, unless one is already due (a stream of writes cannot put it off).
    fn changed(&mut self, now: Instant) {
        self.next.get_or_insert(now + SETTLE);
    }
    /// A game holds the screen: nothing is read and no timer runs; one read when it is gone.
    pub(super) fn hold(&mut self, held: bool, now: Instant) {
        if self.held && !held && !self.watches.is_empty() {
            self.next = Some(now);
        }
        self.held = held;
    }
    pub(super) fn due(&self) -> Option<Instant> {
        if self.held {
            return None;
        }
        [self.next, self.expiry].into_iter().flatten().min()
    }
    /// The list to show, if a read is due. `running`: whether steam.exe is up.
    pub(super) fn read(
        &mut self,
        now: Instant,
        running: impl FnOnce() -> bool,
    ) -> Option<Vec<Download>> {
        if self.due().is_none_or(|due| due > now) {
            return None;
        }
        self.next = None;
        let mut seen = HashSet::new();
        for (dir, _) in &self.watches {
            let Ok(entries) = std::fs::read_dir(dir) else {
                continue;
            };
            for entry in entries.flatten() {
                let name = entry.file_name().to_string_lossy().to_ascii_lowercase();
                if !(name.starts_with("appmanifest_") && name.ends_with(".acf")) {
                    continue;
                }
                let path = entry.path();
                seen.insert(path.clone());
                let Ok(written) = std::fs::metadata(&path).and_then(|m| m.modified()) else {
                    continue;
                };
                if self.stamps.get(&path) == Some(&written) {
                    continue;
                }
                // Being written: its own close wakes the watch again.
                let Some(m) = std::fs::read_to_string(&path)
                    .ok()
                    .and_then(|text| games::steam_download(&text))
                else {
                    continue;
                };
                self.stamps.insert(path.clone(), written);
                // StateFlags: 4 installed, 2 update required, 256 running, 512 paused,
                // 1024 started, 1048576 downloading (V1 SteamBusy).
                if m.flags & (256 | 1024 | 1_048_576) != 0 && m.flags & 512 == 0 {
                    let item = self.items.entry(path).or_insert_with(|| {
                        let mut item = Item::new("", now);
                        item.d.key = format!("steam:{}", m.id);
                        item.d.source = "Steam";
                        // A manifest left "busy" long ago is not shown until its bytes move.
                        let age = written.elapsed().unwrap_or_default().min(STALLED);
                        item.alive = now.checked_sub(age).unwrap_or(now);
                        item
                    });
                    item.d.name = m.name;
                    item.d.total = m.total;
                    item.d.finished = false;
                    item.ended = None;
                    item.sample(m.done, now);
                } else if let Some(item) = self.items.get_mut(&path)
                    && !item.d.finished
                {
                    if m.flags & 4 != 0 && m.flags & 2 == 0 {
                        item.d.finished = true;
                        item.d.done = item.d.total;
                        item.d.speed = 0.;
                        item.ended = Some(now);
                    } else {
                        // Paused or cancelled.
                        self.items.remove(&path);
                    }
                }
            }
        }
        self.stamps.retain(|path, _| seen.contains(path));
        self.items.retain(|path, item| {
            seen.contains(path) && item.ended.is_none_or(|t| now - t <= KEEP_DONE)
        });
        // A manifest left "updating" when Steam closed would show forever.
        if self.items.values().any(|i| !i.d.finished) && !running() {
            self.items.retain(|_, i| i.d.finished);
        }
        let shown: Vec<&Item> = self
            .items
            .values()
            .filter(|i| i.d.finished || now - i.alive < STALLED)
            .collect();
        // Past the deadline, not on it: "Done" is kept through its 8th second.
        self.expiry = shown
            .iter()
            .map(|i| match i.ended {
                Some(t) => t + KEEP_DONE + Duration::from_millis(1),
                None => i.alive + STALLED,
            })
            .min();
        Some(shown.into_iter().map(|i| i.d.clone()).collect())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    /// A temp `steamapps` with manifests written by the test; never a real Steam.
    struct Folder(PathBuf);
    impl Folder {
        fn new(name: &str) -> Self {
            let dir =
                std::env::temp_dir().join(format!("glass-steam-{name}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir(&dir).expect("temp folder");
            Self(dir)
        }
        fn path(&self) -> PathBuf {
            self.0.join("appmanifest_7.acf")
        }
        fn write(&self, flags: u32, done: u64) {
            let acf = format!(
                "\"AppState\"\n{{\n\"appid\" \"7\"\n\"name\" \"Seven\"\n\"StateFlags\" \"{flags}\"\n\"BytesToDownload\" \"1000\"\n\"BytesDownloaded\" \"{done}\"\n}}"
            );
            std::fs::write(self.path(), acf).expect("manifest");
            // Distinct write times even within one clock tick.
            static STEP: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
            let step = STEP.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            self.age(Duration::from_millis(500).saturating_sub(Duration::from_millis(step)));
        }
        fn age(&self, age: Duration) {
            std::fs::File::options()
                .write(true)
                .open(self.path())
                .and_then(|f| f.set_modified(SystemTime::now() - age))
                .expect("write time");
        }
    }
    impl Drop for Folder {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }
    /// The manifest changed: what the watch's wake does, and the read 2 s later.
    fn after(s: &mut Steam, at: Instant) -> Vec<Download> {
        s.changed(at);
        s.read(at + SETTLE, || true).expect("a read")
    }
    const BUSY: u32 = 1026;
    const INSTALLED: u32 = 4;

    #[test]
    fn a_download_shows_its_progress_then_done_then_leaves() {
        let f = Folder::new("done");
        f.write(BUSY, 100);
        let t = Instant::now();
        let mut s = Steam::open(vec![f.0.clone()], t);
        // Already downloading when the shell started: read at once.
        let rows = s.read(t, || true).expect("first read");
        assert_eq!(rows.len(), 1);
        assert!(rows[0].key == "steam:7" && rows[0].source == "Steam" && !rows[0].finished);
        assert_eq!((rows[0].done, rows[0].total), (100, 1000));
        f.write(BUSY, 500);
        s.changed(t + Duration::from_secs(8));
        assert!(
            s.read(t + Duration::from_secs(9), || true).is_none(),
            "not before 2 s"
        );
        let rows = s.read(t + Duration::from_secs(10), || true).expect("read");
        assert_eq!(rows[0].done, 500);
        assert!((rows[0].speed - 40.).abs() < 1., "{}", rows[0].speed);
        // Nothing polls: the next wake of its own is the stall deadline.
        assert_eq!(s.due(), Some(t + Duration::from_secs(10) + STALLED));
        f.write(INSTALLED, 1000);
        let rows = after(&mut s, t + Duration::from_secs(20));
        assert!(rows[0].finished && rows[0].done == 1000);
        let gone = s.due().expect("Done leaves");
        assert!(gone > t + Duration::from_secs(22) + KEEP_DONE);
        assert!(s.read(gone, || true).expect("expiry").is_empty());
        assert_eq!(s.due(), None);
    }
    #[test]
    fn a_download_that_stops_growing_hides_without_a_timer_and_returns() {
        let f = Folder::new("stall");
        f.write(BUSY, 100);
        let t = Instant::now();
        let mut s = Steam::open(vec![f.0.clone()], t);
        s.read(t, || true).expect("first read");
        let deadline = s.due().expect("stall deadline");
        assert!(s.read(deadline, || true).expect("deadline").is_empty());
        assert_eq!(s.due(), None, "hidden: no timer");
        // Rewritten without growth (a queued update): still hidden.
        f.write(BUSY, 100);
        assert!(after(&mut s, deadline + Duration::from_secs(5)).is_empty());
        f.write(BUSY, 200);
        assert_eq!(after(&mut s, deadline + Duration::from_secs(60)).len(), 1);
    }
    #[test]
    fn an_old_busy_manifest_is_not_shown_at_start() {
        let f = Folder::new("old");
        f.write(1024, 0);
        f.age(Duration::from_secs(86_400));
        let t = Instant::now();
        let mut s = Steam::open(vec![f.0.clone()], t);
        assert!(s.read(t, || true).expect("first read").is_empty());
        assert_eq!(s.due(), None);
    }
    #[test]
    fn paused_cancelled_and_steam_closed_leave() {
        let f = Folder::new("leave");
        f.write(BUSY, 100);
        let t = Instant::now();
        let mut s = Steam::open(vec![f.0.clone()], t);
        assert_eq!(s.read(t, || true).expect("read").len(), 1);
        f.write(BUSY | 512, 100);
        assert!(after(&mut s, t + SETTLE).is_empty(), "paused");
        f.write(BUSY, 200);
        assert_eq!(after(&mut s, t + SETTLE * 3).len(), 1);
        std::fs::remove_file(f.path()).expect("cancelled");
        assert!(after(&mut s, t + SETTLE * 6).is_empty(), "cancelled");
        f.write(BUSY, 300);
        s.changed(t + SETTLE * 9);
        assert!(
            s.read(t + SETTLE * 10, || false).expect("read").is_empty(),
            "Steam closed"
        );
    }
    #[test]
    fn a_game_holding_the_screen_means_no_read_and_no_timer() {
        let f = Folder::new("game");
        f.write(BUSY, 100);
        let t = Instant::now();
        let mut s = Steam::open(vec![f.0.clone()], t);
        s.hold(true, t);
        assert_eq!(s.due(), None);
        s.changed(t);
        assert!(s.read(t + Duration::from_secs(600), || true).is_none());
        assert_eq!(s.due(), None);
        let back = t + Duration::from_secs(700);
        s.hold(false, back);
        assert_eq!(s.due(), Some(back), "read once on release");
        assert_eq!(s.read(back, || true).expect("read").len(), 1);
    }
    #[test]
    fn windows_reports_a_manifest_rewritten_in_place() {
        use windows::Win32::{Foundation::WAIT_OBJECT_0, System::Threading::WaitForSingleObject};
        let f = Folder::new("watch");
        f.write(BUSY, 100);
        let t = Instant::now();
        let mut s = Steam::open(vec![f.0.clone()], t);
        s.read(t, || true).expect("first read");
        let event = s.handles().next().expect("one watch a library");
        std::fs::write(f.path(), "rewritten").expect("in place");
        // SAFETY: the watch holds the event for this bounded wait.
        assert_eq!(unsafe { WaitForSingleObject(event, 2000) }, WAIT_OBJECT_0);
        let at = t + Duration::from_secs(5);
        s.woke(0, at);
        assert_eq!(s.due(), Some(at + SETTLE));
    }
}
