//! Friendly app names, as Start shows them: a packaged app's Start name ("WhatsApp", not
//! "WhatsApp.Root"), else the exe's FileDescription ("Google Chrome", not "chrome"). Read from
//! this PC only and cached per AUMID / exe path; never sent anywhere. None: unknown, so the caller
//! keeps its own (usually the exe's file name).
use crate::pilot_data::Image;
use std::{
    collections::HashMap,
    sync::{LazyLock, Mutex},
    time::{Duration, Instant},
};
use windows::{
    Win32::{
        Foundation::{CloseHandle, HANDLE},
        Storage::FileSystem::{GetFileVersionInfoSizeW, GetFileVersionInfoW, VerQueryValueW},
        System::Threading::{OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION},
    },
    core::{HSTRING, PCWSTR},
};

const NAME_LIMIT: usize = 512;
const MISS_TTL: Duration = Duration::from_secs(5);
#[derive(Default)]
struct Names(HashMap<String, (Option<String>, Instant)>);
impl Names {
    fn get(&self, key: &str, now: Instant) -> Option<Option<String>> {
        let (name, at) = self.0.get(key)?;
        (name.is_some() || now.duration_since(*at) < MISS_TTL).then(|| name.clone())
    }
    fn remember(&mut self, key: String, name: Option<String>, now: Instant) {
        if self.0.len() >= NAME_LIMIT
            && !self.0.contains_key(&key)
            && let Some(oldest) = self
                .0
                .iter()
                .min_by_key(|(_, (_, at))| *at)
                .map(|(k, _)| k.clone())
        {
            self.0.remove(&oldest);
        }
        self.0.insert(key, (name, now));
    }
}
static NAMES: LazyLock<Mutex<Names>> = LazyLock::new(Default::default);

