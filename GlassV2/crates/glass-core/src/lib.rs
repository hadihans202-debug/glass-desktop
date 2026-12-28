#![forbid(unsafe_code)]
pub mod dock;
pub mod lid_look;
pub mod notes;
pub fn linear(rgb: u32, n: u32) -> f64 {
    let v = ((rgb >> n) & 255) as f64 / 255.;
    if v <= 0.04045 {
        v / 12.92
    } else {
        ((v + 0.055) / 1.055).powf(2.4)
    }
}
pub fn luminance(rgb: u32) -> f64 {
    0.2126 * linear(rgb, 16) + 0.7152 * linear(rgb, 8) + 0.0722 * linear(rgb, 0)
}

/// Shared foreground-safe material overlay. The backdrop shader supplies
/// diffusion and the rim. Keep chroma independent of the wallpaper hue.
/// Follows the one Liquid Glass value ([`glass_sys::tint`]) between the liquid and the
/// frosted colours. On a glass plate only the colour is used: glass-ui sets its strength.
pub fn glass_fill(wash: u32, wallpaper: u32, frosted: bool) -> u32 {
    let level = glass_sys::tint::thread_level().unwrap_or(if frosted { 100 } else { 0 });
    glass_fill_level(wash, wallpaper, level)
}
/// [`glass_fill`] at a glass level: 0 the liquid colours, 100 the frosted ones, mixed between.
pub fn glass_fill_level(wash: u32, wallpaper: u32, level: u8) -> u32 {
    let (k, liquid) = (
        u32::from(level.min(100)),
        designed_fill(wash, wallpaper, false),
    );
    match k {
        0 => liquid,
        100 => designed_fill(wash, wallpaper, true),
        _ => {
            let frosted = designed_fill(wash, wallpaper, true);
            (0..32).step_by(8).fold(0, |out, n| {
                let [a, b] = [liquid, frosted].map(|v| (v >> n) & 255);
                out | ((a * (100 - k) + b * k + 50) / 100) << n
            })
        }
    }
}
fn designed_fill(wash: u32, wallpaper: u32, frosted: bool) -> u32 {
    let light = luminance(wallpaper) > 0.32;
    let wash = wash & 0xffffff;
    if wash == 0 {
        return match (light, frosted) {
            (true, false) => 0x8cffffff,
            (true, true) => 0xbef8faff,
            (false, false) => 0xaa0c1016,
            (false, true) => 0xbe393c42,
        };
    }
    let [r, g, b] = [wash >> 16, (wash >> 8) & 255, wash & 255];
    let min = r.min(g).min(b);
    let span = r.max(g).max(b) - min;
    let (base, range) = match (light, frosted) {
        (true, true) => (208, 47),
        (true, false) => (174, 81),
        (false, true) => (30, 38),
        (false, false) => (20, 48),
    };
    let channel = |v: u32| {
        base + if span == 0 || span < 9 && wash == (wallpaper & 0xffffff) {
            range / 2
        } else {
            ((v - min) * range + span / 2) / span
        }
    };
    0xbe000000 | channel(r) << 16 | channel(g) << 8 | channel(b)
}
pub fn glass_color(name: &str) -> u32 {
    match name {
        "frost" => 0xecf2fa,
        "graphite" => 0x464850,
        "ocean" => 0x146ee6,
        "teal" => 0x00a5af,
        "mint" => 0x28c382,
        "lavender" => 0x9678f0,
        "rose" => 0xf05a96,
        "sunset" => 0xff9628,
        "ruby" => 0xdc1e3c,
        _ => 0,
    }
}

pub use glass_sys::{Instance, ProcessSample, gpu_bytes, sample};
use std::{
    collections::BTreeMap,
    fs::{self, OpenOptions},
    io::{self, ErrorKind, Write},
    path::{Path, PathBuf},
    time::{Duration, SystemTime},
};

