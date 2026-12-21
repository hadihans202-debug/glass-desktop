//! Local lyrics, the owner-approved built-in online sources (LRCLIB, NetEase, Megalobiz, Lrcmux, Genius), the owner's
//! script and an explicitly enabled owner endpoint. Only title, artist and length leave the PC. Results are cached on
//! disk under a hash of the song (never its name). Songs and lyrics never enter diagnostics.
use crate::Data;
use ::lyrics::{
    Source, Track,
    online::{self, Hit, Http, Online},
};
use std::{
    collections::BTreeMap,
    io::Read,
    path::{Path, PathBuf},
    sync::{Arc, Mutex, PoisonError, atomic::AtomicBool},
    thread,
    time::{Duration, Instant, SystemTime},
};

/// One place in the asking order. The owner's folder is not one: it always comes first.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Slot {
    Online(Online),
    Script,
    Custom,
}
impl Slot {
    fn id(self) -> &'static str {
        match self {
            Self::Online(o) => o.id(),
            Self::Script => "script",
            Self::Custom => "custom",
        }
    }
}

#[derive(Clone, PartialEq)]
pub struct Options {
    pub enabled: bool,
    folder: Option<PathBuf>,
    custom: Option<String>,
    script: Option<PathBuf>,
    /// The sources to ask, enabled ones only, in order.
    order: Vec<Slot>,
    offsets: BTreeMap<String, i64>,
}
impl Default for Options {
    fn default() -> Self {
        Self::from_values(&BTreeMap::new())
    }
}
fn benched(value: Option<&String>) -> bool {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs_f64()
        / 86400.
        + 25569.;
    value
        .and_then(|v| v.parse::<f64>().ok())
        .is_some_and(|until| until.is_finite() && until > now)
}
impl Options {
    pub fn from_values(v: &BTreeMap<String, String>) -> Self {
        let enabled =
            |k: &str| !matches!(v.get(k).map(String::as_str), Some("0" | "off" | "false"));
        let folder = if enabled("lyrics_src_folder") {
            v.get("lyrics_folder")
                .filter(|v| !v.trim().is_empty())
                .map(PathBuf::from)
                .or_else(|| {
                    std::env::var_os("USERPROFILE")
                        .map(|p| PathBuf::from(p).join("Music").join("Lyrics"))
                })
        } else {
            None
        };
        let offsets = v
            .iter()
            .filter_map(|(k, v)| {
                let id = k.strip_prefix("lyrics_offset_")?;
                let offset = v.parse::<f64>().ok()?;
                (id.len() == 8 && offset.is_finite())
                    .then(|| (id.to_owned(), (offset * 1000.) as i64))
            })
            .collect();
        let script = v
            .get("lyrics_script")
            .filter(|p| {
                Path::new(p).is_absolute()
                    && enabled("lyrics_src_script")
                    && !benched(v.get("lyrics_off_script"))
            })
            .map(PathBuf::from);
        let custom = v
            .get("lyrics_custom_url")
            .filter(|_| {
                v.get("lyrics_network").is_some_and(|s| s == "1")
                    && enabled("lyrics_src_custom")
                    && enabled("lyrics")
            })
            .cloned();
        // Saved order first, then the rest: built-ins in the default order, then script/custom.
        let saved: Vec<&str> = v
            .get("lyrics_order")
            .map_or(vec![], |o| o.split(',').map(str::trim).collect());
        let custom_first = saved
            .iter()
            .find(|k| matches!(**k, "script" | "custom"))
            .is_some_and(|k| *k == "custom");
        let tail = if custom_first {
            ["custom", "script"]
        } else {
            ["script", "custom"]
        };
        let mut order = Vec::new();
        for id in saved
            .iter()
            .copied()
            .chain(Online::ALL.map(Online::id))
            .chain(tail)
        {
            let slot = match id {
                "script" => script.is_some().then_some(Slot::Script),
                "custom" => custom.is_some().then_some(Slot::Custom),
                _ => Online::from_id(id)
                    .filter(|o| {
                        !matches!(o, Online::Netease | Online::Megalobiz)
                            && enabled("lyrics_network")
                            && enabled(&format!("lyrics_src_{}", o.id()))
                            && !benched(v.get(&format!("lyrics_off_{}", o.id())))
                    })
                    .map(Slot::Online),
            };
            if let Some(slot) = slot
                && !order.contains(&slot)
            {
                order.push(slot)
            }
        }
        Self {
            enabled: enabled("lyrics"),
            script,
            custom,
            order,
            folder,
            offsets,
        }
    }
    /// Changes whenever the sources, their order, the script or the custom address change: part of the cache key.
    fn salt(&self) -> u64 {
        let order: Vec<_> = self.order.iter().map(|s| s.id()).collect();
        fnv(&[
            &order.join(","),
            &self
                .script
                .as_ref()
                .map_or(String::new(), |p| p.to_string_lossy().into_owned()),
            self.custom.as_deref().unwrap_or(""),
        ])
    }
    pub(crate) fn track_key(d: &Data) -> String {
        let hash = d
            .title
            .encode_utf16()
            .chain("|".encode_utf16())
            .chain(d.artist.encode_utf16())
            .fold(2166136261u32, |h, c| {
                (h ^ u32::from(c)).wrapping_mul(16777619)
            });
        format!("lyrics_offset_{hash:08x}")
    }
    pub(crate) fn offset(&self, d: &Data) -> i64 {
        self.offsets
            .get(&Self::track_key(d)[14..])
            .copied()
            .unwrap_or(0)
    }
}

