//! SteamGridDB covers: only a game's Steam id or name goes out, with the owner's key from
//! Credential Manager in a header. Pictures are cached under V2's folder by a hash of the game key.
use crate::{art::Bitmap, sys};
use std::{
    collections::{HashMap, HashSet},
    ops::Range,
    path::{Path, PathBuf},
    sync::{Arc, Mutex, mpsc},
};

/// Picture URLs of the wanted size from a `grids/...` (600x900) or, `wide`, a `heroes/...`
/// (1920x620) reply, deduplicated, CDN only.
pub fn grid_urls(reply: &str, wide: bool) -> Vec<String> {
    let Ok(v) = serde_json::from_str::<serde_json::Value>(reply) else {
        return vec![];
    };
    if v.get("success").and_then(|s| s.as_bool()) != Some(true) {
        return vec![];
    }
    let rows: Vec<(u32, u32, &str)> = v
        .get("data")
        .and_then(|d| d.as_array())
        .into_iter()
        .flatten()
        .filter_map(|g| {
            let n = |k: &str| g.get(k)?.as_u64().map(|v| v as u32);
            Some((n("width")?, n("height")?, g.get("url")?.as_str()?))
        })
        .collect();
    games::candidates(rows, if wide { (1920, 620) } else { (600, 900) })
        .into_iter()
        .map(str::to_owned)
        .collect()
}
pub(crate) fn fingerprint(key: &str) -> u64 {
    // FNV-1a: file names and recovery tokens carry no title or path.
    key.bytes().fold(0xcbf2_9ce4_8422_2325u64, |h, b| {
        (h ^ u64::from(b)).wrapping_mul(0x100_0000_01b3)
    })
}
fn stem(key: &str) -> String {
    format!("{:016x}", fingerprint(key))
}
// Leave old files in place: the owner may have explicitly chosen one.
fn automatic_stem(game: &games::Game) -> String {
    let mut base = stem(&game.key);
    if games::catalog_title(&game.name) == "Grand Theft Auto VI" {
        base.push_str("-catalog2");
    }
    base
}
/// Up to eight cached or downloaded candidates for one game, and false when SteamGridDB could
/// not be reached or none of its pictures loaded. Worker thread only.
pub fn find(game: &games::Game, dir: &Path, wide: bool) -> (Vec<PathBuf>, bool) {
    let (files, _, loaded) = fetch(game, dir, 8, wide);
    (files, loaded)
}
fn fresh(path: &Path) -> bool {
    path.metadata()
        .and_then(|m| m.modified())
        .ok()
        .and_then(|t| t.elapsed().ok())
        .is_some_and(|age| age < std::time::Duration::from_secs(24 * 3600))
}
/// Up to `max` candidates: the cached run when it is long enough, else downloaded. Also says
/// whether an empty result is conclusive enough for a temporary negative cache, then what
/// `find` says about loading. Banners (`wide`) are cached under their own names.
fn fetch(game: &games::Game, dir: &Path, max: usize, wide: bool) -> (Vec<PathBuf>, bool, bool) {
    let mut base = automatic_stem(game);
    if wide {
        base.push_str("-hero");
    }
    let cached: Vec<PathBuf> = (0..8)
        .map(|i| dir.join(format!("{base}-{i}.img")))
        .take_while(|p| p.is_file())
        .collect();
    // Cache complete short lists only. Missing images invalidate the count.
    let count = dir.join(format!("{base}-count"));
    if cached.len() >= max
        || (fresh(&count)
            && std::fs::read(&count).is_ok_and(|v| v.as_slice() == [cached.len() as u8]))
    {
        return (cached, true, true);
    }
    let Some(key) = sys::key() else {
        return (cached, false, false);
    };
    let mut lookup = game.cover_lookup(|_, _| None);
    let (mut urls, mut answered, mut reached) = (vec![], false, false);
    for _ in 0..3 {
        let Some(request) = lookup.request(wide) else {
            break;
        };
        let reply = sys::get(&request, Some(&key), 1 << 20).and_then(|b| String::from_utf8(b).ok());
        reached |= reply.is_some();
        answered = reply.as_ref().is_some_and(|text| {
            serde_json::from_str::<serde_json::Value>(text).is_ok_and(|j| {
                j.get("success").and_then(|v| v.as_bool()) == Some(true)
                    && j.get("data")
                        .and_then(|v| v.as_array())
                        .is_some_and(|v| v.is_empty())
            })
        });
        let reply = reply.unwrap_or_default();
        urls = grid_urls(&reply, wide);
        if !urls.is_empty() {
            break;
        }
        match lookup.next(game, &reply) {
            Some(next) => lookup = next,
            None => break,
        }
    }
    let _ = std::fs::create_dir_all(dir);
    let mut saved = vec![];
    for url in urls.iter().take(max) {
        let Some(bytes) = sys::get(url, None, 8 << 20) else {
            continue;
        };
        // Numbered by what was saved, so the cached run has no gaps; whole files only.
        let path = dir.join(format!("{base}-{}.img", saved.len()));
        if save(&path, &bytes).is_ok() {
            saved.push(path);
        }
    }
    if max > 1
        && urls.len() < max
        && saved.len() == urls.len()
        && (!urls.is_empty() || (answered && cached.is_empty()))
    {
        let _ = save(&count, &[saved.len() as u8]);
    }
    if saved.is_empty() {
        saved = cached;
    }
    let loaded = reached && (urls.is_empty() || !saved.is_empty());
    (saved, answered, loaded)
}
/// V1 `FetchCovers`: a cover for a game with none on this PC, from the cache or one download.
/// A `-none` file marks "SteamGridDB has nothing" so it is not asked again on every open; it
/// is only written when SteamGridDB answered (never for no key or offline). Worker thread only.
pub fn auto(game: &games::Game, dir: &Path) -> Option<String> {
    let none = dir.join(format!("{}-none", automatic_stem(game)));
    if fresh(&none) {
        return None;
    }
    let (files, answered, _) = fetch(game, dir, 1, false);
    if files.is_empty() && answered {
        let _ = save(&none, b"");
    }
    files.first().map(|p| p.to_string_lossy().into_owned())
}
/// Only the cached cover, no network: for the first, instant list.
pub fn cached(game: &games::Game, dir: &Path) -> Option<String> {
    let p = dir.join(format!("{}-0.img", automatic_stem(game)));
    p.is_file().then(|| p.to_string_lossy().into_owned())
}
/// A picture from the owner's PC, copied in beside the downloaded covers (so the cover stays if
/// the original moves) under a new name, never over the cover in use. At most 8 MB, as downloads.
pub fn own(key: &str, from: &Path, dir: &Path) -> std::io::Result<PathBuf> {
    let bytes = std::fs::read(from)?;
    if bytes.is_empty() || bytes.len() > 8 << 20 {
        return Err(std::io::ErrorKind::InvalidData.into());
    }
    std::fs::create_dir_all(dir)?;
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let path = dir.join(format!("{}-own{stamp}.img", stem(key)));
    save(&path, &bytes)?;
    Ok(path)
}
/// The file to store for a choice. A numbered download is overwritten by a later search, so
/// it is copied with `own`; anything else is stored as it is.
pub fn keep(key: &str, file: &str) -> std::io::Result<String> {
    let path = Path::new(file);
    let numbered = path.file_name().and_then(|n| n.to_str()).is_some_and(|n| {
        n.starts_with(&stem(key))
            && n.strip_suffix(".img")
                .and_then(|n| n.rsplit_once('-'))
                .is_some_and(|(_, i)| i.bytes().all(|b| b.is_ascii_digit()))
    });
    match path.parent() {
        Some(dir) if numbered && path.is_file() => {
            Ok(own(key, path, dir)?.to_string_lossy().into_owned())
        }
        _ => Ok(file.into()),
    }
}
/// The chooser shows the chosen picture under its own path (so OK without a new pick keeps
/// it): in place of the download it was copied from, else as the last of the eight.
pub fn as_chosen(files: &mut Vec<PathBuf>, chosen: Option<&str>) {
    let Some(chosen) = chosen.map(PathBuf::from) else {
        return;
    };
    if files.contains(&chosen) {
        return;
    }
    let Ok(bytes) = std::fs::read(&chosen) else {
        return;
    };
    match files
        .iter()
        .position(|f| std::fs::read(f).is_ok_and(|b| b == bytes))
    {
        Some(i) => files[i] = chosen,
        None => {
            files.truncate(7);
            files.push(chosen);
        }
    }
}
#[test]
fn a_chooser_keeps_the_chosen_picture() -> std::io::Result<()> {
    let dir = std::env::temp_dir().join(format!("gw-chosen-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir)?;
    let at = |n: &str, bytes: &[u8]| {
        std::fs::write(dir.join(n), bytes).expect("file");
        dir.join(n)
    };
    let (a, b) = (at("a-0.img", b"first"), at("a-1.img", b"second"));
    let own = at("a-own1.img", b"second");
    let chosen = own.to_string_lossy().into_owned();
    let mut files = vec![a.clone(), b];
    as_chosen(&mut files, Some(&chosen));
    assert_eq!(
        files,
        [a.clone(), own.clone()],
        "the download it was copied from"
    );
    let gone = at("a-own2.img", b"no longer offered");
    let mut files = vec![a.clone(); 8];
    as_chosen(&mut files, Some(&gone.to_string_lossy()));
    assert_eq!((files.len(), &files[7]), (8, &gone), "kept as a choice");
    std::fs::remove_dir_all(&dir)
}
pub(crate) fn save(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let part = path.with_extension("part");
    std::fs::write(&part, bytes)?;
    std::fs::rename(&part, path)
}
/// The cover cache's limit on disk.
const CAP: u64 = 200 << 20;
/// After a rescan: drop cached covers of games no longer in the library, then the oldest
/// files past `CAP`. Chosen covers (`keep_files`) always stay. Worker thread only.
pub fn tidy(dir: &Path, games: &[String], keep_files: &[String]) {
    let stems: HashSet<String> = games.iter().map(|k| stem(k)).collect();
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    let mut files: Vec<(std::time::SystemTime, u64, PathBuf)> = vec![];
    for e in entries.flatten() {
        let path = e.path();
        let name = e.file_name().to_string_lossy().into_owned();
        let Some((owner, _)) = name.split_once('-') else {
            continue;
        };
        if keep_files.iter().any(|k| Path::new(k).eq(path.as_path())) {
            continue;
        }
        if !stems.contains(owner) || name.ends_with(".part") {
            let _ = std::fs::remove_file(&path);
        } else if let Ok(m) = e.metadata() {
            files.push((m.modified().unwrap_or(std::time::UNIX_EPOCH), m.len(), path));
        }
    }
    let mut total: u64 = files.iter().map(|f| f.1).sum();
    files.sort();
    for (_, len, path) in files {
        if total <= CAP {
            break;
        }
        if std::fs::remove_file(&path).is_ok() {
            total -= len;
        }
    }
}
/// Wide Steam artwork when available. Otherwise use V1's soft wash of the
/// portrait. Decode, round and shade once on the existing cover worker.
/// `wide:<file>` is the banner the owner chose: that picture itself, centre cropped.
pub(crate) fn banner(path: &str, scale: f32) -> Option<Bitmap> {
    let (path, chosen) = match path.strip_prefix("wide:") {
        Some(p) => (p, true),
        None => (path, false),
    };
    let scale = scale.min(1.5);
    let w = (crate::ui::HERO_W as f32 * scale) as u32;
    let h = (crate::ui::HERO_H as f32 * scale) as u32;
    let mut art = if let Some(n) = path.strip_prefix("fixture:") {
        crate::art::cover(n.parse().ok()?, w, h, 18. * scale)
    } else if chosen {
        sys::decode(Path::new(path), w, h, 18. * scale)?
    } else {
        let path = Path::new(path);
        let name = path.file_name()?.to_str()?;
        let wide = ["library_600x900.jpg", "library_capsule.jpg"]
            .iter()
            .find_map(|suffix| {
                let prefix = name.strip_suffix(suffix)?;
                let sibling = path.with_file_name(format!("{prefix}library_hero.jpg"));
                sys::decode(&sibling, w, h, 18. * scale)
            });
        // Rounded at full size: a small picture's corner stretches into a square smudge.
        wide.or_else(|| {
            let mut soft = crate::art::enlarge(&sys::decode(path, 128, 26, 0.)?, w, h);
            crate::art::round(&mut soft, 18. * scale);
            Some(soft)
        })?
    };
    for row in Arc::make_mut(&mut art.bgra).chunks_exact_mut(art.width as usize * 4) {
        for (i, px) in row.as_chunks_mut::<4>().0.iter_mut().enumerate() {
            let x = i as f32 / art.width as f32;
            let shade = if x < 0.42 {
                240. - 40. * x / 0.42
            } else {
                200. - 160. * (x - 0.42) / 0.58
            };
            for c in &mut px[..3] {
                *c = (*c as f32 * (1. - shade / 255.)) as u8;
            }
        }
    }
    Some(art)
}

/// The grid's covers in memory: only what the visible rows (and an open sheet) show, plus a
/// few spare. A few workers decode them; a request that is no longer wanted (scrolled
/// away, cover changed) is skipped, and a late result for an old file is dropped. Decoded
/// covers join the grid a few per frame (`reveal`): the graphics driver keeps its upload
/// memory at the high-water mark of pixels sent at once, for as long as the process lives.
pub struct Cache {
    pub scale: f32,
    /// Grid rows that get cards.
    pub rows: Range<usize>,
    shown: HashMap<String, (String, Bitmap, u64)>,
    /// Decoded, waiting for their frame: (game, file, picture), oldest first.
    pending: Vec<(String, String, Bitmap)>,
    loading: Arc<Mutex<HashMap<String, String>>>,
    /// Files that do not decode, and whether as a banner.
    failed: HashSet<(bool, String)>,
    jobs: mpsc::Sender<(String, String, f32)>,
    tick: u64,
}
/// Pictures decoded at once: a screenful one after the other came well after its window.
const WORKERS: usize = 4;
/// Covers kept beyond what is on screen, for a short scroll back.
const SPARE: usize = 6;
type Done = Box<dyn Fn(String, String, Option<Bitmap>) + Send + Sync>;
fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}
/// The cover or, for a "hero:" key, the banner in this file.
fn picture(key: &str, path: &str, scale: f32) -> Option<Bitmap> {
    if key.starts_with("hero:") {
        return banner(path, scale);
    }
    let [w, h] = crate::ui::COVER.map(|v| (v as f32 * scale).round() as u32);
    match path.strip_prefix("fixture:") {
        // Made-up games: generated art, never a file.
        Some(n) => Some(crate::art::cover(n.parse().ok()?, w, h, 12. * scale)),
        None => sys::decode(Path::new(path), w, h, 12. * scale),
    }
}
impl Cache {
    /// `done` hands each decoded cover (game, file, picture) back to the UI thread.
    pub fn new(scale: f32, rows: Range<usize>, done: Done) -> Self {
        Self::with(WORKERS, scale, rows, done)
    }
    /// Reads no picture: every place says that its cover is on its way.
    pub fn places(scale: f32, rows: Range<usize>) -> Self {
        Self::with(0, scale, rows, Box::new(|_, _, _| {}))
    }
    fn with(workers: usize, scale: f32, rows: Range<usize>, done: Done) -> Self {
        let (jobs, queue) = mpsc::channel::<(String, String, f32)>();
        let loading = Arc::new(Mutex::new(HashMap::<String, String>::new()));
        let (queue, done) = (Arc::new(Mutex::new(queue)), Arc::new(done));
        for _ in 0..workers {
            let (queue, done, wanted) = (queue.clone(), done.clone(), loading.clone());
            std::thread::spawn(move || {
                let _com = glass_sys::status::Worker::new();
                loop {
                    // On its own line: the queue is free again while this one decodes.
                    let job = lock(&queue).recv();
                    let Ok((key, path, scale)) = job else { break };
                    if lock(&wanted).get(&key) != Some(&path) {
                        continue;
                    }
                    let b = picture(&key, &path, scale);
                    done(key, path, b);
                }
            });
        }
        Self {
            scale,
            rows,
            shown: HashMap::new(),
            pending: vec![],
            loading,
            failed: HashSet::new(),
            jobs,
            tick: 0,
        }
    }
    pub fn get(&self, key: &str) -> Option<&Bitmap> {
        self.shown.get(key).map(|e| &e.1)
    }
    /// What is on screen now: each game with its cover file (`None`: no art).
    pub fn want(&mut self, wanted: &[(&str, Option<&str>)]) {
        self.tick += 1;
        let mut loading = lock(&self.loading);
        loading.retain(|k, _| wanted.iter().any(|(w, _)| w == k));
        self.pending
            .retain(|(k, p, _)| wanted.contains(&(k.as_str(), Some(p.as_str()))));
        for &(key, path) in wanted {
            let Some(path) = path else {
                self.shown.remove(key);
                continue;
            };
            let queued = self.pending.iter().any(|(k, p, _)| k == key && p == path);
            match self.shown.get_mut(key) {
                Some(e) if e.0 == path => e.2 = self.tick,
                _ if queued
                    || loading.get(key).is_some_and(|p| p == path)
                    || self
                        .failed
                        .contains(&(key.starts_with("hero:"), path.to_owned())) => {}
                _ => {
                    loading.insert(key.into(), path.into());
                    let _ = self.jobs.send((key.into(), path.into(), self.scale));
                }
            }
        }
        let mut spare: Vec<(u64, String)> = self
            .shown
            .iter()
            .filter(|(k, _)| !wanted.iter().any(|(w, _)| w == k))
            .map(|(k, e)| (e.2, k.clone()))
            .collect();
        spare.sort_unstable_by(|a, b| b.cmp(a));
        for (_, k) in spare.into_iter().skip(SPARE) {
            self.shown.remove(&k);
        }
    }
    /// A decoded cover: kept only if that game still wants that file; it shows at the next
    /// `reveal`. True if it was kept.
    pub fn arrived(&mut self, key: String, path: String, b: Option<Bitmap>) -> bool {
        let mut loading = lock(&self.loading);
        if loading.get(&key) != Some(&path) {
            return false;
        }
        loading.remove(&key);
        match b {
            Some(b) => {
                self.pending.push((key, path, b));
                true
            }
            None => {
                self.failed.insert((key.starts_with("hero:"), path));
                false
            }
        }
    }
    /// Moves up to `n` decoded covers into the grid; true if any moved.
    pub fn reveal(&mut self, n: usize) -> bool {
        let n = n.min(self.pending.len());
        for (key, path, b) in self.pending.drain(..n) {
            self.shown.insert(key, (path, b, self.tick));
        }
        n > 0
    }
    /// Decoded covers still waiting for a frame.
    pub fn queued(&self) -> usize {
        self.pending.len()
    }
    /// Covers asked for and not decoded yet.
    pub fn waiting(&self) -> usize {
        lock(&self.loading).len()
    }
    /// Is this picture on its way?
    pub fn loading(&self, key: &str) -> bool {
        lock(&self.loading).contains_key(key) || self.pending.iter().any(|(k, ..)| k == key)
    }
    pub fn len(&self) -> usize {
        self.shown.len()
    }
    pub fn is_empty(&self) -> bool {
        self.shown.is_empty()
    }
}
#[test]
fn grid_reply() {
    let ok = r#"{"success":true,"data":[
        {"width":600,"height":900,"url":"https://cdn2.steamgriddb.com/grid/a.png"},
        {"width":920,"height":430,"url":"https://cdn2.steamgriddb.com/grid/b.png"},
        {"width":600,"height":900,"url":"https://example.invalid/c.png"},
        {"width":600,"height":900,"url":"https://cdn2.steamgriddb.com/grid/a.png"}]}"#;
    assert_eq!(
        grid_urls(ok, false),
        ["https://cdn2.steamgriddb.com/grid/a.png"]
    );
    let hero = r#"{"success":true,"data":[
        {"width":600,"height":900,"url":"https://cdn2.steamgriddb.com/grid/a.png"},
        {"width":1920,"height":620,"url":"https://cdn2.steamgriddb.com/hero/h.png"}]}"#;
    assert_eq!(
        grid_urls(hero, true),
        ["https://cdn2.steamgriddb.com/hero/h.png"]
    );
    assert!(grid_urls(r#"{"success":false,"data":[]}"#, false).is_empty());
    assert!(grid_urls("<html>", false).is_empty());
    assert_eq!(stem("steam:7").len(), 16);
    assert_ne!(stem("steam:7"), stem("steam:8"));
}
#[test]
fn cache_follows_screen_and_choice() {
    let (tx, rx) = mpsc::channel();
    let done: Done = Box::new(move |k, p, b| {
        let _ = tx.send((k, p, b));
    });
    let mut c = Cache::new(0.25, 0..1, done);
    let settle = |c: &mut Cache, n: usize| {
        for _ in 0..n {
            let (k, p, b) = rx
                .recv_timeout(std::time::Duration::from_secs(5))
                .expect("decoded");
            c.arrived(k, p, b);
        }
        // A few per frame: 10 decoded covers take three reveals of four.
        assert!(c.reveal(4) && c.queued() == n.saturating_sub(4));
        while c.reveal(4) {}
    };
    let screen: Vec<(String, String)> = (0..10)
        .map(|i| (format!("steam:{i}"), format!("fixture:{i}")))
        .collect();
    let view = |r: Range<usize>| -> Vec<(&str, Option<&str>)> {
        screen[r]
            .iter()
            .map(|(k, p)| (k.as_str(), Some(p.as_str())))
            .collect()
    };
    c.want(&view(0..10));
    settle(&mut c, 10);
    assert_eq!(c.len(), 10);
    // Scrolled on: off-screen covers go, beyond a few spare.
    c.want(&view(9..10));
    assert_eq!(c.len(), 1 + SPARE);
    // A newly chosen cover replaces the shown one once decoded; a stale result is dropped.
    c.want(&[("steam:9", Some("fixture:42"))]);
    assert!(!c.arrived("steam:9".into(), "fixture:9".into(), None));
    settle(&mut c, 1);
    let fresh = crate::art::cover(42, 36, 54, 3.);
    assert!(c.get("steam:9").is_some_and(|b| b.bgra == fresh.bgra));
    // Cover reset to none: dropped.
    c.want(&[("steam:9", None)]);
    assert!(c.get("steam:9").is_none());
}
/// A big banner first held every cover back until it was read.
#[test]
fn a_slow_picture_does_not_hold_the_others() {
    let (tx, rx) = mpsc::channel();
    let (go, held) = mpsc::channel::<()>();
    let held = Mutex::new(held);
    let soon = std::time::Duration::from_secs(5);
    let mut c = Cache::new(
        0.25,
        0..1,
        Box::new(move |k, _, _| {
            if k == "hero:a" {
                let _ = lock(&held).recv_timeout(2 * soon);
            }
            let _ = tx.send(k);
        }),
    );
    c.want(&[
        ("hero:a", Some("fixture:1")),
        ("a", Some("fixture:1")),
        ("b", Some("fixture:2")),
    ]);
    let mut got: Vec<_> = (0..2).filter_map(|_| rx.recv_timeout(soon).ok()).collect();
    got.sort_unstable();
    assert_eq!(got, ["a", "b"]);
    let _ = go.send(());
    assert_eq!(rx.recv_timeout(soon).as_deref(), Ok("hero:a"));
}
#[test]
fn tidy_keeps_library_and_choices() {
    let dir = std::env::temp_dir().join(format!("p7-covers-{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("dir");
    let file = |key: &str, i: usize| dir.join(format!("{}-{i}.img", stem(key)));
    save(&file("steam:1", 0), b"a").expect("save");
    save(&file("steam:2", 0), b"b").expect("save");
    save(&file("steam:3", 0), b"c").expect("save");
    std::fs::write(file("steam:1", 1).with_extension("part"), b"half").expect("part");
    let chosen = file("steam:3", 0).to_string_lossy().into_owned();
    tidy(&dir, &["steam:1".into()], &[chosen]);
    let mut left: Vec<String> = std::fs::read_dir(&dir)
        .expect("read")
        .flatten()
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .collect();
    left.sort();
    let mut want = vec![
        format!("{}-0.img", stem("steam:1")),
        format!("{}-0.img", stem("steam:3")),
    ];
    want.sort();
    assert_eq!(left, want);
    let _ = std::fs::remove_dir_all(&dir);
}
#[test]
fn own_pictures_are_copied_by_hash_and_capped() -> std::io::Result<()> {
    let dir = std::env::temp_dir().join(format!("gw-own-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir)?;
    let src = dir.join("My Cover.png");
    std::fs::write(&src, b"picture")?;
    let a = own("steam:7", &src, &dir.join("covers"))?;
    let b = own("steam:7", &src, &dir.join("covers"))?;
    // Named by the game's hash (no title), new each time, never one of the numbered downloads.
    let name = a
        .file_name()
        .unwrap_or_default()
        .to_string_lossy()
        .into_owned();
    assert!(name.starts_with(&format!("{}-own", stem("steam:7"))) && a != b);
    assert_eq!(std::fs::read(&a)?, b"picture");
    std::fs::write(&src, vec![0u8; 7 << 20])?;
    assert!(own("steam:7", &src, &dir.join("covers")).is_ok());
    std::fs::write(&src, vec![0u8; (8 << 20) + 1])?;
    assert!(own("steam:7", &src, &dir.join("covers")).is_err());
    std::fs::write(&src, b"")?;
    assert!(own("steam:7", &src, &dir.join("covers")).is_err());
    // A tidy keeps them while the game is in the library.
    tidy(&dir.join("covers"), &["steam:7".into()], &[]);
    assert!(a.is_file() && b.is_file());
    std::fs::remove_dir_all(&dir)
}
#[test]
fn auto_uses_cache_and_marks_nothing() {
    let dir = std::env::temp_dir().join(format!("g1-auto-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("dir");
    let game = |key: &str| games::Game {
        key: key.into(),
        name: "Sample".into(),
        location: String::new(),
        cover: None,
    };
    save(&dir.join(format!("{}-0.img", stem("epic:A"))), b"x").expect("save");
    let hit = dir.join(format!("{}-0.img", stem("epic:A")));
    assert_eq!(
        auto(&game("epic:A"), &dir),
        Some(hit.to_string_lossy().into_owned())
    );
    assert_eq!(cached(&game("epic:A"), &dir), auto(&game("epic:A"), &dir));
    // Marked as having nothing: no lookup at all.
    save(&dir.join(format!("{}-none", stem("epic:B"))), b"").expect("save");
    assert_eq!(auto(&game("epic:B"), &dir), None);
    assert_eq!(cached(&game("epic:B"), &dir), None);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn cover_match_ignores_old_mod_art_without_changing_manual_selection() {
    let mut game = games::Game {
        key: "manual:1".into(),
        name: "Example".into(),
        location: String::new(),
        cover: None,
    };
    let old = stem(&game.key);
    assert_eq!(automatic_stem(&game), old);
    game.name = "GTA VI".into();
    assert_ne!(automatic_stem(&game), old);
    game.cover = Some("chosen.img".into());
    assert!(matches!(
        game.cover_lookup(|_, _| None),
        games::CoverLookup::Local(_)
    ));
}

#[test]
fn chosen_banner_decodes_at_full_width() {
    let _com = glass_sys::status::Worker::new();
    let dir = std::env::temp_dir().join(format!("gw-hero-{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("dir");
    let path = dir.join("hero.png");
    glass_ui::diagnostics::png(&path, 1920, 620, vec![255; 1920 * 620 * 4]).expect("png");
    let got = banner(&format!("wide:{}", path.to_string_lossy()), 1.);
    let _ = std::fs::remove_dir_all(&dir);
    assert_eq!(got.map(|b| b.width), Some(crate::ui::HERO_W));
}

/// A game with only a portrait: the banner's corner was a tiny picture's, stretched to a smudge.
#[test]
fn a_banner_from_a_portrait_has_a_clean_corner() {
    let _com = glass_sys::status::Worker::new();
    let dir = std::env::temp_dir().join(format!("gw-soft-{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("dir");
    let path = dir.join("cover.png");
    glass_ui::diagnostics::png(&path, 600, 900, vec![255; 600 * 900 * 4]).expect("png");
    let got = banner(&path.to_string_lossy(), 1.).expect("banner");
    let _ = std::fs::remove_dir_all(&dir);
    assert_eq!(
        (got.width, got.height),
        (crate::ui::HERO_W, crate::ui::HERO_H)
    );
    for y in 0..24 {
        for x in 0..24 {
            let alpha = got.bgra[((y * got.width + x) * 4 + 3) as usize];
            let want = crate::art::corner(x, y, got.width, got.height, 18.) * 255.;
            assert!((f32::from(alpha) - want).abs() <= 1., "{x} {y}: {alpha}");
        }
    }
}
