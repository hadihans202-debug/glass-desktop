//! Zip: one bundle of files and folders, stored as they are (it does not shrink them).
use super::{Why, out, serve::Ctx};
use std::{
    collections::HashSet,
    ffi::OsStr,
    fs::{File, OpenOptions},
    io::{ErrorKind, Read, Seek, SeekFrom, Write},
    os::windows::fs::{MetadataExt, OpenOptionsExt},
    path::{Path, PathBuf},
};
use windows::Win32::{
    Foundation::{ERROR_LOCK_VIOLATION, ERROR_SHARING_VIOLATION, FILETIME, SYSTEMTIME},
    Storage::FileSystem::FILE_SHARE_READ,
    System::Time::{FileTimeToSystemTime, SystemTimeToTzSpecificLocalTime},
};

/// Files and folders in one zip, both ways.
pub(super) const MAX_ENTRIES: usize = 100_000;
/// Copied at once.
pub(super) const CHUNK: usize = 1 << 20;
/// Sent at most this many times: a count, not a list.
pub(super) const MAX_SKIPS: usize = 999;

const CRC: [u32; 256] = {
    let mut table = [0; 256];
    let mut i = 0;
    while i < 256 {
        let (mut c, mut bit) = (i as u32, 0);
        while bit < 8 {
            c = if c & 1 == 1 {
                0xedb8_8320 ^ (c >> 1)
            } else {
                c >> 1
            };
            bit += 1;
        }
        table[i] = c;
        i += 1;
    }
    table
};
/// Start with 0, feed the last result back in.
pub(super) fn crc(so_far: u32, bytes: &[u8]) -> u32 {
    !bytes
        .iter()
        .fold(!so_far, |c, b| CRC[usize::from(c as u8 ^ b)] ^ (c >> 8))
}
pub(super) fn read_failed(e: &std::io::Error) -> Why {
    let code = e.raw_os_error().unwrap_or_default() as u32;
    if e.kind() == ErrorKind::NotFound {
        Why::Gone
    } else if [ERROR_SHARING_VIOLATION.0, ERROR_LOCK_VIOLATION.0].contains(&code) {
        Why::Busy
    } else {
        Why::Unreadable
    }
}
/// A share of a job as [`Ctx::progress`] wants it: in thousandths, so it reads as a percentage.
pub(super) fn part(ctx: &mut Ctx, done: u64, total: u64) {
    let share = u128::from(done.min(total)) * 1000 / u128::from(total.max(1));
    ctx.progress(share as u32, 1000);
}

struct Entry {
    path: PathBuf,
    name: String,
    folder: bool,
    len: u64,
    time: u64,
}
struct Found {
    entries: Vec<Entry>,
    links: usize,
    online: usize,
    zone: Option<u8>,
}
/// Everything under the picked files. Links are never followed and cloud-only files never opened.
fn walk(ctx: &mut Ctx, files: &[PathBuf]) -> Result<Found, Why> {
    let mut found = Found {
        entries: Vec::new(),
        links: 0,
        online: 0,
        zone: None,
    };
    let mut used = HashSet::new();
    for (i, file) in files.iter().enumerate() {
        let name = file.file_name().ok_or(Why::Unreadable)?;
        let mut stack = vec![(file.clone(), free_name(&mut used, file, name)?)];
        while let Some((path, name)) = stack.pop() {
            ctx.check()?;
            ctx.progress(0, 0);
            let read = path.symlink_metadata().map_err(|e| read_failed(&e));
            let meta = ctx.input(i, read)?;
            if meta.is_symlink() {
                found.links += 1;
                continue;
            }
            let cloud = out::online_only(&path).map_err(|e| read_failed(&e));
            if ctx.input(i, cloud)? {
                found.online += 1;
                continue;
            }
            let folder = meta.is_dir();
            if folder {
                let list: std::io::Result<Vec<_>> =
                    std::fs::read_dir(&path).and_then(|d| d.collect());
                for e in ctx.input(i, list.map_err(|e| read_failed(&e)))? {
                    let inner = format!("{name}/{}", e.file_name().to_string_lossy());
                    stack.push((e.path(), inner));
                }
            } else {
                found.zone = found.zone.max(out::zone(&path));
            }
            found.entries.push(Entry {
                len: if folder { 0 } else { meta.file_size() },
                time: meta.last_write_time(),
                name: if folder { name + "/" } else { name },
                path,
                folder,
            });
            if found.entries.len() + stack.len() > MAX_ENTRIES {
                return Err(Why::TooMany);
            }
        }
    }
    Ok(found)
}
/// Two picks may have one name (compared as Windows does, without case): the second gets " (2)".
fn free_name(used: &mut HashSet<String>, file: &Path, name: &OsStr) -> Result<String, Why> {
    let name = name.to_string_lossy().into_owned();
    if used.insert(name.to_lowercase()) {
        return Ok(name);
    }
    let stem = file.file_stem().unwrap_or_default();
    let ext = file.extension().unwrap_or_default().to_string_lossy();
    (2..1000)
        .map(|n| out::candidate(stem, "", &ext, n))
        .map(|n| n.to_string_lossy().into_owned())
        .find(|n| used.insert(n.to_lowercase()))
        .ok_or(Why::TooMany)
}

