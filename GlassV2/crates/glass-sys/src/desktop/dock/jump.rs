//! An app's Windows jump list for the Dock menu (V1 JumpLists.cs): the app's own categories
//! and recent/frequent documents, then its tasks (Chrome's New window...). Recent and frequent
//! come from IApplicationDocumentLists; tasks and own categories only live in
//! `CustomDestinations\<hash>.customDestinations-ms`, a list of serialized shell links.
//! Read off the UI thread, kept a minute. Nothing is logged or written to disk.
use std::{
    collections::{HashMap, HashSet},
    path::{Path, PathBuf},
    sync::{Condvar, LazyLock, Mutex},
    time::{Duration, Instant},
};
use windows::{
    Win32::{
        System::Com::{StructuredStorage::*, *},
        UI::{
            Shell::{Common::*, PropertiesSystem::*, *},
            WindowsAndMessaging::SW_SHOWNORMAL,
        },
    },
    core::{GUID, HSTRING, IUnknown, Interface, PWSTR, Result},
};

const MAX_DOCS: usize = 6;
const MAX_TASKS: usize = 5;
const FRESH: Duration = Duration::from_secs(60);
const FOOTER: u32 = 0xBABF_FBAB;
const APPS: &str = "shell:AppsFolder\\";

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct JumpItem {
    pub name: String,
    pub target: String,
    pub args: String,
    /// A recent document: opened with this exe (the list's own app), as the taskbar does.
    pub with: Option<String>,
    /// From the Tasks part (shown below the documents).
    pub task: bool,
}

/// The file name Windows uses for an AppID's lists: CRC-64 (reflected, poly 0x92C64265D32139A4,
/// init !0, no final xor) of the upper-cased ID in UTF-16, hex without leading zeros.
pub fn hash(app_id: &str) -> String {
    let mut crc = !0u64;
    // (ToUpperInvariant keeps one char per char: ß stays ß)
    let upper = app_id.chars().map(|c| {
        let mut u = c.to_uppercase();
        match (u.next(), u.next()) {
            (Some(x), None) => x,
            _ => c,
        }
    });
    for unit in upper.collect::<String>().encode_utf16() {
        for b in unit.to_le_bytes() {
            crc ^= u64::from(b);
            for _ in 0..8 {
                crc = if crc & 1 != 0 {
                    (crc >> 1) ^ 0x92C6_4265_D321_39A4
                } else {
                    crc >> 1
                };
            }
        }
    }
    format!("{crc:x}")
}

fn recent() -> Option<PathBuf> {
    Some(PathBuf::from(std::env::var_os("APPDATA")?).join(r"Microsoft\Windows\Recent"))
}
fn has_lists(app_id: &str) -> bool {
    let (Some(dir), h) = (recent(), hash(app_id)) else {
        return false;
    };
    dir.join(format!(r"CustomDestinations\{h}.customDestinations-ms"))
        .is_file()
        || dir
            .join(format!(
                r"AutomaticDestinations\{h}.automaticDestinations-ms"
            ))
            .is_file()
}