pub struct Settings {
    path: PathBuf,
    values: BTreeMap<String, String>,
}
fn parse(text: &str) -> BTreeMap<String, String> {
    text.trim_start_matches('\u{feff}')
        .lines()
        .filter(|s| !s.starts_with('#'))
        .filter_map(|line| {
            let (k, v) = line.split_once('=')?;
            (!k.trim().is_empty()).then(|| (k.trim().to_lowercase(), v.trim().to_owned()))
        })
        .collect()
}
fn retry_replace(
    mut replace: impl FnMut() -> io::Result<()>,
    mut wait: impl FnMut(),
) -> io::Result<()> {
    for _ in 0..5 {
        match replace() {
            Err(e)
                if e.kind() == ErrorKind::PermissionDenied
                    || matches!(e.raw_os_error(), Some(32 | 33)) =>
            {
                wait()
            }
            result => return result,
        }
    }
    replace()
}
fn publish(path: &Path, text: &str, first: bool) -> io::Result<()> {
    let stamp = SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let tmp = path.with_extension(format!("{}.{stamp}.tmp", std::process::id()));
    let mut file = OpenOptions::new().create_new(true).write(true).open(&tmp)?;
    let result = (|| {
        file.write_all(text.as_bytes())?;
        file.sync_all()?;
        drop(file);
        if first {
            fs::hard_link(&tmp, path)
        } else {
            retry_replace(
                || fs::rename(&tmp, path),
                || std::thread::sleep(Duration::from_millis(20)),
            )
        }
    })();
    if first || result.is_err() {
        let _ = fs::remove_file(tmp);
    }
    result
}
/// V1's settings: only ever read, and only as a one-time import source. May be absent.
pub const V1_SETTINGS: &str = r"C:\Program Files\G14 Tools\ModePicker\Glass\glass-settings.txt";
/// `%LOCALAPPDATA%\GlassV2\Settings`: the shared V2 settings (the Settings window's file).
pub fn settings_dir() -> Option<PathBuf> {
    Some(PathBuf::from(std::env::var_os("LOCALAPPDATA")?).join(r"GlassV2\Settings"))
}
/// The shared V2 settings, the single source for every V2 reader. The first open anywhere
/// imports V1's file once (read-only), all but the `live_controls` safety gate; without V1 it
/// starts empty.
pub fn shared() -> io::Result<Settings> {
    let dir = settings_dir().ok_or(ErrorKind::NotFound)?;
    Settings::open_selected(&dir, Some(Path::new(V1_SETTINGS)), |k| k != "live_controls")
}
/// Written once into every new V2 settings file, so a later format change can tell old files apart.
pub const SCHEMA_KEY: &str = "v2_schema";
pub const SCHEMA: u32 = 1;
impl Settings {
    /// Supply a separate V2 directory. No V1 discovery or writes.
    pub fn open(dir: &Path, copy: Option<&Path>) -> io::Result<Self> {
        Self::load(dir, copy, None)
    }
    /// Import only declared settings on first open. The source is never changed.
    pub fn open_selected(
        dir: &Path,
        copy: Option<&Path>,
        keep: fn(&str) -> bool,
    ) -> io::Result<Self> {
        Self::load(dir, copy, Some(keep))
    }
    pub fn selected(&self, keep: fn(&str) -> bool) -> BTreeMap<String, String> {
        self.values
            .iter()
            .filter(|(key, _)| keep(key))
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect()
    }
    fn load(dir: &Path, copy: Option<&Path>, keep: Option<fn(&str) -> bool>) -> io::Result<Self> {
        fs::create_dir_all(dir)?;
        let path = dir.join("glass-v2-settings.txt");
        let text = match fs::read_to_string(&path) {
            Ok(text) => text,
            Err(e) if e.kind() == ErrorKind::NotFound => {
                // No V1 (uninstalled): nothing to import, V2 starts from its defaults.
                let data = match copy.map(fs::read_to_string) {
                    Some(Err(e)) if e.kind() == ErrorKind::NotFound => String::new(),
                    other => other.transpose()?.unwrap_or_default(),
                };
                // A zero-filled copy (power cut mid-write) is not imported; the next start retries.
                if data.contains('\0') {
                    return Err(ErrorKind::InvalidData.into());
                }
                let mut data = if let Some(keep) = keep {
                    parse(&data)
                        .into_iter()
                        .filter(|(k, _)| keep(k))
                        .map(|(k, v)| format!("{k}={v}\n"))
                        .collect::<String>()
                } else {
                    data
                };
                if !data.is_empty() && !data.ends_with('\n') {
                    data.push_str("\r\n");
                }
                data.push_str(&format!("{SCHEMA_KEY}={SCHEMA}\r\n"));
                match publish(&path, &data, true) {
                    // Another V2 process created it first: use theirs.
                    Err(e) if e.kind() == ErrorKind::AlreadyExists => fs::read_to_string(&path)?,
                    r => r.map(|()| data)?,
                }
            }
            Err(e) => return Err(e),
        };
        Ok(Self {
            path,
            values: parse(&text),
        })
    }
    pub fn get(&self, key: &str) -> Option<&str> {
        self.values.get(&key.to_lowercase()).map(String::as_str)
    }
    pub fn set(&mut self, key: &str, value: &str) -> io::Result<()> {
        self.set_many([(key, value)])
    }
    /// Update only a pre-existing component profile, under the same lock as its owner.
    pub fn merge_existing(dir: &Path, edits: &[(&str, &str)]) -> io::Result<()> {
        let path = dir.join("glass-v2-settings.txt");
        if !path.try_exists()? {
            return Ok(());
        }
        Self {
            path,
            values: BTreeMap::new(),
        }
        .set_many(edits.iter().copied())
    }
    /// Validate and publish coalesced changes as a single replacement.
    pub fn set_many<'a>(
        &mut self,
        edits: impl IntoIterator<Item = (&'a str, &'a str)>,
    ) -> io::Result<()> {
        self.merge(edits, None)
    }
    /// For read-modify-write lists. A stale edit must leave newer rows intact.
    pub fn set_if_current(&mut self, key: &str, next: &str) -> io::Result<()> {
        self.merge([(key, next)], Some(key))
    }
    fn merge<'a>(
        &mut self,
        edits: impl IntoIterator<Item = (&'a str, &'a str)>,
        check: Option<&str>,
    ) -> io::Result<()> {
        // Readers see an atomic rename, but writers must also serialize the
        // read/merge step across the shell, Settings and ModePicker. Lock a
        // stable sibling because the settings file itself is replaced.
        let guard = OpenOptions::new()
            .create(true)
            .truncate(false)
            .read(true)
            .write(true)
            .open(self.path.with_extension("lock"))?;
        // A stalled writer must not hang another panel indefinitely.
        let start = std::time::Instant::now();
        loop {
            match guard.try_lock() {
                Ok(()) => break,
                Err(fs::TryLockError::WouldBlock)
                    if start.elapsed() < Duration::from_millis(150) =>
                {
                    std::thread::sleep(Duration::from_millis(3));
                }
                Err(e) => return Err(e.into()),
            }
        }
        let current = fs::read_to_string(&self.path)?;
        if current.contains('\0')
            || current
                .trim_start_matches('\u{feff}')
                .lines()
                .any(|l| !l.trim().is_empty() && !l.starts_with('#') && !l.contains('='))
        {
            return Err(ErrorKind::InvalidData.into());
        }
        let mut values = parse(&current);
        if let Some(key) = check
            && values.get(&key.to_lowercase()).map(String::as_str) != self.get(key)
        {
            return Err(ErrorKind::WouldBlock.into());
        }
        for (key, value) in edits {
            if key.is_empty()
                || key.trim() != key
                || key.starts_with(['#', '\u{feff}'])
                || key.contains(['=', '\n', '\r'])
                || value.contains(['\r', '\n'])
            {
                return Err(ErrorKind::InvalidInput.into());
            }
            if key.eq_ignore_ascii_case("keep_awake") {
                if value.trim() == "hour" {
                    let end = unix_ms().saturating_add(3_600_000);
                    values.insert("keep_awake_until".into(), end.to_string());
                } else {
                    values.remove("keep_awake_until");
                }
            }
            values.insert(key.to_lowercase(), value.trim().to_owned());
        }
        let text: String = values.iter().map(|(k, v)| format!("{k}={v}\r\n")).collect();
        if let Err(error) = publish(&self.path, &text, false) {
            if let Some(dir) = self.path.parent() {
                let _ = log(dir, Event::SettingsUnavailable);
            }
            return Err(error);
        }
        self.values = values;
        Ok(())
    }
}
pub fn unix_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64
}
pub fn encode(rows: &[Vec<String>]) -> String {
    fn escape(s: &str) -> String {
        let mut out = String::new();
        for b in s.bytes() {
            if b.is_ascii_alphanumeric() || b"-._~".contains(&b) {
                out.push(b as char)
            } else {
                out.push_str(&format!("%{b:02X}"))
            }
        }
        out
    }
    rows.iter()
        .map(|row| row.iter().map(|s| escape(s)).collect::<Vec<_>>().join(","))
        .collect::<Vec<_>>()
        .join("|")
}
pub use glass_sys::desktop::decode;

