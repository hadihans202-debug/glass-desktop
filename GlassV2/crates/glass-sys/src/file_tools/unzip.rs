//! Unzip to a new folder. A zip comes from anywhere, so nothing in it is believed: the whole list
//! is checked before the first byte is written, names come only from that list, and everything lands
//! in one new folder of ours that goes away again if anything is wrong ([`out::PathTemp`]'s drop,
//! which also runs when code here panics).
use super::{
    Why,
    inflate::{Flow, inflate},
    out,
    serve::{Ctx, numbered},
    zip::{CHUNK, MAX_ENTRIES, MAX_SKIPS, crc, part, read_failed},
};
use std::{
    collections::HashMap,
    ffi::OsStr,
    fs::File,
    io::{ErrorKind, Read, Seek, SeekFrom, Write},
    path::{Path, PathBuf},
};
use windows::Win32::Globalization::{CP_OEMCP, MULTI_BYTE_TO_WIDE_CHAR_FLAGS, MultiByteToWideChar};

/// The zip's own list of files, all of it.
const MAX_LIST: u64 = 32 << 20;
const MAX_NAME: usize = 1024;
const MAX_DEPTH: usize = 40;
/// Left free on the disk.
const SPARE: u64 = 1 << 30;

/// Little-endian number at `at`; `None` past the end.
fn num<const N: usize>(b: &[u8], at: usize) -> Option<u64> {
    let bytes: [u8; N] = b.get(at..at.checked_add(N)?)?.try_into().ok()?;
    let mut all = [0; 8];
    all[..N].copy_from_slice(&bytes);
    Some(u64::from_le_bytes(all))
}
fn read_at(file: &mut File, at: u64, len: usize) -> Result<Vec<u8>, Why> {
    let mut b = vec![0; len];
    file.seek(SeekFrom::Start(at))
        .and_then(|_| file.read_exact(&mut b))
        .map_err(|e| match e.kind() {
            ErrorKind::UnexpectedEof => Why::Damaged,
            _ => read_failed(&e),
        })?;
    Ok(b)
}