#[derive(Clone, Default)]
pub struct Lyrics {
    pub script_blocked: bool,
    track: Option<Arc<Track>>,
    duration: i64,
    adjustment: i64,
    fit_cache: std::cell::RefCell<Option<Fitted>>,
}
#[derive(Clone)]
struct Fitted {
    line: String,
    split: usize,
    output: (String, String),
}
/// One background conversion at a time. A new track invalidates a late result.
#[derive(Default)]
pub struct ScriptChoice {
    pub latin: bool,
    source: Option<Arc<Track>>,
    converted: Option<Arc<Track>>,
    worker: Option<thread::JoinHandle<Option<Track>>>,
}
impl ScriptChoice {
    pub fn pending(&self) -> bool {
        self.worker.is_some()
    }
    pub fn sync(&mut self, data: &mut Data, opts: &Options) -> bool {
        let lyrics = &mut data.lyrics;
        let current = lyrics.track.as_ref();
        let matches = |t: &Arc<Track>| current.is_some_and(|c| Arc::ptr_eq(t, c));
        if !self.source.as_ref().is_some_and(matches)
            && !self.converted.as_ref().is_some_and(matches)
        {
            if let Some(worker) = &self.worker {
                if !worker.is_finished() {
                    return false;
                }
                self.worker.take();
            }
            self.source = None;
            self.converted = None;
            if !self.latin {
                return false;
            }
            let Some(track) = current.cloned() else {
                return false;
            };
            let search = (opts.enabled && opts.order.contains(&Slot::Online(Online::Lrclib)))
                .then(|| (data.title.clone(), data.artist.clone(), data.duration));
            self.source = Some(track.clone());
            self.worker = thread::Builder::new()
                .name("lyrics-script-display".into())
                .spawn(move || {
                    if let Some((title, artist, duration)) = search
                        && !BENCH.off(Online::Lrclib)
                        && track
                            .lines
                            .iter()
                            .any(|l| l.text.chars().any(|c| c.is_alphabetic() && c > '\u{024f}'))
                        && let Some(found) =
                            online::romanized(&mut Net, &title, &artist, duration as u32, &track)
                    {
                        return Some(found);
                    }
                    let mut roman = glass_sys::roman::Roman::open()?;
                    track.map_script(|s| roman.convert(s))
                })
                .ok();
            if self.worker.is_none() {
                // Reset the script control and permit a fresh tap on this track.
                self.source = None;
                self.latin = false;
            }
            return true;
        }
        if self.worker.as_ref().is_some_and(|t| t.is_finished()) {
            self.converted = self
                .worker
                .take()
                .and_then(|t| t.join().ok())
                .flatten()
                .map(Arc::new);
            if self.converted.is_none() {
                self.source = None;
                self.latin = false;
                return true;
            }
        }
        let target = if self.latin {
            self.converted.as_ref()
        } else {
            self.source.as_ref()
        };
        if let Some(t) = target
            && !matches(t)
        {
            lyrics.track = Some(t.clone());
            lyrics.fit_cache.take();
            return true;
        }
        false
    }
}
impl Lyrics {
    pub fn fixture() -> Self {
        let mut v = Self::default();
        v.add("[00:00]A light on the water\n[01:11]<01:11>We <01:11.60>chase <01:12.25>the <01:13>moon\n[01:15]Into the blue",195);
        v
    }
    pub fn highlight(&self, position_ms: u64) -> Option<(&str, &str)> {
        self.track.as_ref()?.highlight(
            position_ms.try_into().unwrap_or(i64::MAX),
            self.adjustment,
            self.duration,
        )
    }
    // Schedule exactly at the next change of the source's timed prefix.
    // Compare the line index too, since adjacent refrains can repeat.
    pub(crate) fn next_change(&self, ms: u64, limit: u64) -> u64 {
        let Some(track) = &self.track else {
            return limit;
        };
        let key = |t: u64| {
            (
                track.active(t.min(i64::MAX as u64) as i64, self.adjustment),
                self.highlight(t).map(|v| v.0.len()),
            )
        };
        let initial = key(ms);
        if key(ms.saturating_add(limit)) == initial {
            return limit;
        }
        let (mut lo, mut hi) = (0, limit);
        while hi - lo > 1 {
            let mid = (lo + hi) / 2;
            if key(ms.saturating_add(mid)) == initial {
                lo = mid
            } else {
                hi = mid
            }
        }
        hi
    }
    pub(crate) fn line_at(&self, ms: u64, delta: isize) -> Option<(&str, u64)> {
        let track = self.track.as_ref()?;
        let active = track
            .active(ms.try_into().ok()?, self.adjustment)
            .map_or(-1, |i| i as isize);
        let line = track
            .lines
            .get(usize::try_from(active.checked_add(delta)?).ok()?)?;
        let at = line
            .ms
            .saturating_sub(track.offset_ms)
            .saturating_sub(self.adjustment);
        Some((&line.text, at.max(0) as u64))
    }
    pub fn next_line(&self, ms: u64) -> Option<&str> {
        let track = self.track.as_ref()?;
        let index = track
            .active(ms.try_into().ok()?, self.adjustment)
            .map_or(0, |i| i + 1);
        Some(&track.lines.get(index)?.text)
    }
    pub fn is_loaded(&self) -> bool {
        self.track.is_some()
    }
    pub fn guessed(&self) -> bool {
        self.track
            .as_ref()
            .is_some_and(|t| t.source == Source::Plain)
    }
    pub(crate) fn retime(&mut self, length: u64, adjustment: i64) {
        self.duration = i64::try_from(length).unwrap_or(i64::MAX);
        self.adjustment = adjustment;
    }
    pub fn nudge(&mut self, delta_ms: i64) {
        self.adjustment = if delta_ms == 0 {
            0
        } else {
            self.adjustment.saturating_add(delta_ms)
        }
    }
    pub fn add(&mut self, text: &str, duration_seconds: u64) -> bool {
        let duration = i64::try_from(duration_seconds.saturating_mul(1000)).unwrap_or(i64::MAX);
        if text.contains('\0') || text.lines().any(|l| l.len() > 8192) {
            return false;
        }
        let Some(track) =
            Track::parse(Source::Owner, text).or_else(|| Track::plain(text, duration))
        else {
            return false;
        };
        self.duration = duration;
        self.track = Some(Arc::new(track));
        true
    }
}

