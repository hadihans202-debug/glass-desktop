//! What a shut down, restart or log out would cut off right now ("2 downloads · call"): words and
//! counts only, never a name. The bar's live feed says it, every place that asks "Shut down?"
//! reads it. Empty: nothing known, or the switch is off; it never means nothing is running.
use std::sync::Mutex;
use windows::{
    Win32::{Foundation::*, System::Memory::*},
    core::HSTRING,
};
static LINE: Mutex<String> = Mutex::new(String::new());
pub fn publish(line: &str) {
    let mut now = LINE.lock().unwrap_or_else(|e| e.into_inner());
    if *now != line {
        line.clone_into(&mut now);
    }
}
pub fn line() -> String {
    LINE.lock().unwrap_or_else(|e| e.into_inner()).clone()
}

/// The same words for another process (ModePicker's restart cards): a small page in memory.
/// It lives while somebody holds it, and the publisher does, so a closed shell leaves nothing.
const PAGE: &str = r"Local\GlassV2.CutOff";
const ROOM: usize = 256;
struct Page(HANDLE, *mut u8);
// SAFETY: the handle and the view are used only under `MINE`'s lock, or by their one owner.
unsafe impl Send for Page {}
impl Page {
    fn open(name: &str) -> Option<Self> {
        let name = HSTRING::from(name);
        // SAFETY: a page-file mapping of a fixed size, mapped whole; checked before use.
        unsafe {
            let map = CreateFileMappingW(
                INVALID_HANDLE_VALUE,
                None,
                PAGE_READWRITE,
                0,
                ROOM as u32,
                &name,
            )
            .ok()?;
            let view = MapViewOfFile(map, FILE_MAP_ALL_ACCESS, 0, 0, ROOM);
            if view.Value.is_null() {
                let _ = CloseHandle(map);
                return None;
            }
            Some(Self(map, view.Value.cast()))
        }
    }
    fn write(&self, line: &str) {
        let mut n = line.len().min(ROOM - 1);
        while !line.is_char_boundary(n) {
            n -= 1;
        }
        // SAFETY: at most ROOM - 1 bytes and the ending zero, inside our own view.
        // shortcut: a reader may see half a change, once; these are a few words on a card.
        unsafe {
            std::ptr::copy_nonoverlapping(line.as_ptr(), self.1, n);
            self.1.add(n).write(0);
        }
    }
    fn read(&self) -> String {
        // SAFETY: the view is ROOM bytes long.
        let bytes = unsafe { std::slice::from_raw_parts(self.1, ROOM) };
        let end = bytes.iter().position(|b| *b == 0).unwrap_or(0);
        String::from_utf8_lossy(&bytes[..end]).into_owned()
    }
}
impl Drop for Page {
    fn drop(&mut self) {
        // SAFETY: opened in `open`, closed once.
        unsafe {
            let _ = UnmapViewOfFile(MEMORY_MAPPED_VIEW_ADDRESS {
                Value: self.1.cast(),
            });
            let _ = CloseHandle(self.0);
        }
    }
}
static MINE: Mutex<Option<Page>> = Mutex::new(None);
/// The shell's bar, beside [`publish`].
pub fn share(line: &str) {
    let mut mine = MINE.lock().unwrap_or_else(|e| e.into_inner());
    if mine.is_none() {
        *mine = Page::open(PAGE);
    }
    if let Some(page) = mine.as_ref() {
        page.write(line);
    }
}
/// What the shell shared last; empty: nothing, or no shell.
pub fn shared() -> String {
    Page::open(PAGE).map_or_else(String::new, |p| p.read())
}
#[test]
fn another_opener_reads_the_words_until_the_writer_goes() {
    let name = format!("{PAGE}.test{}", std::process::id());
    let writer = Page::open(&name).expect("a page");
    writer.write("2 downloads · call");
    let reader = Page::open(&name).expect("the same page");
    assert_eq!(reader.read(), "2 downloads · call");
    writer.write(&"é".repeat(400));
    assert_eq!(reader.read(), "é".repeat(127));
    drop((writer, reader));
    assert_eq!(Page::open(&name).expect("new").read(), "");
}