/// One line of the list. Sizes are what the zip says, not yet true.
struct Listed {
    name: Vec<u8>,
    utf8: bool,
    packed: bool,
    crc: u32,
    from: u64,
    size: u64,
    /// Its header in the file, and where the next thing begins: its data must end before that.
    at: u64,
    until: u64,
}
/// The end record: where the list is, how long, how many lines.
fn find_list(file: &mut File, len: u64) -> Result<(u64, u64, u64), Why> {
    let tail = read_at(file, len.saturating_sub(65_557), len.min(65_557) as usize)?;
    let at = (0..tail.len().saturating_sub(21))
        .rev()
        .find(|&i| {
            tail[i..].starts_with(b"PK\x05\x06")
                && num::<2>(&tail, i + 20).is_some_and(|c| i as u64 + 22 + c <= tail.len() as u64)
        })
        .ok_or(Why::Damaged)?;
    let end = len - tail.len() as u64 + at as u64;
    let get = |n: Option<u64>| n.ok_or(Why::Damaged);
    let (disk, first) = (get(num::<2>(&tail, at + 4))?, get(num::<2>(&tail, at + 6))?);
    let (here, count) = (
        get(num::<2>(&tail, at + 8))?,
        get(num::<2>(&tail, at + 10))?,
    );
    let (size, start) = (
        get(num::<4>(&tail, at + 12))?,
        get(num::<4>(&tail, at + 16))?,
    );
    let mut found = (start, size, count);
    let mut split = disk != first || here != count;
    let mut until = end;
    if count == 0xffff || size == 0xffff_ffff || start == 0xffff_ffff {
        // The 64-bit pair: a pointer right before the end record, to the real one.
        if let Some(p) = end.checked_sub(20) {
            let pointer = read_at(file, p, 20)?;
            if pointer.starts_with(b"PK\x06\x07") {
                until = get(num::<8>(&pointer, 8))?;
                if until.checked_add(56).is_none_or(|e| e > p) {
                    return Err(Why::Damaged);
                }
                let big = read_at(file, until, 56)?;
                if !big.starts_with(b"PK\x06\x06") {
                    return Err(Why::Damaged);
                }
                let v = |at| num::<8>(&big, at).unwrap_or(u64::MAX);
                found = (v(48), v(40), v(32));
                split = v(24) != v(32) || num::<4>(&big, 16) != num::<4>(&big, 20);
            }
        }
    }
    if split {
        // One of several parts.
        return Err(Why::Packing);
    }
    match found.0.checked_add(found.1) {
        Some(end) if end <= until => Ok(found),
        _ => Err(Why::Damaged),
    }
}
/// Reads and checks the whole list; writes nothing.
fn list(file: &mut File, len: u64) -> Result<Vec<Listed>, Why> {
    let (start, size, count) = find_list(file, len)?;
    if size > MAX_LIST || count > MAX_ENTRIES as u64 {
        return Err(Why::Unsafe);
    }
    let bytes = read_at(file, start, size as usize)?;
    let mut left = bytes.as_slice();
    let mut all = Vec::new();
    // The short count starts again at 65536: lines behind it are files too, never dropped quietly.
    while (all.len() as u64) < count || left.starts_with(b"PK\x01\x02") {
        if all.len() == MAX_ENTRIES {
            return Err(Why::Unsafe);
        }
        all.push(line(&mut left)?);
    }
    // Files that share data are how a small zip grows without end.
    let mut order: Vec<usize> = (0..all.len()).collect();
    order.sort_by_key(|&i| all[i].at);
    let mut until = start;
    for &i in order.iter().rev() {
        let e = &mut all[i];
        let ends = (e.at.checked_add(30 + e.name.len() as u64)).and_then(|n| n.checked_add(e.from));
        if ends.is_none_or(|n| n > until) {
            return Err(Why::Unsafe);
        }
        e.until = until;
        until = e.at;
    }
    Ok(all)
}
fn line(left: &mut &[u8]) -> Result<Listed, Why> {
    let whole = |b: &[u8]| -> Option<(Listed, usize, u64, u64)> {
        if !b.starts_with(b"PK\x01\x02") {
            return None;
        }
        let (flags, method) = (num::<2>(b, 8)?, num::<2>(b, 10)?);
        let (name, extra) = (num::<2>(b, 28)? as usize, num::<2>(b, 30)? as usize);
        let mut e = Listed {
            name: b.get(46..46 + name)?.to_vec(),
            utf8: flags & 0x800 != 0,
            packed: method == 8,
            crc: num::<4>(b, 16)? as u32,
            from: num::<4>(b, 20)?,
            size: num::<4>(b, 24)?,
            at: num::<4>(b, 42)?,
            until: 0,
        };
        // 64-bit values stand in the extra part, only for the fields that are full.
        let mut x = b.get(46 + name..46 + name + extra)?;
        while x.len() >= 4 {
            let (id, n) = (num::<2>(x, 0)?, num::<2>(x, 2)? as usize);
            let Some(part) = x.get(4..4 + n) else { break };
            if id == 1 {
                let mut at = 0;
                for field in [&mut e.size, &mut e.from, &mut e.at] {
                    if *field == 0xffff_ffff {
                        *field = num::<8>(part, at)?;
                        at += 8;
                    }
                }
            }
            x = &x[4 + n..];
        }
        let all = 46 + name + extra + num::<2>(b, 32)? as usize;
        (all <= b.len()).then_some((e, all, flags, method))
    };
    let (e, all, flags, method) = whole(left).ok_or(Why::Damaged)?;
    *left = &left[all..];
    // 1 = locked, 0x40 = locked another way, 0x2000 = the list itself is hidden, 99 = AES.
    if flags & 0x2041 != 0 || method == 99 {
        return Err(Why::Password);
    }
    match method {
        8 => {}
        0 if e.from == e.size => {}
        0 => return Err(Why::Damaged),
        _ => return Err(Why::Packing),
    }
    if e.name.len() > MAX_NAME {
        return Err(Why::Unsafe);
    }
    Ok(e)
}