/// Date and time the way zip keeps them: local, from 1980, two-second steps.
fn dos_time(time: u64) -> [u8; 4] {
    let file = FILETIME {
        dwLowDateTime: time as u32,
        dwHighDateTime: (time >> 32) as u32,
    };
    let (mut utc, mut t) = (SYSTEMTIME::default(), SYSTEMTIME::default());
    // SAFETY: plain values in and out for the calls.
    let known = unsafe {
        FileTimeToSystemTime(&file, &mut utc)
            .and_then(|()| SystemTimeToTzSpecificLocalTime(None, &utc, &mut t))
    };
    if known.is_err() || !(1980..=2107).contains(&t.wYear) {
        return [0, 0, 0x21, 0];
    }
    let clock = t.wHour << 11 | t.wMinute << 5 | (t.wSecond / 2);
    let date = (t.wYear - 1980) << 9 | t.wMonth << 5 | t.wDay;
    let ([a, b], [c, d]) = (clock.to_le_bytes(), date.to_le_bytes());
    [a, b, c, d]
}

/// Writes the zip. A size or place of `limit` and up goes into the 64-bit fields.
struct Writer<'a> {
    to: &'a mut File,
    at: u64,
    limit: u64,
    list: Vec<u8>,
    count: u64,
}
impl Writer<'_> {
    fn put(&mut self, bytes: &[u8]) -> Result<(), Why> {
        self.to.write_all(bytes).map_err(|e| out::failed(&e))?;
        self.at += bytes.len() as u64;
        Ok(())
    }
    /// The 26 bytes both headers share, from "version needed" to the name's length.
    fn head(&self, e: &Entry, big: bool, crc: u32, len: u64) -> Result<Vec<u8>, Why> {
        let len = if len >= self.limit {
            u32::MAX
        } else {
            len as u32
        };
        // 0x800: the name is UTF-8. Method 0: stored.
        let mut h = vec![if big { 45 } else { 20 }, 0, 0, 8, 0, 0];
        h.extend(dos_time(e.time));
        h.extend(crc.to_le_bytes());
        h.extend(len.to_le_bytes());
        h.extend(len.to_le_bytes());
        let name = u16::try_from(e.name.len()).map_err(|_| Why::Name)?;
        h.extend(name.to_le_bytes());
        Ok(h)
    }
    fn add(&mut self, e: &Entry, mut each: impl FnMut(u64) -> Result<(), Why>) -> Result<(), Why> {
        let start = self.at;
        let big = e.len >= self.limit;
        let mut head = b"PK\x03\x04".to_vec();
        head.extend(self.head(e, big, 0, e.len)?);
        let mut extra = Vec::new();
        if big {
            extra.extend([1, 0, 16, 0]);
            extra.extend(e.len.to_le_bytes());
            extra.extend(e.len.to_le_bytes());
        }
        head.extend((extra.len() as u16).to_le_bytes());
        head.extend(e.name.as_bytes());
        head.extend(&extra);
        self.put(&head)?;
        let mut sum = 0;
        if !e.folder {
            // Nobody may write to it meanwhile; one that is being written fails here.
            let mut from = OpenOptions::new()
                .read(true)
                .share_mode(FILE_SHARE_READ.0)
                .open(&e.path)
                .map_err(|e| read_failed(&e))?;
            let mut buf = vec![0; CHUNK.min(e.len as usize + 1)];
            let mut left = e.len;
            loop {
                let n = from.read(&mut buf).map_err(|e| read_failed(&e))?;
                if n == 0 {
                    break;
                }
                // Longer than when it was looked at: something still writes to it.
                left = left.checked_sub(n as u64).ok_or(Why::Busy)?;
                sum = crc(sum, &buf[..n]);
                self.put(&buf[..n])?;
                each(n as u64)?;
            }
            if left > 0 {
                return Err(Why::Busy);
            }
            let patch = |to: &mut File| {
                to.seek(SeekFrom::Start(start + 14))?;
                to.write_all(&sum.to_le_bytes())?;
                to.seek(SeekFrom::End(0)).map(drop)
            };
            patch(self.to).map_err(|e| out::failed(&e))?;
        }
        let mut extra = Vec::new();
        if big {
            extra.extend(e.len.to_le_bytes());
            extra.extend(e.len.to_le_bytes());
        }
        let far = start >= self.limit;
        if far {
            extra.extend(start.to_le_bytes());
        }
        if !extra.is_empty() {
            let len = extra.len() as u8;
            extra.splice(0..0, [1, 0, len, 0]);
        }
        let head = self.head(e, big || far, sum, e.len)?;
        self.list.extend(b"PK\x01\x02\x2d\x00");
        self.list.extend(head);
        self.list.extend((extra.len() as u16).to_le_bytes());
        // No comment, first disk, no inner attributes; then Windows' folder bit.
        self.list.extend([0; 6]);
        self.list.extend([if e.folder { 0x10 } else { 0 }, 0, 0, 0]);
        let place = if far { u32::MAX } else { start as u32 };
        self.list.extend(place.to_le_bytes());
        self.list.extend(e.name.as_bytes());
        self.list.extend(extra);
        self.count += 1;
        Ok(())
    }
    fn end(mut self) -> Result<(), Why> {
        let (start, count) = (self.at, self.count);
        let list = std::mem::take(&mut self.list);
        self.put(&list)?;
        let len = list.len() as u64;
        let far = start >= self.limit || len >= self.limit;
        let mut end = Vec::new();
        if far || count >= 0xffff {
            let here = self.at;
            end.extend(b"PK\x06\x06");
            end.extend(44u64.to_le_bytes());
            end.extend([45, 0, 45, 0]);
            end.extend([0; 8]);
            for v in [count, count, len, start] {
                end.extend(v.to_le_bytes());
            }
            end.extend(b"PK\x06\x07\0\0\0\0");
            end.extend(here.to_le_bytes());
            end.extend(1u32.to_le_bytes());
        }
        end.extend(b"PK\x05\x06\0\0\0\0");
        let short = count.min(0xffff) as u16;
        end.extend(short.to_le_bytes());
        end.extend(short.to_le_bytes());
        for v in [len, start] {
            let v = if far { u32::MAX } else { v as u32 };
            end.extend(v.to_le_bytes());
        }
        end.extend([0; 2]);
        self.put(&end)
    }
}

