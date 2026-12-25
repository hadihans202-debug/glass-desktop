//! Worker-owned Shell discovery. One receiver per generation, so replacing it
//! cancels stale work. No application names, arguments or icons go to disk.
use crate::pilot_data::{Image, catalog_icon};
use std::{
    collections::BTreeMap,
    os::windows::fs::MetadataExt,
    path::{Path, PathBuf},
    sync::{
        Arc,
        mpsc::{self, Receiver},
    },
};
use windows::{
    Win32::{Foundation::PROPERTYKEY, System::Com::CoTaskMemFree, UI::Shell::*},
    core::{GUID, HSTRING, Interface, PWSTR, Result},
};

#[derive(Clone, PartialEq, Eq, PartialOrd, Ord)]
pub enum Launch {
    AppId(String),
    File(PathBuf),
    /// Synthetic entries have no executable target.
    Fixture,
}
#[derive(PartialEq, Eq)]
pub struct App {
    pub name: String,
    pub launch: Launch,
    key: (String, String),
    aliases: Vec<String>,
    shortcut_icon: Option<PathBuf>,
    scanned_exe: bool,
}
impl App {
    fn new(name: String, launch: Launch, target: &str, args: String) -> Self {
        let mut app = Self {
            name,
            launch,
            // The Shell can use forward slashes or a verbatim drive prefix
            // for the same application. Arguments still distinguish profiles.
            key: (
                target
                    .strip_prefix(r"\\?\")
                    .unwrap_or(target)
                    .replace('/', "\\")
                    .to_lowercase(),
                args.trim().to_owned(),
            ),
            aliases: vec![],
            shortcut_icon: None,
            scanned_exe: false,
        };
        app.aliases.push(app.name.to_lowercase());
        if target.to_ascii_lowercase().ends_with(".exe")
            && let Some(stem) = Path::new(target).file_stem().and_then(|s| s.to_str())
        {
            app.aliases.push(stem.to_lowercase());
        }
        app
    }
    fn scanned(name: String, path: PathBuf) -> Self {
        let mut app = Self::new(
            name,
            Launch::File(path.clone()),
            &path.to_string_lossy(),
            String::new(),
        );
        app.scanned_exe = true;
        app
    }
    fn shortcut(&self) -> Option<&Path> {
        match &self.launch {
            Launch::File(path)
                if path
                    .extension()
                    .is_some_and(|e| e.eq_ignore_ascii_case("lnk")) =>
            {
                Some(path)
            }
            _ => None,
        }
    }
    /// The index only merges identical program AND argument pairs. A Shell registration
    /// may win the launch slot, but its matching shortcut still carries profile arguments.
    pub fn matched_shortcut(&self) -> Option<&Path> {
        self.shortcut_icon.as_deref()
    }
    /// Reuse an old icon only when both its registration and artwork source match.
    pub fn same_art(&self, other: &Self) -> bool {
        self.launch == other.launch && self.shortcut_icon == other.shortcut_icon
    }
    /// Arguments stay case sensitive. Two browser profiles can share an executable.
    pub fn identity(&self) -> (&str, &str) {
        (&self.key.0, &self.key.1)
    }
}
#[derive(Default, PartialEq, Eq)]
pub struct Index(Vec<App>);
impl Index {
    // Only surviving AppId rows can look up a Shell item in Catalog::page.
    // Drop merged aliases on the catalog STA, not at process shutdown.
    fn retain_items<T>(&self, items: &mut BTreeMap<String, T>) {
        let live: std::collections::BTreeSet<_> = self
            .apps()
            .iter()
            .filter_map(|a| {
                if let Launch::AppId(id) = &a.launch {
                    Some(id.as_str())
                } else {
                    None
                }
            })
            .collect();
        items.retain(|id, _| live.contains(id.as_str()));
    }