/// The name's text: UTF-8 if it says so or is, else the old DOS letters of this PC.
fn words(name: &[u8], utf8: bool) -> String {
    match std::str::from_utf8(name) {
        Ok(s) => s.into(),
        Err(_) if utf8 => String::from_utf8_lossy(name).into(),
        Err(_) => {
            // One unit per byte at most.
            let mut wide = vec![0; name.len()];
            // SAFETY: both slices are sized and live for the call.
            let n = unsafe {
                MultiByteToWideChar(
                    CP_OEMCP,
                    MULTI_BYTE_TO_WIDE_CHAR_FLAGS(0),
                    name,
                    Some(&mut wide),
                )
            };
            String::from_utf16_lossy(&wide[..(n.max(0) as usize).min(wide.len())])
        }
    }
}
/// Can Windows hold a file or folder of this name (and Explorer handle it)?
fn holds(part: &str) -> bool {
    let bad = |c: char| c < ' ' || r#":<>"|?*/\"#.contains(c);
    if part.is_empty()
        || part.encode_utf16().count() > 255
        || part.contains(bad)
        || part.ends_with(['.', ' '])
    {
        return false;
    }
    // Device names count with any ending, also behind a space: "CON .txt".
    let stem = part.split('.').next().unwrap_or_default();
    let stem = stem.trim_end_matches(' ').to_ascii_uppercase();
    let numbered = |s: &str| {
        let mut left = s.chars();
        left.next().is_some_and(|c| "0123456789¹²³".contains(c)) && left.next().is_none()
    };
    !(["CON", "PRN", "AUX", "NUL", "CONIN$", "CONOUT$"].contains(&stem.as_str())
        || ["COM", "LPT"]
            .iter()
            .any(|d| stem.strip_prefix(d).is_some_and(numbered)))
}
/// The name cut into folders and file. `Err` = it tries to get out of its folder, the whole zip is
/// refused. An empty answer = Windows cannot hold it, or it names nothing.
fn parts(name: &str) -> Result<Vec<&str>, Why> {
    let mut c = name.chars();
    let drive = c.next().is_some_and(|c| c.is_ascii_alphabetic()) && c.next() == Some(':');
    let split = || name.split(['/', '\\']).filter(|p| !matches!(*p, "" | "."));
    if drive || name.starts_with(['/', '\\']) || split().any(|p| p == "..") {
        return Err(Why::Unsafe);
    }
    if split().count() > MAX_DEPTH {
        return Err(Why::Unsafe);
    }
    Ok(if split().all(holds) {
        split().collect()
    } else {
        Vec::new()
    })
}