/// A process's name: its package's Start name, else its exe's description. The package lookup
/// needs COM on the calling thread.
pub fn of_process(pid: u32) -> Option<String> {
    app_id(pid)
        .and_then(|id| of_app(&id))
        .or_else(|| of_exe(&crate::desktop::process_file(pid).ok()?))
}
/// Every name a process's app goes by (exe stem, then `of_process`); none when unreadable.
pub fn known(pid: u32) -> Vec<String> {
    let exe = crate::desktop::process_file(pid).ok();
    let stem = exe.and_then(|p| Some(std::path::Path::new(&p).file_stem()?.to_str()?.to_owned()));
    stem.into_iter().chain(of_process(pid)).collect()
}
/// A packaged app's Start name by AUMID (needs COM; a failure is not cached, so it retries).
pub fn of_app(aumid: &str) -> Option<String> {
    let key = format!("app:{}", aumid.to_lowercase());
    if let Some(hit) = NAMES.lock().ok()?.get(&key, Instant::now()) {
        return hit;
    }
    let name = shell_name(&format!("shell:AppsFolder\\{aumid}"))
        .filter(|n| !n.eq_ignore_ascii_case(aumid) && !bare_family(n))
        .or_else(|| package_name(aumid))?;
    remember(key, Some(name.clone()));
    Some(name)
}
/// An exe's FileDescription by full path.
pub fn of_exe(exe: &str) -> Option<String> {
    if exe.is_empty() {
        return None;
    }
    if own_exe(exe) {
        return Some(own_name(exe).into());
    }
    // Its file description says "Windows Explorer"; Start, the Dock and Apps say "File Explorer".
    if exe.to_lowercase().ends_with("\\explorer.exe") {
        return Some("File Explorer".into());
    }
    let key = exe.to_lowercase();
    if let Some(hit) = NAMES.lock().ok()?.get(&key, Instant::now()) {
        return hit;
    }
    // Some packaged exes carry no description (Phone Link's).
    let name = description(exe).or_else(|| {
        exe.to_lowercase()
            .contains("\\windowsapps\\")
            .then(|| package_name(exe))?
    });
    remember(key, name.clone());
    name
}
fn remember(key: String, name: Option<String>) {
    if let Ok(mut names) = NAMES.lock() {
        names.remember(key, name, Instant::now());
    }
}
/// This build's own exe (the bar, Dock and Settings all run as it).
pub fn own_exe(exe: &str) -> bool {
    static ME: LazyLock<String> = LazyLock::new(|| {
        std::env::current_exe()
            .map(|p| p.to_string_lossy().to_lowercase())
            .unwrap_or_default()
    });
    !ME.is_empty() && exe.to_lowercase() == *ME
}
/// What this build's own exe is called: ModePicker ships as its own exe, the rest is Glass.
fn own_name(exe: &str) -> &'static str {
    let picker = std::path::Path::new(exe)
        .file_stem()
        .is_some_and(|s| s.eq_ignore_ascii_case("ModePickerV2"));
    if picker { "ModePicker" } else { "Glass" }
}
/// The Start name of the package behind an id the Shell does not list. Needs COM.
fn package_name(id: &str) -> Option<String> {
    start_package(id).map(|(_, name)| name)
}
/// A package family's Start logo, by the id Start really lists (not always "!App"). Needs COM.
pub fn package_icon(family: &str) -> Option<Image> {
    crate::pilot_data::app_icon(&start_package(family)?.0).ok()
}
/// The Start entry (AUMID, name) behind a packaged id.
fn start_package(id: &str) -> Option<(String, String)> {
    type Entries = Option<(Instant, Vec<(String, String)>)>;
    static ENTRIES: Mutex<Entries> = Mutex::new(None);
    let mut cache = ENTRIES.lock().ok()?;
    if cache
        .as_ref()
        .is_none_or(|(at, _)| at.elapsed() > ENTRIES_TTL)
    {
        *cache = Some((Instant::now(), start_entries()?));
    }
    package_entry(id, &cache.as_ref()?.1).cloned()
}
const ENTRIES_TTL: Duration = Duration::from_secs(60);
/// Start's packaged apps as (AUMID, name).
fn start_entries() -> Option<Vec<(String, String)>> {
    use windows::Win32::System::Com::CoTaskMemFree;
    use windows::Win32::UI::Shell::{
        BHID_EnumItems, FOLDERID_AppsFolder, IEnumShellItems, IShellItem, KF_FLAG_DEFAULT,
        SHGetKnownFolderItem, SIGDN, SIGDN_NORMALDISPLAY, SIGDN_PARENTRELATIVEPARSING,
    };
    // SAFETY: interfaces stay on this thread; each returned string is copied, then freed once.
    unsafe {
        let text = |item: &IShellItem, form: SIGDN| {
            let p = item.GetDisplayName(form).ok()?;
            let s = p.to_string().ok();
            CoTaskMemFree(Some(p.0 as *const _));
            s
        };
        let folder: IShellItem =
            SHGetKnownFolderItem(&FOLDERID_AppsFolder, KF_FLAG_DEFAULT, None).ok()?;
        let items: IEnumShellItems = folder.BindToHandler(None, &BHID_EnumItems).ok()?;
        let mut out = Vec::new();
        for _ in 0..4096 {
            let mut slot = [None];
            items.Next(&mut slot, None).ok()?;
            let Some(item) = slot[0].take() else { break };
            if let Some(id) = text(&item, SIGDN_PARENTRELATIVEPARSING)
                && id.contains('!')
                && let Some(name) = text(&item, SIGDN_NORMALDISPLAY)
            {
                out.push((id, name));
            }
        }
        Some(out)
    }
}
/// The name and icon ModePicker's Sound page shows for a process (V1 `AppName`, plus packaged
/// apps): the Start entry and its logo, else the exe's description and icon. Needs COM.
pub fn app_look(pid: u32) -> (Option<String>, Option<Image>) {
    use crate::pilot_data::{app_icon, icon};
    if let Some(id) = app_id(pid)
        && let Some(name) = of_app(&id)
    {
        return (Some(name), app_icon(&id).ok());
    }
    let Ok(path) = crate::desktop::process_file(pid) else {
        return (None, None);
    };
    (of_exe(&path), icon(&path).ok())
}

#[link(name = "kernel32")]
unsafe extern "system" {
    fn GetApplicationUserModelId(process: HANDLE, len: *mut u32, id: *mut u16) -> u32;
}
/// A packaged process's AppUserModelID.
pub fn app_id(pid: u32) -> Option<String> {
    let mut buf = [0u16; 256];
    let mut len = buf.len() as u32;
    // SAFETY: query-only handle closed before return; the length is the buffer's in characters.
    unsafe {
        let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
        let r = GetApplicationUserModelId(h, &mut len, buf.as_mut_ptr());
        let _ = CloseHandle(h);
        if r != 0 || len == 0 {
            return None;
        }
    }
    let end = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    Some(String::from_utf16_lossy(&buf[..end])).filter(|s| !s.is_empty())
}