pub(super) fn zip(ctx: &mut Ctx, files: &[PathBuf]) -> Result<(), Why> {
    bundle(ctx, files, u64::from(u32::MAX))
}
fn bundle(ctx: &mut Ctx, files: &[PathBuf], limit: u64) -> Result<(), Why> {
    let found = walk(ctx, files)?;
    if found.online > 0 {
        for _ in 0..found.online.min(MAX_SKIPS) {
            ctx.skip(Why::Online);
        }
        return Err(Why::Online);
    }
    let (Some(first), false) = (files.first(), found.entries.is_empty()) else {
        return Err(Why::Nothing);
    };
    let dir = first.parent().ok_or(Why::CantSave)?;
    let total: u64 = found.entries.iter().map(|e| e.len).sum();
    let heads: usize = found.entries.iter().map(|e| 200 + 2 * e.name.len()).sum();
    out::room(dir, total + heads as u64)?;
    let mut temp = out::Temp::new(dir, found.zone)?;
    let mut to = Writer {
        to: temp.file(),
        at: 0,
        limit,
        list: Vec::new(),
        count: 0,
    };
    let mut done = 0;
    for e in &found.entries {
        ctx.check()?;
        to.add(e, |n| {
            done += n;
            part(ctx, done, total);
            ctx.check()
        })?;
        part(ctx, done, total);
    }
    to.end()?;
    let name = match (
        files.len(),
        found.entries.iter().any(|e| e.path == *first && e.folder),
    ) {
        (1, false) => first.file_stem(),
        (1, true) => first.file_name(),
        _ => None,
    };
    let made = temp.publish(name.unwrap_or(OsStr::new("Files")), "", "zip")?;
    for _ in 0..found.links.min(MAX_SKIPS) {
        ctx.skip(Why::Link);
    }
    ctx.made(&made);
    Ok(())
}