enum Taken {
    Folder,
    /// The number to try next for another file of this name.
    File(u32),
}
/// Where each entry goes, below the new folder.
struct Plan {
    /// Folders to make, parents first.
    folders: Vec<PathBuf>,
    files: Vec<(Listed, PathBuf)>,
    total: u64,
    left_out: usize,
}
fn plan(all: Vec<Listed>) -> Result<Plan, Why> {
    let mut plan = Plan {
        folders: Vec::new(),
        files: Vec::new(),
        total: 0,
        left_out: 0,
    };
    // Compared as Windows does, without case.
    let mut taken: HashMap<String, Taken> = HashMap::new();
    'next: for e in all {
        let name = words(&e.name, e.utf8);
        let mut parts = parts(&name)?;
        let folder = name.ends_with(['/', '\\']);
        let file = if folder { None } else { parts.pop() };
        if parts.is_empty() && file.is_none() {
            // "./" is no loss, a name that cannot be held is.
            plan.left_out += usize::from(!name.trim_matches(['.', '/', '\\']).is_empty());
            continue;
        }
        let (mut key, mut path) = (String::new(), PathBuf::new());
        for p in parts {
            key += &p.to_lowercase();
            path.push(p);
            match taken.get(&key) {
                Some(Taken::Folder) => {}
                Some(Taken::File(_)) => {
                    plan.left_out += 1;
                    continue 'next;
                }
                None => {
                    taken.insert(key.clone(), Taken::Folder);
                    plan.folders.push(path.clone());
                }
            }
            key.push('/');
        }
        if let Some(file) = file {
            let Some(name) = free(&mut taken, &key, file) else {
                plan.left_out += 1;
                continue;
            };
            plan.total = plan.total.checked_add(e.size).ok_or(Why::Unsafe)?;
            plan.files.push((e, path.join(name)));
        }
        if plan.folders.len() + plan.files.len() > MAX_ENTRIES {
            return Err(Why::Unsafe);
        }
    }
    Ok(plan)
}
/// The file's own name, or " (2)" when another file has it. `None` = a folder has it.
fn free(taken: &mut HashMap<String, Taken>, folder: &str, file: &str) -> Option<String> {
    let key = folder.to_owned() + &file.to_lowercase();
    let mut n = match taken.get(&key) {
        None => {
            taken.insert(key, Taken::File(2));
            return Some(file.into());
        }
        Some(Taken::Folder) => return None,
        Some(Taken::File(n)) => *n,
    };
    let path = Path::new(file);
    let ext = path.extension().unwrap_or_default().to_string_lossy();
    let name = loop {
        if n > 999 {
            return None;
        }
        let name = out::candidate(path.file_stem()?, "", &ext, n);
        let name = name.to_string_lossy().into_owned();
        n += 1;
        let other = folder.to_owned() + &name.to_lowercase();
        if let std::collections::hash_map::Entry::Vacant(v) = taken.entry(other) {
            v.insert(Taken::File(2));
            break name;
        }
    };
    taken.insert(key, Taken::File(n));
    Some(name)
}

/// One file on its way out.
struct Copy<'a, 'b> {
    ctx: &'a mut Ctx<'b>,
    from: &'a mut File,
    left: u64,
    to: File,
    sum: u32,
    /// Bytes of the whole zip: written, to write.
    done: &'a mut u64,
    total: u64,
    place: Place,
}
impl Flow for Copy<'_, '_> {
    fn more(&mut self, buf: &mut [u8]) -> Result<usize, Why> {
        self.ctx.check()?;
        let want = self.left.min(buf.len() as u64) as usize;
        let n = self.from.read(&mut buf[..want]);
        let n = n.map_err(|e| read_failed(&e))?;
        self.left -= n as u64;
        Ok(n)
    }
    fn give(&mut self, bytes: &[u8]) -> Result<(), Why> {
        self.ctx.check()?;
        self.to.write_all(bytes).map_err(|e| out::failed(&e))?;
        self.sum = crc(self.sum, bytes);
        *self.done += bytes.len() as u64;
        self.place.part(self.ctx, *self.done, self.total);
        Ok(())
    }
}
impl Copy<'_, '_> {
    fn run(&mut self, e: &Listed) -> Result<(), Why> {
        let head = read_at(self.from, e.at, 30)?;
        if !head.starts_with(b"PK\x03\x04") {
            return Err(Why::Damaged);
        }
        // Only the lengths are taken from here, never the name.
        let get = |at| num::<2>(&head, at).unwrap_or_default();
        let start = e.at + 30 + get(26) + get(28);
        if start.checked_add(e.from).is_none_or(|n| n > e.until) {
            return Err(Why::Unsafe);
        }
        let seek = self.from.seek(SeekFrom::Start(start));
        seek.map_err(|e| read_failed(&e))?;
        self.left = e.from;
        if e.packed {
            inflate(self, e.size)?;
        } else {
            let mut buf = vec![0; CHUNK.min(e.size as usize)];
            while self.left > 0 {
                let n = self.more(&mut buf)?;
                if n == 0 {
                    return Err(Why::Damaged);
                }
                self.give(&buf[..n])?;
            }
        }
        if self.sum != e.crc {
            return Err(Why::Damaged);
        }
        Ok(())
    }
}

