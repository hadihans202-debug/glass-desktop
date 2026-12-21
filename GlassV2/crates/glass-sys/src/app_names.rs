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
/// A packaged app's Start name by AUMID (needs COM; a failure is not cached, so it retries).
pub fn of_app(aumid: &str) -> Option<String> {
    let key = format!("app:{}", aumid.to_lowercase());
    if let Some(hit) = NAMES.lock().ok()?.get(&key, Instant::now()) {
        return hit;
    }
    let name = shell_name(&format!("shell:AppsFolder\\{aumid}"))?;
    remember(key, Some(name.clone()));
    Some(name)
}
/// An exe's FileDescription by full path.
pub fn of_exe(exe: &str) -> Option<String> {
    if exe.is_empty() {
        return None;
    }
    let key = exe.to_lowercase();
    if let Some(hit) = NAMES.lock().ok()?.get(&key, Instant::now()) {
        return hit;
    }
    let name = description(exe);
    remember(key, name.clone());
    name
}
fn remember(key: String, name: Option<String>) {
    if let Ok(mut names) = NAMES.lock() {
        names.remember(key, name, Instant::now());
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