/// Known folders Windows swaps into a classic exe's AppID (V1 `Folders`).
const FOLDERS: [&str; 9] = [
    "5CD7AEE2-2219-4A67-B85D-6C9CE15660CB", // UserProgramFiles
    "6D809377-6AF0-444B-8957-A3773F02200E", // Program Files
    "7C5A40EF-A0FB-4BFC-874A-C0F2E0B9FA8E", // Program Files (x86)
    "1AC14E77-02E7-4E5D-B744-2EB1AE5198B7", // System32
    "D65231B0-B2F1-4857-A4CE-A8E7C6EA7D27", // SysWOW64
    "F38BF404-1D43-42F2-9305-67DE0B28FC23", // Windows
    "F1B32785-6FBA-4FCF-9D55-7B8E7F157091", // LocalAppData
    "3EB685DB-65F9-4CF6-A03A-E3EF65729F3D", // RoamingAppData
    "5E6C858F-0E22-4760-9AFE-EA3317B67173", // the user's profile
];
/// "{GUID}\rest" when `exe` sits under `root`.
fn swapped(exe: &str, root: &str, guid: &str) -> Option<String> {
    let root = root.trim_end_matches('\\');
    let head = exe.get(..root.len())?;
    let rest = &exe[root.len()..];
    (head.eq_ignore_ascii_case(root) && rest.starts_with('\\')).then(|| format!("{{{guid}}}{rest}"))
}
/// The AppID whose list to show: the window's or Start's ID; for a classic exe, Windows' own
/// known-folder form when a list file exists for it (which folder it picks isn't documented).
fn app_id(id: Option<&str>, exe: Option<&str>) -> Option<String> {
    if let Some(id) = id.filter(|s| !s.is_empty() && !s.contains(':')) {
        return Some(id.into());
    }
    let exe = exe?;
    for guid in FOLDERS {
        let Ok(g) = GUID::try_from(guid) else {
            continue;
        };
        // SAFETY: the returned string is owned by us and freed once.
        let root = unsafe {
            let Ok(p) = SHGetKnownFolderPath(&g, KNOWN_FOLDER_FLAG(0), None) else {
                continue;
            };
            let s = p.to_string().ok();
            CoTaskMemFree(Some(p.0 as _));
            s
        };
        if let Some(candidate) = root.and_then(|r| swapped(exe, &r, guid))
            && has_lists(&candidate)
        {
            return Some(candidate);
        }
    }
    Some(exe.into())
}

#[derive(Default)]
struct Lists {
    done: HashMap<String, (Instant, Vec<JumpItem>)>,
    reading: HashSet<String>,
}
static LISTS: LazyLock<(Mutex<Lists>, Condvar)> = LazyLock::new(Default::default);

/// The list for an app (`id`: a window's or Start's AppID; `exe`: its program), waiting at most
/// `wait` so a right-click stays snappy. None if not read yet (it still lands for next time);
/// a minute-old list is returned while it refreshes. `wait` zero = start reading (on hover).
pub fn get(id: Option<&str>, exe: Option<&str>, wait: Duration) -> Option<Vec<JumpItem>> {
    let key = id.or(exe)?.to_lowercase();
    let (lock, ready) = &*LISTS;
    let mut lists = lock.lock().ok()?;
    let stale = match lists.done.get(&key) {
        Some((at, list)) if at.elapsed() < FRESH => return Some(list.clone()),
        Some((_, list)) => Some(list.clone()),
        None => None,
    };
    if lists.reading.insert(key.clone()) {
        let (id, exe, k) = (id.map(String::from), exe.map(String::from), key.clone());
        let spawned = std::thread::Builder::new()
            .name("glass-jump".into())
            .spawn(move || {
                // SAFETY: the shell links and items below need an apartment; balanced below.
                let com = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) }.is_ok();
                let list = app_id(id.as_deref(), exe.as_deref())
                    .map(|a| read(&a, exe.as_deref()))
                    .unwrap_or_default();
                if com {
                    // SAFETY: balances the successful CoInitializeEx above.
                    unsafe { CoUninitialize() };
                }
                let (lock, ready) = &*LISTS;
                if let Ok(mut l) = lock.lock() {
                    if l.done.len() > 200 {
                        l.done.clear();
                    }
                    l.reading.remove(&k);
                    l.done.insert(k, (Instant::now(), list));
                }
                ready.notify_all();
            });
        if spawned.is_err() {
            lists.reading.remove(&key);
            return stale;
        }
    }
    let deadline = Instant::now() + wait;
    loop {
        if !lists.reading.contains(&key) {
            return lists.done.get(&key).map(|(_, l)| l.clone()).or(stale);
        }
        let left = deadline.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return stale;
        }
        lists = ready.wait_timeout(lists, left).ok()?.0;
    }
}