pub(super) fn unzip(ctx: &mut Ctx, files: &[PathBuf]) -> Result<(), Why> {
    let count = files.len() as u64;
    numbered(ctx, files, |ctx, i, path| {
        one(ctx, path, Place(i as u64, count))
    })
}
/// Which of the picked zips (from 0), of how many: the ring fills once over all of them.
#[derive(Clone, Copy)]
struct Place(u64, u64);
impl Place {
    fn part(self, ctx: &mut Ctx, done: u64, total: u64) {
        let share = u128::from(done.min(total)) * 1000 / u128::from(total.max(1));
        part(ctx, self.0 * 1000 + share as u64, self.1 * 1000);
    }
}
/// The files and [`SPARE`]; for a small zip only its own size again.
fn need(total: u64) -> u64 {
    total.saturating_add(SPARE.min(total))
}
fn one(ctx: &mut Ctx, path: &Path, place: Place) -> Result<PathBuf, Why> {
    let zone = out::zone(path);
    let mut from = File::open(path).map_err(|e| read_failed(&e))?;
    let len = from.metadata().map_err(|e| read_failed(&e))?.len();
    let plan = plan(list(&mut from, len)?)?;
    if plan.files.is_empty() && plan.folders.is_empty() {
        return Err(if plan.left_out > 0 {
            Why::Name
        } else {
            Why::EmptyZip
        });
    }
    if plan.total > 4 << 30 && plan.total / 200 > len {
        return Err(Why::Unsafe);
    }
    let dir = path.parent().ok_or(Why::CantSave)?;
    out::room(dir, need(plan.total))?;
    let temp = out::PathTemp::new(dir, "", None, |p| ctx.temp(p))?;
    let root = temp.path();
    let mut left_out = plan.left_out;
    for f in &plan.folders {
        ctx.check()?;
        place.part(ctx, 0, plan.total);
        std::fs::create_dir(root.join(f))
            .or_else(|e| match e.kind() {
                // Two names that only Windows takes for the same.
                ErrorKind::AlreadyExists => Ok(()),
                _ => Err(e),
            })
            .map_err(|e| out::failed(&e))?;
    }
    let mut done = 0;
    for (e, name) in &plan.files {
        ctx.check()?;
        let to = root.join(name);
        let file = match File::create_new(&to) {
            Ok(f) => f,
            Err(e) if e.kind() == ErrorKind::AlreadyExists => {
                left_out += 1;
                continue;
            }
            Err(e) => return Err(out::failed(&e)),
        };
        // First the mark: no moment without it.
        out::mark(&to, zone)?;
        Copy {
            ctx,
            from: &mut from,
            left: 0,
            to: file,
            sum: 0,
            done: &mut done,
            total: plan.total,
            place,
        }
        .run(e)?;
        // An empty file writes nothing, so say it here too.
        place.part(ctx, done, plan.total);
    }
    let stem = path.file_stem().and_then(OsStr::to_str);
    let name = stem.filter(|s| holds(s)).unwrap_or("Unzipped");
    let made = temp.publish(OsStr::new(name), "", "")?;
    for _ in 0..left_out.min(MAX_SKIPS) {
        ctx.skip(Why::Name);
    }
    Ok(made)
}

#[cfg(test)]
mod tests {
    use super::super::{
        out::tests::Dir,
        serve::{Reply, tests::local},
        zip::tests::{made, prose},
    };
    use super::*;

