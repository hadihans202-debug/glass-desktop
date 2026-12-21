//! Spotlight shell boundary. Only explicit activation executes a target.
use crate::catalog::{App, Launch};
use windows::{
    Win32::{
        Foundation::HWND,
        UI::{
            Input::{Ime::*, KeyboardAndMouse::*},
            Shell::{ILCreateFromPathW, ILFree, SHOpenFolderAndSelectItems, ShellExecuteW},
            WindowsAndMessaging::SW_SHOWNORMAL,
        },
    },
    core::{HSTRING, w},
};

pub fn composition(hwnd: HWND, commit: bool) -> String {
    // SAFETY: the owning STA reads at most the initialized part of this buffer,
    // then releases its borrowed IME context before returning.
    unsafe {
        let im = ImmGetContext(hwnd);
        if im.0.is_null() {
            return String::new();
        }
        let mut buf = [0u16; 512];
        let n = ImmGetCompositionStringW(
            im,
            if commit { GCS_RESULTSTR } else { GCS_COMPSTR },
            Some(buf.as_mut_ptr().cast()),
            1024,
        );
        let _ = ImmReleaseContext(hwnd, im);
        String::from_utf16_lossy(&buf[..((n.max(0) / 2) as usize).min(buf.len())])
    }
}
pub fn candidate(hwnd: HWND, x: i32, y: i32) {
    // SAFETY: this STA owns the edit window and releases the borrowed context.
    unsafe {
        let im = ImmGetContext(hwnd);
        if !im.0.is_null() {
            let form = CANDIDATEFORM {
                dwStyle: CFS_CANDIDATEPOS,
                ptCurrentPos: windows::Win32::Foundation::POINT { x, y },
                ..Default::default()
            };
            let _ = ImmSetCompositionWindow(
                im,
                &COMPOSITIONFORM {
                    dwStyle: CFS_POINT,
                    ptCurrentPos: form.ptCurrentPos,
                    ..Default::default()
                },
            );
            let _ = ImmSetCandidateWindow(im, &form);
            let _ = ImmReleaseContext(hwnd, im);
        }
    }
}
/// Show a file selected in File Explorer.
pub fn reveal(path: &std::path::Path) -> bool {
    // SAFETY: cidl=0 selects the single fully qualified item. Free the shell PIDL once.
    unsafe {
        let pidl = ILCreateFromPathW(&HSTRING::from(path));
        if pidl.is_null() {
            return false;
        }
        let ok = SHOpenFolderAndSelectItems(pidl, None, 0).is_ok();
        ILFree(Some(pidl));
        ok
    }
}
pub struct Shortcut(HWND);
impl Shortcut {
    pub fn register(hwnd: HWND) -> Option<Self> {
        // SAFETY: registration scoped to our own window and released on this STA.
        unsafe {
            RegisterHotKey(Some(hwnd), 612, MOD_CONTROL | MOD_ALT | MOD_NOREPEAT, 0x20).ok()?;
        }
        Some(Self(hwnd))
    }
}
impl Drop for Shortcut {
    fn drop(&mut self) {
        // SAFETY: paired with the successful registration.
        let _ = unsafe { UnregisterHotKey(Some(self.0), 612) };
    }
}
fn execute(value: &str) -> bool {
    if value.is_empty() || value.contains('\0') {
        return false;
    }
    let path = std::path::Path::new(value);
    let dir = path
        .parent()
        .filter(|_| {
            path.is_absolute()
                && path
                    .extension()
                    .is_some_and(|x| x.eq_ignore_ascii_case("exe"))
        })
        .map(HSTRING::from);
    // SAFETY: terminated verb and target live through ShellExecute. No command line.
    unsafe {
        ShellExecuteW(
            None,
            w!("open"),
            &HSTRING::from(value),
            None,
            dir.as_ref().map_or(windows::core::PCWSTR::null(), |v| {
                windows::core::PCWSTR(v.as_ptr())
            }),
            SW_SHOWNORMAL,
        )
        .0 as usize
            > 32
    }
}
pub fn launch(app: &App, action: u8) -> bool {
    if action == 3 && !matches!(app.launch, Launch::Fixture) {
        return execute("ms-settings:appsfeatures");
    }
    match &app.launch {
        Launch::Fixture => false,
        Launch::AppId(id) if action == 0 => {
            crate::desktop::dock::launch(&crate::desktop::dock::Identity::App(id.clone())).is_ok()
        }
        Launch::File(p) if p.is_absolute() && p.is_file() && action <= 2 => {
            if action == 1 {
                return reveal(p);
            }
            if action == 2 {
                return crate::app_actions::run_as_admin(p);
            }
            p.to_str().is_some_and(execute)
        }
        _ => false,
    }
}
pub fn rates_source() -> bool {
    execute("https://www.exchangerate-api.com")
}
/// Opens a web address in the default browser; only http(s), nothing else is executed.
pub fn open_url(url: &str) -> bool {
    let lower = url.to_ascii_lowercase();
    (lower.starts_with("https://") || lower.starts_with("http://"))
        && !url.contains(char::is_whitespace)
        && execute(url)
}
/// `%XX` for every byte but RFC 3986 unreserved ones.
fn escape(text: &str) -> String {
    use std::fmt::Write;
    let mut out = String::new();
    for b in text.bytes() {
        if b.is_ascii_alphanumeric() || b"-._~".contains(&b) {
            out.push(b as char)
        } else {
            let _ = write!(out, "%{b:02X}");
        }
    }
    out
}
/// The dictionary page a definition row opens (V1: Merriam-Webster).
pub fn dictionary(word: &str) -> bool {
    open_url(&format!(
        "https://www.merriam-webster.com/dictionary/{}",
        escape(word)
    ))
}
/// The first meaning of `word` from V1's source, api.dictionaryapi.dev: (definition, part of
/// speech). Only the word itself leaves the PC. None when offline, slow or unknown.
pub fn define(word: &str) -> Option<(String, String)> {
    definition(&crate::agenda::https_get(
        "api.dictionaryapi.dev",
        &format!("/api/v2/entries/en/{}", escape(word)),
    )?)
}
fn definition(body: &str) -> Option<(String, String)> {
    let v: serde_json::Value = serde_json::from_str(body).ok()?;
    let meaning = &v[0]["meanings"][0];
    let text = meaning["definitions"][0]["definition"].as_str()?.trim();
    (!text.is_empty()).then(|| {
        (
            text.chars().take(400).collect(),
            meaning["partOfSpeech"].as_str().unwrap_or("").to_owned(),
        )
    })
}
// Spotlight and the bar are resident shell threads. The named event is
// only a wakeup. An external signal carries no question or voice request.
type QuestionSlot = Option<(std::time::Instant, String)>;
static QUESTION: std::sync::Mutex<QuestionSlot> = std::sync::Mutex::new(None);