#[derive(Debug, Clone, Copy)]
pub enum Event {
    SettingsUnavailable,
}
pub const LOG_LIMIT: u64 = 65536;
static WRITER: std::sync::Mutex<()> = std::sync::Mutex::new(());
pub fn log(dir: &Path, event: Event) -> io::Result<()> {
    let _guard = WRITER.lock().unwrap_or_else(|e| e.into_inner());
    let path = dir.join("glass-v2.log");
    let stamp = SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs();
    let line = format!("{stamp} {event:?}\n");
    if let Some(size) = match fs::metadata(&path) {
        Ok(m) => Some(m.len()),
        Err(e) if e.kind() == ErrorKind::NotFound => None,
        Err(e) => return Err(e),
    } && size + line.len() as u64 > LOG_LIMIT
    {
        fs::rename(&path, dir.join("glass-v2.old"))?;
    }
    OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)?
        .write_all(line.as_bytes())
}
#[cfg(test)]
mod tests {
    use super::*;
    use std::{env, process};
    #[test]
    fn concurrent_settings_preserve_other_panels() -> io::Result<()> {
        let dir = env::temp_dir().join(format!("glass-writers-{}", process::id()));
        fs::create_dir(&dir)?;
        let mut a = Settings::open(&dir, None)?;
        let mut b = Settings::open(&dir, None)?;
        let start = std::sync::Barrier::new(2);
        std::thread::scope(|s| -> io::Result<()> {
            let first = s.spawn(|| {
                start.wait();
                a.set("panel_a", "1")
            });
            start.wait();
            b.set("panel_b", "2")?;
            first.join().expect("writer")?;
            Ok(())
        })?;
        let now = Settings::open(&dir, None)?;
        assert_eq!(now.get("panel_a"), Some("1"));
        assert_eq!(now.get("panel_b"), Some("2"));
        let mut stale = Settings::open(&dir, None)?;
        a.set("list", "newer")?;
        assert_eq!(
            stale
                .set_if_current("list", "older")
                .expect_err("conflict")
                .kind(),
            ErrorKind::WouldBlock
        );
        assert_eq!(Settings::open(&dir, None)?.get("list"), Some("newer"));
        fs::remove_dir_all(dir)
    }
    #[test]
    fn settings() -> io::Result<()> {
        let dir = env::temp_dir().join(format!("glass-test-settings-{}", process::id()));
        fs::create_dir(&dir)?;
        let source = dir.join("fixture.txt");
        let original = "\u{feff}# ignore=x\r\nA=1\r\na = b=c \r\n";
        fs::write(&source, original)?;
        let dir = dir.join("fresh");
        let mut settings = Settings::open(&dir, Some(&source))?;
        assert_eq!(settings.get("A"), Some("b=c"));
        fs::write(&settings.path, "other=keep")?;
        settings.set("A", "2")?;
        assert!(settings.set_many([("a", "9"), ("bad=key", "no")]).is_err());
        assert_eq!(settings.get("a"), Some("2"));
        assert_eq!(settings.get("other"), Some("keep"));
        assert!(settings.set("foo", "x\nbad=3").is_err());
        assert_eq!(Settings::open(&dir, Some(&source))?.get("a"), Some("2"));
        fs::write(&settings.path, [255])?;
        assert!(settings.set("a", "3").is_err());
        assert!(Settings::open(&dir, Some(&source)).is_err());
        assert_eq!(fs::read(&settings.path)?, [255]);
        assert_eq!(fs::read_to_string(&source)?, original);
        fs::remove_dir_all(source.parent().ok_or(ErrorKind::InvalidInput)?)
    }
    #[test]
    fn import_schema_locked_and_partial() -> io::Result<()> {
        use std::os::windows::fs::OpenOptionsExt;
        let root = env::temp_dir().join(format!("glass-test-import-{}", process::id()));
        fs::create_dir(&root)?;
        let source = root.join("v1.txt");
        let original = "dock=true\r\nunknown_key=x";
        fs::write(&source, original)?;
        // Locked by its writer: no V2 file, nothing changed, the next open imports.
        let dir = root.join("locked");
        let lock = OpenOptions::new().read(true).share_mode(0).open(&source)?;
        assert!(Settings::open(&dir, Some(&source)).is_err());
        assert!(!dir.join("glass-v2-settings.txt").exists());
        drop(lock);
        let settings = Settings::open(&dir, Some(&source))?;
        assert_eq!(settings.get("unknown_key"), Some("x"));
        assert_eq!(settings.get(SCHEMA_KEY), Some("1"));
        // Repeated import: a changed source is not imported again, nothing is duplicated.
        fs::write(&source, "dock=false")?;
        let again = Settings::open(&dir, Some(&source))?;
        assert_eq!(again.get("dock"), Some("true"));
        let text = fs::read_to_string(dir.join("glass-v2-settings.txt"))?;
        assert_eq!(text.matches(SCHEMA_KEY).count(), 1);
        assert_eq!(fs::read_to_string(&source)?, "dock=false");
        // A zero-filled (partial) copy is refused and left alone; a selected import also gets the key.
        fs::write(&source, "dock=true\0\0\0")?;
        let partial = root.join("partial");
        assert!(Settings::open(&partial, Some(&source)).is_err());
        assert!(!partial.join("glass-v2-settings.txt").exists());
        fs::write(&source, original)?;
        let picked = Settings::open_selected(&root.join("picked"), Some(&source), |k| k == "dock")?;
        assert_eq!(picked.get("unknown_key"), None);
        assert_eq!(picked.get(SCHEMA_KEY), Some("1"));
        assert_eq!(fs::read_to_string(&source)?, original);
        // V1 uninstalled: V2 starts empty and works; V1 appearing later is not imported.
        let gone = root.join("gone");
        let fresh = Settings::open(&gone, Some(&root.join("missing.txt")))?;
        assert_eq!(
            (fresh.get("dock"), fresh.get(SCHEMA_KEY)),
            (None, Some("1"))
        );
        assert_eq!(Settings::open(&gone, Some(&source))?.get("dock"), None);
        // Another process created the file between our read and publish: theirs is used.
        let raced = root.join("raced");
        fs::create_dir_all(&raced)?;
        let path = raced.join("glass-v2-settings.txt");
        fs::write(&path, "dock=theirs\r\n")?;
        assert!(
            matches!(publish(&path, "dock=ours", true), Err(e) if e.kind() == ErrorKind::AlreadyExists)
        );
        assert_eq!(
            Settings::open(&raced, Some(&source))?.get("dock"),
            Some("theirs")
        );
        fs::remove_dir_all(root)
    }
    #[test]
    fn lists() {
        let text = "a%7Cb,%2C%25%2B%20%C3%A9|,~";
        let rows = decode(&format!("|bad|{text}||"), 2);
        assert_eq!(rows, [["a|b", ",%+ é"], ["", "~"]]);
        assert_eq!(encode(&rows), text);
        assert_eq!(decode("a+%zz", 1), [["a+%zz"]])
    }
    #[test]
    fn rotation() -> io::Result<()> {
        let dir = env::temp_dir().join(format!("glass-test-log-{}", process::id()));
        fs::create_dir(&dir)?;
        let current = dir.join("glass-v2.log");
        for _ in 0..2 {
            fs::write(&current, vec![0; LOG_LIMIT as usize])?;
            log(&dir, Event::SettingsUnavailable)?;
            assert_eq!(fs::metadata(dir.join("glass-v2.old"))?.len(), LOG_LIMIT);
        }
        assert!(fs::read_to_string(current)?.contains("SettingsUnavailable"));
        fs::remove_dir_all(dir)
    }
    #[test]
    fn instance_and_counters() -> Result<(), Box<dyn std::error::Error>> {
        let first = Instance::acquire()?;
        assert!(first.is_some() && Instance::acquire()?.is_none());
        drop(first);
        assert!(Instance::acquire()?.is_some());
        let initial = sample()?;
        let end = sample()?;
        println!("{end:?}");
        assert!(
            end.private_working_set > 0
                && end.private_working_set <= end.resident
                && end.private_commit > 0
                && end.cpu >= initial.cpu
        );
        Ok(())
    }
}