/// First strong letter chooses the edge to align the highlighted prefix.
pub fn rtl(text: &str) -> bool {
    text.chars().find(|c|c.is_alphabetic()).is_some_and(|c|matches!(c as u32,0x0590..=0x08ff|0xfb1d..=0xfdff|0xfe70..=0xfefc|0x10800..=0x10fff|0x1e800..=0x1eeff))
}
/// The measure closure can saturate at 264. Keep complete words so grapheme
/// clusters, emoji sequences and bidi text go to DirectWrite in logical order.
/// A lone oversized word uses the text layer's native trimming.
pub fn fit(d: &Data, ms: u64, measure: impl Fn(&str) -> u32) -> Option<(String, String)> {
    let (lit, dim) = d.lyrics.highlight(ms)?;
    let text = format!("{lit}{dim}");
    let cache = &d.lyrics.fit_cache;
    if let Some(hit) = cache.borrow().as_ref()
        && hit.line == text
        && hit.split == lit.len()
    {
        return Some(hit.output.clone());
    }
    let output = fit_line(&text, lit, dim, measure)?;
    cache.replace(Some(Fitted {
        line: text,
        split: lit.len(),
        output: output.clone(),
    }));
    Some(output)
}
fn fit_line(
    text: &str,
    lit: &str,
    dim: &str,
    measure: impl Fn(&str) -> u32,
) -> Option<(String, String)> {
    if measure(text) < 264 {
        return Some((text.to_owned(), lit.to_owned()));
    }
    let mut start = lit
        .trim_end()
        .rfind(char::is_whitespace)
        .map_or(0, |i| i + lit[i..].chars().next().map_or(0, char::len_utf8));
    let mut end = lit.len() + dim.find(char::is_whitespace).unwrap_or(dim.len());
    if lit.ends_with(char::is_whitespace) {
        end = lit.len()
    }
    // Expand around the active word. Do not remeasure an unbounded number of
    // zero-width words from an external response.
    for _ in 0..32 {
        let mut changed = false;
        if end < text.len() {
            let suffix = text[end..].trim_start();
            let next = text.len() - suffix.len()
                + suffix.find(char::is_whitespace).unwrap_or(suffix.len());
            if measure(&text[start..next]) < 264 {
                end = next;
                changed = true
            }
        }
        if start > 0 {
            let prev = text[..start]
                .trim_end()
                .char_indices()
                .rev()
                .find(|(_, c)| c.is_whitespace())
                .map_or(0, |(i, c)| i + c.len_utf8());
            if measure(&text[prev..end]) < 264 {
                start = prev;
                changed = true
            }
        }
        if !changed {
            break;
        }
    }
    Some((
        text[start..end].trim_end().to_owned(),
        lit[start..].trim_end().to_owned(),
    ))
}

#[derive(Clone)]
struct Request {
    album: String,
    title: String,
    artist: String,
    duration: u64,
    folder: Option<PathBuf>,
    custom: Option<String>,
    script: Option<PathBuf>,
    order: Vec<Slot>,
    /// Where answers are kept; `None` = no cache.
    cache: Option<PathBuf>,
    salt: u64,
    cancelled: Arc<AtomicBool>,
    adjustment: i64,
}
/// What the asked sources said. The first synced answer wins, else the first plain one.
#[derive(Default)]
struct Chain {
    synced: Option<String>,
    plain: Option<String>,
    /// Every source in the order really answered (none failed, benched, cancelled or came back empty from the owner's own).
    complete: bool,
    blocked: bool,
}
/// Sources that failed are left alone for a day in this process (nothing is written to settings).
struct Bench(Mutex<Vec<(Online, Instant)>>);
static BENCH: Bench = Bench(Mutex::new(Vec::new()));
impl Bench {
    fn off(&self, o: Online) -> bool {
        let mut g = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        g.retain(|(_, t)| t.elapsed() < Duration::from_secs(86400));
        g.iter().any(|(x, _)| *x == o)
    }
    fn set(&self, o: Online) {
        self.0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push((o, Instant::now()))
    }
}
/// The rules `Lyrics::add` applies, so a chosen answer can always be shown.
fn valid(text: &str) -> bool {
    !text.contains('\0') && !text.lines().any(|l| l.len() > 8192)
}
fn classify(text: &str) -> Option<Hit> {
    if !valid(text) {
        None
    } else if Track::parse(Source::Owner, text).is_some() {
        Some(Hit::Synced(text.to_owned()))
    } else {
        Track::plain(text, 0).map(|_| Hit::Plain(text.to_owned()))
    }
}
/// Asks `order` until a synced answer. `owner` returns the text of the script / custom address.
fn run_chain(
    order: &[Slot],
    bench: &Bench,
    cancelled: &AtomicBool,
    http: &mut impl Http,
    (title, artist, secs): (&str, &str, u32),
    mut owner: impl FnMut(Slot) -> Option<String>,
) -> Chain {
    let mut out = Chain {
        complete: true,
        ..Default::default()
    };
    for &slot in order {
        if cancelled.load(std::sync::atomic::Ordering::Acquire) {
            out.complete = false;
            break;
        }
        let hit = match slot {
            Slot::Online(o) if bench.off(o) => None,
            Slot::Online(o) => match online::ask(http, o, title, artist, secs) {
                Ok(h) => h
                    .map(|h| match h {
                        Hit::Plain(t) => Hit::Plain(online::clean_plain(&t)),
                        h => h,
                    })
                    .and_then(|h| match h {
                        Hit::Synced(t) | Hit::Plain(t) if !valid(&t) => None,
                        Hit::Plain(t) if t.trim().is_empty() => None,
                        h => Some(h),
                    }),
                Err(()) => {
                    bench.set(o);
                    None
                }
            },
            Slot::Script | Slot::Custom => owner(slot).and_then(|t| classify(&t)),
        };
        // Not answered, or nothing for the song from the owner's own: no "none" may be remembered.
        if hit.is_none() && !matches!(slot, Slot::Online(o) if !bench.off(o)) {
            out.complete = false;
        }
        match hit {
            Some(Hit::Synced(t)) => {
                out.synced = Some(t);
                break;
            }
            Some(Hit::Plain(t)) if out.plain.is_none() => out.plain = Some(t),
            _ => {}
        }
    }
    out
}
/// The built-in sources' transport. Tests never touch the network.
struct Net;
impl Http for Net {
    fn get(&mut self, url: &str) -> Result<Option<String>, ()> {
        #[cfg(test)]
        {
            let _ = url;
            Err(())
        }
        #[cfg(not(test))]
        glass_sys::lyrics_server::get(url)
    }
}