/// Documents (own categories, then recent/frequent) first, then tasks.
fn read(app_id: &str, exe: Option<&str>) -> Vec<JumpItem> {
    let (mut docs, mut tasks, mut known) = (vec![], vec![], vec![]);
    let custom = recent().map(|d| {
        d.join(format!(
            r"CustomDestinations\{}.customDestinations-ms",
            hash(app_id)
        ))
    });
    match custom.and_then(|p| std::fs::read(p).ok()) {
        Some(data) if data.len() <= 4 << 20 => {
            parse(&data, &mut docs, &mut tasks, &mut known, load_link)
        }
        // An app that never set a jump list gets Windows' Recent.
        _ => known.push(2),
    }
    // Documents open in this app (not the type's default); not for packaged apps or Explorer.
    let with = exe
        .filter(|e| !app_id.contains('!') && !e.to_ascii_lowercase().ends_with("\\explorer.exe"));
    if let Some(dir) = recent() {
        let path = dir.join(format!(
            r"AutomaticDestinations\{}.automaticDestinations-ms",
            hash(app_id)
        ));
        let mut pinned = pins(&path, with);
        pinned.append(&mut docs);
        docs = pinned;
    }
    let mut seen = vec![];
    for k in known {
        // KDC_FREQUENT=1 -> ADLT_FREQUENT, KDC_RECENT=2 -> ADLT_RECENT
        if matches!(k, 1 | 2) && !seen.contains(&k) {
            seen.push(k);
            let kind = if k == 1 { ADLT_FREQUENT } else { ADLT_RECENT };
            documents(app_id, kind, &mut docs, with);
        }
    }
    merge(docs, tasks)
}

// DestList layout (libyal dtformats). Skip private path data and load only pinned
// numbered streams. Unknown or incomplete formats fall back to the normal shell list.
fn pin_numbers(bytes: &[u8]) -> Option<Vec<u32>> {
    fn word(b: &[u8], offset: usize) -> Option<u32> {
        Some(u32::from_le_bytes(
            b.get(offset..offset + 4)?.try_into().ok()?,
        ))
    }
    let len_at = match word(bytes, 0)? {
        1 => 112,
        3 | 4 | 6 => 128,
        _ => return None,
    };
    let mut tail = bytes.get(32..)?;
    let expected = word(bytes, 8)? as usize;
    if expected == 0 {
        return Some(vec![]);
    }
    let mut pins = Vec::new();
    for _ in 0..word(bytes, 4)? {
        let id = word(tail, 88)?;
        let rank = word(tail, 108)? as i32;
        let units = u16::from_le_bytes(tail.get(len_at..len_at + 2)?.try_into().ok()?);
        tail = tail.get(len_at + 2 + usize::from(units) * 2..)?;
        if len_at == 128 {
            let size = usize::try_from(word(tail, 0)?).ok()?;
            tail = tail.get(size.checked_add(4)?..)?;
        }
        if rank >= 0 && id != 0 {
            pins.push((rank, id));
        }
    }
    if pins.len() != expected {
        return None;
    }
    pins.sort_by_key(|p| p.0);
    Some(pins.into_iter().map(|p| p.1).collect())
}