    pub fn apps(&self) -> &[App] {
        &self.0
    }
    fn build(apps: Vec<App>) -> Self {
        let mut map = BTreeMap::new();
        for app in apps {
            if app.name.trim().is_empty()
                || app.key.0.is_empty()
                || crate::app_names::bare_family(app.name.trim())
            {
                continue;
            }
            let entry = map.entry(app.key.clone()).or_insert_with(Vec::new);
            entry.push(app);
        }
        // A Programs scan can add a console executable beside a GUI shortcut
        // (Ollama). Match only a bare sibling in the same installation. Never
        // collapse registered apps, shortcuts or profiles by display name.
        let shortcuts: std::collections::BTreeSet<_> = map
            .values()
            .flatten()
            .filter(|a| !a.scanned_exe && a.key.1.is_empty() && a.key.0.ends_with(".exe"))
            .filter_map(|a| {
                Some((
                    Path::new(&a.key.0).parent()?.to_owned(),
                    a.name.trim().to_lowercase(),
                ))
            })
            .collect();
        let mut rows = Vec::with_capacity(map.len());
        for mut group in map.into_values() {
            if group.iter().all(|a| {
                a.scanned_exe
                    && Path::new(&a.key.0).parent().is_some_and(|root| {
                        shortcuts.contains(&(root.to_owned(), a.name.trim().to_lowercase()))
                    })
            }) {
                continue;
            }
            // Prefer a registered Shell entry to a direct executable.
            group.sort_by_key(|a| {
                (
                    match &a.launch {
                        Launch::File(path)
                            if path
                                .extension()
                                .is_some_and(|s| s.eq_ignore_ascii_case("lnk")) =>
                        {
                            1
                        }
                        Launch::File(_) => 2,
                        _ => 0,
                    },
                    a.name.to_lowercase(),
                    a.name.clone(),
                    a.launch.clone(),
                )
            });
            let mut it = group.into_iter();
            if let Some(mut a) = it.next() {
                for other in it {
                    // Keep the launch ID stable for hidden apps and folder membership.
                    if matches!(&a.launch, Launch::AppId(_)) && a.shortcut_icon.is_none() {
                        a.shortcut_icon = other.shortcut().map(Path::to_owned);
                    }
                    a.aliases.extend(other.aliases)
                }
                a.aliases.sort();
                a.aliases.dedup();
                rows.push(a)
            }
        }
        rows.sort_by_cached_key(|a| a.name.to_lowercase());
        Self(rows)
    }
    /// Indices remain stable while icon pages arrive. Counts belong to this snapshot.
    pub fn ranked(&self, query: &str, usage: &[u32]) -> Vec<usize> {
        let q = query.trim().to_lowercase();
        let mut hits = Vec::new();
        for (i, app) in self.0.iter().enumerate() {
            let score = app
                .aliases
                .iter()
                .map(|s| score(s, &q))
                .max()
                .unwrap_or_default();
            if score > 0 {
                // Use never lifts a match inside a word (40) above a word's start (75).
                let most = if score == 40 { 34 } else { 40 };
                let bonus = (usage.get(i).copied().unwrap_or_default().min(10) * 4).min(most);
                hits.push((std::cmp::Reverse(score + bonus), i));
            }
        }
        hits.sort_unstable();
        hits.into_iter().map(|(_, i)| i).collect()
    }
    pub fn named_fixture(names: &[&str]) -> Self {
        Self(
            names
                .iter()
                .enumerate()
                .map(|(i, n)| {
                    App::new(
                        (*n).into(),
                        Launch::Fixture,
                        &format!("Fixture{i:03}!App"),
                        String::new(),
                    )
                })
                .collect(),
        )
    }
    pub fn fixture() -> Self {
        let mut apps = vec![];
        for (name, id, arg) in [
            ("PowerShell", "shell.exe", ""),
            ("Terminal alias", "shell.exe", ""),
            ("Assistant", "Sample!Assistant", ""),
            ("Chat", "Sample!Chat", ""),
            ("Time Tracker", "user/tracker.exe", ""),
            ("Browser Home", "browser.exe", "Home"),
            ("Browser Work", "browser.exe", "Work"),
        ] {
            let launch = if id.contains('!') {
                Launch::AppId(id.into())
            } else {
                Launch::File(id.into())
            };
            apps.push(App::new(name.into(), launch, id, arg.into()));
        }
        for n in 0..210 {
            let id = format!("Fixture{n:03}!App");
            apps.push(App::new(
                format!("Studio {n:03}"),
                Launch::AppId(id.clone()),
                &id,
                String::new(),
            ));
        }
        let mut idx = Self::build(apps);
        for app in &mut idx.0 {
            app.launch = Launch::Fixture
        }
        idx
    }
}
fn score(name: &str, q: &str) -> u32 {
    if name == q {
        return 120;
    }
    if name.starts_with(q) {
        return 100;
    }
    let words = name
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty());
    if words.clone().any(|w| w.starts_with(q)) {
        return 75;
    }
    if words.clone().filter_map(|w| w.chars().next()).eq(q.chars()) {
        return 60;
    }
    if name.contains(q) {
        return 40;
    }
    if q.len() > 2 && words.clone().any(|word| swapped(word, q)) {
        return 55;
    }
    if let Some((abbr, tail)) = q.split_once(' ')
        && name.ends_with(tail)
        && words
            .filter_map(|w| w.chars().next())
            .take(abbr.chars().count())
            .eq(abbr.chars())
    {
        return 60;
    }
    0
}
fn swapped(name: &str, q: &str) -> bool {
    let mut a = name.chars();
    let mut b = q.chars();
    while let (Some(x), Some(y)) = (a.next(), b.next()) {
        if x != y {
            return a.next() == Some(y) && b.next() == Some(x) && b.all(|ch| a.next() == Some(ch));
        }
    }
    false
}