#[cfg(test)]
pub(super) mod tests {
    use super::super::{
        out::tests::Dir,
        serve::{Reply, tests::local},
        unzip::unzip,
    };
    use super::*;
    use std::process::Command;

    pub fn made(said: &[Reply]) -> Option<PathBuf> {
        said.iter().rev().find_map(|r| match r {
            Reply::Made(p) => Some(p.clone()),
            _ => None,
        })
    }
    fn write(path: &Path, bytes: &[u8]) {
        std::fs::create_dir_all(path.parent().expect("parent")).expect("folder");
        std::fs::write(path, bytes).expect("file");
    }
    fn tar(dir: &Path, args: &[&str]) {
        let tar =
            Path::new(&std::env::var_os("SystemRoot").expect("root")).join("System32/tar.exe");
        let done = Command::new(tar).current_dir(dir).args(args).output();
        assert!(done.expect("tar").status.success());
    }
    pub fn same(a: &Path, b: &Path) {
        let list = |p: &Path| {
            let mut l: Vec<_> = std::fs::read_dir(p)
                .expect("list")
                .map(|e| e.expect("entry").file_name())
                .collect();
            l.sort();
            l
        };
        assert_eq!(a.is_dir(), b.is_dir());
        if a.is_dir() {
            assert_eq!(list(a), list(b));
            for n in list(a) {
                same(&a.join(&n), &b.join(&n));
            }
        } else {
            assert!(std::fs::read(a).expect("a") == std::fs::read(b).expect("b"));
        }
    }
    /// Text that packs well, with enough variety for real tables.
    pub fn prose(len: usize) -> Vec<u8> {
        let mut seed = 7u32;
        let words = ["glass ", "dock ", "a", "\r\n", "Wetter ", "0123", "quartz-"];
        let mut text = Vec::new();
        while text.len() < len {
            seed = seed.wrapping_mul(1_103_515_245).wrapping_add(12_345);
            text.extend(words[(seed >> 16) as usize % words.len()].as_bytes());
        }
        text.truncate(len);
        text
    }

