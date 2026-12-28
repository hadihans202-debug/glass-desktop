//! "Colour and symbol for folders": what the owner picked for a folder in the Dock or in Apps.
//! Only Glass draws it: no desktop.ini, nothing in File Explorer. One small file in Glass's own
//! settings folder, a line a folder: a hash of what the folder is, never its name or path. It is
//! read once, on the first question; after that an answer is a look into a map.
use std::{
    collections::HashMap,
    io::{self, ErrorKind},
    path::{Path, PathBuf},
    sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError},
    thread::JoinHandle,
};

/// The colours, by their names in the glass palette (`glass_core::glass_color`).
pub const TINTS: [&str; 8] = [
    "graphite", "ocean", "teal", "mint", "lavender", "rose", "sunset", "ruby",
];
/// The symbols: icons Glass draws elsewhere too, from the Windows icon font.
pub const SYMBOLS: [(char, &str); 17] = [
    ('\u{e735}', "Star"),
    ('\u{eb52}', "Heart"),
    ('\u{e80f}', "Home"),
    ('\u{e821}', "Work"),
    ('\u{e77b}', "People"),
    ('\u{e7fc}', "Games"),
    ('\u{e8d6}', "Music"),
    ('\u{eb9f}', "Pictures"),
    ('\u{e714}', "Video"),
    ('\u{e722}', "Camera"),
    ('\u{e8a5}', "Documents"),
    ('\u{e787}', "Calendar"),
    ('\u{e774}', "Web"),
    ('\u{e756}', "Code"),
    ('\u{e790}', "Art"),
    ('\u{e90f}', "Tools"),
    ('\u{e72e}', "Private"),
];
/// A place in [`TINTS`] and one in [`SYMBOLS`], counted from 1; 0: as the folder always looked.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub struct Look {
    pub tint: usize,
    pub symbol: usize,
}
impl Look {
    pub fn tint(self) -> Option<&'static str> {
        TINTS.get(self.tint.checked_sub(1)?).copied()
    }
    pub fn symbol(self) -> Option<char> {
        SYMBOLS.get(self.symbol.checked_sub(1)?).map(|s| s.0)
    }
    /// `ocean.e7fc`; an empty side is the usual look. A colour or symbol this Glass does not
    /// have reads as the usual one.
    fn read(text: &str) -> Self {
        let (tint, symbol) = text.split_once('.').unwrap_or((text, ""));
        let glyph = u32::from_str_radix(symbol, 16)
            .ok()
            .and_then(char::from_u32);
        let place = |at: Option<usize>| at.map_or(0, |i| i + 1);
        Self {
            tint: place(TINTS.iter().position(|t| *t == tint)),
            symbol: place(SYMBOLS.iter().position(|s| Some(s.0) == glyph)),
        }
    }
    fn write(self) -> String {
        let glyph = self.symbol().map(|c| format!("{:x}", u32::from(c)));
        format!(
            "{}.{}",
            self.tint().unwrap_or(""),
            glyph.unwrap_or_default()
        )
    }
}

/// FNV-1a: the same in every version of Glass (std's hasher is not).
fn hash(id: &str) -> u64 {
    id.to_lowercase()
        .bytes()
        .fold(0xcbf2_9ce4_8422_2325, |h, b| {
            (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3)
        })
}
fn parse(text: &str) -> HashMap<u64, Look> {
    text.lines()
        .filter_map(|line| {
            let (key, look) = line.trim().split_once('=')?;
            let look = Look::read(look);
            let key = u64::from_str_radix(key, 16).ok()?;
            (look != Look::default()).then_some((key, look))
        })
        .collect()
}
/// The looks picked so far. A folder that is gone keeps its line and asks for nothing.
// shortcut: one Glass process owns the file (the Dock and Apps are threads of the shell); a
// second one that saves too would need the lock `glass_core::Settings` has.
pub struct Looks {
    /// None: kept in memory only (a test, or a file that could not be read and is left alone).
    path: Option<PathBuf>,
    map: Mutex<HashMap<u64, Look>>,
    disk: Mutex<()>,
}
fn hold<T>(lock: &Mutex<T>) -> MutexGuard<'_, T> {
    lock.lock().unwrap_or_else(PoisonError::into_inner)
}
impl Looks {
    pub fn open(path: Option<PathBuf>) -> Arc<Self> {
        let (map, path) = match path.as_deref().map(std::fs::read_to_string) {
            Some(Ok(text)) => (parse(&text), path),
            Some(Err(e)) if e.kind() == ErrorKind::NotFound => (HashMap::new(), path),
            _ => (HashMap::new(), None),
        };
        Arc::new(Self {
            path,
            map: Mutex::new(map),
            disk: Mutex::new(()),
        })
    }
    /// The look of the folder that `id` stands for.
    pub fn of(&self, id: &str) -> Look {
        hold(&self.map).get(&hash(id)).copied().unwrap_or_default()
    }
    /// Every one of `ids` looks like this from now on. The file is written off this thread; the
    /// handle is for whoever wants to wait. None: nothing changed.
    pub fn set(self: &Arc<Self>, ids: &[String], look: Look) -> Option<JoinHandle<()>> {
        let mut map = hold(&self.map);
        let before = map.clone();
        for id in ids {
            if look == Look::default() {
                map.remove(&hash(id));
            } else {
                map.insert(hash(id), look);
            }
        }
        let changed = *map != before;
        drop(map);
        let me = self.clone();
        changed.then(|| {
            crate::named("folder-look", move || {
                let Some(path) = &me.path else { return };
                // The last one to come writes the newest looks.
                let _one = hold(&me.disk);
                let looks = hold(&me.map).clone();
                if save(path, &looks).is_err() {
                    eprintln!("Folder looks not saved; kept until Glass ends");
                }
            })
        })
    }
}
fn save(path: &Path, looks: &HashMap<u64, Look>) -> io::Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let mut lines: Vec<_> = looks
        .iter()
        .map(|(key, look)| format!("{key:016x}={}\r\n", look.write()))
        .collect();
    lines.sort_unstable();
    let new = path.with_extension("tmp");
    std::fs::write(&new, lines.concat())?;
    std::fs::rename(new, path)
}
/// The owner's looks (`%LOCALAPPDATA%\GlassV2\Settings\folder-looks.txt`).
pub fn live() -> Arc<Looks> {
    static LIVE: OnceLock<Arc<Looks>> = OnceLock::new();
    LIVE.get_or_init(|| {
        let base = std::env::var_os("LOCALAPPDATA").map(PathBuf::from);
        Looks::open(base.map(|b| b.join(r"GlassV2\Settings\folder-looks.txt")))
    })
    .clone()
}