fn pins(path: &Path, with: Option<&str>) -> Vec<JumpItem> {
    // SAFETY: read-only storage on the existing STA. Stream names are fixed or numeric.
    unsafe {
        let Ok(file) = StgOpenStorage(
            &HSTRING::from(path.as_os_str()),
            None,
            STGM_READ | STGM_SHARE_DENY_WRITE,
            None,
            0,
        ) else {
            return vec![];
        };
        let read = |name: &str, max: u64| -> Option<Vec<u8>> {
            let stream = file
                .OpenStream(
                    &HSTRING::from(name),
                    None,
                    STGM_READ | STGM_SHARE_EXCLUSIVE,
                    0,
                )
                .ok()?;
            let mut stat = STATSTG::default();
            stream.Stat(&mut stat, STATFLAG_NONAME).ok()?;
            if stat.cbSize == 0 || stat.cbSize > max {
                return None;
            }
            let mut buf = vec![0u8; stat.cbSize as usize];
            let mut n = 0;
            stream
                .Read(buf.as_mut_ptr().cast(), buf.len() as u32, Some(&mut n))
                .ok()
                .ok()?;
            (n as usize == buf.len()).then_some(buf)
        };
        let Some(data) = read("DestList", 4 << 20) else {
            return vec![];
        };
        let Some(ids) = pin_numbers(&data) else {
            return vec![];
        };
        ids.into_iter()
            .take(MAX_DOCS * 2)
            .filter_map(|id| {
                let data = read(&format!("{id:x}"), 256 << 10)?;
                let mut j = load_link(&data)?.0?;
                if j.args.is_empty()
                    && Path::new(&j.target).is_absolute()
                    && !j.target.to_ascii_lowercase().ends_with(".exe")
                {
                    j.with = with.map(str::to_owned);
                }
                Some(j)
            })
            .take(MAX_DOCS)
            .collect()
    }
}

/// At most 6 documents then 5 tasks; nameless entries dropped.
fn merge(docs: Vec<JumpItem>, tasks: Vec<JumpItem>) -> Vec<JumpItem> {
    let mut names = HashSet::new();
    let docs = docs
        .into_iter()
        .filter(|d| !d.name.is_empty() && names.insert((d.target.to_lowercase(), d.args.clone())))
        .take(MAX_DOCS);
    let tasks = tasks
        .into_iter()
        .filter(|t| !t.name.is_empty())
        .take(MAX_TASKS);
    docs.chain(tasks).collect()
}

/// CustomDestinations: version, category count, 0; per category a type (0 = the app's own,
/// with a name; 1 = a known one, Recent/Frequent; 2 = Tasks), its entries (a CLSID, then that
/// shell link's stream) and the footer 0xBABFFBAB. Anything unexpected stops; what was read
/// stays. `load` reads one link from the bytes after its CLSID: (item, bytes used).
fn parse(
    data: &[u8],
    docs: &mut Vec<JumpItem>,
    tasks: &mut Vec<JumpItem>,
    known: &mut Vec<u32>,
    mut load: impl FnMut(&[u8]) -> Option<(Option<JumpItem>, usize)>,
) {
    let mut at = 0usize;
    let take = |at: &mut usize, n: usize| -> Option<&[u8]> {
        let s = data.get(*at..at.checked_add(n)?)?;
        *at += n;
        Some(s)
    };
    let int = |s: &[u8]| u32::from_le_bytes([s[0], s[1], s[2], s[3]]);
    let Some(head) = take(&mut at, 12) else {
        return;
    };
    let count = int(&head[4..8]);
    for _ in 0..count {
        let Some(kind) = take(&mut at, 4).map(int) else {
            return;
        };
        match kind {
            1 => match take(&mut at, 4) {
                Some(k) => known.push(int(k)),
                None => return,
            },
            0 | 2 => {
                if kind == 0 {
                    let Some(chars) = take(&mut at, 2) else {
                        return;
                    };
                    let chars = usize::from(u16::from_le_bytes([chars[0], chars[1]]));
                    if take(&mut at, chars * 2).is_none() {
                        return;
                    }
                }
                let Some(n) = take(&mut at, 4).map(int) else {
                    return;
                };
                for _ in 0..n {
                    // The file names the class to create: only ever a shell link.
                    if take(&mut at, 16) != Some(&SHELL_LINK_CLSID[..]) {
                        return;
                    }
                    let Some((item, used)) = load(&data[at..]) else {
                        return;
                    };
                    at += used;
                    if let Some(mut j) = item {
                        j.task = kind == 2;
                        if j.task { tasks.push(j) } else { docs.push(j) }
                    }
                }
            }
            _ => return,
        }
        if take(&mut at, 4).map(int) != Some(FOOTER) {
            return;
        }
    }
}
/// CLSID_ShellLink {00021401-0000-0000-C000-000000000046} as stored (little-endian fields).
const SHELL_LINK_CLSID: [u8; 16] = [
    0x01, 0x14, 0x02, 0, 0, 0, 0, 0, 0xC0, 0, 0, 0, 0, 0, 0, 0x46,
];

