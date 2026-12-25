//! Where results go: names, the temp file, the internet mark, the final move.
use super::Why;
use std::{
    ffi::{OsStr, OsString},
    fs::{File, OpenOptions},
    io::{ErrorKind, Read, Write},
    os::windows::{
        ffi::{OsStrExt, OsStringExt},
        fs::{MetadataExt, OpenOptionsExt},
        io::AsRawHandle,
    },
    path::{Path, PathBuf},
    time::{Duration, SystemTime},
};
use windows::{
    Win32::{Foundation::*, Storage::FileSystem::*},
    core::HSTRING,
};

/// Our own proof on a temp file, removed from the finished one.
const STREAM: &str = "GlassV2.Temp";
/// Windows' "came from the internet" stream.
const MARK: &str = "Zone.Identifier";
/// Give up after this many taken names.
const TRIES: u32 = 999;

/// `stem` + `keep` + " (n)" + ".ext" (n from 2), 255 UTF-16 units at most. Only the stem is ever
/// cut, never `keep` (the " (under 2 MB)" tag, a batch number) and never half a character.
/// An empty `ext` gives a folder name.
pub fn candidate(stem: &OsStr, keep: &str, ext: &str, n: u32) -> OsString {
    let number = if n > 1 {
        format!(" ({n})")
    } else {
        String::new()
    };
    let dot = if ext.is_empty() { "" } else { "." };
    let tail: Vec<u16> = format!("{keep}{number}{dot}{ext}").encode_utf16().collect();
    // " (999)" always fits, so every try cuts at the same place.
    let room = 255usize.saturating_sub(tail.len() - number.len() + 6);
    let mut name: Vec<u16> = stem.encode_wide().collect();
    if name.len() > room {
        name.truncate(room);
        if name.last().is_some_and(|u| (0xd800..0xdc00).contains(u)) {
            name.pop();
        }
        // Windows drops a dot or space at the end of a folder's name.
        while name.last().is_some_and(|u| [0x20, 0x2e].contains(u)) {
            name.pop();
        }
    }
    name.extend(tail);
    OsString::from_wide(&name)
}

/// A cloud placeholder: opening it would download it. Ask this BEFORE opening anything.
pub fn online_only(path: &Path) -> std::io::Result<bool> {
    // The file itself, not a link to it: `metadata` could already fetch it.
    let bits = path.symlink_metadata()?.file_attributes();
    Ok(bits
        & (FILE_ATTRIBUTE_OFFLINE.0
            | FILE_ATTRIBUTE_RECALL_ON_OPEN.0
            | FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS.0)
        != 0)
}

fn stream(path: &Path, name: &str) -> PathBuf {
    let mut s = path.as_os_str().to_owned();
    s.push(":");
    s.push(name);
    s.into()
}
/// The internet zone of a file (3 = downloaded), `None` without a mark. A mark that is there but
/// cannot be read counts as downloaded. For several sources take the highest (`max`).
pub fn zone(path: &Path) -> Option<u8> {
    let mut text = Vec::new();
    match File::open(stream(path, MARK)).and_then(|f| f.take(4096).read_to_end(&mut text)) {
        // The second code: a drive without streams (exFAT stick).
        Err(e)
            if e.kind() == ErrorKind::NotFound
                || e.raw_os_error() == Some(ERROR_INVALID_NAME.0 as i32) =>
        {
            None
        }
        Err(_) => Some(3),
        Ok(_) => Some(zone_id(&text)),
    }
}
fn zone_id(text: &[u8]) -> u8 {
    String::from_utf8_lossy(text)
        .lines()
        .filter_map(|l| l.split_once('='))
        .find(|(k, _)| k.trim().eq_ignore_ascii_case("ZoneId"))
        .and_then(|(_, v)| v.trim().parse().ok())
        .filter(|n| *n <= 4)
        .unwrap_or(3)
}
/// The zone alone. The source's web addresses stay out of the copy.
pub(super) fn mark(path: &Path, zone: Option<u8>) -> Result<(), Why> {
    let Some(zone) = zone else { return Ok(()) };
    std::fs::write(
        stream(path, MARK),
        format!("[ZoneTransfer]\r\nZoneId={zone}\r\n"),
    )
    .map_err(|e| match failed(&e) {
        Why::DiskFull => Why::DiskFull,
        _ => Why::NoMark,
    })
}