#[cfg(test)]
mod tests {
    use super::*;
    fn file(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("glass-looks-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("folder");
        let file = dir.join(name);
        let _ = std::fs::remove_file(&file);
        file
    }
    fn wait(save: Option<JoinHandle<()>>) {
        save.expect("a change").join().expect("saved")
    }
    #[test]
    fn a_look_comes_back_and_the_file_names_no_folder() {
        let path = file("round.txt");
        let look = Look { tint: 2, symbol: 6 };
        let looks = Looks::open(Some(path.clone()));
        assert_eq!(looks.of(r"dock:C:\Plans"), Look::default());
        wait(looks.set(&[r"dock:C:\Plans".into(), "apps:Two!App".into()], look));
        assert!(looks.set(&["apps:two!app".into()], look).is_none(), "same");
        let text = std::fs::read_to_string(&path).expect("file");
        assert_eq!(text.lines().count(), 2);
        assert!(text.lines().all(|l| l.ends_with("=ocean.e7fc")), "{text}");
        assert!(!text.to_lowercase().contains("plans") && !text.contains("App"));
        let again = Looks::open(Some(path.clone()));
        assert_eq!(again.of(r"dock:c:\plans"), look, "Windows ignores case");
        assert_eq!(again.of("dock:other"), Look::default());
        // Back to the usual look: its line goes, the other one stays.
        wait(again.set(&[r"dock:C:\Plans".into()], Look::default()));
        let last = Looks::open(Some(path));
        assert_eq!(last.of(r"dock:C:\Plans"), Look::default());
        assert_eq!(last.of("apps:Two!App"), look);
    }
    #[test]
    fn every_colour_and_symbol_reads_back() {
        for tint in 0..=TINTS.len() {
            for symbol in 0..=SYMBOLS.len() {
                let look = Look { tint, symbol };
                assert_eq!(Look::read(&look.write()), look);
            }
        }
        assert_eq!(
            Look {
                tint: 99,
                symbol: 99
            }
            .write(),
            "."
        );
    }
    #[test]
    fn unknown_and_stale_lines_do_no_harm() {
        let path = file("stale.txt");
        let known = hash("dock:here");
        let text = format!(
            "rubbish\nnot-hex=ocean.\n{known:016x}=ruby.ffff\n0000000000000001=plaid.e7fc\n\
             0000000000000002=plaid.\n0000000000000003=teal.\n=\n"
        );
        std::fs::write(&path, text).expect("write");
        let looks = Looks::open(Some(path.clone()));
        assert_eq!(looks.of("dock:here"), Look { tint: 8, symbol: 0 });
        assert_eq!(hold(&looks.map).len(), 3, "a colour, a symbol, a colour");
        // A folder that is gone keeps its look for when it is back.
        wait(looks.set(&["dock:here".into()], Look { tint: 1, symbol: 0 }));
        let text = std::fs::read_to_string(&path).expect("file");
        assert!(text.contains("0000000000000003=teal."), "{text}");
    }
    #[test]
    fn a_file_that_cannot_be_read_is_never_written_over() {
        // (a folder of that name: there, and not readable as text)
        let path = file("odd").with_extension("dir");
        std::fs::create_dir_all(&path).expect("folder");
        let looks = Looks::open(Some(path.clone()));
        assert!(looks.path.is_none());
        let look = Look { tint: 3, symbol: 0 };
        wait(looks.set(&["dock:x".into()], look));
        assert_eq!(looks.of("dock:x"), look, "until Glass ends");
        assert!(path.is_dir());
    }
}