fn load_link(rest: &[u8]) -> Option<(Option<JumpItem>, usize)> {
    // SAFETY: in-process COM objects on this STA; the memory stream copies `rest`.
    unsafe {
        let stream = SHCreateMemStream(Some(rest))?;
        let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER).ok()?;
        link.cast::<IPersistStream>().ok()?.Load(&stream).ok()?;
        let mut used = 0u64;
        stream.Seek(0, STREAM_SEEK_CUR, Some(&mut used)).ok()?;
        Some((from_link(&link), usize::try_from(used).ok()?))
    }
}

fn documents(app_id: &str, kind: APPDOCLISTTYPE, docs: &mut Vec<JumpItem>, with: Option<&str>) {
    // SAFETY: COM calls on this STA; every returned object is owned and released on drop.
    unsafe {
        let Ok(lists) = CoCreateInstance::<_, IApplicationDocumentLists>(
            &ApplicationDocumentLists,
            None,
            CLSCTX_INPROC_SERVER,
        ) else {
            return;
        };
        if lists.SetAppID(&HSTRING::from(app_id)).is_err() {
            return;
        }
        let Ok(arr) = lists.GetList::<IObjectArray>(kind, (MAX_DOCS * 2) as u32) else {
            return;
        };
        for i in 0..arr.GetCount().unwrap_or(0) {
            if docs.len() >= MAX_DOCS * 2 {
                break;
            }
            let Ok(o) = arr.GetAt::<IUnknown>(i) else {
                continue;
            };
            let item = match o.cast::<IShellLinkW>() {
                Ok(link) => from_link(&link),
                Err(_) => o
                    .cast::<IShellItem>()
                    .ok()
                    .and_then(|s| from_item(&s, with)),
            };
            docs.extend(item);
        }
    }
}

fn text(buf: &[u16]) -> String {
    let len = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    String::from_utf16_lossy(&buf[..len])
}
/// A shell-allocated string, freed here.
fn owned(p: PWSTR) -> Option<String> {
    // SAFETY: `p` came from a shell call that hands ownership to the caller.
    unsafe {
        let s = p.to_string().ok();
        CoTaskMemFree(Some(p.0 as _));
        s
    }
}

const APP_MODEL: GUID = GUID::from_u128(0x9f4c2855_9f79_4b39_a8d0_e1d42de1d5f3);
const TITLE: GUID = GUID::from_u128(0xf29f85e0_4ff9_1068_ab91_08002b27b3d9);

fn prop(o: &impl Interface, fmtid: GUID, pid: u32) -> Option<String> {
    let store = o.cast::<IPropertyStore>().ok()?;
    let mut buf = [0u16; 1024];
    // SAFETY: read one property and clear the owned variant on both outcomes.
    unsafe {
        let mut v = store
            .GetValue(&windows::Win32::Foundation::PROPERTYKEY { fmtid, pid })
            .ok()?;
        let read = PropVariantToString(&v, &mut buf);
        let _ = PropVariantClear(&mut v);
        read.ok()?;
    }
    let s = text(&buf);
    if s.starts_with('@') {
        let mut out = [0u16; 512];
        // SAFETY: a terminated source and a writable buffer for an "@file,-id" resource.
        if unsafe { SHLoadIndirectString(&HSTRING::from(&s), &mut out, None) }.is_ok() {
            return Some(text(&out));
        }
    }
    (!s.is_empty()).then_some(s)
}