/// What Explorer calls a shell item.
fn shell_name(parse: &str) -> Option<String> {
    use windows::Win32::System::Com::CoTaskMemFree;
    use windows::Win32::UI::Shell::{IShellItem, SHCreateItemFromParsingName, SIGDN_NORMALDISPLAY};
    // SAFETY: the returned string is copied, then freed once.
    unsafe {
        let item: IShellItem = SHCreateItemFromParsingName(&HSTRING::from(parse), None).ok()?;
        let p = item.GetDisplayName(SIGDN_NORMALDISPLAY).ok()?;
        let s = p.to_string().ok();
        CoTaskMemFree(Some(p.0 as *const _));
        s.map(|s| s.trim().to_owned()).filter(|s| !s.is_empty())
    }
}

/// The exe's FileDescription in its first listed language.
fn description(exe: &str) -> Option<String> {
    let path = HSTRING::from(exe);
    let path = PCWSTR(path.as_ptr());
    // SAFETY: NUL-terminated path; the buffer is sized by the first call and outlives every
    // pointer VerQueryValueW returns into it; lengths are checked before reading.
    unsafe {
        let size = GetFileVersionInfoSizeW(path, None);
        if size == 0 {
            return None;
        }
        let mut buf = vec![0u8; size as usize];
        GetFileVersionInfoW(path, None, size, buf.as_mut_ptr().cast()).ok()?;
        let (mut p, mut len) = (std::ptr::null_mut(), 0u32);
        let query = |q: &str, p: &mut *mut std::ffi::c_void, len: &mut u32| {
            let q = HSTRING::from(q);
            VerQueryValueW(buf.as_ptr().cast(), PCWSTR(q.as_ptr()), p, len).as_bool()
        };
        if !query(r"\VarFileInfo\Translation", &mut p, &mut len) || len < 4 {
            return None;
        }
        let (lang, page) = (*(p as *const u16), *(p as *const u16).add(1));
        let key = format!(r"\StringFileInfo\{lang:04x}{page:04x}\FileDescription");
        if !query(&key, &mut p, &mut len) || len == 0 {
            return None;
        }
        let text = std::slice::from_raw_parts(p as *const u16, len as usize);
        let end = text.iter().position(|&c| c == 0).unwrap_or(text.len());
        let s = String::from_utf16_lossy(&text[..end]).trim().to_owned();
        (!s.is_empty()).then_some(s)
    }
}

#[test]
fn names_come_from_the_exe_and_are_cached() {
    let windir = std::env::var("WINDIR").unwrap_or_else(|_| r"C:\Windows".into());
    let notepad = format!(r"{windir}\System32\notepad.exe");
    let name = of_exe(&notepad).expect("notepad has a description");
    assert!(!name.to_lowercase().ends_with(".exe"), "{name}");
    assert_eq!(
        of_exe(&notepad.to_uppercase()),
        Some(name),
        "cached per path"
    );
    assert_eq!(of_exe(""), None);
    assert_eq!(of_exe(r"C:\no\such.exe"), None);
    // This test process is not packaged: it falls back to its exe's (missing) description.
    assert_eq!(app_id(std::process::id()), None);
}

#[test]
fn failures_expire_and_versioned_paths_stay_bounded() {
    let mut cache = Names::default();
    let now = Instant::now();
    cache.remember("first".into(), None, now);
    assert_eq!(cache.get("first", now), Some(None));
    assert_eq!(cache.get("first", now + MISS_TTL), None);
    for i in 0..NAME_LIMIT {
        cache.remember(i.to_string(), Some(i.to_string()), now + MISS_TTL);
    }
    assert_eq!(cache.0.len(), NAME_LIMIT);
    assert!(!cache.0.contains_key("first"));
    assert!(cache.get("0", now + MISS_TTL * 2).is_some());
}