    /// A zip entry as a hostile hand would write it: every field can lie.
    struct Bad {
        name: Vec<u8>,
        data: Vec<u8>,
        flags: u16,
        method: u16,
        size: Option<u32>,
        sum: Option<u32>,
        at: Option<u32>,
    }
    fn e(name: &str) -> Bad {
        Bad {
            name: name.into(),
            data: b"data".to_vec(),
            flags: 0,
            method: 0,
            size: None,
            sum: None,
            at: None,
        }
    }
    fn pack(entries: &[Bad]) -> Vec<u8> {
        let (mut zip, mut list) = (Vec::new(), Vec::new());
        for e in entries {
            let at = e.at.unwrap_or(zip.len() as u32);
            let len = e.data.len() as u32;
            let mut head = Vec::new();
            for v in [20, e.flags, e.method, 0, 0x21] {
                head.extend(v.to_le_bytes());
            }
            head.extend(e.sum.unwrap_or(crc(0, &e.data)).to_le_bytes());
            head.extend(len.to_le_bytes());
            head.extend(e.size.unwrap_or(len).to_le_bytes());
            head.extend((e.name.len() as u16).to_le_bytes());
            head.extend([0; 2]);
            zip.extend(b"PK\x03\x04");
            zip.extend(&head);
            zip.extend(&e.name);
            zip.extend(&e.data);
            list.extend(b"PK\x01\x02\x14\0");
            list.extend(&head);
            list.extend([0; 10]);
            list.extend(at.to_le_bytes());
            list.extend(&e.name);
        }
        let start = zip.len() as u32;
        zip.extend(&list);
        zip.extend(b"PK\x05\x06\0\0\0\0");
        zip.extend((entries.len() as u16).to_le_bytes());
        zip.extend((entries.len() as u16).to_le_bytes());
        zip.extend((list.len() as u32).to_le_bytes());
        zip.extend(start.to_le_bytes());
        zip.extend([0; 2]);
        zip
    }
    /// What the owner is told, and what is on the disk afterwards.
    fn open(name: &str, bytes: &[u8]) -> (Dir, Vec<Reply>) {
        let d = Dir::new("unzip");
        // One folder further in, so an escape by ".." would still be seen.
        std::fs::create_dir(d.0.join("in")).expect("folder");
        std::fs::write(d.0.join("in").join(name), bytes).expect("zip");
        let (end, said) = local(false, |c| unzip(c, &[d.0.join("in").join(name)]));
        assert_eq!(end, Ok(()));
        assert_eq!(d.names(), ["in"], "nothing beside it");
        (d, said)
    }
    fn refused(entries: &[Bad]) -> Why {
        refused_bytes(&pack(entries))
    }
    fn refused_bytes(bytes: &[u8]) -> Why {
        let (d, said) = open("a.zip", bytes);
        let left = std::fs::read_dir(d.0.join("in")).expect("list").count();
        assert_eq!(left, 1, "only the zip is there");
        match said.last() {
            Some(Reply::Skip(why)) => *why,
            _ => panic!("not refused"),
        }
    }