impl Request {
    fn matches(&self, d: &Data) -> bool {
        self.album == d.album
            && self.title == d.title
            && self.artist == d.artist
            && self.duration == d.duration
    }
    /// Sites and files list "Song (feat. X)" as "Song": a miss is asked again without it (V1 L63).
    fn load(&self) -> Lyrics {
        let found = self.load_title(&self.title);
        let bare = bare(&self.title);
        if found.track.is_some()
            || bare == self.title
            || self.cancelled.load(std::sync::atomic::Ordering::Acquire)
        {
            return found;
        }
        let mut again = self.load_title(&bare);
        again.script_blocked |= found.script_blocked;
        again
    }
    fn load_title(&self, title: &str) -> Lyrics {
        let mut result = Lyrics {
            adjustment: self.adjustment,
            ..Default::default()
        };
        let mut plain = None;
        for ext in ["lrc", "txt"] {
            if let Some(folder) = &self.folder
                && let Some(text) = read_local(folder, &self.artist, title, ext)
            {
                if result.add(&text, self.duration) && !result.guessed() {
                    return result;
                }
                if result.guessed() && plain.is_none() {
                    plain = Some(result.clone());
                }
            }
        }
        let chain = self.chain(title);
        result.script_blocked |= chain.blocked;
        if let Some(text) = chain.synced
            && result.add(&text, self.duration)
        {
            return result;
        }
        if plain.is_none()
            && let Some(text) = chain.plain
            && result.add(&text, self.duration)
        {
            plain = Some(result.clone());
        }
        plain.unwrap_or(result)
    }
    /// The cached answer for the song, else every source in order (and the answer is cached).
    fn chain(&self, title: &str) -> Chain {
        if self.order.is_empty() {
            return Chain::default();
        }
        let secs = u32::try_from(self.duration).unwrap_or(u32::MAX);
        let key = fnv(&[
            title,
            &self.artist,
            &self.duration.to_string(),
            &self.salt.to_string(),
        ]);
        if let Some(dir) = &self.cache
            && let Some(hit) = cache_read(dir, key, SystemTime::now())
        {
            let mut out = Chain {
                complete: true,
                ..Default::default()
            };
            match hit {
                Cached::Synced(t) => out.synced = Some(t),
                Cached::Plain(t) => out.plain = Some(t),
                Cached::None => {}
            }
            return out;
        }
        let blocked = std::cell::Cell::new(false);
        let mut out = run_chain(
            &self.order,
            &BENCH,
            &self.cancelled,
            &mut Net,
            (title, &self.artist, secs),
            |slot| match slot {
                Slot::Custom => self.custom.as_ref().and_then(|url| {
                    glass_sys::lyrics_server::fetch(url, title, &self.artist, self.duration)
                }),
                _ => self.script.as_deref().and_then(|path| {
                    if glass_sys::lyrics_server::script::elevated() == Some(true) {
                        blocked.set(true);
                        return None;
                    }
                    glass_sys::lyrics_server::script::fetch(
                        path,
                        &self.artist,
                        title,
                        self.duration,
                        &self.album,
                        &self.cancelled,
                    )
                }),
            },
        );
        out.blocked = blocked.get();
        out.complete &= !out.blocked;
        if let Some(dir) = &self.cache {
            // A synced answer is final; plain or "none" only when nothing was left unasked.
            match (&out.synced, &out.plain, out.complete) {
                (Some(t), _, _) => cache_write(dir, key, &Cached::Synced(t.clone())),
                (None, Some(t), true) => cache_write(dir, key, &Cached::Plain(t.clone())),
                (None, None, true) => cache_write(dir, key, &Cached::None),
                _ => {}
            }
        }
        out
    }
}

fn fnv(parts: &[&str]) -> u64 {
    parts
        .iter()
        .flat_map(|p| p.bytes().chain([0xff]))
        .fold(0xcbf29ce484222325u64, |h, b| {
            (h ^ u64::from(b)).wrapping_mul(0x100000001b3)
        })
}