fn string(p: PWSTR) -> Option<String> {
    if p.is_null() {
        return None;
    }
    // SAFETY: GetDisplayName/GetString transfer a terminated task-allocated string.
    unsafe {
        let s = p.to_string().ok();
        CoTaskMemFree(Some(p.0.cast()));
        s
    }
}
fn property(item: &IShellItem, fmtid: u128, pid: u32) -> Option<String> {
    let props = item.cast::<IShellItem2>().ok()?;
    // SAFETY: the property key lives throughout the synchronous call.
    string(unsafe {
        props
            .GetString(&PROPERTYKEY {
                fmtid: GUID::from_u128(fmtid),
                pid,
            })
            .ok()?
    })
    .filter(|s| !s.is_empty())
}
fn item_app(item: &IShellItem, shortcut: Option<PathBuf>) -> Option<App> {
    // SAFETY: the COM apartment and item outlive these Shell calls.
    let name = string(unsafe { item.GetDisplayName(SIGDN_NORMALDISPLAY).ok()? })?;
    if junk(&name) {
        return None;
    }
    let target = property(item, 0xb9b4b3fc_2b51_4a42_b5d8_324146afcf25, 2);
    let args = property(item, 0x436f2667_14e2_4feb_b30a_146c53b5b674, 100).unwrap_or_default();
    if let Some(path) = shortcut {
        let exe = target?;
        // A friendly shortcut name must not hide an uninstaller or crash tool.
        // Not the whole junk list: Squirrel apps (Discord, Slack) start via Update.exe.
        if Path::new(&exe)
            .file_stem()
            .and_then(|s| s.to_str())
            .is_some_and(uninstaller)
        {
            return None;
        }
        if !(local_exe(&exe)
            || (Path::new(&exe)
                .extension()
                .is_some_and(|s| s.eq_ignore_ascii_case("msc") || s.eq_ignore_ascii_case("cpl"))
                && exe.as_bytes().get(1) == Some(&b':')
                && Path::new(&exe).is_absolute()
                && Path::new(&exe).is_file()))
        {
            return None;
        }
        return Some(App::new(name, Launch::File(path), &exe, args));
    }
    let id = property(item, 0x9f4c2855_9f79_4b39_a8d0_e1d42de1d5f3, 5).or_else(|| {
        // SAFETY: the item remains alive until its name has been copied.
        string(unsafe { item.GetDisplayName(SIGDN_PARENTRELATIVEPARSING).ok()? })
    })?;
    if id.contains('\0') {
        return None;
    }
    if id.contains(['\\', '/']) {
        // Win32 AppsFolder IDs may contain a known-folder GUID followed by
        // a relative path. Never execute the ID. Only take the Shell's verified
        // local executable, and never strip arguments from a launcher.
        let exe = target.filter(|t| local_exe(t))?;
        let stem = Path::new(&exe).file_stem()?.to_str()?;
        if !args.trim().is_empty() || uninstaller(stem) || junk(stem) {
            return None;
        }
        return Some(App::new(
            name,
            Launch::File(PathBuf::from(&exe)),
            &exe,
            args,
        ));
    }
    let key = if id.contains('!') {
        &id
    } else {
        target.as_ref().filter(|t| local_exe(t)).unwrap_or(&id)
    };
    Some(App::new(name, Launch::AppId(id.clone()), key, args))
}
fn local_exe(s: &str) -> bool {
    let p = Path::new(s);
    p.is_absolute()
        && s.as_bytes().get(1) == Some(&b':')
        && s.to_ascii_lowercase().ends_with(".exe")
        && p.is_file()
}
fn registered(apps: &mut Vec<App>, items_by_id: &mut BTreeMap<String, IShellItem>) -> Result<()> {
    // SAFETY: all interfaces stay on the creating worker. Next clears the slot on EOF.
    unsafe {
        let folder: IShellItem = SHGetKnownFolderItem(&FOLDERID_AppsFolder, KF_FLAG_DEFAULT, None)?;
        let items: IEnumShellItems = folder.BindToHandler(None, &BHID_EnumItems)?;
        loop {
            if apps.len() >= 4096 {
                break;
            }
            let mut slot = [None];
            items.Next(&mut slot, None)?;
            let Some(item) = slot[0].take() else { break };
            if let Some(a) = item_app(&item, None) {
                if let Launch::AppId(id) = &a.launch {
                    items_by_id.insert(id.clone(), item);
                }
                apps.push(a)
            }
        }
    }
    Ok(())
}
/// Uninstallers and crash tools by exe name, for shortcut targets.
fn uninstaller(stem: &str) -> bool {
    let lower = stem.to_lowercase();
    lower
        .strip_prefix("unins")
        .is_some_and(|d| !d.is_empty() && d.bytes().all(|b| b.is_ascii_digit()))
        || lower == "uninstall"
        || lower.contains("crashreport")
        || lower.contains("crashhandler")
}
fn junk(name: &str) -> bool {
    let lower = name.to_lowercase();
    let words = lower
        .split(|c: char| !c.is_alphanumeric())
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>();
    words.iter().any(|w| {
        // unins000.exe and its siblings; crash tools named in one word.
        w.strip_prefix("unins")
            .is_some_and(|d| !d.is_empty() && d.bytes().all(|b| b.is_ascii_digit()))
            || w.contains("crashreport")
            || w.contains("crashhandler")
            || matches!(
                *w,
                "uninstall"
                    | "readme"
                    | "website"
                    | "documentation"
                    | "license"
                    | "manual"
                    | "changelog"
                    | "tutorial"
                    | "crack"
                    | "keygen"
                    | "setup"
                    | "unins"
                    | "crashpad"
                    | "helper"
                    | "updater"
                    | "installer"
            )
    }) || words.windows(2).any(|pair| {
        matches!(
            pair,
            ["read", "me"] | ["release", "notes"] | ["crash", "report" | "reporter" | "handler"]
        )
    }) || matches!(
        words.strip_suffix(&["exe"]).unwrap_or(&words),
        ["elevate" | "update" | "crash"]
    )
}
fn scan(dir: &Path, depth: u8, shortcuts: bool, apps: &mut Vec<App>) {
    let Ok(entries) = dir.read_dir() else { return };
    for e in entries.flatten() {
        if apps.len() >= 4096 {
            break;
        }
        let Ok(meta) = e.metadata() else { continue };
        if meta.file_attributes() & 0x400 != 0 {
            continue;
        }
        let path = e.path();
        if meta.is_dir() {
            if depth > 0 {
                scan(&path, depth - 1, shortcuts, apps)
            }
            continue;
        }
        let Some(name) = path.file_stem().and_then(|s| s.to_str()) else {
            continue;
        };
        if junk(name) {
            continue;
        }
        let ext = path
            .extension()
            .and_then(|s| s.to_str())
            .unwrap_or_default();
        if shortcuts && ext.eq_ignore_ascii_case("lnk") {
            // SAFETY: parsing a local shortcut does not execute or resolve it interactively.
            let item: Result<IShellItem> =
                unsafe { SHCreateItemFromParsingName(&HSTRING::from(path.as_path()), None) };
            if let Ok(item) = item
                && let Some(a) = item_app(&item, Some(path))
            {
                apps.push(a)
            }
        } else if !shortcuts && ext.eq_ignore_ascii_case("exe") {
            apps.push(App::scanned(name.into(), path));
        }
    }
}

const SIDE: usize = 4;
/// The sizes a small icon is really drawn in.
const SMALL: [u32; 2] = [48, 32];
/// Asked for more pixels than an icon has, the shell centres the small one in a thin grey square:
/// then the small one itself is read.
fn unframed(px: u32, read: impl Fn(u32) -> Option<Image>) -> Option<Image> {
    let image = read(px)?;
    if !crate::desktop::dock::shell::framed(&image) {
        return Some(image);
    }
    SMALL
        .iter()
        .filter(|s| **s < px)
        .find_map(|s| read(*s).filter(|i| !crate::desktop::dock::shell::framed(i)))
        .or(Some(image))
}
/// Sparse page of premultiplied BGRA squares. Keep source pixels at native size.
pub type IconSlice = (usize, u32, Arc<[u8]>);
pub struct Atlas {
    pub first: usize,
    pub populated: u16,
    /// Which of the 16 were asked for.
    pub asked: u16,
    pub icons: Vec<IconSlice>,
}
impl Atlas {
    fn page(first: usize, px: usize, images: impl Iterator<Item = Option<Image>>) -> Self {
        let mut icons = Vec::new();
        let mut populated = 0;
        for (i, img) in images.take(SIDE * SIDE).enumerate() {
            let Some(img) = img else { continue };
            let (w, h) = (img.width as usize, img.height as usize);
            if w == 0
                || h == 0
                || w > px
                || h > px
                || img.pixels.len() != 4 * w * h
                || !img.pixels.as_chunks::<4>().0.iter().any(|p| p[3] != 0)
            {
                continue;
            }
            // A small icon read at its own size fills its tile like any other.
            let side = if w == h && SMALL.contains(&(w as u32)) {
                w
            } else {
                px
            };
            let pixels = if (w, h) == (side, side) {
                img.pixels
            } else {
                let mut square = vec![0; px * px * 4];
                let left = (px - w) / 2;
                let top = (px - h) / 2;
                for (y, row) in img.pixels.chunks_exact(w * 4).enumerate() {
                    let start = ((top + y) * px + left) * 4;
                    square[start..start + row.len()].copy_from_slice(row);
                }
                square.into()
            };
            icons.push((first + i, side as u32, pixels));
            populated |= 1 << i;
        }
        Self {
            first,
            populated,
            asked: u16::MAX,
            icons,
        }
    }
}

