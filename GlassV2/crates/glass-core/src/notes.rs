//! Quick Notes.txt: ModePicker's Notes page and note window, and Spotlight's "note ..." row.
use std::{
    io::{self, ErrorKind, Write},
    path::{Path, PathBuf},
};

pub const NOTES_FILE: &str = "Quick Notes.txt";
/// `%LOCALAPPDATA%\GlassV2\ModePicker\Quick Notes.txt`.
pub fn path() -> Option<PathBuf> {
    let root = PathBuf::from(std::env::var_os("LOCALAPPDATA")?);
    Some(root.join(r"GlassV2\ModePicker").join(NOTES_FILE))
}
/// One saved note: "2026-12-19 14:05  text", later lines indented under the text. None when empty.
pub fn note_entry(stamp: &str, text: &str) -> Option<String> {
    let text = text.trim();
    if text.is_empty() {
        return None;
    }
    let body = text
        .lines()
        .collect::<Vec<_>>()
        .join(&format!("\r\n{}", " ".repeat(18)));
    Some(format!("{stamp}  {body}\r\n"))
}
/// Adds one note with the time now to `file`. The note is in no error and no log.
pub fn save(file: &Path, text: &str) -> io::Result<()> {
    let t = glass_sys::preview::time();
    let stamp = format!(
        "{:04}-{:02}-{:02} {:02}:{:02}",
        t.wYear, t.wMonth, t.wDay, t.wHour, t.wMinute
    );
    let entry = note_entry(&stamp, text).ok_or(ErrorKind::InvalidInput)?;
    append(file, &entry)
}
/// Never truncates or renames. A file that is not readable UTF-8 text is left alone.
// shortcut: no lock. ModePicker reads the file and replaces it, so a note saved here in those few
// milliseconds could be lost; give both one lock if it ever happens.
fn append(file: &Path, entry: &str) -> io::Result<()> {
    let open_line = match std::fs::read_to_string(file) {
        Ok(old) => !old.is_empty() && !old.ends_with('\n'),
        Err(e) if e.kind() == ErrorKind::NotFound => false,
        Err(e) => return Err(e),
    };
    if let Some(dir) = file.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let entry = if open_line {
        format!("\r\n{entry}")
    } else {
        entry.into()
    };
    std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(file)?
        .write_all(entry.as_bytes())
}

#[test]
fn a_note_is_added_after_the_old_text() -> io::Result<()> {
    let dir = std::env::temp_dir().join(format!("glass-notes-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    // The folder is not there yet: ModePicker never ran.
    let file = dir.join("ModePicker").join(NOTES_FILE);
    save(&file, "سلام 🙂")?;
    let first = std::fs::read_to_string(&file)?;
    assert!(first.ends_with("  سلام 🙂\r\n") && first.starts_with("20"));
    // A hand-edited file without a last line break keeps every byte.
    std::fs::write(&file, "2026-01-01 10:00  old")?;
    append(&file, "2026-01-02 11:00  new\r\n")?;
    assert_eq!(
        std::fs::read_to_string(&file)?,
        "2026-01-01 10:00  old\r\n2026-01-02 11:00  new\r\n"
    );
    assert_eq!(
        save(&file, "  ").map_err(|e| e.kind()),
        Err(ErrorKind::InvalidInput)
    );
    // Saved again as UTF-16 or ANSI by an editor: refused, not mixed.
    for bytes in [&[0xff, 0xfe, b'a', 0][..], &[b'a', 0xe9, b'b'][..]] {
        std::fs::write(&file, bytes)?;
        assert!(save(&file, "x").is_err());
        assert_eq!(std::fs::read(&file)?, bytes);
    }
    std::fs::remove_dir_all(&dir)
}