fn take_recent(slot: &mut QuestionSlot) -> Option<String> {
    slot.take()
        .filter(|(when, _)| when.elapsed().as_secs() < 5)
        .map(|(_, text)| text)
}

pub fn take_friday_question() -> Option<String> {
    take_recent(&mut *QUESTION.lock().ok()?)
}

pub fn ask_friday(query: &str) -> bool {
    let text = question(query);
    if text.is_empty() || !crate::preview::in_shell() {
        return false;
    }
    let Ok(mut pending) = QUESTION.lock() else {
        return false;
    };
    if pending
        .as_ref()
        .is_some_and(|(when, _)| when.elapsed().as_secs() < 5)
    {
        return false;
    }
    *pending = Some((std::time::Instant::now(), text));
    let asked = crate::preview::ask("friday").unwrap_or(false);
    if !asked {
        *pending = None;
    }
    asked
}

#[test]
fn typed_question_is_one_shot_and_expires() {
    let now = std::time::Instant::now();
    let mut pending = Some((now, "test".into()));
    assert_eq!(take_recent(&mut pending).as_deref(), Some("test"));
    assert!(take_recent(&mut pending).is_none());
    pending = Some((now - std::time::Duration::from_secs(6), "expired".into()));
    assert!(take_recent(&mut pending).is_none() && pending.is_none());
}
/// One line for FRIDAY: trimmed, control characters as spaces, at most her preview length.
fn question(query: &str) -> String {
    query
        .trim()
        .chars()
        .take(crate::friday_link::PREVIEW)
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect()
}
#[test]
fn dictionary_answers_and_addresses() {
    assert_eq!(question("  what\nis\tthis? "), "what is this?");
    assert_eq!(question(&"\u{e9}".repeat(400)).chars().count(), 300);
    let body = r#"[{"word":"serendipity","meanings":[{"partOfSpeech":"noun","definitions":[{"definition":"  A happy accident. "}]}]}]"#;
    assert_eq!(
        definition(body),
        Some(("A happy accident.".into(), "noun".into()))
    );
    for bad in [
        "",
        "{}",
        r#"{"title":"No Definitions Found"}"#,
        r#"[{"meanings":[]}]"#,
    ] {
        assert_eq!(definition(bad), None, "{bad}");
    }
    assert_eq!(escape("\u{1f3b5}"), "%F0%9F%8E%B5");
    assert_eq!(escape("ad hoc/\u{e9}"), "ad%20hoc%2F%C3%A9");
    for no in [
        "file:///c:/x",
        "javascript:x",
        "ms-settings:",
        "https://a b.com",
        "",
    ] {
        assert!(!open_url(no), "{no}");
    }
}

