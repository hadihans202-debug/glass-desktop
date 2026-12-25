//! Files dragged over a Dock window (OLE, so there is a drag-over; `Drops` hears only the drop),
//! and the apps that say they open them. Paths go into no error and no log.
use super::*;
use std::{
    cell::Cell,
    ffi::OsString,
    os::windows::ffi::OsStringExt,
    path::{Path, PathBuf},
    sync::{Mutex, PoisonError},
};
use windows::{
    Win32::{
        Foundation::POINTL,
        System::{Com::*, Ole::*, SystemServices::MODIFIERKEYS_FLAGS},
    },
    core::{HSTRING, Interface, PWSTR, Ref, implement},
};

/// What a drag of files does over the window.
pub enum Carry {
    Enter(Vec<PathBuf>),
    Over,
    Leave,
    Drop(Vec<PathBuf>),
}
/// Gets the screen point (physical px); true: the files are taken there.
type Hook = Box<dyn Fn([i32; 2], Carry) -> bool>;
#[implement(IDropTarget, Agile = false)]
struct Target {
    hwnd: HWND,
    hook: Hook,
    /// Keeps the dragged picture in sight over the window.
    picture: Option<IDropTargetHelper>,
    /// The drag carries real files (a mail attachment or a web picture does not).
    files: Cell<bool>,
}
/// Copy, else a link, else nothing. Never a move: the source may delete its files after one.
fn effect(allowed: DROPEFFECT, taken: bool) -> DROPEFFECT {
    [DROPEFFECT_COPY, DROPEFFECT_LINK]
        .into_iter()
        .find(|e| taken && allowed.contains(*e))
        .unwrap_or(DROPEFFECT_NONE)
}
fn paths(data: &IDataObject) -> Vec<PathBuf> {
    let format = FORMATETC {
        cfFormat: CF_HDROP.0,
        dwAspect: DVASPECT_CONTENT.0,
        lindex: -1,
        tymed: TYMED_HGLOBAL.0 as u32,
        ..Default::default()
    };
    let mut files = vec![];
    // SAFETY: the medium is ours until released; names are read into buffers of their own length.
    unsafe {
        let Ok(mut medium) = data.GetData(&format) else {
            return files;
        };
        if medium.tymed == TYMED_HGLOBAL.0 as u32 {
            let drop = HDROP(medium.u.hGlobal.0);
            for i in 0..DragQueryFileW(drop, u32::MAX, None).min(4096) {
                let mut name = vec![0u16; DragQueryFileW(drop, i, None) as usize + 1];
                let n = DragQueryFileW(drop, i, Some(&mut name)) as usize;
                files.push(PathBuf::from(OsString::from_wide(&name[..n])));
            }
        }
        ReleaseStgMedium(&mut medium);
    }
    files
}
impl Target_Impl {
    fn answer(&self, at: &POINTL, carry: Carry, allowed: *mut DROPEFFECT) -> DROPEFFECT {
        let taken = self.files.get() && (self.hook)([at.x, at.y], carry);
        // SAFETY: OLE passes its own in/out effect for this call; null is left alone.
        unsafe {
            let Some(allowed) = allowed.as_mut() else {
                return DROPEFFECT_NONE;
            };
            *allowed = effect(*allowed, taken);
            *allowed
        }
    }
}
fn point(at: &POINTL) -> POINT {
    POINT { x: at.x, y: at.y }
}
impl IDropTarget_Impl for Target_Impl {
    fn DragEnter(
        &self,
        data: Ref<IDataObject>,
        _: MODIFIERKEYS_FLAGS,
        at: &POINTL,
        allowed: *mut DROPEFFECT,
    ) -> Result<()> {
        let files = data.as_ref().map(paths).unwrap_or_default();
        self.files.set(!files.is_empty());
        let e = self.answer(at, Carry::Enter(files), allowed);
        if let Some(p) = &self.picture {
            // SAFETY: live arguments of this call, on the window's own thread.
            let _ = unsafe { p.DragEnter(self.hwnd, data.as_ref(), &point(at), e) };
        }
        Ok(())
    }
    fn DragOver(&self, _: MODIFIERKEYS_FLAGS, at: &POINTL, allowed: *mut DROPEFFECT) -> Result<()> {
        let e = self.answer(at, Carry::Over, allowed);
        if let Some(p) = &self.picture {
            // SAFETY: live arguments of this call, on the window's own thread.
            let _ = unsafe { p.DragOver(&point(at), e) };
        }
        Ok(())
    }
    fn DragLeave(&self) -> Result<()> {
        if self.files.replace(false) {
            (self.hook)([0; 2], Carry::Leave);
        }
        if let Some(p) = &self.picture {
            // SAFETY: live arguments of this call, on the window's own thread.
            let _ = unsafe { p.DragLeave() };
        }
        Ok(())
    }
    fn Drop(
        &self,
        data: Ref<IDataObject>,
        _: MODIFIERKEYS_FLAGS,
        at: &POINTL,
        allowed: *mut DROPEFFECT,
    ) -> Result<()> {
        let files = data.as_ref().map(paths).unwrap_or_default();
        let e = self.answer(at, Carry::Drop(files), allowed);
        self.files.set(false);
        if let Some(p) = &self.picture {
            // SAFETY: live arguments of this call, on the window's own thread.
            let _ = unsafe { p.Drop(data.as_ref(), &point(at), e) };
        }
        Ok(())
    }
}
fn target(hwnd: HWND, hook: Hook) -> IDropTarget {
    // SAFETY: an in-process shell object on this thread's apartment.
    let picture =
        unsafe { CoCreateInstance(&CLSID_DragDropHelper, None, CLSCTX_INPROC_SERVER) }.ok();
    Target {
        hwnd,
        hook,
        picture,
        files: Cell::new(false),
    }
    .into()
}
/// A window that takes dragged files until this is dropped, on the window's own thread.
pub struct Carries(HWND);
impl Carries {
    /// Not for an elevated process: a drag from File Explorer never reaches it (use `Drops`).
    pub fn accept(hwnd: HWND, hook: impl Fn([i32; 2], Carry) -> bool + 'static) -> Result<Self> {
        if crate::lyrics_server::script::elevated() != Some(false) {
            return Err(E_ACCESSDENIED.into());
        }
        // SAFETY: our own window on this STA; OLE is let go again here or in Drop.
        unsafe {
            OleInitialize(None)?;
            if let Err(e) = RegisterDragDrop(hwnd, &target(hwnd, Box::new(hook))) {
                OleUninitialize();
                return Err(e);
            }
        }
        Ok(Self(hwnd))
    }
}
impl Drop for Carries {
    fn drop(&mut self) {
        // SAFETY: same thread as `accept`, before the window goes.
        unsafe {
            let _ = RevokeDragDrop(self.0);
            OleUninitialize();
        }
    }
}