/// One file per song in `%LOCALAPPDATA%\GlassV2\lyrics`, named by a hash. The last line marks a complete write.
enum Cached {
    Synced(String),
    Plain(String),
    None,
}
const END: &str = "\n#glass-end\n";
const NONE_DAYS: u64 = 7;
fn cache_dir() -> Option<PathBuf> {
    std::env::var_os("LOCALAPPDATA").map(|p| PathBuf::from(p).join("GlassV2").join("lyrics"))
}
fn cache_read(dir: &Path, key: u64, now: SystemTime) -> Option<Cached> {
    let path = dir.join(format!("{key:016x}.lrc"));
    let meta = path.metadata().ok()?;
    if !meta.is_file() || meta.len() > 5_000_000 {
        return None;
    }
    let text = std::fs::read_to_string(&path).ok()?;
    let body = text.strip_suffix(END)?;
    let (kind, body) = body.split_once('\n').unwrap_or((body, ""));
    match kind {
        "S" => Some(Cached::Synced(body.to_owned())),
        "P" => Some(Cached::Plain(body.to_owned())),
        "N" => (now
            .duration_since(meta.modified().ok()?)
            .unwrap_or_default()
            < Duration::from_secs(NONE_DAYS * 86400))
        .then_some(Cached::None),
        _ => None,
    }
}
fn cache_write(dir: &Path, key: u64, value: &Cached) {
    let (kind, body) = match value {
        Cached::Synced(t) => ("S", t.as_str()),
        Cached::Plain(t) => ("P", t.as_str()),
        Cached::None => ("N", ""),
    };
    let text = if body.is_empty() {
        format!("{kind}{END}")
    } else {
        format!("{kind}\n{body}{END}")
    };
    if std::fs::create_dir_all(dir).is_ok()
        && std::fs::write(dir.join(format!("{key:016x}.lrc")), text).is_ok()
    {
        cache_trim(dir);
    }
}
/// Over 3000 files: the oldest go until 2500 are left.
fn cache_trim(dir: &Path) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    let mut files: Vec<_> = entries
        .filter_map(|e| {
            let e = e.ok()?;
            let m = e.metadata().ok()?;
            (m.is_file() && e.path().extension().is_some_and(|x| x == "lrc"))
                .then(|| Some((m.modified().ok()?, e.path())))?
        })
        .collect();
    if files.len() > 3000 {
        files.sort();
        let extra = files.len() - 2500;
        for (_, p) in files.into_iter().take(extra) {
            let _ = std::fs::remove_file(p);
        }
    }
}

/// The title without a credit in brackets: "(feat. X)", "[ft. X]", "(featuring X)", and
/// "(with X)" when a capitalised name follows a lowercase "with" ("(With Me)" is the title's).
fn bare(title: &str) -> String {
    online::strip_credits(title)
}
#[test]
fn credits_are_dropped_from_titles() {
    assert_eq!(bare("Song (feat. X & Y)"), "Song");
    assert_eq!(bare("Song [ft. X] - Remix"), "Song - Remix");
    assert_eq!(bare("Sunflower (with Swae Lee)"), "Sunflower");
    assert_eq!(bare("Stay (With Me)"), "Stay (With Me)");
    assert_eq!(bare("Plain (Live"), "Plain (Live");
    assert_eq!(bare("Featherweight (Acoustic)"), "Featherweight (Acoustic)");
}
fn read_local(folder: &Path, artist: &str, title: &str, ext: &str) -> Option<String> {
    use std::path::{Component, Prefix};
    if !folder.is_absolute()
        || !matches!(folder.components().next(),Some(Component::Prefix(p)) if matches!(p.kind(),Prefix::Disk(_)))
    {
        return None;
    }
    let name = if artist.is_empty() {
        format!("{title}.{ext}")
    } else {
        format!("{artist} - {title}.{ext}")
    };
    if name.contains(['/', '\\', ':', '*', '?', '"', '<', '>', '|'])
        || name.chars().any(char::is_control)
        || name.encode_utf16().count() > 255
    {
        return None;
    }
    let path = folder.join(name);
    if !path.symlink_metadata().ok()?.is_file() {
        return None;
    }
    let mut contents = String::new();
    std::fs::File::open(path)
        .ok()?
        .take(1_048_577)
        .read_to_string(&mut contents)
        .ok()?;
    (contents.len() <= 1_048_576).then_some(contents)
}