/// The reason for a failed write.
pub fn failed(e: &std::io::Error) -> Why {
    if e.kind() == ErrorKind::StorageFull {
        Why::DiskFull
    } else {
        Why::CantSave
    }
}
/// Room for a large result in `dir`? Ask before writing a zip or copies. Unknown counts as yes.
pub fn room(dir: &Path, bytes: u64) -> Result<(), Why> {
    let Ok(full) = dir.canonicalize() else {
        return Err(Why::CantSave);
    };
    let mut free = 0u64;
    // SAFETY: terminated path and one writable number for the call.
    let known =
        unsafe { GetDiskFreeSpaceExW(&HSTRING::from(full.as_path()), Some(&mut free), None, None) };
    if known.is_ok() && free < bytes {
        return Err(Why::DiskFull);
    }
    Ok(())
}

fn temp_name(ext: &str) -> String {
    let id = windows::core::GUID::new().unwrap_or_default().to_u128();
    let dot = if ext.is_empty() { "" } else { "." };
    format!(
        "~glass-{:016x}.glass-partial{dot}{ext}",
        (id >> 64) as u64 ^ id as u64
    )
}
/// Exactly a name [`temp_name`] makes: nothing else is ever deleted by name.
pub(super) fn is_temp(path: &Path) -> bool {
    path.file_name()
        .and_then(|n| n.to_str())
        .and_then(|n| n.strip_prefix("~glass-"))
        .and_then(|n| n.split_at_checked(16))
        .is_some_and(|(id, end)| {
            id.bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
                && end.strip_prefix(".glass-partial").is_some_and(|e| {
                    e.is_empty()
                        || e.strip_prefix('.').is_some_and(|e| {
                            !e.is_empty() && e.bytes().all(|b| b.is_ascii_alphanumeric())
                        })
                })
        })
}