/// An app in the Dock: its pin, and its running copies.
#[derive(Clone)]
pub struct Tile {
    pub identity: Identity,
    pub exe: Option<String>,
    pub aumid: Option<String>,
    pub pids: Vec<u32>,
}
/// An app Windows lists for a file type: its exe and its app ID, lower case, either may be empty.
#[derive(Clone, Debug, PartialEq)]
struct Opener {
    exe: String,
    id: String,
}
fn takes(o: &Opener, tile: &Tile, resolved: Option<&str>) -> bool {
    let (pin_id, pin_exe) = match &tile.identity {
        Identity::App(id) => (Some(id.as_str()), None),
        Identity::Exe(p) => (None, Some(p.as_str())),
    };
    let same = |a: &str, all: [Option<&str>; 3]| {
        !a.is_empty() && all.iter().flatten().any(|b| b.to_lowercase() == a)
    };
    let ids = [pin_id, tile.aumid.as_deref(), None];
    // A web app runs in the browser's exe, and the browser would open the file, not the app.
    let web = ids
        .iter()
        .flatten()
        .any(|id| id.to_lowercase().contains("_crx_"));
    same(&o.id, ids) || !web && same(&o.exe, [pin_exe, tile.exe.as_deref(), resolved])
}
/// The file type apps are asked for; None for what no app is handed: programs, shortcuts, scripts.
fn kind(file: &Path) -> Option<String> {
    let ext = file.extension()?.to_str()?.to_lowercase();
    const RUNS: &str = "exe com scr msi msix appx lnk url appref-ms bat cmd ps1 vbs vbe js jse wsf wsh hta reg cpl msc dll sys";
    (!RUNS.split(' ').any(|r| r == ext)).then(|| format!(".{ext}"))
}
/// The distinct types of a drag; None: no app lights (over 15 files, or one no app is handed).
fn kinds(files: &[PathBuf]) -> Option<Vec<String>> {
    if files.is_empty() || files.len() > 15 {
        return None;
    }
    let mut all = files.iter().map(|f| kind(f)).collect::<Option<Vec<_>>>()?;
    all.sort();
    all.dedup();
    Some(all)
}
fn text(p: Result<PWSTR>) -> String {
    let Ok(p) = p else {
        return String::new();
    };
    if p.is_null() {
        return String::new();
    }
    // SAFETY: the shell hands over a terminated string of its allocator.
    unsafe {
        let s = p.to_string().unwrap_or_default();
        CoTaskMemFree(Some(p.0.cast()));
        s.to_lowercase()
    }
}
/// The apps that say they open this type ("Open with"'s recommended ones).
fn handlers(kind: &str) -> Vec<(Opener, IAssocHandler)> {
    let mut found = vec![];
    // SAFETY: on a thread with an apartment; the slot and count outlive each call.
    unsafe {
        let Ok(list) = SHAssocEnumHandlers(&HSTRING::from(kind), ASSOC_FILTER_RECOMMENDED) else {
            return found;
        };
        for _ in 0..100 {
            let (mut slot, mut got) = ([None], 0);
            if list.Next(&mut slot, Some(&mut got)).is_err() || got == 0 {
                break;
            }
            let Some(h) = slot[0].take() else {
                continue;
            };
            let id = h.cast::<IObjectWithAppUserModelID>();
            let id = id.map(|i| text(i.GetAppID())).unwrap_or_default();
            found.push((
                Opener {
                    exe: text(h.GetName()),
                    id,
                },
                h,
            ));
        }
    }
    found
}
/// The exe behind an app ID in Start: a closed Word is pinned by ID and listed by its exe.
fn resolved(tile: &Tile) -> Option<String> {
    let Identity::App(id) = &tile.identity else {
        return None;
    };
    // SAFETY: on a thread with an apartment; the key outlives the call.
    unsafe {
        let name = HSTRING::from(format!("shell:AppsFolder\\{id}"));
        let item: IShellItem2 = SHCreateItemFromParsingName(&name, None).ok()?;
        let target = PROPERTYKEY {
            fmtid: GUID::from_u128(0xb9b4b3fc_2b51_4a42_b5d8_324146afcf25),
            pid: 2,
        };
        Some(text(item.GetString(&target))).filter(|s| !s.is_empty())
    }
}
/// The lists already read, kept for five minutes: an app installed since counts then.
type Lists = (Option<Instant>, HashMap<String, Vec<Opener>>);
static LISTS: Mutex<Option<Lists>> = Mutex::new(None);
fn openers(kind: &str) -> Vec<Opener> {
    let mut held = LISTS.lock().unwrap_or_else(PoisonError::into_inner);
    let (read, lists) = held.get_or_insert_default();
    if read.is_none_or(|t| t.elapsed() > Duration::from_secs(300)) {
        (*read, *lists) = (Some(Instant::now()), HashMap::new());
    }
    lists
        .entry(kind.into())
        .or_insert_with(|| handlers(kind).into_iter().map(|h| h.0).collect())
        .clone()
}
/// Runs `f` on its own thread with the apartment shell calls need: they can take 100 ms and more,
/// a dead network folder many seconds, and the Dock and Explorer's drag never wait.
fn aside(f: impl FnOnce() + Send + 'static) {
    std::thread::spawn(move || {
        // SAFETY: balanced below on this thread.
        let com = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) }.is_ok();
        f();
        if com {
            // SAFETY: balances the call above.
            unsafe { CoUninitialize() };
        }
    });
}
/// Which of `tiles` open every one of `files`; `done` gets their ids on another thread.
pub fn openers_of(
    files: Vec<PathBuf>,
    tiles: Vec<(usize, Tile)>,
    done: impl FnOnce(Vec<usize>) + Send + 'static,
) {
    let Some(kinds) = kinds(&files) else {
        return;
    };
    aside(move || {
        if !files.iter().all(|f| f.is_file()) {
            return;
        }
        let lists: Vec<_> = kinds.iter().map(|k| openers(k)).collect();
        let ids = tiles
            .into_iter()
            .filter(|(_, t)| {
                let exe = t.exe.is_none().then(|| resolved(t)).flatten();
                (lists.iter()).all(|l| l.iter().any(|o| takes(o, t, exe.as_deref())))
                    // An app run as administrator refuses files or opens a second copy.
                    && t.pids.iter().all(|p| normal_access(*p))
            })
            .map(|(id, _)| id)
            .collect();
        done(ids)
    });
}
/// Opens the files in that app; `done` (on another thread) only if it took them all.
pub fn open_in(tile: Tile, files: Vec<PathBuf>, done: impl FnOnce() + Send + 'static) {
    // Tests start no app.
    if cfg!(test) {
        return;
    }
    aside(move || {
        let exe = tile.exe.is_none().then(|| resolved(&tile)).flatten();
        let took = files.iter().all(|f| {
            let list = kind(f).map(|k| handlers(&k)).unwrap_or_default();
            let app = (list.into_iter()).find(|(o, _)| takes(o, &tile, exe.as_deref()));
            app.is_some_and(|(_, h)| {
                // SAFETY: a live handler and the shell's own data object for one file.
                shell::data(f).is_ok_and(|d| unsafe { h.Invoke(&d) }.is_ok())
            })
        });
        if took {
            done()
        }
    });
}

