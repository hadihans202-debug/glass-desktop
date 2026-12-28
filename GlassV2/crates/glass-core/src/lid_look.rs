//! The looks of the lid light (ASUS Slash), and the one that is on it now. ModePicker writes
//! that one after every write to the strip; the About laptop shows it.
use std::path::{Path, PathBuf};

/// G-Helper's names, in the order of ModePicker's `hw::SLASH_MODES`. Also what a choice is
/// stored as.
pub const NAMES: [&str; 19] = [
    "Bounce",
    "Slash",
    "Loading",
    "Bit Stream",
    "Transmission",
    "Flow",
    "Flux",
    "Phantom",
    "Spectrum",
    "Hazard",
    "Interfacing",
    "Ramp",
    "Game Over",
    "Start",
    "Buzzer",
    "Static",
    "FX1",
    "FX2",
    "FX3",
];
/// The strip takes brightness 1-3 and a wait of 0-5 s between two runs of a pattern.
pub const BRIGHT: [&str; 3] = ["Low", "Medium", "High"];
/// A full bar: 7 segments of 4 steps each.
pub const FULL: u8 = 28;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Look {
    Off,
    /// `pattern` indexes [`NAMES`].
    Show {
        pattern: u8,
        brightness: u8,
        pause: u8,
    },
    /// The strip fills up with what is going on: `level` of [`FULL`].
    Bar {
        level: u8,
        brightness: u8,
    },
}
impl Look {
    pub fn new(pattern: u8) -> Self {
        Self::Show {
            pattern,
            brightness: 3,
            pause: 0,
        }
    }
    /// A choice as text. How full a bar is belongs to the moment, not to the choice.
    pub fn store(self) -> String {
        match self {
            Self::Off => "off".into(),
            Self::Show {
                pattern,
                brightness,
                pause,
            } => format!("{}:{brightness}:{pause}", NAMES[usize::from(pattern)]),
            Self::Bar { brightness, .. } => format!("bar:{brightness}"),
        }
    }
    /// "Flow · High · waits 2 s"
    pub fn words(self) -> String {
        let bright = |b: u8| BRIGHT[usize::from(b.clamp(1, 3)) - 1];
        match self {
            Self::Off => "Off".into(),
            Self::Show {
                pattern,
                brightness,
                pause,
            } => {
                let mut s = format!("{} · {}", NAMES[usize::from(pattern)], bright(brightness));
                if pause > 0 {
                    s.push_str(&format!(" · waits {pause} s"));
                }
                s
            }
            Self::Bar { brightness, .. } => format!("Fills up · {}", bright(brightness)),
        }
    }
}
/// A stored choice, or the text of [`save_now`]; None for something unreadable, and for the
/// "keep" that "No change" once wrote: it stores nothing now.
pub fn parse(v: &str) -> Option<Look> {
    if v == "off" {
        return Some(Look::Off);
    }
    let mut p = v.split(':');
    let name = p.next()?;
    let brightness = p.next()?.parse().ok().filter(|b| (1..=3).contains(b))?;
    let look = if name == "bar" {
        let level = p.next().map_or(Some(0), |l| l.parse().ok())?;
        (level <= FULL).then_some(Look::Bar { level, brightness })?
    } else {
        Look::Show {
            pattern: NAMES.iter().position(|n| *n == name)? as u8,
            brightness,
            pause: p.next()?.parse().ok().filter(|b| *b <= 5)?,
        }
    };
    p.next().is_none().then_some(look)
}

/// Where ModePicker keeps what the strip shows now.
pub fn now_path() -> Option<PathBuf> {
    Some(crate::settings_dir()?.with_file_name(r"ModePicker\lid-now.txt"))
}
/// What the strip shows now; None: not known (no file, or nothing readable in it).
pub fn read_now(path: &Path) -> Option<Look> {
    parse(std::fs::read_to_string(path).ok()?.trim())
}
/// Written only when it changed.
pub fn save_now(path: &Path, look: Look) -> std::io::Result<()> {
    if read_now(path) == Some(look) {
        return Ok(());
    }
    let text = match look {
        Look::Bar { level, .. } => format!("{}:{level}", look.store()),
        _ => look.store(),
    };
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    std::fs::write(path, text)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn choices_are_text_and_junk_is_none() {
        for pattern in 0..NAMES.len() as u8 {
            let l = Look::Show {
                pattern,
                brightness: 2,
                pause: 4,
            };
            assert_eq!(parse(&l.store()), Some(l));
        }
        assert_eq!(parse(&Look::Off.store()), Some(Look::Off));
        let bar = |level| Look::Bar {
            level,
            brightness: 3,
        };
        assert_eq!(bar(14).store(), "bar:3", "the level is not a choice");
        assert_eq!(parse("bar:3"), Some(bar(0)));
        assert_eq!(bar(9).words(), "Fills up · High");
        for bad in [
            "",
            "keep",
            "flow",
            "Flow",
            "Flow:0:0",
            "Flow:4:0",
            "Flow:1:6",
            "Flow:1:1:1",
            "Nope:1:1",
            "bar",
            "bar:0",
            "bar:4",
            "bar:3:29",
            "bar:3:x",
            "bar:3:1:1",
        ] {
            assert_eq!(parse(bad), None, "{bad:?}");
        }
    }

    #[test]
    fn what_shows_now_goes_through_the_file() {
        assert!(now_path().is_none_or(|p| p.ends_with(r"GlassV2\ModePicker\lid-now.txt")));
        let dir = std::env::temp_dir().join(format!("glass-lid-now-{}", std::process::id()));
        let path = dir.join(r"ModePicker\lid-now.txt");
        assert_eq!(read_now(&path), None, "no file: not known");
        for look in [
            Look::new(5),
            Look::Off,
            Look::Bar {
                level: 14,
                brightness: 2,
            },
        ] {
            assert!(save_now(&path, look).is_ok());
            assert_eq!(read_now(&path), Some(look));
        }
        assert!(std::fs::write(&path, "junk").is_ok());
        assert_eq!(read_now(&path), None);
        let _ = std::fs::remove_dir_all(dir);
    }
}
