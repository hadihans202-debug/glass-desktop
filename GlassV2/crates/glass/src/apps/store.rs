//! The app icons read so far, for the next page that shows them: reading one from Windows takes
//! 10-100 ms, from here well under one. They lie in a temporary file that Windows keeps in its
//! own cache and deletes with the process, so they cost Glass no memory.
use super::{Index, Slice, id};
use glass_sys::catalog::{App, Launch};
use std::{
    collections::HashMap,
    fs::File,
    io::{Read, Write},
    os::windows::fs::{FileExt, OpenOptionsExt},
    path::PathBuf,
    sync::{Arc, Mutex},
};

/// About 330 icons at 200 %; with it full, the rest are read from Windows as before.
const LIMIT: u64 = 32 << 20;
struct Kept {
    launch: Launch,
    shortcut: Option<PathBuf>,
    side: u32,
    at: u64,
}
struct Store {
    file: File,
    end: u64,
    kept: HashMap<(String, u32), Kept>,
}
static STORE: Mutex<Option<Store>> = Mutex::new(None);
impl Store {
    fn new() -> std::io::Result<Self> {
        const TEMPORARY: u32 = 0x100;
        const DELETE_ON_CLOSE: u32 = 0x0400_0000;
        let name = format!("glass-icons-{}.tmp", std::process::id());
        let file = std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(true)
            .share_mode(0)
            .attributes(TEMPORARY)
            .custom_flags(DELETE_ON_CLOSE)
            .open(std::env::temp_dir().join(name))?;
        Ok(Self {
            file,
            end: 0,
            kept: HashMap::new(),
        })
    }
    fn find(&self, app: &App, px: u32) -> Option<&Kept> {
        let kept = self.kept.get(&(id(app).to_owned(), px))?;
        let same = kept.launch == app.launch && kept.shortcut.as_deref() == app.matched_shortcut();
        same.then_some(kept)
    }
    fn read(&self, kept: &Kept) -> Option<Arc<[u8]>> {
        let mut bytes = vec![0; (kept.side * kept.side * 4) as usize];
        let mut done = 0;
        while done < bytes.len() {
            match (self.file).seek_read(&mut bytes[done..], kept.at + done as u64) {
                Ok(n) if n > 0 => done += n,
                _ => return None,
            }
        }
        Some(bytes.into())
    }
    fn write(&mut self, bytes: &[u8]) -> Option<u64> {
        let (at, mut done) = (self.end, 0);
        if at + bytes.len() as u64 > LIMIT {
            return None;
        }
        while done < bytes.len() {
            done +=
                (self.file.seek_write(&bytes[done..], at + done as u64).ok()).filter(|n| *n > 0)?;
        }
        self.end = at + bytes.len() as u64;
        Some(at)
    }
}
/// One icon from the reading process to the shell: id, side, then side*side BGRA pixels.
pub fn send(out: &mut impl Write, id: &str, side: u32, bytes: &[u8]) -> std::io::Result<()> {
    out.write_all(&(id.len() as u32).to_le_bytes())?;
    out.write_all(id.as_bytes())?;
    out.write_all(&side.to_le_bytes())?;
    out.write_all(bytes)?;
    out.flush()
}
/// The next one; `None` at the end, or at anything that is not an icon.
pub fn receive(from: &mut impl Read) -> Option<(String, u32, Arc<[u8]>)> {
    let mut number = [0; 4];
    from.read_exact(&mut number).ok()?;
    let len = u32::from_le_bytes(number) as usize;
    let mut id = vec![0; (len <= 0x8000).then_some(len)?];
    from.read_exact(&mut id).ok()?;
    from.read_exact(&mut number).ok()?;
    let side = u32::from_le_bytes(number);
    let mut bytes = vec![
        0;
        (1..=256)
            .contains(&side)
            .then(|| (side * side * 4) as usize)?
    ];
    from.read_exact(&mut bytes).ok()?;
    Some((String::from_utf8(id).ok()?, side, bytes.into()))
}
#[test]
fn an_icon_crosses_the_pipe_and_junk_ends_it() {
    let mut wire = vec![];
    send(&mut wire, "Fixture!App", 2, &[7; 16]).expect("sent");
    let mut from = wire.as_slice();
    let (id, side, bytes) = receive(&mut from).expect("back");
    assert_eq!(
        (id.as_str(), side, &bytes[..]),
        ("Fixture!App", 2, &[7; 16][..])
    );
    assert!(receive(&mut from).is_none(), "end");
    assert!(receive(&mut &wire[..wire.len() - 1]).is_none(), "cut short");
    assert!(receive(&mut &[0xff; 64][..]).is_none(), "absurd length");
}
#[cfg(test)]
pub fn forget() {
    *STORE.lock().expect("store") = None;
}
pub fn has(app: &App, px: u32) -> bool {
    (STORE.lock()).is_ok_and(|s| s.as_ref().is_some_and(|s| s.find(app, px).is_some()))
}
/// The biggest icon kept of `app`: for a surface that draws it at its own size.
pub fn icon(app: &App) -> Option<glass_sys::pilot_data::Image> {
    let slot = STORE.lock().ok()?;
    let store = slot.as_ref()?;
    let of_app = |k: &&(String, u32)| k.0 == id(app);
    let px = store.kept.keys().filter(of_app).map(|k| k.1).max()?;
    let kept = store.find(app, px)?;
    Some(glass_sys::pilot_data::Image {
        width: kept.side,
        height: kept.side,
        pixels: store.read(kept)?,
    })
}
/// The icons of `ids` that are here, as read for `px`.
pub fn take(index: &Index, ids: &[usize], px: u32) -> Vec<Slice> {
    let Ok(slot) = STORE.lock() else {
        return vec![];
    };
    let Some(store) = slot.as_ref() else {
        return vec![];
    };
    ids.iter()
        .filter_map(|&i| {
            let kept = store.find(index.apps().get(i)?, px)?;
            Some((i, kept.side, store.read(kept)?))
        })
        .collect()
}
pub fn put(index: &Index, icons: &[Slice], px: u32) {
    let Ok(mut slot) = STORE.lock() else {
        return;
    };
    if slot.is_none() {
        *slot = Store::new().ok();
    }
    let Some(store) = slot.as_mut() else {
        return;
    };
    for (i, side, bytes) in icons {
        let Some(app) = index.apps().get(*i).filter(|a| store.find(a, px).is_none()) else {
            continue;
        };
        if let Some(at) = store.write(bytes) {
            let kept = Kept {
                launch: app.launch.clone(),
                shortcut: app.matched_shortcut().map(Into::into),
                side: *side,
                at,
            };
            store.kept.insert((id(app).to_owned(), px), kept);
        }
    }
}