/// A package family name ("Publisher.App_1a2b3c4d5e6fg"): never a name to show.
pub fn bare_family(name: &str) -> bool {
    name.rsplit_once('_').is_some_and(|(app, publisher)| {
        !app.is_empty()
            && !app.contains(' ')
            && publisher.len() == 13
            // A publisher id is Crockford base32: never i, l, o or u.
            && publisher
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() && !b"ilou".contains(&b.to_ascii_lowercase()))
    })
}
/// The installed app a packaged AUMID, family name or WindowsApps exe belongs to, out of
/// `entries` (AUMID, Start name).
fn package_entry<'a>(id: &str, entries: &'a [(String, String)]) -> Option<&'a (String, String)> {
    let id = id.to_lowercase();
    let hint = if id.contains('\\') {
        match id.split_once("\\windowsapps\\") {
            // Name_version_arch_resource_publisher is the folder; the family drops the middle.
            Some((_, rest)) => {
                let folder = rest.split('\\').next()?;
                let (name, rest) = folder.split_once('_')?;
                format!("{name}_{}", rest.rsplit('_').next()?)
            }
            None => std::path::Path::new(&id).file_stem()?.to_str()?.to_owned(),
        }
    } else {
        id.split('!').next()?.to_owned()
    };
    let found: Vec<_> = entries
        .iter()
        .filter(|(aumid, _)| {
            let family = aumid.split('!').next().unwrap_or_default().to_lowercase();
            family.split_once('_').is_some_and(|(name, _)| {
                hint == family
                    || hint == name
                    || (name.contains('.') && hint.starts_with(&format!("{name}.")))
            })
        })
        .collect();
    // A package with several apps: its main one, else no guess.
    match found.as_slice() {
        [only] => Some(only),
        many => many
            .iter()
            .find(|(aumid, _)| aumid.ends_with("!App"))
            .copied(),
    }
}
#[test]
fn a_package_is_named_as_start_names_it() {
    let entries = [
        ("Microsoft.YourPhone_8wekyb3d8bbwe!App", "Phone Link"),
        ("Microsoft.Xbox_8wekyb3d8bbwe!Bar", "Game Bar"),
        ("Microsoft.Xbox_8wekyb3d8bbwe!App", "Xbox"),
        ("Two.Apps_8wekyb3d8bbwe!one", "One"),
        ("Two.Apps_8wekyb3d8bbwe!two", "Two"),
        ("Chrome", "Google Chrome"),
        ("Claude_pzs8sxrjxfjjc!Claude", "Claude"),
    ]
    .map(|(a, b)| (a.to_owned(), b.to_owned()));
    let name = |id| package_entry(id, &entries).map(|(_, name)| name.as_str());
    // Not every package's app is "!App": its icon needs the id Start lists.
    assert_eq!(
        package_entry("Claude_pzs8sxrjxfjjc", &entries).map(|(id, _)| id.as_str()),
        Some("Claude_pzs8sxrjxfjjc!Claude")
    );
    for id in [
        "microsoft.yourphone",
        "microsoft.yourphone.start",
        "Microsoft.YourPhone_8wekyb3d8bbwe",
        "microsoft.yourphone_8wekyb3d8bbwe!other",
        r"c:\program files\windowsapps\microsoft.yourphone_1.2.3.0_x64__8wekyb3d8bbwe\phoneexperiencehost.exe",
        r"C:\Apps\Microsoft.YourPhone.exe",
    ] {
        assert_eq!(name(id), Some("Phone Link"), "{id}");
    }
    assert_eq!(name("microsoft.xbox"), Some("Xbox"));
    for id in [
        "two.apps",
        "microsoft.your",
        "chrome",
        "other.app",
        r"C:\Tools\editor.exe",
    ] {
        assert_eq!(name(id), None, "{id}");
    }
}
#[test]
fn a_family_name_is_not_a_name() {
    assert!(bare_family("NotepadPlusPlus_2247w0b46hfww"));
    assert!(bare_family("Microsoft.YourPhone_8wekyb3d8bbwe"));
    for name in [
        "Notepad++",
        "Phone Link",
        "snake_case",
        "a_2247w0b46hfw!",
        "_2247w0b46hfww",
        "Python_Documentation",
        "Nvidia_Configuration",
    ] {
        assert!(!bare_family(name), "{name}");
    }
}
#[test]
fn our_own_exe_is_glass() {
    let me = std::env::current_exe().expect("exe");
    let me = me.to_str().expect("path");
    assert_eq!(of_exe(me).as_deref(), Some("Glass"));
    assert_eq!(of_exe(&me.to_uppercase()).as_deref(), Some("Glass"));
    assert_eq!(
        crate::desktop::dock::shell::display_name(&crate::desktop::dock::Identity::Exe(
            me.to_lowercase()
        ))
        .as_deref(),
        Some("Glass")
    );
}

#[test]
fn modepickers_own_exe_is_modepicker() {
    assert_eq!(own_name(r"C:\x\modepickerv2.EXE"), "ModePicker");
    assert_eq!(own_name(r"C:\x\GlassV2.exe"), "Glass");
}

#[test]
fn explorer_is_called_what_the_dock_calls_it() {
    let name = of_exe(r"C:\Windows\Explorer.EXE");
    assert_eq!(name.as_deref(), Some("File Explorer"));
}