fn from_link(link: &IShellLinkW) -> Option<JumpItem> {
    let mut buf = [0u16; 1024];
    // SAFETY: writable buffers for each getter; the PIDL is freed once.
    unsafe {
        let _ = link.GetPath(&mut buf, std::ptr::null_mut(), 0);
        let mut target = text(&buf);
        if target.is_empty()
            && let Ok(pidl) = link.GetIDList()
            && !pidl.is_null()
        {
            // A link to a shell item, not a file: its parsing name.
            target = SHGetNameFromIDList(pidl, SIGDN_DESKTOPABSOLUTEPARSING)
                .ok()
                .and_then(owned)
                .unwrap_or_default();
            CoTaskMemFree(Some(pidl as _));
        }
        buf.fill(0);
        let _ = link.GetArguments(&mut buf);
        let mut args = text(&buf);
        // Store apps' items point nowhere real: they name the app in AppUserModel.ID (5) and
        // keep their arguments in property 20.
        if let Some(app) = prop(link, APP_MODEL, 5)
            && app.contains('!')
            && !Path::new(&target).exists()
        {
            target = format!("{APPS}{app}");
            args = prop(link, APP_MODEL, 20).unwrap_or(args);
        }
        let mut name = prop(link, TITLE, 2)
            .or_else(|| prop(link, APP_MODEL, 27))
            .unwrap_or_default();
        if name.is_empty() {
            buf.fill(0);
            let _ = link.GetDescription(&mut buf);
            name = text(&buf);
        }
        if name.is_empty() {
            name = Path::new(&target)
                .file_stem()
                .map(|s| s.to_string_lossy().into_owned())
                .unwrap_or_default();
        }
        // (separators have no target)
        (!target.is_empty()).then(|| JumpItem {
            name,
            target,
            args,
            ..Default::default()
        })
    }
}

fn from_item(item: &IShellItem, with: Option<&str>) -> Option<JumpItem> {
    // SAFETY: shell-allocated names, freed by `owned`.
    let (display, parsing) = unsafe {
        (
            item.GetDisplayName(SIGDN_NORMALDISPLAY)
                .ok()
                .and_then(owned),
            item.GetDisplayName(SIGDN_DESKTOPABSOLUTEPARSING)
                .ok()
                .and_then(owned)?,
        )
    };
    Some(JumpItem {
        name: display.unwrap_or_else(|| {
            Path::new(&parsing)
                .file_name()
                .map(|s| s.to_string_lossy().into_owned())
                .unwrap_or_default()
        }),
        with: with
            .filter(|_| Path::new(&parsing).is_file())
            .map(String::from),
        target: parsing,
        ..Default::default()
    })
}