/// The half-made result. Windows deletes it by itself when the helper dies (delete-on-close set on
/// our handle); [`Temp::publish`] turns it into the real file through that same handle.
pub struct Temp {
    file: File,
    /// `\\?\` form, so long paths work in the raw calls.
    path: PathBuf,
    /// The folder as the owner knows it.
    dir: PathBuf,
    finished: bool,
}
impl Temp {
    /// `zone`: the highest [`zone`] of everything that goes into the result.
    pub fn new(dir: &Path, zone: Option<u8>) -> Result<Self, Why> {
        let full = dir.canonicalize().map_err(|e| failed(&e))?;
        let path = full.join(temp_name(""));
        let file = OpenOptions::new()
            .create_new(true)
            .write(true)
            .access_mode(GENERIC_READ.0 | GENERIC_WRITE.0 | DELETE.0)
            .open(&path)
            .map_err(|e| failed(&e))?;
        let temp = Self {
            file,
            path,
            dir: dir.to_owned(),
            finished: false,
        };
        // Both streams first: once delete-on-close is set nothing can open the file again.
        // A drive without streams only loses the proof.
        let _ = std::fs::write(stream(&temp.path, STREAM), b"1");
        // An error from here on drops `temp`, which deletes the file.
        mark(&temp.path, zone)?;
        temp.vanish(true)?;
        Ok(temp)
    }
    /// Write through this. Check every write; [`failed`] names the reason.
    pub fn file(&mut self) -> &mut File {
        &mut self.file
    }
    fn vanish(&self, on: bool) -> Result<(), Why> {
        let info = FILE_DISPOSITION_INFO { DeleteFile: on };
        // SAFETY: our own open handle with delete access and a size-matched input.
        unsafe {
            SetFileInformationByHandle(
                HANDLE(self.file.as_raw_handle()),
                FileDispositionInfo,
                (&raw const info).cast(),
                size_of_val(&info) as u32,
            )
        }
        .map_err(|_| Why::CantSave)
    }
    /// Gives the finished file its name, the next free one if it is taken. Never replaces.
    pub fn publish(mut self, stem: &OsStr, keep: &str, ext: &str) -> Result<PathBuf, Why> {
        self.file.sync_all().map_err(|e| failed(&e))?;
        self.vanish(false)?;
        let folder = self.path.with_file_name("");
        for n in 1..=TRIES {
            let name = candidate(stem, keep, ext, n);
            match self.rename(&folder.join(&name)) {
                Ok(()) => {
                    let _ = std::fs::remove_file(stream(&folder.join(&name), STREAM));
                    self.finished = true;
                    return Ok(self.dir.join(name));
                }
                Err(e) if taken(&e) => {}
                Err(_) => break,
            }
        }
        Err(Why::CantSave)
    }
    fn rename(&self, to: &Path) -> windows::core::Result<()> {
        let name: Vec<u16> = to.as_os_str().encode_wide().collect();
        // One spare unit stays zero as the terminator; u64 gives the struct's alignment.
        let mut buf = vec![0u64; (size_of::<FILE_RENAME_INFO>() + name.len() * 2 + 2).div_ceil(8)];
        let size = (buf.len() * 8) as u32;
        // SAFETY: the zeroed, aligned buffer holds the header and the whole name;
        // zero = never replace, no root folder. The handle is ours and open.
        unsafe {
            let info = buf.as_mut_ptr().cast::<FILE_RENAME_INFO>();
            (*info).FileNameLength = (name.len() * 2) as u32;
            std::ptr::copy_nonoverlapping(
                name.as_ptr(),
                (&raw mut (*info).FileName).cast::<u16>(),
                name.len(),
            );
            SetFileInformationByHandle(
                HANDLE(self.file.as_raw_handle()),
                FileRenameInfo,
                info.cast(),
                size,
            )
        }
    }
}
impl Drop for Temp {
    fn drop(&mut self) {
        if !self.finished {
            let _ = self.vanish(true);
        }
    }
}
fn taken(e: &windows::core::Error) -> bool {
    [ERROR_ALREADY_EXISTS, ERROR_FILE_EXISTS]
        .iter()
        .any(|c| e.code() == c.to_hresult())
}