#[derive(Clone, PartialEq, Eq)]
pub enum Hit {
    Item {
        path: std::path::PathBuf,
        folder: bool,
        modified: i64,
    },
    Page(&'static str, &'static str),
}
impl Hit {
    pub fn name(&self) -> String {
        match self {
            Self::Item { path, .. } => path
                .file_name()
                .unwrap_or_default()
                .to_string_lossy()
                .into_owned(),
            Self::Page(title, _) => title.to_string(),
        }
    }
    pub fn open(&self, location: bool) -> bool {
        match self {
            Self::Page(_, uri) => !location && execute(uri),
            Self::Item { path, .. } if path.is_absolute() && path.exists() => {
                if location {
                    return reveal(path);
                }
                path.to_str().is_some_and(execute)
            }
            _ => false,
        }
    }
}
fn indexed(q: &str, chip: usize) -> windows::core::Result<Vec<Hit>> {
    use windows::Storage::{
        Search::{FolderDepth, IndexerOption, QueryOptions},
        StorageFolder, StorageItemTypes,
    };
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(6);
    macro_rules! bounded {
        ($call:expr) => {{
            let op = $call?;
            while op.Status()?.0 == 0 {
                if std::time::Instant::now() >= deadline {
                    let _ = op.Cancel();
                    return Err(windows::Win32::Foundation::E_ABORT.into());
                }
                std::thread::sleep(std::time::Duration::from_millis(3));
            }
            op.GetResults()
        }};
    }
    let mut rows = vec![];
    let Some(root) = std::env::var_os("USERPROFILE") else {
        return Ok(rows);
    };
    let folder = bounded!(StorageFolder::GetFolderFromPathAsync(&HSTRING::from(
        std::path::Path::new(&root)
    )))?;
    let options = QueryOptions::new()?;
    options.SetFolderDepth(FolderDepth::Deep)?;
    options.SetIndexerOption(IndexerOption::OnlyUseIndexer)?;
    let term = q.replace('"', " ");
    let filter = match chip {
        2 => " AND NOT System.Kind:=folder",
        3 => " AND System.Kind:=folder",
        _ => "",
    };
    options.SetApplicationSearchFilter(&HSTRING::from(format!(
        "System.FileName:~=\"{term}\"{filter}"
    )))?;
    let order = options.SortOrder()?;
    order.Clear()?;
    for (key, asc) in [
        ("System.DateModified", false),
        ("System.ItemPathDisplay", true),
    ] {
        order.Append(&windows::Storage::Search::SortEntry {
            PropertyName: key.into(),
            AscendingOrder: asc,
        })?;
    }
    let result = bounded!(
        folder
            .CreateItemQueryWithOptions(&options)?
            .GetItemsAsync(0, 12)
    )?;
    for i in 0..result.Size()? {
        let Ok(item) = result.GetAt(i) else { continue };
        let Ok(path) = item.Path() else { continue };
        let path = std::path::PathBuf::from(path.to_os_string());
        if !path.is_absolute()
            || !path
                .file_name()
                .is_some_and(|n| n.to_string_lossy().to_lowercase().contains(q))
        {
            continue;
        }
        let Ok(folder) = item.IsOfType(StorageItemTypes::Folder) else {
            continue;
        };
        if (chip == 2 && folder) || (chip == 3 && !folder) {
            continue;
        }
        let modified =
            (|| -> windows::core::Result<_> { bounded!(item.GetBasicPropertiesAsync()) })()
                .and_then(|p| p.DateModified())
                .map_or(0, |v| v.UniversalTime / 10_000_000 - 11_644_473_600);
        rows.push(Hit::Item {
            path,
            folder,
            modified,
        });
        if rows.len() >= if chip == 0 { 3 } else { 6 } {
            break;
        }
    }

    Ok(rows)
}
pub fn find(query: &str, chip: usize, fixture: bool) -> Vec<Hit> {
    let q = query.trim().to_lowercase();
    if q.is_empty() {
        return vec![];
    }
    let mut hits = vec![];
    if matches!(chip, 0 | 2 | 3) {
        if fixture {
            for (name, folder) in [
                ("Studio lighting.png", false),
                ("Studio brief.pdf", false),
                ("Studio archive", true),
                ("Field notes.txt", false),
            ] {
                if name.to_lowercase().contains(&q)
                    && !(chip == 2 && folder || chip == 3 && !folder)
                {
                    hits.push(Hit::Item {
                        path: name.into(),
                        folder,
                        modified: std::time::SystemTime::now()
                            .duration_since(std::time::UNIX_EPOCH)
                            .unwrap_or_default()
                            .as_secs() as i64
                            - if name.ends_with("pdf") { 172800 } else { 0 },
                    })
                }
            }
        } else {
            hits = indexed(&q, chip).unwrap_or_default()
        }
    }
    if matches!(chip, 0 | 4) {
        for (name, uri) in [
            ("Display", "ms-settings:display"),
            ("Sound", "ms-settings:sound"),
            ("Bluetooth & devices", "ms-settings:bluetooth"),
            ("Wi-Fi", "ms-settings:network-wifi"),
            ("Network & internet", "ms-settings:network"),
            ("Power & battery", "ms-settings:powersleep"),
            ("Installed apps", "ms-settings:appsfeatures"),
            ("Notifications", "ms-settings:notifications"),
            ("Personalization", "ms-settings:personalization"),
            ("Background", "ms-settings:personalization-background"),
            ("Windows Update", "ms-settings:windowsupdate"),
            ("Accessibility", "ms-settings:easeofaccess"),
            ("Date & time", "ms-settings:dateandtime"),
            ("Accounts", "ms-settings:yourinfo"),
            ("Storage", "ms-settings:storagesense"),
            ("Privacy & security", "ms-settings:privacy"),
            ("Windows Settings", "ms-settings:"),
            // System tools the app list lacks (Task Manager, Services, Event Viewer and
            // Control Panel already come from the Start menu).
            ("Device Manager", "devmgmt.msc"),
            ("Disk Management", "diskmgmt.msc"),
        ] {
            let keywords = match name {
                "Display" => "brightness resolution screen",
                "Sound" => "volume audio speakers microphone sound settings",
                "Background" => "wallpaper desktop",
                "Personalization" => "dark mode light mode theme",
                "Wi-Fi" => "wifi wireless",
                "Device Manager" => "devmgmt drivers hardware devices",
                "Disk Management" => "diskmgmt partitions drives format",
                _ => "",
            };
            if name.to_lowercase().contains(&q) || keywords.contains(&q) {
                hits.push(Hit::Page(name, uri))
            }
        }
    }
    hits
}
#[test]
fn scoped_search() {
    for word in ["wifi", "brightness", "volume", "dark mode", "wallpaper"] {
        assert_eq!(find(word, 4, true).len(), 1);
    }
    assert_eq!(find("studio", 2, true).len(), 2);
    assert_eq!(find("studio", 3, true).len(), 1);
    assert_eq!(find("sound", 4, true).len(), 1);
    assert!(find("sound", 2, true).is_empty());
    for word in ["device manager", "Device", "devmgmt", "drivers"] {
        assert!(
            find(word, 0, true).contains(&Hit::Page("Device Manager", "devmgmt.msc")),
            "{word}"
        );
    }
    assert!(find("diskmgmt", 4, true).contains(&Hit::Page("Disk Management", "diskmgmt.msc")));
}

#[test]
#[ignore = "Read-only Windows index availability check, synthetic unmatched query"]
fn search_available() -> windows::core::Result<()> {
    let _com = crate::status::Worker::new()?;
    let hits = indexed("glassfixture90zzx762unsupplied", 0)?;
    assert!(hits.is_empty());
    Ok(())
}

pub fn hresult(e: &(dyn std::error::Error + 'static)) -> Option<i32> {
    e.downcast_ref::<windows::core::Error>().map(|e| e.code().0)
}

pub fn regional_currency() -> String {
    use windows::Win32::Globalization::{GetLocaleInfoEx, LOCALE_SINTLSYMBOL};
    let mut buf = [0u16; 8];
    // SAFETY: null selects the current user's locale, the slice supplies its capacity.
    let n = unsafe {
        GetLocaleInfoEx(
            windows::core::PCWSTR::null(),
            LOCALE_SINTLSYMBOL,
            Some(&mut buf),
        )
    };
    if n == 4 {
        String::from_utf16_lossy(&buf[..3]).to_ascii_lowercase()
    } else {
        String::new()
    }
}