    #[test]
    fn dangerous_zips_are_refused_whole() {
        for name in [
            "../x",
            "a/../../x",
            r"a\..\..\x",
            "/x",
            r"\x",
            r"C:\x",
            "c:x",
            r"\\server\share\x",
        ] {
            assert_eq!(refused(&[e("fine.txt"), e(name)]), Why::Unsafe, "{name}");
        }
        let locked = |flags, method| {
            refused(&[Bad {
                flags,
                method,
                ..e("a")
            }])
        };
        assert_eq!(locked(1, 0), Why::Password);
        assert_eq!(locked(0, 99), Why::Password);
        assert_eq!(locked(0, 9), Why::Packing);
        assert_eq!(locked(0, 12), Why::Packing);
        let same = Bad {
            at: Some(0),
            ..e("b")
        };
        assert_eq!(refused(&[e("a"), same]), Why::Unsafe, "shared data");
        let deep = "d/".repeat(MAX_DEPTH) + "x";
        assert_eq!(refused(&[e(&deep)]), Why::Unsafe, "too deep");
        assert_eq!(refused(&[e(&"n".repeat(1025))]), Why::Unsafe, "long name");
        // 5 GB from a hundred bytes.
        let huge = |n| Bad {
            size: Some(u32::MAX - 1),
            method: 8,
            ..e(n)
        };
        let why = refused(&[huge("a"), huge("b")]);
        assert_eq!(why, Why::Unsafe, "a bomb");
    }
    #[test]
    fn too_many_things_are_refused_before_writing() {
        // Each entry brings new folders: few entries, very many folders.
        let mut many = Vec::new();
        for i in 0..2600 {
            many.push(e(&(format!("{i}/") + &"d/".repeat(38) + "x")));
        }
        assert_eq!(refused(&many), Why::Unsafe);
        // The end record claims a list of 33 MB, or 200000 lines.
        let mut zip = vec![0; 34 << 20];
        let list = zip.len() as u32;
        zip.extend(b"PK\x05\x06\0\0\0\0\x01\0\x01\0");
        zip.extend(list.to_le_bytes());
        zip.extend([0; 6]);
        assert_eq!(refused_bytes(&zip), Why::Unsafe);
    }
    #[test]
    fn files_behind_a_short_count_are_not_dropped() {
        let mut zip = pack(&[e("a"), e("b"), e("c")]);
        let end = zip.len() - 22;
        // As when 65537 files are written down as 1.
        zip[end + 8..end + 12].copy_from_slice(&[1, 0, 1, 0]);
        let (_d, said) = open("a.zip", &zip);
        let folder = made(&said).expect("folder");
        assert_eq!(std::fs::read_dir(folder).expect("list").count(), 3);
    }
    #[test]
    fn the_ring_fills_once_over_several_zips() {
        let shares = |i| {
            let (_, said) = local(false, |c| {
                Place(i, 2).part(c, 5, 10);
                Ok(())
            });
            said
        };
        assert_eq!(shares(0), [Reply::Progress(250, 1000)]);
        assert_eq!(shares(1), [Reply::Progress(750, 1000)]);
    }
    #[test]
    fn damaged_zips_leave_nothing() {
        let sum = Bad {
            sum: Some(1),
            ..e("b")
        };
        assert_eq!(refused(&[e("a"), sum]), Why::Damaged, "wrong check number");
        let size = |size, method, data: &[u8]| {
            refused(&[Bad {
                size: Some(size),
                method,
                data: data.into(),
                sum: Some(crc(0, b"a")),
                ..e("a")
            }])
        };
        assert_eq!(size(3, 0, b"data"), Why::Damaged);
        assert_eq!(size(2, 8, &[0x4b, 4, 0]), Why::Damaged, "less than stated");
        assert_eq!(size(0, 8, &[0x4b, 4, 0]), Why::Damaged, "more than stated");
        let whole = pack(&[e("a"), e("b")]);
        for cut in 1..whole.len() {
            assert_eq!(refused_bytes(&whole[..cut]), Why::Damaged, "cut at {cut}");
        }
        assert_eq!(refused_bytes(b""), Why::Damaged);
        assert_eq!(refused_bytes(&pack(&[])), Why::EmptyZip);
    }
    #[test]
    fn names_windows_cannot_hold_are_left_out_and_counted() {
        let bad = [
            "CON.txt", "con .txt", "x/NUL", "COM¹", "lpt0.a.b", "CONIN$", "ab:c", "what?", "tail.",
            "tail ", "x /y", "tab\t",
        ];
        let mut all: Vec<_> = bad.iter().map(|n| e(n)).collect();
        all.extend(["COM10.txt", "CONSOLE", "./ok//fine.txt"].map(e));
        let (d, said) = open("a.zip", &pack(&all));
        let out = d.0.join("in/a");
        assert_eq!(made(&said), Some(out.clone()));
        let skips = said.iter().filter(|r| **r == Reply::Skip(Why::Name));
        assert_eq!(skips.count(), bad.len());
        for n in ["COM10.txt", "CONSOLE", "ok/fine.txt"] {
            assert_eq!(std::fs::read(out.join(n)).expect(n), b"data");
        }
        assert_eq!(std::fs::read_dir(&out).expect("list").count(), 3);
    }
    #[test]
    fn same_names_and_clashes() {
        let all = [
            "a.txt",
            "A.TXT",
            "a (2).txt",
            "dir",
            "dir/inside",
            "sub/",
            "sub",
        ]
        .map(e);
        let (d, said) = open("a.zip", &pack(&all));
        let out = d.0.join("in/a");
        let mut names: Vec<_> = std::fs::read_dir(&out)
            .expect("list")
            .map(|e| e.expect("entry").file_name().into_string().expect("name"))
            .collect();
        names.sort();
        assert_eq!(names, ["A (2).TXT", "a (2) (2).txt", "a.txt", "dir", "sub"]);
        assert!(out.join("dir").is_file() && out.join("sub").is_dir());
        let skips = said.iter().filter(|r| **r == Reply::Skip(Why::Name));
        assert_eq!(skips.count(), 2);
    }
    #[test]
    fn the_new_folder_has_a_name_windows_holds() {
        for (zip, folder) in [
            ("CON.x.zip", "Unzipped"),
            ("notes .zip", "Unzipped"),
            ("v1.2.zip", "v1.2"),
        ] {
            let (d, said) = open(zip, &pack(&[e("a")]));
            assert_eq!(made(&said), Some(d.0.join("in").join(folder)), "{zip}");
        }
    }
    #[test]
    fn old_dos_letters_become_text() {
        assert_eq!(words("é".as_bytes(), false), "é");
        let old = words(&[b'a', 0x82], false);
        assert_eq!((old.chars().count(), old.starts_with('a')), (2, true));
        assert!(words(&[b'a', 0xff], true).contains('\u{fffd}'));
    }
    #[test]
    fn broken_bytes_never_panic_or_escape() {
        let mut seed = 0x1234_5678_9abc_def1u64;
        let mut next = move || {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            seed as usize
        };
        let whole = pack(&[
            e("a/b.txt"),
            Bad {
                data: prose(300),
                ..e("c")
            },
            Bad {
                method: 8,
                data: vec![0x4b, 4, 0],
                size: Some(1),
                sum: Some(crc(0, b"a")),
                ..e("d")
            },
        ]);
        let d = Dir::new("unzip-noise");
        std::fs::create_dir(d.0.join("in")).expect("folder");
        let zip = d.0.join("in/z.zip");
        for _ in 0..400 {
            let mut bytes = whole.clone();
            for _ in 0..1 + next() % 4 {
                let at = next() % bytes.len();
                bytes[at] = next() as u8;
            }
            std::fs::write(&zip, &bytes).expect("zip");
            let (end, said) = local(false, |c| unzip(c, std::slice::from_ref(&zip)));
            assert!(end.is_ok() || end == Err(Why::DiskFull));
            assert_eq!(d.names(), ["in"]);
            if let Some(made) = made(&said) {
                std::fs::remove_dir_all(made).expect("result");
            }
            let left = std::fs::read_dir(d.0.join("in")).expect("list").count();
            assert_eq!(left, 1, "nothing half-made stays");
        }
        let (end, _) = local(true, |c| unzip(c, &[zip]));
        assert_eq!(end, Err(Why::Stopped));
    }
    #[test]
    fn a_small_zip_needs_little_room() {
        assert_eq!(need(10_000), 20_000);
        assert_eq!(need(4 << 30), 5 << 30);
        assert_eq!(need(u64::MAX), u64::MAX);
    }
}