/// How an item starts: a Store app's item with arguments is activated with them; a task's
/// program with its arguments; a document in the list's own app; anything else opened.
#[derive(Debug, PartialEq, Eq)]
enum Start<'a> {
    Activate(&'a str, &'a str),
    Shell(&'a str, String),
}
fn start(j: &JumpItem) -> Start<'_> {
    let store = j
        .target
        .get(..APPS.len())
        .is_some_and(|h| h.eq_ignore_ascii_case(APPS));
    if store && !j.args.is_empty() {
        Start::Activate(&j.target[APPS.len()..], &j.args)
    } else if !j.args.is_empty() {
        Start::Shell(&j.target, j.args.clone())
    } else if let Some(with) = &j.with {
        Start::Shell(with, format!("\"{}\"", j.target))
    } else {
        Start::Shell(&j.target, String::new())
    }
}
/// Run an item as the taskbar does, on its own thread (COM, and the Dock never waits).
pub fn run(j: JumpItem) {
    std::thread::spawn(move || {
        // SAFETY: an apartment for the shell/activation calls, balanced below.
        let com = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) }.is_ok();
        let _ = run_now(&j);
        if com {
            // SAFETY: balances the successful CoInitializeEx above.
            unsafe { CoUninitialize() };
        }
    });
}
fn run_now(j: &JumpItem) -> Result<()> {
    // SAFETY: terminated local strings borrowed only for each call.
    unsafe {
        match start(j) {
            Start::Activate(app, args) => {
                let m: IApplicationActivationManager =
                    CoCreateInstance(&ApplicationActivationManager, None, CLSCTX_LOCAL_SERVER)?;
                m.ActivateApplication(&HSTRING::from(app), &HSTRING::from(args), AO_NONE)?;
            }
            Start::Shell(file, params) => {
                let code = ShellExecuteW(
                    None,
                    windows::core::w!("open"),
                    &HSTRING::from(file),
                    &HSTRING::from(params),
                    None,
                    SW_SHOWNORMAL,
                );
                if code.0 as usize <= 32 {
                    return Err(windows::Win32::Foundation::E_FAIL.into());
                }
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hash_matches_windows_file_names() {
        assert_eq!(hash("Chrome"), "5d696d521de238c3");
        assert_eq!(hash("Microsoft.Windows.Explorer"), "f01b4d95cf55d32a");
        assert_eq!(hash("chrome"), hash("CHROME"));
        assert_eq!(
            swapped(
                r"C:\Program Files\Steam\steam.exe",
                r"c:\program files\",
                "G"
            ),
            Some(r"{G}\Steam\steam.exe".into())
        );
        assert_eq!(
            swapped(r"C:\Program Files2\x.exe", r"C:\Program Files", "G"),
            None
        );
        assert_eq!(app_id(Some("Chrome"), None).as_deref(), Some("Chrome"));
        assert_eq!(app_id(None, None), None);
    }

    fn entry(out: &mut Vec<u8>, tag: u8) {
        out.extend(SHELL_LINK_CLSID);
        out.extend([tag, 0, 0]); // fake link: tag + 2 more bytes
    }
    fn fake(rest: &[u8]) -> Option<(Option<JumpItem>, usize)> {
        let tag = *rest.first()?;
        let item = (tag != 0).then(|| JumpItem {
            name: format!("n{tag}"),
            target: format!("t{tag}"),
            ..Default::default()
        });
        Some((item, 3))
    }

    #[test]
    fn custom_destinations_parse_and_stop_on_surprises() {
        let mut d = vec![];
        let int = |d: &mut Vec<u8>, v: u32| d.extend(v.to_le_bytes());
        int(&mut d, 2);
        int(&mut d, 3);
        int(&mut d, 0);
        // An own category "Pinned" with one link, then a separator (no target).
        int(&mut d, 0);
        d.extend(6u16.to_le_bytes());
        d.extend("Pinned".encode_utf16().flat_map(u16::to_le_bytes));
        int(&mut d, 2);
        entry(&mut d, 1);
        entry(&mut d, 0);
        int(&mut d, FOOTER);
        int(&mut d, 1);
        int(&mut d, 2); // Recent
        int(&mut d, FOOTER);
        int(&mut d, 2);
        int(&mut d, 1);
        entry(&mut d, 7);
        int(&mut d, FOOTER);
        let (mut docs, mut tasks, mut known) = (vec![], vec![], vec![]);
        parse(&d, &mut docs, &mut tasks, &mut known, fake);
        assert_eq!(docs.iter().map(|j| &j.name[..]).collect::<Vec<_>>(), ["n1"]);
        assert_eq!(tasks.len(), 1);
        assert!(tasks[0].task && !docs[0].task);
        assert_eq!(known, [2]);
        // A foreign class stops reading; what came before stays. Truncation never panics.
        let cut = d.len() - 4 - 19;
        let mut bad = d[..cut].to_vec();
        bad.extend([0xAA; 16]);
        let (mut docs, mut tasks, mut known) = (vec![], vec![], vec![]);
        parse(&bad, &mut docs, &mut tasks, &mut known, fake);
        assert_eq!((docs.len(), tasks.len(), known.len()), (1, 0, 1));
        for n in 0..d.len() {
            parse(&d[..n], &mut vec![], &mut vec![], &mut vec![], fake);
        }
    }

    #[test]
    fn pinned_before_recent_in_shell_order() {
        for version in [1u32, 3, 4, 6] {
            let mut b = vec![0u8; 32];
            b[..4].copy_from_slice(&version.to_le_bytes());
            b[4] = 3;
            b[8] = 2;
            for (id, rank) in [(9u8, 1i32), (4, -1), (7, 0)] {
                let at = b.len();
                let len = if version == 1 { 112 } else { 128 };
                b.resize(at + len + 4, 0);
                b[at + 88] = id;
                b[at + 108..at + 112].copy_from_slice(&rank.to_le_bytes());
                b[at + len] = 1;
                if version != 1 {
                    b.extend([2, 0, 0, 0, 0, 0]);
                }
            }
            assert_eq!(pin_numbers(&b), Some(vec![7, 9]));
            for n in 0..b.len() {
                assert!(pin_numbers(&b[..n]).is_none())
            }
        }
        let doc = |target: &str| JumpItem {
            name: "Same".into(),
            target: target.into(),
            ..Default::default()
        };
        assert_eq!(merge(vec![doc("A"), doc("a"), doc("B")], vec![]).len(), 2);
    }

    #[test]
    #[ignore = "reads real Windows jump lists, counts only"]
    fn installed_pin_counts() {
        // SAFETY: dedicated test thread, balanced STA initialization.
        unsafe {
            CoInitializeEx(None, COINIT_APARTMENTTHREADED)
                .ok()
                .expect("STA")
        };
        let mut files = 0;
        let mut found = 0;
        for e in std::fs::read_dir(recent().expect("Recent").join("AutomaticDestinations"))
            .expect("automatic lists")
            .flatten()
        {
            let p = e.path();
            if p.extension()
                .is_some_and(|s| s == "automaticDestinations-ms")
            {
                files += 1;
                found += pins(&p, None).len();
            }
        }
        // SAFETY: balances this test thread’s successful CoInitializeEx.
        unsafe { CoUninitialize() };
        println!("lists {files} pins {found}");
        assert!(files > 0);
    }

    #[test]
    fn merge_and_start_rules() {
        let item = |name: &str, task| JumpItem {
            name: name.into(),
            target: name.into(),
            task,
            ..Default::default()
        };
        let docs = ["a", "a", "", "b", "c", "d", "e", "f", "g"].map(|n| item(n, false));
        let tasks = ["x"; 7].map(|n| item(n, true));
        let list = merge(docs.into(), tasks.into());
        assert_eq!(list.iter().filter(|j| !j.task).count(), 6);
        assert_eq!(list.iter().filter(|j| j.task).count(), 5);
        assert_eq!(list[1].name, "b");
        let mut j = JumpItem {
            target: r"shell:appsfolder\Spotify!App".into(),
            args: "spotify:playlist".into(),
            ..Default::default()
        };
        assert_eq!(
            start(&j),
            Start::Activate("Spotify!App", "spotify:playlist")
        );
        j.args.clear();
        assert_eq!(start(&j), Start::Shell(&j.target, String::new()));
        let doc = JumpItem {
            target: r"C:\d\notes.txt".into(),
            with: Some(r"C:\app\app.exe".into()),
            ..Default::default()
        };
        assert_eq!(
            start(&doc),
            Start::Shell(r"C:\app\app.exe", "\"C:\\d\\notes.txt\"".into())
        );
    }

    /// Read-only, by hand: lists for whatever apps this PC has; prints counts only.
    #[test]
    #[ignore]
    fn real_lists_counts_only() {
        for id in ["Chrome", "Microsoft.Windows.Explorer"] {
            let list = get(Some(id), None, Duration::from_secs(5)).unwrap_or_default();
            println!("{}: {} items", hash(id), list.len());
        }
    }
}
