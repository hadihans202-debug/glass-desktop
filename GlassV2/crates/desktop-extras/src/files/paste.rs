//! Explorer retains its native Undo for directories, name collisions and ambiguous results.
//! Keep receipts only for unambiguous ordinary files, in memory on the local confirmation.
use super::*;
use std::{
    fs,
    os::windows::{ffi::OsStringExt, fs::OpenOptionsExt, io::AsRawHandle},
};
use windows::Win32::Storage::FileSystem::*;

#[derive(PartialEq, Eq)]
struct Stamp {
    id: (u32, u32, u32),
    created: (u32, u32),
    written: (u32, u32),
    size: (u32, u32),
}
fn stamp(path: &Path, directory: bool) -> Option<Stamp> {
    let file = fs::OpenOptions::new()
        .access_mode(FILE_READ_ATTRIBUTES.0)
        .custom_flags((FILE_FLAG_OPEN_REPARSE_POINT | FILE_FLAG_BACKUP_SEMANTICS).0)
        .open(path)
        .ok()?;
    let mut info = BY_HANDLE_FILE_INFORMATION::default();
    // SAFETY: the borrowed handle and output buffer live until the synchronous call returns.
    unsafe {
        GetFileInformationByHandle(HANDLE(file.as_raw_handle()), &mut info).ok()?;
    }
    if info.dwFileAttributes & (FILE_ATTRIBUTE_REPARSE_POINT | FILE_ATTRIBUTE_OFFLINE).0 != 0
        || (info.dwFileAttributes & FILE_ATTRIBUTE_DIRECTORY.0 != 0) != directory
        || (!directory && info.nNumberOfLinks != 1)
        || (info.nFileIndexHigh == 0 && info.nFileIndexLow == 0)
    {
        return None;
    }
    Some(Stamp {
        id: (
            info.dwVolumeSerialNumber,
            info.nFileIndexHigh,
            info.nFileIndexLow,
        ),
        created: (
            info.ftCreationTime.dwHighDateTime,
            info.ftCreationTime.dwLowDateTime,
        ),
        written: (
            info.ftLastWriteTime.dwHighDateTime,
            info.ftLastWriteTime.dwLowDateTime,
        ),
        size: (info.nFileSizeHigh, info.nFileSizeLow),
    })
}
fn absent(path: &Path) -> bool {
    fs::symlink_metadata(path).is_err_and(|e| e.kind() == std::io::ErrorKind::NotFound)
}
struct Entry {
    from: PathBuf,
    to: PathBuf,
    parent: (u32, u32, u32),
    original: Stamp,
}
impl Entry {
    fn capture(dir: &Path, from: PathBuf) -> Option<Self> {
        if !from.is_absolute() {
            return None;
        }
        let to = dir.join(from.file_name()?);
        if !absent(&to) {
            return None;
        }
        Some(Self {
            parent: stamp(from.parent()?, true)?.id,
            original: stamp(&from, false)?,
            from,
            to,
        })
    }
    // A same-size edit with its timestamp restored must never be recycled.
    // Only compare bytes on explicit Undo, off the UI thread, with bounded memory.
    fn identical(&self) -> std::io::Result<bool> {
        use std::io::Read;
        let mut src = fs::File::open(&self.from)?;
        let mut dst = fs::File::open(&self.to)?;
        let (mut a, mut b) = ([0u8; 16384], [0u8; 16384]);
        loop {
            let n = src.read(&mut a)?;
            if n == 0 {
                return Ok(dst.read(&mut b)? == 0);
            }
            dst.read_exact(&mut b[..n])?;
            if a[..n] != b[..n] {
                return Ok(false);
            }
        }
    }
    fn valid(&self, cut: bool, target: &Stamp) -> bool {
        if self
            .from
            .parent()
            .and_then(|d| stamp(d, true))
            .is_none_or(|p| p.id != self.parent)
        {
            return false;
        }
        if cut {
            self.original == *target && absent(&self.from)
        } else {
            self.original.id != target.id
                && self.original.size == target.size
                && self.original.written == target.written
                && stamp(&self.from, false).as_ref() == Some(&self.original)
        }
    }
}
pub(super) struct Pending {
    cut: bool,
    entries: Vec<Entry>,
}
pub(super) struct Receipt {
    cut: bool,
    entries: Vec<(Entry, Stamp)>,
}
impl Pending {
    // SAFETY: the caller keeps the clipboard medium alive for the duration of this read.
    pub(super) unsafe fn capture(dir: &Path, drop: HDROP, n: u32, cut: bool) -> Option<Self> {
        if !(1..=256).contains(&n) {
            return None;
        }
        let mut entries = Vec::new();
        let mut names = std::collections::HashSet::new();
        for i in 0..n {
            let mut buf = [0u16; 1024];
            // SAFETY: drop remains live and the slice includes space for the terminator.
            let len = unsafe { DragQueryFileW(drop, i, Some(&mut buf)) } as usize;
            if len == 0 || len >= buf.len() - 1 {
                return None;
            }
            let from = PathBuf::from(std::ffi::OsString::from_wide(&buf[..len]));
            let entry = Entry::capture(dir, from)?;
            if !names.insert(entry.to.to_str()?.to_lowercase()) {
                return None;
            }
            entries.push(entry);
        }
        Some(Self { cut, entries })
    }
    pub(super) fn finish(self) -> Option<Receipt> {
        let mut entries = Vec::new();
        for e in self.entries {
            let target = stamp(&e.to, false)?;
            if !e.valid(self.cut, &target) {
                return None;
            }
            entries.push((e, target));
        }
        Some(Receipt {
            cut: self.cut,
            entries,
        })
    }
}
impl Receipt {
    fn unchanged(&self) -> bool {
        self.entries.iter().all(|(e, target)| {
            e.valid(self.cut, target) && stamp(&e.to, false).as_ref() == Some(target)
        }) && (self.cut
            || self
                .entries
                .iter()
                .all(|(e, _)| e.identical().unwrap_or(false)))
    }
    pub(super) fn undo(self) {
        if !self.unchanged() {
            return;
        }
        if self.cut {
            for (e, target) in self.entries {
                if !e.valid(true, &target)
                    || stamp(&e.to, false).as_ref() != Some(&target)
                    || !glass_sys::live::restore_without_replacing(&e.to, &e.from)
                {
                    return;
                }
            }
        } else {
            // SAFETY: a fresh worker owns and balances this STA. Use the same recycle-only
            // policy as Trash, never a permanent filesystem deletion or a global Ctrl+Z.
            unsafe {
                if OleInitialize(None).is_err() {
                    return;
                }
                for (e, target) in self.entries {
                    if !e.valid(false, &target)
                        || stamp(&e.to, false).as_ref() != Some(&target)
                        || recycle(&e.to).is_err()
                    {
                        break;
                    }
                }
                OleUninitialize();
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn paste_undo_preserves_collisions_edits_and_replacements() -> std::io::Result<()> {
        let base = std::env::temp_dir().join(format!(
            "glass-paste-{}-{}",
            std::process::id(),
            glass_sys::live::filetime_now()
        ));
        fs::create_dir(&base)?;
        let dest = base.join("dest");
        fs::create_dir(&dest)?;
        let from = base.join("a.txt");
        let to = dest.join("a.txt");
        fs::write(&from, b"source")?;
        let pending = |from: &Path, cut| Pending {
            cut,
            entries: vec![Entry::capture(&dest, from.to_owned()).expect("unique source")],
        };
        let copy = pending(&from, false);
        fs::copy(&from, &to)?;
        let r = copy.finish().expect("paste receipt");
        assert!(r.unchanged());
        assert!(Entry::capture(&dest, from.clone()).is_none());
        assert!(r.entries[0].0.identical()?);
        // Same-size writes can share a Windows clock tick. Force the timestamp
        // match so this always exercises the byte comparison.
        let modified = fs::metadata(&to)?.modified()?;
        fs::write(&to, b"edited")?;
        fs::File::options()
            .write(true)
            .open(&to)?
            .set_modified(modified)?;
        assert_eq!(fs::metadata(&to)?.modified()?, modified);
        assert!(!r.entries[0].0.identical()?);
        assert!(!r.unchanged());
        fs::remove_file(&to)?;
        fs::copy(&from, &to)?;
        assert!(!r.unchanged());
        fs::remove_file(&to)?;
        // NTFS tunneling can give a move the deleted destination's creation time.
        // Keep refusing those ambiguous receipts, and use fresh names for positive cases.
        let mut ambiguous = pending(&from, true);
        fs::rename(&from, &to)?;
        let target = stamp(&to, false).expect("moved target");
        ambiguous.entries[0].original.created = (target.created.0, target.created.1 ^ 1);
        assert!(ambiguous.finish().is_none());
        let from = base.join("collision.txt");
        fs::rename(&to, &from)?;
        let to = dest.join("collision.txt");
        let moved = pending(&from, true);
        fs::rename(&from, &to)?;
        let r = moved.finish().expect("move receipt");
        assert!(r.unchanged());
        fs::write(&from, b"new")?;
        r.undo();
        assert_eq!(fs::read(&from)?, b"new");
        assert_eq!(fs::read(&to)?, b"source");
        fs::remove_file(&from)?;
        let from = base.join("restore.txt");
        fs::rename(&to, &from)?;
        let to = dest.join("restore.txt");
        let moved = pending(&from, true);
        fs::rename(&from, &to)?;
        moved.finish().expect("new move receipt").undo();
        assert!(absent(&to));
        assert_eq!(fs::read(&from)?, b"source");
        fs::remove_file(&from)?;
        fs::remove_dir(&dest)?;
        fs::remove_dir(&base)
    }
}