use std::sync::{
    Mutex, Weak,
    atomic::{AtomicU64, Ordering},
};
use windows::Win32::{
    Foundation::{HWND, LPARAM, LRESULT, WPARAM},
    UI::WindowsAndMessaging::*,
};

type Wake = dyn Fn() + Send + Sync;
static LISTENERS: Mutex<Vec<Weak<Wake>>> = Mutex::new(Vec::new());
static REVISION: AtomicU64 = AtomicU64::new(0);
/// Each view consumes changes independently. Closed views need no polling.
pub struct Changes {
    _wake: Arc<Wake>,
    seen: u64,
}
impl Changes {
    pub fn new(wake: impl Fn() + Send + Sync + 'static) -> std::io::Result<Self> {
        let wake: Arc<Wake> = Arc::new(wake);
        let mut listeners = LISTENERS.lock().map_err(|_| std::io::ErrorKind::Other)?;
        listeners.retain(|listener| listener.strong_count() > 0);
        listeners.push(Arc::downgrade(&wake));
        Ok(Self {
            _wake: wake,
            seen: REVISION.load(Ordering::Acquire),
        })
    }
    pub fn changed(&mut self) -> bool {
        let now = REVISION.load(Ordering::Acquire);
        std::mem::replace(&mut self.seen, now) != now
    }
}
const CHANGED: u32 = WM_APP + 101;
/// Timer IDs on the watch window: a burst of notices settles into one revision,
/// and an incomplete enumeration schedules a bounded retry.
const SETTLE: usize = 1;
// Each watch window belongs to one STA. A replaced or retired worker
// cannot consume or cancel the next apartment's debounce.
thread_local! {
    static SETTLING: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}
const RETRY: usize = 2;
unsafe extern "system" fn notice(
    hwnd: HWND,
    msg: u32,
    w: WPARAM,
    l: LPARAM,
    _id: usize,
    _data: usize,
) -> LRESULT {
    if msg == CHANGED {
        // At most one refresh per 400 ms: a long stream of notices (the Store
        // updating many apps) must not postpone the refresh until it stops.
        if SETTLING.replace(true) {
            return LRESULT(0);
        }
        // SAFETY: timer on this STA's own window.
        if unsafe { SetTimer(Some(hwnd), SETTLE, 400, None) } != 0 {
            return LRESULT(0);
        }
        // A missing timer must not swallow this or every subsequent change.
        SETTLING.set(false);
    } else if msg == WM_TIMER && matches!(w.0, SETTLE | RETRY) {
        // SAFETY: one-shot use of this window's own timer.
        unsafe {
            let _ = KillTimer(Some(hwnd), w.0);
        }
        if w.0 == SETTLE {
            SETTLING.set(false);
        }
    } else {
        // SAFETY: unchanged parameters from the installed subclass.
        return unsafe { DefSubclassProc(hwnd, msg, w, l) };
    }
    REVISION.fetch_add(1, Ordering::Release);
    let listeners = LISTENERS.lock().unwrap_or_else(|e| e.into_inner()).clone();
    for wake in listeners.iter().filter_map(Weak::upgrade) {
        let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| wake()));
    }
    LRESULT(0)
}
struct Watch(HWND, Vec<u32>);
impl Watch {
    fn install() -> Result<Self> {
        use windows::core::w;
        let events = SHCNE_CREATE
            | SHCNE_DELETE
            | SHCNE_MKDIR
            | SHCNE_RMDIR
            | SHCNE_RENAMEITEM
            | SHCNE_RENAMEFOLDER
            | SHCNE_UPDATEDIR
            | SHCNE_UPDATEITEM;
        // SAFETY: private message-only window on this STA. The Shell copies each
        // PIDL at registration. No notification payload is read or retained.
        unsafe {
            let hwnd = CreateWindowExW(
                WINDOW_EX_STYLE::default(),
                w!("STATIC"),
                w!(""),
                WINDOW_STYLE::default(),
                0,
                0,
                0,
                0,
                Some(HWND_MESSAGE),
                None,
                None,
                None,
            )?;
            let mut watch = Self(hwnd, vec![]);
            SetWindowSubclass(hwnd, Some(notice), 1, 0).ok()?;
            for folder in [
                FOLDERID_Programs,
                FOLDERID_CommonPrograms,
                FOLDERID_AppsFolder,
            ] {
                let Ok(pidl) = SHGetKnownFolderIDList(&folder, 0, None) else {
                    continue;
                };
                let entry = SHChangeNotifyEntry {
                    pidl,
                    fRecursive: true.into(),
                };
                let id = SHChangeNotifyRegister(
                    hwnd,
                    SHCNRF_ShellLevel | SHCNRF_InterruptLevel | SHCNRF_RecursiveInterrupt,
                    events.0 as i32,
                    CHANGED,
                    1,
                    &entry,
                );
                CoTaskMemFree(Some(pidl.cast()));
                if id != 0 {
                    watch.1.push(id)
                }
            }
            Ok(watch)
        }
    }
}
impl Drop for Watch {
    fn drop(&mut self) {
        SETTLING.set(false);
        // SAFETY: all registrations and the window belong to this STA.
        unsafe {
            for id in self.1.drain(..) {
                let _ = SHChangeNotifyDeregister(id);
            }
            let _ = RemoveWindowSubclass(self.0, Some(notice), 1);
            let _ = DestroyWindow(self.0);
        }
    }
}