#[test]
fn a_dropped_file_is_never_moved() {
    let any = DROPEFFECT_COPY | DROPEFFECT_MOVE | DROPEFFECT_LINK;
    assert_eq!(effect(any, true), DROPEFFECT_COPY);
    assert_eq!(
        effect(DROPEFFECT_MOVE | DROPEFFECT_LINK, true),
        DROPEFFECT_LINK
    );
    assert_eq!(effect(DROPEFFECT_MOVE, true), DROPEFFECT_NONE);
    assert_eq!(effect(any, false), DROPEFFECT_NONE);
}
#[test]
fn an_app_is_found_by_its_id_or_its_exe() {
    let app = |identity, exe: Option<&str>, aumid: Option<&str>| Tile {
        identity,
        exe: exe.map(str::to_owned),
        aumid: aumid.map(str::to_owned),
        pids: vec![],
    };
    let by = |exe: &str, id: &str| Opener {
        exe: exe.into(),
        id: id.into(),
    };
    let word = app(Identity::App("office.word".into()), None, None);
    let list = by(r"c:\office\winword.exe", "");
    assert!(!takes(&list, &word, None));
    assert!(takes(&list, &word, Some(r"C:\Office\WINWORD.EXE")));
    let running = app(
        Identity::App("office.word".into()),
        Some(r"C:\Office\WinWord.exe"),
        None,
    );
    assert!(takes(&list, &running, None));
    assert!(takes(
        &by("photo viewer", "ms.photos!app"),
        &app(Identity::App("ms.photos!app".into()), None, None),
        None
    ));
    assert!(takes(
        &by(r"c:\chrome.exe", "chrome"),
        &app(Identity::Exe(r"c:\chrome.exe".into()), None, None),
        None
    ));
    // A web app's window runs in Chrome, which would open the file in a normal window.
    let web = app(
        Identity::App("Chrome._crx_x".into()),
        Some(r"c:\chrome.exe"),
        None,
    );
    assert!(!takes(&by(r"c:\chrome.exe", "chrome"), &web, None));
    assert!(takes(&by(r"c:\chrome.exe", "chrome._crx_x"), &web, None));
    // Windows lists nameless ones too: they are nobody.
    assert!(!takes(
        &by("", ""),
        &app(Identity::App("".into()), Some(""), Some("")),
        Some("")
    ));
}
#[test]
fn programs_folders_and_long_lists_go_to_no_app() {
    let all = |names: &[&str]| kinds(&names.iter().map(PathBuf::from).collect::<Vec<_>>());
    assert_eq!(
        all(&["a.PDF", "b.pdf", "c.txt"]),
        Some(vec![".pdf".into(), ".txt".into()])
    );
    for names in [
        &["a.pdf", "b.exe"][..],
        &["a.LNK"],
        &["a.ps1"],
        &["Folder"],
        &[],
    ] {
        assert_eq!(all(names), None, "{names:?}");
    }
    assert!(all(&["a.pdf"; 15]).is_some() && all(&["a.pdf"; 16]).is_none());
}
#[test]
fn a_drag_of_a_real_file_reaches_the_hook() -> Result<()> {
    use std::{cell::RefCell, rc::Rc};
    let own = std::env::current_exe().map_err(|_| E_FAIL)?;
    let seen: Rc<RefCell<Vec<(&str, usize)>>> = Rc::default();
    let log = seen.clone();
    let hook = move |at: [i32; 2], c: Carry| {
        let (what, files) = match &c {
            Carry::Enter(f) => ("enter", f.len()),
            Carry::Over => ("over", 0),
            Carry::Leave => ("leave", 0),
            Carry::Drop(f) => ("drop", f.len()),
        };
        log.borrow_mut().push((what, files));
        at[0] < 100
    };
    // SAFETY: this test thread owns its apartment; no drag loop, no window and no drop on disk.
    unsafe {
        OleInitialize(None)?;
        let t = target(HWND::default(), Box::new(hook));
        let data = shell::data(&own)?;
        assert!(paths(&data) == [own], "the file itself");
        let keys = MODIFIERKEYS_FLAGS(0);
        let step = |x: i32, enter: bool| -> Result<DROPEFFECT> {
            let mut e = DROPEFFECT_COPY | DROPEFFECT_MOVE;
            let at = POINTL { x, y: 5 };
            if enter {
                t.DragEnter(&data, keys, at, &mut e)?;
            } else {
                t.DragOver(keys, at, &mut e)?;
            }
            Ok(e)
        };
        assert_eq!(step(5, true)?, DROPEFFECT_COPY);
        assert_eq!(step(500, false)?, DROPEFFECT_NONE);
        let mut e = DROPEFFECT_COPY;
        t.Drop(&data, keys, POINTL { x: 5, y: 5 }, &mut e)?;
        assert_eq!(e, DROPEFFECT_COPY);
        // Over: nothing more is heard until files come again.
        t.DragLeave()?;
        assert_eq!(step(5, false)?, DROPEFFECT_NONE);
        assert_eq!(*seen.borrow(), [("enter", 1), ("over", 0), ("drop", 1)]);
        drop((t, data));
        OleUninitialize();
    }
    Ok(())
}
#[test]
fn windows_names_the_apps_for_a_type() {
    // Read only: Windows itself always lists an app for text; the names stay out of the output.
    let (tx, rx) = std::sync::mpsc::channel();
    aside(move || {
        let _ = tx.send(openers(".txt"));
    });
    let list = rx.recv_timeout(Duration::from_secs(20)).expect("answer");
    assert!(list.iter().any(|o| !o.exe.is_empty() || !o.id.is_empty()));
}