/// A temp for writers that open by path themselves (Office, video) and for folders (unzip, PDF
/// pages). Windows cannot delete this one by itself, so the shell is told the name before it exists
/// and removes it when the helper dies.
pub struct PathTemp {
    path: PathBuf,
    dir: PathBuf,
    name: String,
    zone: Option<u8>,
}
impl PathTemp {
    /// `ext` empty = a folder. `tell` is [`super::serve::Ctx::temp`].
    pub fn new(
        dir: &Path,
        ext: &str,
        zone: Option<u8>,
        tell: impl FnOnce(&Path),
    ) -> Result<Self, Why> {
        let name = temp_name(ext);
        let path = dir.canonicalize().map_err(|e| failed(&e))?.join(&name);
        tell(&path);
        if ext.is_empty() {
            std::fs::create_dir(&path)
        } else {
            File::create_new(&path).map(drop)
        }
        .map_err(|e| failed(&e))?;
        let temp = Self {
            path,
            dir: dir.to_owned(),
            name,
            zone,
        };
        let _ = std::fs::write(stream(&temp.path, STREAM), b"1");
        if !ext.is_empty() {
            mark(&temp.path, zone)?;
        }
        Ok(temp)
    }
    /// For the writer, without `\\?\`: Office and WinRT do not take that form.
    pub fn path(&self) -> PathBuf {
        self.dir.join(&self.name)
    }
    /// The writer must have closed the file. A folder gets the mark on each file from its writer.
    pub fn publish(self, stem: &OsStr, keep: &str, ext: &str) -> Result<PathBuf, Why> {
        if !ext.is_empty() {
            OpenOptions::new()
                .write(true)
                .open(&self.path)
                .and_then(|f| f.sync_all())
                .map_err(|e| failed(&e))?;
            // The writer may have replaced the file, and the mark with it.
            mark(&self.path, self.zone)?;
        }
        let folder = self.path.with_file_name("");
        let from = HSTRING::from(self.path.as_path());
        let mut waits = 0;
        let mut n = 1;
        while n <= TRIES {
            let name = candidate(stem, keep, ext, n);
            let to = folder.join(&name);
            // SAFETY: terminated paths for the call. No replace flag.
            match unsafe { MoveFileExW(&from, &HSTRING::from(to.as_path()), Default::default()) } {
                Ok(()) => {
                    let _ = std::fs::remove_file(stream(&to, STREAM));
                    return Ok(self.dir.join(name));
                }
                Err(e) if taken(&e) => n += 1,
                // Antivirus or the indexer may still hold what was just written.
                Err(e)
                    if waits < 10
                        && [ERROR_ACCESS_DENIED, ERROR_SHARING_VIOLATION]
                            .iter()
                            .any(|c| e.code() == c.to_hresult()) =>
                {
                    waits += 1;
                    std::thread::sleep(Duration::from_millis(200));
                }
                Err(_) => break,
            }
        }
        Err(Why::CantSave)
    }
}
impl Drop for PathTemp {
    fn drop(&mut self) {
        // After a move there is nothing under this name any more.
        remove_temp(&self.path);
    }
}
/// Deletes a [`PathTemp`] by name. Anything not named like one is left alone.
pub(super) fn remove_temp(path: &Path) {
    if !path.is_absolute() || !is_temp(path) {
        return;
    }
    // Antivirus or the indexer may still hold what was just written.
    for _ in 0..10 {
        let gone = match path.symlink_metadata() {
            Ok(m) if m.is_dir() => std::fs::remove_dir_all(path),
            Ok(_) => std::fs::remove_file(path),
            Err(_) => Ok(()),
        };
        if gone.is_ok() {
            return;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
}

/// After a power cut, or a shell that quit while a job ran: removes our own leftovers in a folder a job is about to use. Only an exact
/// temp name that also carries our stream, a day old, and open nowhere else.
pub(super) fn sweep(dir: &Path) {
    let Ok(full) = dir.canonicalize() else { return };
    for entry in std::fs::read_dir(full).into_iter().flatten().flatten() {
        let path = entry.path();
        let old = |m: std::fs::Metadata| {
            m.modified()
                .ok()
                .and_then(|t| SystemTime::now().duration_since(t).ok())
                .is_some_and(|age| age > Duration::from_secs(24 * 3600))
        };
        let Ok(meta) = entry.metadata() else { continue };
        let folder = meta.is_dir();
        if !is_temp(&path) || !old(meta) || File::open(stream(&path, STREAM)).is_err() {
            continue;
        }
        if folder {
            // One job at a time: nobody works in it any more.
            remove_temp(&path);
        } else {
            // Opened alone and deleted with that handle: a file in use stays.
            let _ = OpenOptions::new()
                .access_mode(DELETE.0)
                .share_mode(0)
                .custom_flags(FILE_FLAG_DELETE_ON_CLOSE.0)
                .open(&path);
        }
    }
}

/// Writes a finished small result (a picture) in one go.
pub fn save(
    source: &Path,
    bytes: &[u8],
    keep: &str,
    ext: &str,
    zone: Option<u8>,
) -> Result<PathBuf, Why> {
    let (Some(dir), Some(stem)) = (source.parent(), source.file_stem()) else {
        return Err(Why::CantSave);
    };
    let mut temp = Temp::new(dir, zone)?;
    temp.file().write_all(bytes).map_err(|e| failed(&e))?;
    temp.publish(stem, keep, ext)
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;
    /// A fresh folder per test, removed at the end.
    pub struct Dir(pub PathBuf);
    impl Dir {
        pub fn new(tag: &str) -> Self {
            let dir = std::env::temp_dir().join(format!(
                "glass-file-tools-{tag}-{}-{}",
                std::process::id(),
                &temp_name("")[7..15]
            ));
            std::fs::create_dir_all(&dir).expect("test folder");
            Self(dir)
        }
        pub fn names(&self) -> Vec<String> {
            let mut names: Vec<_> = std::fs::read_dir(&self.0)
                .expect("list")
                .map(|e| e.expect("entry").file_name().to_string_lossy().into_owned())
                .collect();
            names.sort();
            names
        }
    }
    impl Drop for Dir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }
    fn put(dir: &Path, stem: &str, keep: &str, ext: &str) -> PathBuf {
        let mut t = Temp::new(dir, None).expect("temp");
        t.file().write_all(b"new").expect("write");
        t.publish(OsStr::new(stem), keep, ext).expect("publish")
    }
    fn name(stem: &str, n: u32) -> String {
        candidate(OsStr::new(stem), " (small)", "jpg", n)
            .into_string()
            .expect("unicode")
    }

    #[test]
    fn names_have_tag_number_and_a_limit() {
        assert_eq!(name("Photo", 1), "Photo (small).jpg");
        assert_eq!(name("Photo", 2), "Photo (small) (2).jpg");
        assert_eq!(candidate(OsStr::new("My files"), "", "", 3), "My files (3)");
        let long = "x".repeat(300);
        assert_eq!(name(&long, 999).encode_utf16().count(), 255);
        assert_eq!(name(&long, 1).len() + 6, 255, "same cut for every number");
        // An emoji on the cut is dropped whole; Arabic is kept.
        let room = name(&long, 1).len() - " (small).jpg".len();
        let emoji = format!("{}\u{1f600}tail", "x".repeat(room - 1));
        assert_eq!(
            name(&emoji, 1),
            format!("{} (small).jpg", "x".repeat(room - 1))
        );
        assert_eq!(name("صورة", 1), "صورة (small).jpg");
        // The number a batch adds is never cut away.
        let batch = candidate(OsStr::new(&long), " 07", "png", 1);
        assert!(batch.to_string_lossy().ends_with("x 07.png"));
    }
    #[test]
    fn a_taken_name_is_never_replaced() {
        let d = Dir::new("taken");
        std::fs::write(d.0.join("a (small).jpg"), b"old").expect("old");
        std::fs::create_dir(d.0.join("a (small) (2).jpg")).expect("folder");
        let made = put(&d.0, "a", " (small)", "jpg");
        assert_eq!(made, d.0.join("a (small) (3).jpg"));
        assert_eq!(std::fs::read(&made).expect("new"), b"new");
        assert_eq!(
            std::fs::read(d.0.join("a (small).jpg")).expect("old"),
            b"old"
        );
        assert_eq!(d.names().len(), 3, "no temp left");
        assert!(
            File::open(stream(&made, STREAM)).is_err(),
            "our proof is gone from the result"
        );
    }
    #[test]
    fn a_temp_dies_with_its_handle() {
        let d = Dir::new("dies");
        let mut t = Temp::new(&d.0, Some(3)).expect("temp");
        t.file().write_all(&[7; 5000]).expect("write");
        assert!(File::open(&t.path).is_err(), "nobody else can open it");
        // What Windows does for a killed process: the handle closes, no code of ours runs.
        t.finished = true;
        drop(t);
        assert!(d.names().is_empty());
        // A failure on the way (Drop) leaves nothing either.
        drop(Temp::new(&d.0, None).expect("temp"));
        assert!(d.names().is_empty());
    }
    #[test]
    fn only_the_zone_is_copied() {
        let d = Dir::new("zone");
        let src = d.0.join("in.jpg");
        std::fs::write(&src, b"x").expect("source");
        assert_eq!(zone(&src), None);
        std::fs::write(
            stream(&src, MARK),
            b"[ZoneTransfer]\r\nZoneId=3\r\nHostUrl=https://example.com/secret\xff\r\n",
        )
        .expect("mark");
        assert_eq!(zone(&src), Some(3));
        let made = save(&src, b"new", " (small)", "jpg", zone(&src)).expect("save");
        assert_eq!(
            std::fs::read(stream(&made, MARK)).expect("mark"),
            b"[ZoneTransfer]\r\nZoneId=3\r\n"
        );
        // No mark in, no mark out.
        assert_eq!(zone(&put(&d.0, "plain", "", "jpg")), None);
        assert_eq!(None.max(Some(3)).max(Some(1)), Some(3), "highest wins");
        assert_eq!(zone_id(b"ZoneId=1"), 1);
        for broken in [&b""[..], b"\xff\xfe", b"ZoneId=", b"ZoneId=99"] {
            assert_eq!(zone_id(broken), 3);
        }
    }
    #[test]
    fn long_paths_work_to_the_end() {
        let d = Dir::new("long");
        let deep = (0..6).fold(d.0.clone(), |p, _| p.join("x".repeat(50)));
        std::fs::create_dir_all(&deep).expect("deep folder");
        let src = deep.join("photo.jpg");
        assert!(src.as_os_str().len() > 300);
        std::fs::write(&src, b"x").expect("source");
        assert_eq!(
            online_only(&src).ok(),
            Some(false),
            "not taken for a cloud file"
        );
        std::fs::write(stream(&src, MARK), b"ZoneId=3").expect("mark");
        let made = save(&src, b"new", " (small)", "jpg", zone(&src)).expect("save");
        assert_eq!(made, deep.join("photo (small).jpg"));
        assert_eq!(zone(&made), Some(3));
        let t = PathTemp::new(&deep, "", None, |_| {}).expect("folder");
        t.publish(OsStr::new("out"), "", "").expect("folder move");
        assert!(deep.join("out").is_dir());
    }
    #[test]
    fn cloud_only_files_are_seen_without_opening() {
        let d = Dir::new("cloud");
        let path = d.0.join("a.jpg");
        std::fs::write(&path, b"x").expect("file");
        // SAFETY: attribute change on our own test file.
        unsafe { SetFileAttributesW(&HSTRING::from(path.as_path()), FILE_ATTRIBUTE_OFFLINE) }
            .expect("attribute");
        assert_eq!(online_only(&path).ok(), Some(true));
        assert!(online_only(&d.0.join("none")).is_err());
    }
    #[test]
    fn a_path_temp_is_told_first_and_removed() {
        let d = Dir::new("path");
        for ext in ["pdf", ""] {
            let mut told = None;
            let t = PathTemp::new(&d.0, ext, Some(3), |p| {
                assert!(!p.exists(), "told before it exists");
                told = Some(p.to_owned());
            })
            .expect("temp");
            let told = told.expect("told");
            assert!(is_temp(&told) && told.exists() && t.path().exists());
            assert!(stream(&told, STREAM).exists(), "the sweep can know it");
            if ext.is_empty() {
                std::fs::write(t.path().join("1.png"), b"x").expect("page");
            } else {
                // Office replaces the file: the mark must come back.
                std::fs::remove_file(t.path()).expect("replace");
                std::fs::write(t.path(), b"pdf").expect("replace");
            }
            let made = t.publish(OsStr::new("doc"), "", ext).expect("publish");
            assert!(made.exists() && !told.exists() && !stream(&made, STREAM).exists());
            assert_eq!(zone(&made), (!ext.is_empty()).then_some(3));
            drop(PathTemp::new(&d.0, ext, None, |_| {}).expect("temp"));
        }
        assert_eq!(d.names(), ["doc", "doc.pdf"]);
        // The shell's clean-up after a killed helper.
        let mut told = PathBuf::new();
        let t = PathTemp::new(&d.0, "", None, |p| told = p.to_owned()).expect("temp");
        std::fs::write(told.join("half.png"), b"x").expect("page");
        std::mem::forget(t);
        remove_temp(&d.0.join("doc.pdf"));
        remove_temp(&told);
        assert_eq!(d.names(), ["doc", "doc.pdf"], "only our own names");
    }
    #[test]
    fn a_temp_that_is_held_for_a_moment_is_still_removed() {
        let d = Dir::new("held");
        let path = d.0.join(temp_name("mp4"));
        std::fs::write(&path, b"half").expect("file");
        // As antivirus does: open, and nobody may delete it meanwhile.
        let held = OpenOptions::new()
            .read(true)
            .share_mode(FILE_SHARE_READ.0)
            .open(&path)
            .expect("open");
        let scan = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(300));
            drop(held);
        });
        remove_temp(&path);
        scan.join().expect("scan");
        assert_eq!(d.names(), [""; 0]);
    }
    #[test]
    fn the_sweep_takes_only_old_temps_of_ours() {
        let d = Dir::new("sweep");
        let make = |proof: bool, days: u64| {
            let path = d.0.join(temp_name(""));
            std::fs::write(&path, b"half").expect("file");
            if proof {
                std::fs::write(stream(&path, STREAM), b"1").expect("stream");
            }
            let file = OpenOptions::new().write(true).open(&path).expect("open");
            file.set_modified(SystemTime::now() - Duration::from_secs(days * 86_400))
                .expect("time");
            path
        };
        let (ours, users, young, busy) =
            (make(true, 2), make(false, 2), make(true, 0), make(true, 2));
        let held = File::open(&busy).expect("in use");
        sweep(&d.0);
        assert!(!ours.exists());
        assert!(users.exists() && young.exists() && busy.exists());
        drop(held);
        // A half-unpacked folder of a job that died with its shell.
        for proof in [true, false] {
            let path = d.0.join(temp_name(""));
            std::fs::create_dir(&path).expect("folder");
            std::fs::write(path.join("half.txt"), b"x").expect("inside");
            if proof {
                std::fs::write(stream(&path, STREAM), b"1").expect("stream");
            }
            let age = |days: u64| {
                let folder = OpenOptions::new()
                    .write(true)
                    .custom_flags(FILE_FLAG_BACKUP_SEMANTICS.0)
                    .open(&path)
                    .expect("open");
                let then = SystemTime::now() - Duration::from_secs(days * 86_400);
                folder.set_modified(then).expect("time");
            };
            age(0);
            sweep(&d.0);
            assert!(path.exists(), "a young one stays");
            age(2);
            sweep(&d.0);
            assert_eq!(path.exists(), !proof);
        }
    }
    #[test]
    fn a_full_disk_is_known_before_writing() {
        let d = Dir::new("room");
        assert_eq!(room(&d.0, 1), Ok(()));
        assert_eq!(room(&d.0, u64::MAX), Err(Why::DiskFull));
        assert_eq!(room(&d.0.join("none"), 1), Err(Why::CantSave));
        for (name, ok) in [
            ("~glass-0123456789abcdef.glass-partial", true),
            ("~glass-0123456789abcdef.glass-partial.pdf", true),
            ("~glass-0123456789abcdeg.glass-partial", false),
            ("~glass-0123456789abcdef.glass-partial.", false),
            ("~glass-0123456789abcdef.glass-partialx", false),
            ("report.glass-partial", false),
        ] {
            assert_eq!(is_temp(Path::new(name)), ok, "{name}");
        }
    }
}