// Each proxy submits only one job at a time. Never block the icon STA on
// an individual view's page requests or on its bounded delivery queue.
type Job = Box<dyn FnOnce(&mut Catalog) + Send>;
struct Worker {
    queue: mpsc::Sender<Job>,
    retired: Arc<std::sync::atomic::AtomicBool>,
    wake: Box<Wake>,
}
impl Worker {
    fn get() -> Option<Arc<Self>> {
        static WORKER: Mutex<Option<Arc<Worker>>> = Mutex::new(None);
        let mut slot = WORKER.lock().ok()?;
        if let Some(worker) = slot.as_ref()
            && !worker.retired.load(Ordering::Acquire)
        {
            return Some(worker.clone());
        }
        // One replacement is allowed for a stalled Shell extension. Never
        // spawn an unbounded chain of abandoned COM apartments.
        static ACTIVE: AtomicU64 = AtomicU64::new(0);
        if ACTIVE.load(Ordering::Acquire) >= 2 {
            return None;
        }
        let (tx, rx) = mpsc::sync_channel(1);
        std::thread::Builder::new()
            .name("catalog-sta".into())
            .spawn(move || {
                use windows::Win32::System::Com::{
                    COINIT_APARTMENTTHREADED, CoInitializeEx, CoUninitialize,
                };
                struct Active;
                impl Drop for Active {
                    fn drop(&mut self) {
                        ACTIVE.fetch_sub(1, Ordering::Release);
                    }
                }
                ACTIVE.fetch_add(1, Ordering::AcqRel);
                let _active = Active;
                struct Apartment;
                impl Drop for Apartment {
                    fn drop(&mut self) {
                        // SAFETY: exactly one successful initialization on this thread.
                        unsafe { CoUninitialize() }
                    }
                }
                // SAFETY: dedicated fresh worker, all Shell interfaces drop before the guard.
                if unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) }.is_err() {
                    return;
                }
                let _com = Apartment;

                let (queue, jobs) = mpsc::channel::<Job>();
                let retired = Arc::new(std::sync::atomic::AtomicBool::new(false));
                let worker = Arc::new(Worker {
                    queue,
                    retired: retired.clone(),
                    wake: Box::new(crate::preview::wake()),
                });
                if tx.send(worker).is_err() {
                    return;
                }
                let mut catalog = Catalog {
                    watch: Watch::install().ok(),
                    ..Default::default()
                };
                let mut msg = MSG::default();
                // SAFETY: pump the owning STA, including notifications while parked.
                while !retired.load(Ordering::Acquire)
                    // SAFETY: borrowed output on the owning STA.
                    && unsafe { GetMessageW(&mut msg, None, 0, 0) }.0 > 0
                {
                    // SAFETY: dispatch only a message returned above.
                    unsafe { DispatchMessageW(&msg) };
                    for job in jobs.try_iter() {
                        if retired.load(Ordering::Acquire) {
                            break;
                        }
                        job(&mut catalog)
                    }
                }
                retired.store(true, Ordering::Release);
                drop(catalog);
            })
            .ok()?;
        let worker = rx.recv_timeout(std::time::Duration::from_secs(5)).ok()?;
        *slot = Some(worker.clone());
        Some(worker)
    }
    fn call<T: Send + 'static>(
        &self,
        job: impl FnOnce(&mut Catalog) -> T + Send + 'static,
    ) -> Option<T> {
        let (tx, rx) = mpsc::sync_channel(1);
        if self.retired.load(Ordering::Acquire) {
            return None;
        }
        let queued = self.queue.send(Box::new(move |catalog| {
            let _ = tx.send(job(catalog));
        }));
        if queued.is_ok() {
            (self.wake)();
            if let Ok(output) = rx.recv_timeout(std::time::Duration::from_secs(20)) {
                return Some(output);
            }
        }
        self.retired.store(true, Ordering::Release);
        (self.wake)();
        None
    }
}
#[derive(Default)]
struct Catalog {
    revision: u64,
    index: Option<Arc<Index>>,
    items: BTreeMap<String, IShellItem>,
    /// The last enumeration and all three Shell watches succeeded.
    complete: bool,
    retries: usize,
    watch: Option<Watch>,
}
impl Catalog {
    fn index(&mut self) -> Arc<Index> {
        let revision = REVISION.load(Ordering::Acquire);
        if self.revision == revision
            && self.complete
            && let Some(index) = &self.index
        {
            return index.clone();
        }
        // Missing watches mean missed notices: reinstall, and stay unfresh until all three hold.
        if self.watch.as_ref().is_none_or(|w| w.1.len() < 3) {
            self.watch = None;
            self.watch = Watch::install().ok();
        }
        let mut items = BTreeMap::new();
        let mut apps = vec![];
        let mut ok = registered(&mut apps, &mut items).is_ok();
        if !ok {
            eprintln!("AppsFolder partial count={} retry=1", apps.len());
            let mut retry = vec![];
            let mut retry_items = BTreeMap::new();
            ok = registered(&mut retry, &mut retry_items).is_ok();
            if !ok {
                eprintln!("AppsFolder retry partial count={}", retry.len());
            }
            // A successful retry wins even if it is smaller than the failed partial.
            if ok || retry.len() >= apps.len() {
                apps = retry;
                items = retry_items;
            }
        }
        // Keep the last list and its Shell items rather than a partial one, for
        // every failure in a row (Apps and Spotlight each ask once per change).
        if !ok && let Some(index) = self.index.clone() {
            self.complete = false;
            self.schedule_retry();
            return index;
        }
        for root in ["APPDATA", "ProgramData"] {
            if let Some(dir) = std::env::var_os(root) {
                scan(
                    &PathBuf::from(dir).join("Microsoft/Windows/Start Menu/Programs"),
                    6,
                    true,
                    &mut apps,
                )
            }
        }
        if let Some(dir) = std::env::var_os("LOCALAPPDATA") {
            scan(&PathBuf::from(dir).join("Programs"), 1, false, &mut apps)
        }

        let index = Index::build(apps);
        #[cfg(test)]
        let before = items.len();
        index.retain_items(&mut items);
        #[cfg(test)]
        eprintln!(
            "shell_items={} released={}",
            items.len(),
            before - items.len()
        );
        self.items = items;
        self.revision = revision;
        self.complete = ok && self.watch.as_ref().is_some_and(|w| w.1.len() == 3);
        if self.complete {
            self.retries = 0;
        } else {
            self.schedule_retry();
        }
        self.retain_index(index)
    }
    /// Bounded: three retries (5 s, 30 s, 2 min), then wait for a real change.
    fn schedule_retry(&mut self) {
        let Some(delay) = [5_000, 30_000, 120_000].get(self.retries) else {
            return;
        };
        self.retries += 1;
        if let Some(w) = &self.watch {
            // SAFETY: timer on this STA's own watch window.
            unsafe { SetTimer(Some(w.0), RETRY, *delay, None) };
        }
    }
    fn retain_index(&mut self, index: Index) -> Arc<Index> {
        if let Some(old) = &self.index
            && **old == index
        {
            return old.clone();
        }
        let index = Arc::new(index);
        self.index = Some(index.clone());
        index
    }
    fn page(&self, index: &Index, px: u32, page: usize, mask: u16) -> Atlas {
        let start = page * SIDE * SIDE;
        let images = index.apps()[start..]
            .iter()
            .take(SIDE * SIDE)
            .enumerate()
            .map(|(slot, a)| {
                if mask & (1 << slot) == 0 {
                    return None;
                }
                // A refresh can retire a Shell item before an older view finishes.
                // Resolve only a missing item again, never enumerate per normal icon.
                let file = |path: &Path, px: u32| {
                    // SAFETY: path remains valid throughout the synchronous call.
                    let item = unsafe { SHCreateItemFromParsingName(&HSTRING::from(path), None) };
                    item.ok()
                        .and_then(|item| catalog_icon(item, px as i32).ok())
                        .or_else(|| {
                            crate::pilot_data::icon(path.to_str()?).ok().filter(|icon| {
                                icon.pixels.as_chunks::<4>().0.iter().any(|p| p[3] != 0)
                            })
                        })
                };
                let read = |px: u32| {
                    let file = |path: &Path| file(path, px);
                    match &a.launch {
                        Launch::Fixture => None,
                        Launch::AppId(id) => a
                            .shortcut_icon
                            .as_deref()
                            .and_then(file)
                            .or_else(|| {
                                self.items
                                    .get(id)
                                    .and_then(|item| item.cast().ok())
                                    .and_then(|item| catalog_icon(item, px as i32).ok())
                            })
                            .or_else(|| crate::pilot_data::sized_icon(id, px as i32).ok()),
                        Launch::File(path) => file(path),
                    }
                    .or_else(|| {
                        let exe = Path::new(&a.key.0);
                        (exe.is_absolute()
                            && a.key.0.ends_with(".exe")
                            && !matches!(&a.launch,Launch::File(p) if p == exe))
                        .then(|| file(exe))
                        .flatten()
                    })
                };
                unframed(px, read)
            });
        Atlas {
            asked: mask,
            ..Atlas::page(start, px as usize, images)
        }
    }
}