#[test]
fn bounded_retry() {
    for (n, success) in [(0, true), (5, true), (6, false)] {
        let mut attempts = 0;
        let mut waits = 0;
        let result = retry_replace(
            || {
                attempts += 1;
                if attempts <= n {
                    Err(ErrorKind::PermissionDenied.into())
                } else {
                    Ok(())
                }
            },
            || waits += 1,
        );
        assert_eq!(result.is_ok(), success);
        assert_eq!(waits, n.min(5));
    }
    assert!(retry_replace(|| Err(ErrorKind::InvalidInput.into()), || panic!()).is_err())
}

pub fn hue(rgb: u32) -> (f64, u8) {
    let [b, g, r, _] = rgb.to_le_bytes();
    let max = r.max(g).max(b);
    let c = max - r.min(g).min(b);
    if c == 0 {
        return (0., 0);
    }
    let diff = |a: u8, b: u8| (a as f64 - b as f64) / c as f64;
    let h = if max == r {
        diff(g, b)
    } else if max == g {
        2. + diff(b, r)
    } else {
        4. + diff(r, g)
    };
    ((h * 60.).rem_euclid(360.), c)
}
#[test]
fn glass_level_mixes_liquid_and_frosted() {
    use glass_sys::tint::force_liquid;
    for (wash, wall) in [(0, 0x101820), (0, 0xf0f0f0), (0x146ee6, 0x161a3a)] {
        let at = |l| glass_fill_level(wash, wall, l);
        // The one value picks the mix, whatever the old `frosted` flag says.
        force_liquid(Some(100));
        assert_eq!(at(0), glass_fill(wash, wall, true));
        force_liquid(Some(0));
        assert_eq!(at(100), glass_fill(wash, wall, false));
        let mid = at(50);
        for n in [24, 16, 8, 0] {
            let [a, b, m] = [at(0), at(100), mid].map(|v| (v >> n) & 255);
            assert!(a.min(b) <= m && m <= a.max(b), "{wash:x} {wall:x} {n}");
        }
    }
    force_liquid(None);
}
#[test]
fn the_old_tint_no_longer_scales_a_fill() {
    // `glass_tint` was a second, hidden slider: the designed alpha stays at any value.
    for g in [0, 30, 100] {
        glass_sys::tint::force_liquid(Some(g));
        assert_eq!(glass_fill_level(0, 0x101820, 0), 0xaa0c1016);
        assert_eq!(glass_fill_level(0, 0x101820, 100), 0xbe393c42);
    }
    glass_sys::tint::force_liquid(None);
}