/// At most one worker and one coalesced replacement. A late response cannot replace a paste.
#[derive(Default)]
pub struct Loader {
    running: Option<thread::JoinHandle<Lyrics>>,
    active: Option<Request>,
    queued: Option<Request>,
}
impl Loader {
    pub fn request(&mut self, opts: &Options, d: &Data) {
        self.cancel();
        if opts.enabled && !d.title.is_empty() && (opts.folder.is_some() || !opts.order.is_empty())
        {
            let request = Request {
                folder: opts.folder.clone(),
                custom: opts.custom.clone(),
                script: opts.script.clone(),
                album: d.album.clone(),
                order: opts.order.clone(),
                cache: cache_dir(),
                salt: opts.salt(),
                cancelled: Default::default(),
                title: d.title.clone(),
                artist: d.artist.clone(),
                duration: d.duration,
                adjustment: opts.offset(d),
            };
            if self.running.is_some() {
                self.queued = Some(request)
            } else {
                self.start(request)
            }
        }
    }
    fn start(&mut self, request: Request) {
        let item = request.clone();
        self.running = thread::Builder::new()
            .name("local-lyrics".into())
            .spawn(move || item.load())
            .ok();
        self.active = Some(request);
    }
    pub fn cancel(&mut self) {
        if let Some(old) = self.active.take() {
            old.cancelled
                .store(true, std::sync::atomic::Ordering::Release);
        }
        self.queued = None;
    }
    pub fn pending(&self) -> bool {
        self.running.is_some()
    }
    // Only the widget has separately verified a stable session and track identity.
    pub(crate) fn correct_duration(&mut self, seconds: u64) {
        for req in self.active.iter_mut().chain(self.queued.iter_mut()) {
            req.duration = seconds;
        }
    }
    pub fn take(&mut self, d: &mut Data) -> bool {
        if !self.running.as_ref().is_some_and(|t| t.is_finished()) {
            return false;
        }
        let result = self.running.take().and_then(|t| t.join().ok());
        if let Some(next) = self.queued.take() {
            self.start(next);
            return false;
        }
        if self.active.take().is_some_and(|r| r.matches(d)) {
            d.lyrics = result.unwrap_or_default();
            true
        } else {
            false
        }
    }
}
impl Drop for Loader {
    fn drop(&mut self) {
        self.cancel();
        // Dropping the handle detaches a slow file or network read. No UI references escape.
    }
}
/// A click starts one read. Discard the result after any track change or new search.
#[derive(Default)]
pub struct Paste {
    worker: Option<thread::JoinHandle<Option<String>>>,
    wanted: bool,
}
impl Paste {
    pub fn start(&mut self) {
        if self.worker.is_none() {
            self.worker = thread::Builder::new()
                .spawn(glass_sys::lyrics_paste::read)
                .ok();
        }
        self.wanted = self.worker.is_some();
    }
    pub fn cancel(&mut self) {
        self.wanted = false;
    }
    pub fn pending(&self) -> bool {
        self.worker.is_some()
    }
    pub fn take(&mut self) -> Option<Option<String>> {
        if !self.worker.as_ref()?.is_finished() {
            return None;
        }
        let text = self.worker.take()?.join().ok().flatten();
        self.wanted.then_some(text)
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn failed_script_conversion_allows_same_track_retry() {
        let mut d = Data::default();
        assert!(d.lyrics.add("[00:00]Hello\n[00:01]World", 4));
        let options = Options {
            enabled: false,
            ..Options::default()
        };
        let mut choice = ScriptChoice {
            latin: true,
            source: d.lyrics.track.clone(),
            worker: Some(thread::spawn(|| None)),
            ..Default::default()
        };
        while choice.pending() {
            choice.sync(&mut d, &options);
            thread::yield_now();
        }
        assert!(!choice.latin && choice.source.is_none());
        choice.latin = true;
        assert!(choice.sync(&mut d, &options));
        // The retry must start a real worker. Supply a deterministic conversion
        // for completion, independent of installed language services.
        let _ = choice
            .worker
            .take()
            .expect("retry worker")
            .join()
            .expect("retry");
        let track = d.lyrics.track.clone().expect("original");
        choice.worker = Some(thread::spawn(move || {
            track.map_script(|s| Some(s.to_uppercase()))
        }));
        while choice.pending() {
            choice.sync(&mut d, &options);
            thread::yield_now();
        }
        assert!(choice.latin);
        assert_eq!(
            d.lyrics.track.as_ref().expect("converted").lines[0].text,
            "HELLO"
        );
    }
    #[test]
    fn cached_fit_and_cancelled_paste() {
        let d = Data::fixture(true);
        let first = fit(&d, 72000, |_| 44);
        assert!(first.is_some());
        assert_eq!(first, fit(&d, 72100, |_| panic!("duplicate measurement")));
        let mut paste = Paste {
            worker: Some(thread::spawn(|| Some("fixture".into()))),
            wanted: true,
        };
        paste.cancel();
        paste.start();
        assert!(paste.wanted);
        paste.cancel();
        while paste.pending() {
            assert!(paste.take().is_none());
            thread::yield_now()
        }
    }
    #[test]
    fn measured_window_keeps_clusters_and_word_in_reading_order() {
        let mut d = Data::default();
        assert!(
            d.lyrics
                .add("[00:00]<00:00>A <00:01>👩🏽‍🚀 <00:02>B <00:03>C", 4)
        );
        let (text, lit) = fit(&d, 1500, |s| {
            if s.contains('A') || s.contains('B') {
                264
            } else {
                40
            }
        })
        .expect("line");
        assert_eq!(text, "👩🏽‍🚀");
        assert_eq!(lit, text);
        assert!(rtl("🎧 23 · العربية"));
        assert!(!rtl("🎧 23 · Music"));
    }
    #[test]
    fn paste_and_shift() {
        let mut v = Lyrics::fixture();
        assert_eq!(v.highlight(72000), Some(("We chase ", "the moon")));
        v.nudge(500);
        assert_eq!(v.highlight(72000), Some(("We chase the ", "moon")));
        assert!(!v.add("", 4));
        assert!(v.add("one\ntwo", 4));
        assert!(v.guessed());
        v.nudge(0);
        assert_eq!(v.highlight(2000), Some(("two", "")));
    }
    #[test]
    fn late_results_cannot_replace_paste_or_new_track() {
        for paste in [false, true] {
            let mut d = Data::fixture(true);
            let opts = Options {
                folder: Some(PathBuf::from("relative")),
                order: vec![],
                ..Default::default()
            };
            let mut loader = Loader::default();
            loader.request(&opts, &d);
            if paste {
                loader.cancel();
            } else {
                d.duration += 1;
            }
            d.lyrics = Lyrics::fixture();
            let deadline = std::time::Instant::now() + std::time::Duration::from_secs(3);
            while loader.pending() {
                assert!(!loader.take(&mut d));
                assert!(std::time::Instant::now() < deadline);
                std::thread::yield_now();
            }
            assert!(d.lyrics.is_loaded());
        }
    }
    #[test]
    fn disabled_or_invalid_sources() {
        let mut v = BTreeMap::from([(
            "lyrics_custom_url".into(),
            "https://example.invalid/?t={title}".into(),
        )]);
        assert!(Options::from_values(&v).custom.is_none());
        v.insert("lyrics_script".into(), r"C:\Fixture\lyrics.cmd".into());
        assert!(Options::from_values(&v).script.is_some());
        v.insert("lyrics_off_script".into(), "1".into());
        assert!(Options::from_values(&v).script.is_some());
        v.insert("lyrics_off_script".into(), "90000.125".into());
        assert!(Options::from_values(&v).script.is_none());
        v.insert("lyrics_network".into(), "1".into());
        assert!(Options::from_values(&v).custom.is_some());
        v.insert("lyrics_src_custom".into(), "0".into());
        assert!(Options::from_values(&v).custom.is_none());
        let opts = Options::from_values(&BTreeMap::from([("lyrics".into(), "0".into())]));
        let mut loader = Loader::default();
        loader.request(&opts, &Data::fixture(true));
        assert!(!loader.pending());
        assert!(read_local(Path::new(r"C:\Lyrics"), "", "../file", "txt").is_none());
        assert!(read_local(Path::new(r"\\remote\dir"), "", "file", "lrc").is_none());
    }

    /// url prefix -> answer; every url asked is kept.
    struct Mock(Vec<(&'static str, Option<&'static str>)>, Vec<String>);
    impl Http for Mock {
        fn get(&mut self, url: &str) -> Result<Option<String>, ()> {
            self.1.push(url.to_owned());
            match self.0.iter().find(|(p, _)| url.starts_with(p)) {
                Some((_, Some("FAIL"))) => Err(()),
                Some((_, body)) => Ok(body.map(str::to_owned)),
                None => Ok(None),
            }
        }
    }
    const PLAIN: &str = r#"{"plainLyrics":"one\ntwo","syncedLyrics":null}"#;
    const NE_SEARCH: &str = r#"{"result":{"songs":[{"id":13,"name":"Song","artists":[{"name":"Band"}],"duration":200000}]},"code":200}"#;
    const NE_LYRIC: &str = r#"{"lrc":{"lyric":"[00:12.34]one\n[00:15.00]two\n"},"code":200}"#;
    fn all_online() -> Vec<Slot> {
        Online::ALL.map(Slot::Online).to_vec()
    }
    fn run(m: &mut Mock, bench: &Bench, order: &[Slot]) -> Chain {
        run_chain(
            order,
            bench,
            &AtomicBool::new(false),
            m,
            ("Song", "Band", 200),
            |_| None,
        )
    }
    fn temp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("glassv2-lyrics-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        d
    }
    #[test]
    fn first_synced_wins_over_an_earlier_plain() {
        let mut m = Mock(
            vec![
                ("https://lrclib.net/api/get?", Some(PLAIN)),
                ("https://music.163.com/api/search/pc?", Some(NE_SEARCH)),
                ("https://music.163.com/api/song/lyric?", Some(NE_LYRIC)),
            ],
            vec![],
        );
        let out = run(&mut m, &Bench(Mutex::new(vec![])), &all_online());
        assert!(out.synced.is_some_and(|s| s.contains("[00:12.34]one")));
        assert_eq!(out.plain.as_deref(), Some("one\ntwo"));
        assert!(
            !m.1.iter()
                .any(|u| u.contains("genius") || u.contains("lrcmux"))
        );
        // only plain anywhere: the first plain, after every source was asked
        let mut m = Mock(vec![("https://lrclib.net/api/get?", Some(PLAIN))], vec![]);
        let out = run(&mut m, &Bench(Mutex::new(vec![])), &all_online());
        assert!(out.synced.is_none() && out.plain.is_some() && out.complete);
    }
    #[test]
    fn failing_source_is_benched_and_not_remembered_as_none() {
        let bench = Bench(Mutex::new(vec![]));
        let mut m = Mock(vec![("https://lrclib.net/", Some("FAIL"))], vec![]);
        let out = run(&mut m, &bench, &all_online());
        assert!(!out.complete && out.synced.is_none() && out.plain.is_none());
        assert!(bench.off(Online::Lrclib) && !bench.off(Online::Genius));
        let mut m = Mock(vec![], vec![]);
        run(&mut m, &bench, &all_online());
        assert!(!m.1.iter().any(|u| u.contains("lrclib")));
        assert!(m.1.iter().any(|u| u.contains("genius")));
        // cancelled between sources
        let stop = AtomicBool::new(true);
        let mut m = Mock(vec![], vec![]);
        let out = run_chain(&all_online(), &bench, &stop, &mut m, ("a", "b", 1), |_| {
            None
        });
        assert!(m.1.is_empty() && !out.complete);
    }
    #[test]
    fn owner_sources_keep_their_place_and_empty_means_unknown() {
        let mut m = Mock(vec![("https://lrclib.net/api/get?", Some(PLAIN))], vec![]);
        let order = [Slot::Script, Slot::Online(Online::Lrclib), Slot::Custom];
        let out = run_chain(
            &order,
            &Bench(Mutex::new(vec![])),
            &AtomicBool::new(false),
            &mut m,
            ("Song", "Band", 1),
            |s| (s == Slot::Custom).then(|| "[00:01]own".to_owned()),
        );
        assert_eq!(out.synced.as_deref(), Some("[00:01]own"));
        assert!(!out.complete);
    }
    #[test]
    fn options_order_and_switches() {
        let ids = |v: &BTreeMap<String, String>| {
            Options::from_values(v)
                .order
                .iter()
                .map(|s| s.id())
                .collect::<Vec<_>>()
        };
        let mut v = BTreeMap::new();
        assert_eq!(ids(&v), ["lrclib", "lrcmux", "genius"]);
        assert!(ids(&BTreeMap::from([("lyrics_network".into(), "0".into())])).is_empty());
        v.insert("lyrics_order".into(), "netease,megalobiz".into());
        assert_eq!(ids(&v), ["lrclib", "lrcmux", "genius"]);
        v.insert("lyrics_src_netease".into(), "off".into());
        v.insert("lyrics_off_genius".into(), "90000.125".into());
        assert_eq!(ids(&v), ["lrclib", "lrcmux"]);
        v.insert("lyrics_order".into(), "lrcmux, custom,bogus,lrclib".into());
        v.insert("lyrics_script".into(), r"C:\Fixture\lyrics.cmd".into());
        v.insert(
            "lyrics_custom_url".into(),
            "https://example.invalid/?t={title}".into(),
        );
        v.insert("lyrics_network".into(), "1".into());
        assert_eq!(ids(&v), ["lrcmux", "custom", "lrclib", "script"]);
        let before = Options::from_values(&v).salt();
        v.insert(
            "lyrics_custom_url".into(),
            "https://example.invalid/?x={title}".into(),
        );
        assert_ne!(Options::from_values(&v).salt(), before);
        // the master switch and an unrelated network switch
        let off = Options::from_values(&BTreeMap::from([("lyrics".into(), "0".into())]));
        assert!(!off.enabled);
        assert!(!Options::default().order.is_empty());
    }
    #[test]
    fn cache_round_trip_truncated_and_expiry() {
        let dir = temp("cache");
        let now = SystemTime::now();
        cache_write(&dir, 1, &Cached::Synced("[00:01]a\n[00:02]b\n".into()));
        cache_write(&dir, 2, &Cached::Plain("x\ny".into()));
        cache_write(&dir, 3, &Cached::None);
        assert!(
            matches!(cache_read(&dir, 1, now), Some(Cached::Synced(t)) if t == "[00:01]a\n[00:02]b\n")
        );
        assert!(matches!(cache_read(&dir, 2, now), Some(Cached::Plain(t)) if t == "x\ny"));
        assert!(matches!(cache_read(&dir, 3, now), Some(Cached::None)));
        assert!(cache_read(&dir, 3, now + Duration::from_secs(8 * 86400)).is_none());
        assert!(matches!(
            cache_read(&dir, 2, now + Duration::from_secs(80 * 86400)),
            Some(Cached::Plain(_))
        ));
        // a half-written file (no end marker) and a missing one are ignored
        let full = std::fs::read_to_string(dir.join(format!("{:016x}.lrc", 1))).expect("file");
        std::fs::write(dir.join(format!("{:016x}.lrc", 4)), &full[..full.len() - 5])
            .expect("write");
        assert!(cache_read(&dir, 4, now).is_none() && cache_read(&dir, 99, now).is_none());
        // trimmed to the newest 2500 once over 3000
        for k in 100..3100u64 {
            std::fs::write(dir.join(format!("{k:016x}.lrc")), "N\n#glass-end\n").expect("write");
        }
        cache_trim(&dir);
        assert_eq!(std::fs::read_dir(&dir).expect("dir").count(), 2500);
        let _ = std::fs::remove_dir_all(&dir);
    }
    #[test]
    fn request_uses_cache_and_never_the_network_in_tests() {
        let dir = temp("request");
        let request = |cache: Option<PathBuf>| Request {
            album: String::new(),
            title: "Song".into(),
            artist: "Band".into(),
            duration: 200,
            folder: None,
            custom: None,
            script: None,
            order: all_online(),
            cache,
            salt: 7,
            cancelled: Default::default(),
            adjustment: 0,
        };
        // test transport fails: nothing found, nothing cached
        assert!(!request(Some(dir.clone())).load().is_loaded());
        assert!(!dir.exists() || std::fs::read_dir(&dir).expect("dir").next().is_none());
        let key = fnv(&["Song", "Band", "200", "7"]);
        cache_write(
            &dir,
            key,
            &Cached::Synced("[00:01]cached line\n[00:09]b".into()),
        );
        let got = request(Some(dir.clone())).load();
        assert!(got.is_loaded() && !got.guessed());
        cache_write(&dir, key, &Cached::Plain("one\ntwo".into()));
        assert!(request(Some(dir.clone())).load().guessed());
        cache_write(&dir, key, &Cached::None);
        assert!(!request(Some(dir.clone())).load().is_loaded());
        let _ = std::fs::remove_dir_all(&dir);
    }
    /// `cargo test --offline -p bar -- --ignored --nocapture real_sources`: real calls, songs only numbered.
    #[test]
    #[ignore]
    fn real_sources() {
        struct Live;
        impl Http for Live {
            fn get(&mut self, url: &str) -> Result<Option<String>, ()> {
                glass_sys::lyrics_server::get(url)
            }
        }
        let songs = [
            (
                "Here Comes the Sun - Remastered 2009",
                "The Beatles",
                185u32,
            ),
            ("Bohemian Rhapsody - Remastered 2011", "Queen", 354),
        ];
        for (n, (title, artist, secs)) in songs.into_iter().enumerate() {
            for o in Online::ALL {
                let t = Instant::now();
                let got = match online::ask(&mut Live, o, title, artist, secs) {
                    Ok(Some(Hit::Synced(_))) => "synced",
                    Ok(Some(Hit::Plain(_))) => "plain",
                    Ok(None) => "none",
                    Err(()) => "failed",
                };
                println!(
                    "song {} {:<10} {:>5} ms {got}",
                    n + 1,
                    o.id(),
                    t.elapsed().as_millis()
                );
            }
        }
    }
}