pub enum Update {
    Paused,
    Indexed(Arc<Index>),
    Icons(Atlas),
}
/// Drop the old receiver on refresh or DPI changes. A bounded queue limits
/// decoded pages ahead of the UI, even if the view is suspended.
pub fn start(px: u32) -> std::io::Result<Receiver<Update>> {
    if px == 0 {
        return Err(std::io::ErrorKind::InvalidInput.into());
    }
    build(px, None, None, false)
}
/// An empty request suspends decoding. Dropping the sender retires this view's proxy.
pub fn paged(px: u32, requests: Receiver<Vec<usize>>) -> std::io::Result<Receiver<Update>> {
    build(px, Some(requests), None, false)
}
pub fn start_index() -> std::io::Result<Receiver<Update>> {
    build(0, None, None, false)
}
/// Apps sends ordered icon indices instead of whole pages. Keep the public
/// paged API for consumers that do need every slot.
pub fn selected_icons(
    index: Option<Arc<Index>>,
    px: u32,
    requests: Receiver<Vec<usize>>,
) -> std::io::Result<Receiver<Update>> {
    build(px, Some(requests), index, true)
}
fn pending_pages(ids: Vec<usize>, selected: bool) -> std::collections::VecDeque<(usize, u16)> {
    if !selected {
        return ids.into_iter().map(|page| (page, u16::MAX)).collect();
    }
    let mut masks = BTreeMap::new();
    let mut order = Vec::new();
    for i in ids {
        let page = i / (SIDE * SIDE);
        let mask = masks.entry(page).or_insert_with(|| {
            order.push(page);
            0u16
        });
        *mask |= 1 << (i % (SIDE * SIDE));
    }
    order.into_iter().map(|page| (page, masks[&page])).collect()
}
fn build(
    px: u32,
    requests: Option<Receiver<Vec<usize>>>,
    existing: Option<Arc<Index>>,
    selected: bool,
) -> std::io::Result<Receiver<Update>> {
    if !(16..=256).contains(&px) && (px != 0 || requests.is_some()) {
        return Err(std::io::ErrorKind::InvalidInput.into());
    }
    let (tx, rx) = mpsc::sync_channel(2);
    std::thread::Builder::new()
        .name("app-index".into())
        .spawn(move || {
            let mut fullscreen = crate::desktop::Fullscreen::default();
            let mut ready = || {
                while fullscreen.active(&[]).unwrap_or(true) {
                    if let Err(mpsc::TrySendError::Disconnected(_)) = tx.try_send(Update::Paused) {
                        return false;
                    }
                    std::thread::sleep(std::time::Duration::from_secs(2));
                }
                true
            };
            if !ready() {
                return;
            }
            let Some(worker) = Worker::get() else { return };
            let Some(index) = existing.or_else(|| worker.call(Catalog::index)) else {
                return;
            };
            if tx.send(Update::Indexed(index.clone())).is_err() {
                return;
            }

            if px == 0 {
                return;
            }
            let mut pages = std::collections::VecDeque::new();
            if requests.is_none() {
                pages.extend((0..index.apps().len().div_ceil(SIDE * SIDE)).map(|p| (p, u16::MAX)))
            }
            loop {
                if let Some(rx) = &requests {
                    if pages.is_empty() {
                        let Ok(next) = rx.recv() else { break };
                        pages = pending_pages(next, selected);
                    }
                    for next in rx.try_iter() {
                        pages = pending_pages(next, selected);
                    }
                }
                let Some((page, mask)) = pages.pop_front() else {
                    if requests.is_some() {
                        continue;
                    }
                    break;
                };
                let Some(start) = page.checked_mul(SIDE * SIDE) else {
                    continue;
                };
                if start >= index.apps().len() {
                    continue;
                }
                if !ready() {
                    return;
                }
                let source = index.clone();
                let Some(atlas) = worker.call(move |catalog| catalog.page(&source, px, page, mask))
                else {
                    return;
                };
                if tx.send(Update::Icons(atlas)).is_err() {
                    return;
                }
            }
        })?;
    Ok(rx)
}
#[cfg(test)]
mod tests {
    #[test]
    fn use_never_lifts_a_match_inside_a_word_over_a_words_start() {
        let index = super::Index::named_fixture(&["Devices bl", "Debuggable"]);
        assert_eq!(index.ranked("bl", &[0, 10]), [0, 1]);
    }
    #[test]
    fn a_small_icon_in_the_shells_square_is_read_at_its_own_size() {
        let image = |d: u32, alpha: fn(u32) -> u8| super::Image {
            width: d,
            height: d,
            pixels: (0..d * d)
                .flat_map(|i| {
                    let (x, y) = (i % d, i / d);
                    [0, 0, 0, alpha(x.min(y).min(d - 1 - x).min(d - 1 - y))]
                })
                .collect(),
        };
        let line = |edge: u32| match edge {
            0 => 48,
            24.. => 255,
            _ => 0,
        };
        let got = super::unframed(96, |px| {
            Some(image(px, if px == 96 { line } else { |_| 255 }))
        });
        assert_eq!(got.as_ref().map(|i| i.width), Some(48));
        // And it fills its tile: kept at 48, not centred in 96.
        let page = super::Atlas::page(0, 96, [got].into_iter());
        assert_eq!(page.icons[0].1, 48);
    }
    use super::*;
    #[test]
    fn aliases_profiles_and_typo() {
        let idx = Index::fixture();
        assert_eq!(idx.apps().len(), 216);
        assert!(idx.apps().iter().all(|a| a.launch == Launch::Fixture));
        let find = |q| idx.ranked(q, &[]);
        assert_eq!(find("powreshell"), find("Terminal alias"));
        assert_eq!(find("PowerShell").len(), 1);
        assert_eq!(find("powreshell"), find("PowerShell"));
        assert_eq!(find("browser").len(), 2);
        for term in ["Assistant", "Chat", "tracker", "tt"] {
            assert_eq!(find(term).len(), 1)
        }
        assert!(!local_exe("missing-shortcut.exe"));
        let all = find("studio");
        assert_eq!(all.len(), 210);
        let mut recent = vec![0; 216];
        recent[all[1]] = u32::MAX;
        assert_eq!(idx.ranked("studio", &recent)[0], all[1]);
        assert_eq!(all, find("STUDIO"));
    }
    #[test]
    fn enumeration_order_does_not_choose_the_alias() {
        let make = |id: &str| {
            App::new(
                "Editor".into(),
                Launch::AppId(id.into()),
                "editor.exe",
                String::new(),
            )
        };
        for pair in [["a", "b"], ["b", "a"]] {
            let idx = Index::build(pair.map(make).into());
            assert_eq!(idx.apps().len(), 1);
            assert!(matches!(&idx.apps()[0].launch,Launch::AppId(id) if id=="a"));
            let mut items = BTreeMap::from([("a".to_string(), 1), ("b".to_string(), 2)]);
            idx.retain_items(&mut items);
            assert_eq!(items.len(), 1);
            assert_eq!(items.get("a"), Some(&1));
        }
    }
    #[test]
    fn package_ids_are_not_search_aliases() {
        let idx = Index::build(
            ["Photos", "Calculator", "Microsoft Edge", "Windows Terminal"]
                .into_iter()
                .map(|name| {
                    App::new(
                        name.into(),
                        Launch::Fixture,
                        &format!("Microsoft.Windows{name}!App"),
                        String::new(),
                    )
                })
                .collect(),
        );
        for q in ["microsoft", "micro", "windows"] {
            assert_eq!(idx.ranked(q, &[]).len(), 1)
        }
        assert!(
            score("microsoft edge", "egde") > 0
                && score("chrome", "chorm") > 0
                && score("visual studio code", "vs code") > 0
        );
        assert!(junk("Elevate") && junk("Uninstall Sample") && !junk("Studio"));
    }
    #[test]
    fn selected_slots_stay_in_demand_order() {
        let pages = pending_pages(vec![32, 15, 35, 32, 17], true);
        assert_eq!(
            pages.into_iter().collect::<Vec<_>>(),
            [(2, 9), (0, 32768), (1, 2)]
        );
        assert!(pending_pages(vec![], true).is_empty());
        assert_eq!(
            pending_pages(vec![2], false).pop_front(),
            Some((2, u16::MAX))
        );
    }
    #[test]
    fn missing_icon_keeps_its_slot() {
        let icon = Image {
            width: 2,
            height: 2,
            pixels: vec![255; 16].into(),
        };
        let blank = Image {
            width: 2,
            height: 2,
            pixels: vec![0; 16].into(),
        };
        let source = icon.pixels.clone();
        let page = Atlas::page(16, 2, [None, Some(icon), Some(blank)].into_iter());
        assert_eq!(page.populated, 2);
        assert_eq!(page.icons.len(), 1);
        assert_eq!((page.icons[0].0, page.icons[0].1), (17, 2));
        assert!(Arc::ptr_eq(&source, &page.icons[0].2));
        let tiny = Image {
            width: 1,
            height: 1,
            pixels: vec![1, 2, 3, 255].into(),
        };
        let padded = Atlas::page(16, 3, [Some(tiny)].into_iter());
        let mut expected = [0u8; 36];
        expected[16..20].copy_from_slice(&[1, 2, 3, 255]);
        assert_eq!(&*padded.icons[0].2, &expected);
        assert!(start(257).is_err());
    }
    #[test]
    fn equal_refresh_keeps_index() {
        let mut catalog = Catalog::default();
        let a = catalog.retain_index(Index::named_fixture(&["Example"]));
        assert!(Arc::ptr_eq(
            &a,
            &catalog.retain_index(Index::named_fixture(&["Example"]))
        ));
        assert!(!Arc::ptr_eq(&a, &catalog.retain_index(Index::default())));
    }
    #[test]
    fn game_titles_are_not_utilities() {
        for name in [
            "Crash Bandicoot",
            "Crash Team Racing",
            "Helperland",
            "SentinelSetup",
            "Updaters",
        ] {
            assert!(!junk(name));
        }
        assert!(junk("Crash Reporter") && junk("Studio-Setup.exe") && junk("Sample_Updater"));
        for name in [
            "unins000",
            "UNINS001.exe",
            "unins",
            "CrashReporter",
            "UnityCrashHandler64",
            "VendorCrashReport_x64",
        ] {
            assert!(junk(name), "{name}");
        }
        for name in [
            "Uninstalled Memories",
            "Uninsured",
            "Crashlands",
            "Insurgency",
        ] {
            assert!(!junk(name), "{name}");
        }
        // Shortcut targets: Squirrel launchers stay, uninstallers go.
        for stem in ["Update", "Discord", "slack", "Setup", "Helper"] {
            assert!(!uninstaller(stem), "{stem}");
        }
        for stem in [
            "unins000",
            "Uninstall",
            "UnityCrashHandler64",
            "CrashReporter",
        ] {
            assert!(uninstaller(stem), "{stem}");
        }
    }
    #[test]
    fn apps_folder_can_report_a_gui_as_a_file_without_a_shortcut() {
        let gui = r"C:\Tools\editor app.exe";
        let idx = Index::build(vec![
            App::new(
                "Editor".into(),
                Launch::File(gui.into()),
                gui,
                String::new(),
            ),
            App::scanned("Editor".into(), r"C:\Tools\editor.exe".into()),
            App::scanned("Editor app".into(), gui.into()),
        ]);
        assert_eq!(idx.apps().len(), 1);
        assert_eq!(idx.apps()[0].name, "Editor");
    }
    #[test]
    fn gui_link_supersedes_only_an_unregistered_sibling() {
        let make = |file: &str, target: &str, args: &str| {
            App::new(
                "Editor".into(),
                Launch::File(file.into()),
                target,
                args.into(),
            )
        };
        let gui = r"C:\Tools\editor app.exe";
        let console = r"C:\Tools\editor.exe";
        let second = r"C:\Tools2\editor.exe";
        let index = Index::build(vec![
            App::scanned("Editor".into(), console.into()),
            App::scanned("Editor".into(), second.into()),
            make("editor.lnk", gui, ""),
            make("profile.lnk", gui, "--profile A"),
            App::new(
                "Editor".into(),
                Launch::AppId("editor".into()),
                gui,
                String::new(),
            ),
        ]);
        assert_eq!(index.apps().len(), 3);
        assert!(index.apps().iter().any(|a| a.identity().1 == "--profile A"));
        assert!(
            index
                .apps()
                .iter()
                .any(|a| a.identity().0 == second.to_lowercase())
        );
        assert!(
            index
                .apps()
                .iter()
                .any(|a| matches!(a.launch, Launch::AppId(_))
                    && a.shortcut_icon.as_deref() == Some(Path::new("editor.lnk")))
        );
    }
    #[test]
    fn launch_priority_and_tools() {
        let make = |s: &str| App::new(s.into(), Launch::File(s.into()), "code.exe", String::new());
        let index = Index::build(vec![make("Code"), make("Visual Studio Code.lnk")]);
        assert_eq!(index.apps()[0].name, "Visual Studio Code.lnk");
        assert!(junk("elevate.exe") && junk("Setup wizard"));
        assert!(
            score("microsoft edge", "egde") > 0
                && score("chrome", "chorm") > 0
                && score("visual studio code", "vs code") > 0
        );
    }
    #[test]
    #[ignore = "Read-only Shell notification registrations, no files changed."]
    fn local_catalog_notifications() {
        let mut changes = Changes::new(|| {}).expect("watch");
        let count = Worker::get().expect("worker").call(|_| {
            let watch = Watch::install().expect("install");
            // SAFETY: a synthetic burst to this test's private window, then pump
            // this STA until the single settled revision arrives.
            unsafe {
                for _ in 0..30 {
                    SendMessageW(watch.0, CHANGED, None, None);
                }
                let before = REVISION.load(Ordering::Acquire);
                let until = std::time::Instant::now() + std::time::Duration::from_secs(2);
                let mut msg = MSG::default();
                while REVISION.load(Ordering::Acquire) == before
                    && std::time::Instant::now() < until
                {
                    while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
                        DispatchMessageW(&msg);
                    }
                    std::thread::sleep(std::time::Duration::from_millis(10));
                }
                assert_eq!(
                    REVISION.load(Ordering::Acquire),
                    before + 1,
                    "one revision per burst"
                );
            }
            watch.1.len()
        });
        assert_eq!(count, Some(3));
        assert!(changes.changed());
        assert!(!changes.changed());
    }
    #[test]
    #[ignore = "Read-only local app enumeration. No names or paths recorded."]
    fn local_atlas() {
        let now = std::time::Instant::now();
        let rx = start(64).expect("worker");
        let mut count = 0;
        let mut pages = 0;
        let mut icons = 0;
        for update in rx {
            match update {
                Update::Paused => continue,
                Update::Indexed(i) => {
                    count = i.apps().len();
                    let packaged = i
                        .apps()
                        .iter()
                        .filter(|a| matches!(&a.launch,Launch::AppId(id) if id.contains('!')))
                        .count();
                    println!(
                        "entries={count} packaged={packaged} index_ms={}",
                        now.elapsed().as_millis()
                    )
                }
                Update::Icons(a) => {
                    assert_eq!(a.first, pages * 16);
                    pages += 1;
                    icons += a.populated.count_ones()
                }
            }
        }
        println!(
            "pages={pages} decoded={icons} total_ms={}",
            now.elapsed().as_millis()
        );
        assert!(count > 0 && icons > 0);
        assert_eq!(pages, count.div_ceil(16));
    }
}

#[test]
fn a_bare_package_family_name_is_not_an_app() {
    let row =
        |name: &str, id: &str| App::new(name.into(), Launch::AppId(id.into()), id, String::new());
    let index = Index::build(vec![
        row("NotepadPlusPlus_2247w0b46hfww", "a"),
        row("Notepad++", "b"),
    ]);
    let names: Vec<_> = index.apps().iter().map(|a| a.name.as_str()).collect();
    assert_eq!(names, ["Notepad++"]);
}
