//! "From this game": the pictures and clips taken while a game ran. Reads folder listings and
//! Windows' own thumbnails; paths stay in memory, never logged, saved or sent.
use crate::art::Bitmap;
use std::path::PathBuf;

/// The most a game's page shows.
pub const MOST: usize = 6;
pub struct Moment {
    pub path: PathBuf,
    /// When it was saved (unix seconds).
    pub at: u64,
    pub clip: bool,
    pub thumb: Bitmap,
}
#[derive(PartialEq, Debug)]
pub struct Found {
    pub path: PathBuf,
    pub at: u64,
    pub clip: bool,
}
/// A folder, and whether its files must match a play time.
pub type Place = (PathBuf, bool);

/// OFFLINE, RECALL_ON_OPEN or RECALL_ON_DATA_ACCESS: reading it would download it.
fn in_cloud(attributes: u32) -> bool {
    attributes & (0x1000 | 0x4_0000 | 0x40_0000) != 0
}
/// Saved while the game ran: it is seen up to 5 s late, and a clip is written after the end.
fn during(at: u64, sessions: &[(u64, u32)]) -> bool {
    sessions.iter().any(|&(start, minutes)| {
        (start.saturating_sub(5)..=start.saturating_add(u64::from(minutes) * 60 + 90)).contains(&at)
    })
}
/// One listing of each folder, nothing deeper; newest first.
pub fn find(places: &[Place], sessions: &[(u64, u32)], most: usize) -> Vec<Found> {
    use std::os::windows::fs::MetadataExt;
    let mut out: Vec<Found> = vec![];
    for (dir, timed) in places {
        for entry in std::fs::read_dir(dir).into_iter().flatten().flatten() {
            let path = entry.path();
            let kind = path
                .extension()
                .map(|e| e.to_string_lossy().to_ascii_lowercase());
            let clip = match kind.as_deref() {
                Some("mp4") => true,
                Some("png" | "jpg" | "jpeg") => false,
                _ => continue,
            };
            // Windows gives these with the listing: no file is opened.
            let Ok(meta) = entry.metadata() else { continue };
            // Empty: still being written.
            if !meta.is_file() || meta.len() == 0 || in_cloud(meta.file_attributes()) {
                continue;
            }
            let at = (meta.modified().ok())
                .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                .map_or(0, |d| d.as_secs());
            if (*timed && !during(at, sessions)) || out.iter().any(|f| f.path == path) {
                continue;
            }
            out.push(Found { path, at, clip });
        }
    }
    out.sort_by_key(|f| std::cmp::Reverse(f.at));
    out.truncate(most);
    out
}
/// Is `folder` the one a recorder made for the game `name`? Letters and digits, any case.
pub fn same_name(folder: &str, name: &str) -> bool {
    let plain = |s: &str| -> String {
        (s.chars().filter(|c| c.is_alphanumeric()))
            .flat_map(char::to_lowercase)
            .collect()
    };
    let name = plain(name);
    !name.is_empty() && plain(folder) == name
}
/// NVIDIA's folder for the game `name` under `videos`. "Desktop" takes a game it did not
/// recognise; beside a folder of the game's own it holds the desktop, not the game.
pub fn nvidia(videos: &std::path::Path, name: &str) -> Vec<Place> {
    let mut own: Vec<Place> = (std::fs::read_dir(videos).into_iter().flatten().flatten())
        .filter(|e| same_name(&e.file_name().to_string_lossy(), name))
        .map(|e| (e.path(), true))
        .collect();
    if own.is_empty() {
        own.push((videos.join("Desktop"), true));
    }
    own
}

#[test]
fn a_games_own_capture_folder_leaves_the_desktop_out() -> std::io::Result<()> {
    let root = std::env::temp_dir().join(format!("games-nvidia-{}", std::process::id()));
    std::fs::create_dir_all(root.join("Desktop"))?;
    let desktop = nvidia(&root, "Neon Drift");
    std::fs::create_dir_all(root.join("NEON DRIFT"))?;
    let own = nvidia(&root, "Neon Drift");
    std::fs::remove_dir_all(&root)?;
    assert_eq!(desktop, [(root.join("Desktop"), true)]);
    assert_eq!(own, [(root.join("NEON DRIFT"), true)]);
    Ok(())
}
#[test]
fn only_pictures_from_its_play_times() -> std::io::Result<()> {
    use std::time::{Duration, UNIX_EPOCH};
    let root = std::env::temp_dir().join(format!("games-moments-{}", std::process::id()));
    let (timed, steam) = (root.join("timed"), root.join("steam"));
    std::fs::create_dir_all(timed.join("folder.png"))?;
    std::fs::create_dir_all(&steam)?;
    let save = |dir: &std::path::Path, name: &str, at: u64, bytes: &[u8]| -> std::io::Result<()> {
        std::fs::write(dir.join(name), bytes)?;
        std::fs::File::options()
            .write(true)
            .open(dir.join(name))?
            .set_modified(UNIX_EPOCH + Duration::from_secs(at))
    };
    // Played from 10 000 for two minutes: 9 995 to 10 210 count.
    let sessions = [(10_000, 2)];
    for (name, at) in [
        ("early.png", 9_994),
        ("first.png", 9_995),
        ("clip.MP4", 10_100),
        ("last.jpg", 10_210),
        ("late.jpeg", 10_211),
        ("notes.txt", 10_100),
    ] {
        save(&timed, name, at, b"x")?;
    }
    save(&timed, "writing.mp4", 10_100, b"")?;
    save(&steam, "any time.jpg", 77, b"x")?;
    let places = [(timed, true), (steam, false), (root.join("missing"), false)];
    let names = |most| -> Vec<(String, bool)> {
        find(&places, &sessions, most)
            .iter()
            .map(|f| {
                (
                    f.path
                        .file_name()
                        .unwrap_or_default()
                        .to_string_lossy()
                        .into(),
                    f.clip,
                )
            })
            .collect()
    };
    let all = [
        ("last.jpg", false),
        ("clip.MP4", true),
        ("first.png", false),
        ("any time.jpg", false),
    ]
    .map(|(n, c)| (n.to_owned(), c));
    assert_eq!(names(6), all);
    assert_eq!(names(2), all[..2]);
    std::fs::remove_dir_all(&root)?;
    assert!(in_cloud(0x1000) && in_cloud(0x4_0000) && in_cloud(0x40_0020) && !in_cloud(0x20));
    assert!(same_name("Neon Drift", "NEON DRIFT\u{2122}") && same_name("Portal 2", "Portal: 2"));
    assert!(!same_name("Portal", "Portal 2") && !same_name("", "\u{2122}"));
    Ok(())
}