    #[test]
    fn the_check_number() {
        assert_eq!(crc(0, b"123456789"), 0xcbf4_3926);
        assert_eq!(crc(crc(0, b"1234"), b"56789"), 0xcbf4_3926);
    }
    #[test]
    fn a_bundle_comes_back_whole() {
        // 100: every size and place goes through the 64-bit fields too.
        for limit in [u64::from(u32::MAX), 100] {
            let d = Dir::new("zip");
            let src = d.0.join("my.stuff");
            write(&src.join("صورة \u{1f600}.txt"), &prose(3_000_000));
            write(&src.join("@x"), b"at");
            write(&src.join("deep/-x"), b"");
            write(&src.join("deep/er/b.bin"), &[7; 200]);
            std::fs::create_dir(src.join("empty")).expect("empty");
            let (end, said) = local(false, |c| bundle(c, std::slice::from_ref(&src), limit));
            assert_eq!(end, Ok(()));
            let zip = made(&said).expect("zip");
            assert_eq!(zip, d.0.join("my.stuff.zip"));
            let bytes = std::fs::read(&zip).expect("bytes");
            assert_eq!(bytes[7] & 8, 8, "names are UTF-8");
            assert!(bytes.windows(8).any(|w| w == "صورة".as_bytes()));
            assert_eq!(bytes.windows(4).any(|w| w == b"PK\x06\x06"), limit == 100);
            let (end, said) = local(false, |c| unzip(c, std::slice::from_ref(&zip)));
            assert_eq!(end, Ok(()));
            let back = made(&said).expect("folder");
            // The folder of this name is taken by the source.
            assert_eq!(back, d.0.join("my.stuff (2)"));
            same(&src, &back.join("my.stuff"));
            assert_eq!(d.names().len(), 3, "no temp left");
        }
    }
    #[test]
    fn windows_own_tool_can_open_it() {
        for limit in [u64::from(u32::MAX), 100] {
            let d = Dir::new("zip-tar");
            write(&d.0.join("in/a.txt"), &prose(5000));
            write(&d.0.join("in/b/c.txt"), b"c");
            let (end, _) = local(false, |c| bundle(c, &[d.0.join("in")], limit));
            assert_eq!(end, Ok(()));
            std::fs::create_dir(d.0.join("out")).expect("out");
            tar(&d.0.join("out"), &["-xf", "../in.zip"]);
            same(&d.0.join("in"), &d.0.join("out/in"));
        }
    }
    #[test]
    fn a_shrunk_zip_from_another_tool_opens() {
        let d = Dir::new("zip-deflate");
        write(&d.0.join("in/a.txt"), &prose(700_000));
        write(
            &d.0.join("in/b/short.txt"),
            b"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
        );
        write(&d.0.join("in/zero"), &[0; 100_000]);
        tar(&d.0, &["-a", "-cf", "packed.zip", "in"]);
        let zip = d.0.join("packed.zip");
        assert!(zip.metadata().expect("zip").len() < 400_000, "it is packed");
        let (end, said) = local(false, |c| unzip(c, &[zip]));
        assert_eq!(end, Ok(()));
        same(&d.0.join("in"), &made(&said).expect("folder").join("in"));
    }
    #[test]
    fn equal_names_are_all_kept() {
        let d = Dir::new("zip-names");
        let picks: Vec<_> = ["1/a.jpg", "2/A.jpg", "3/a (2).jpg"]
            .map(|n| d.0.join(n))
            .into();
        for (i, p) in picks.iter().enumerate() {
            write(p, &[i as u8]);
        }
        write(&d.0.join("1/Files.zip"), b"old");
        let (end, said) = local(false, |c| zip(c, &picks));
        assert_eq!(end, Ok(()));
        let zip = made(&said).expect("zip");
        assert_eq!(zip, d.0.join("1/Files (2).zip"));
        assert_eq!(std::fs::read(d.0.join("1/Files.zip")).expect("old"), b"old");
        let (_, said) = local(false, |c| unzip(c, &[zip]));
        let back = made(&said).expect("folder");
        for (name, byte) in [("a.jpg", 0), ("A (2).jpg", 1), ("a (2) (2).jpg", 2)] {
            assert_eq!(std::fs::read(back.join(name)).expect(name), [byte]);
        }
    }
    #[test]
    fn a_file_in_use_or_only_in_the_cloud_stops_it() {
        use windows::{Win32::Storage::FileSystem::*, core::HSTRING};
        let d = Dir::new("zip-busy");
        write(&d.0.join("in/a.txt"), b"a");
        write(&d.0.join("in/b.txt"), b"b");
        let pick = [d.0.join("in")];
        let writer = OpenOptions::new()
            .append(true)
            .open(d.0.join("in/b.txt"))
            .expect("open");
        let (end, _) = local(false, |c| zip(c, &pick));
        assert_eq!(end, Err(Why::Busy));
        drop(writer);
        for n in ["in/a.txt", "in/b.txt"] {
            // SAFETY: attribute change on our own test file.
            unsafe {
                SetFileAttributesW(
                    &HSTRING::from(d.0.join(n).as_path()),
                    FILE_ATTRIBUTE_OFFLINE,
                )
            }
            .expect("attribute");
        }
        let (end, said) = local(false, |c| zip(c, &pick));
        assert_eq!(end, Err(Why::Online));
        let skips = said.iter().filter(|r| **r == Reply::Skip(Why::Online));
        assert_eq!(skips.count(), 2, "says how many");
        let (end, _) = local(true, |c| zip(c, &pick));
        assert_eq!(end, Err(Why::Stopped));
        assert_eq!(d.names(), ["in"], "nothing half-made");
    }
    #[test]
    fn links_are_left_out_and_never_followed() {
        let d = Dir::new("zip-link");
        write(&d.0.join("far/secret.txt"), b"x");
        write(&d.0.join("in/a.txt"), b"a");
        let link = d.0.join("in").join("link");
        let made_link = Command::new("cmd")
            .args(["/c", "mklink", "/J"])
            .args([&link, &d.0.join("far")])
            .output();
        assert!(made_link.expect("mklink").status.success());
        let (end, said) = local(false, |c| zip(c, &[d.0.join("in")]));
        assert_eq!(end, Ok(()));
        assert!(said.contains(&Reply::Skip(Why::Link)));
        let bytes = std::fs::read(d.0.join("in.zip")).expect("zip");
        assert!(!bytes.windows(6).any(|w| w == b"secret"));
        let (end, _) = local(false, |c| zip(c, &[link]));
        assert_eq!(end, Err(Why::Nothing));
    }
    #[test]
    fn a_mark_deep_inside_reaches_the_zip_and_every_file() {
        let d = Dir::new("zip-mark");
        write(&d.0.join("in/x/tool.exe"), b"MZ");
        write(&d.0.join("in/note.txt"), b"n");
        out::mark(&d.0.join("in/x/tool.exe"), Some(3)).expect("mark");
        let (end, said) = local(false, |c| zip(c, &[d.0.join("in")]));
        assert_eq!(end, Ok(()));
        let zip = made(&said).expect("zip");
        assert_eq!(out::zone(&zip), Some(3));
        let (_, said) = local(false, |c| unzip(c, &[zip]));
        let back = made(&said).expect("folder");
        for n in ["in/x/tool.exe", "in/note.txt"] {
            assert_eq!(out::zone(&back.join(n)), Some(3), "{n}");
        }
    }
    #[test]
    fn long_paths_both_ways() {
        let d = Dir::new("zip-long");
        let deep = (0..6).fold(d.0.clone(), |p, _| p.join("y".repeat(50)));
        write(&deep.join("a.txt"), b"deep");
        assert!(deep.as_os_str().len() > 300);
        let (end, said) = local(false, |c| zip(c, &[deep.join("a.txt")]));
        assert_eq!(end, Ok(()));
        let (end, said) = local(false, |c| unzip(c, &[made(&said).expect("zip")]));
        assert_eq!(end, Ok(()));
        let back = made(&said).expect("folder");
        assert_eq!(back, deep.join("a"));
        assert_eq!(std::fs::read(back.join("a.txt")).expect("file"), b"deep");
    }
}
