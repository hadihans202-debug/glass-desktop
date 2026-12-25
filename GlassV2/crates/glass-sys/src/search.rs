//! Spotlight shell boundary. Only explicit activation executes a target.
use crate::catalog::{App, Launch};
use windows::{
    Win32::{
        Foundation::HWND,
        Storage::FileSystem::FILE_ATTRIBUTE_DIRECTORY,
        System::{
            Com::*,
            Variant::{VARIANT, VT_DATE},
        },
        UI::{
            Input::{Ime::*, KeyboardAndMouse::*},
            Shell::{ILCreateFromPathW, ILFree, SHOpenFolderAndSelectItems, ShellExecuteW},
            WindowsAndMessaging::SW_SHOWNORMAL,
        },
    },
    core::{BSTR, GUID, HSTRING, PCWSTR, w},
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
pub(crate) fn execute(value: &str) -> bool {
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
/// Files shown: a few under All, V1's 14 under the Files or Folders chip.
fn cap(chip: usize) -> usize {
    if chip == 0 { 3 } else { 14 }
}
#[test]
fn a_file_chip_lists_more() {
    assert_eq!((cap(0), cap(2), cap(3)), (3, 14, 14));
}
/// The longest file name Windows has.
const MAX_TERM: usize = 255;
/// One query gets this long, then it is left behind.
const PATIENCE: std::time::Duration = std::time::Duration::from_secs(6);
/// The typed text as the inside of a quoted LIKE pattern, or None: never searched. The one way
/// typed text gets into a query.
fn like_term(q: &str) -> Option<String> {
    if q.chars().count() > MAX_TERM || q.chars().any(char::is_control) {
        return None;
    }
    let mut out = String::with_capacity(q.len());
    for c in q.chars() {
        match c {
            '\'' => out.push_str("''"),
            '%' | '_' | '[' => out.extend(['[', c, ']']),
            _ => out.push(c),
        }
    }
    Some(out)
}
/// The Windows Search query for names containing `q` under `root`, newest first.
fn statement(root: &str, q: &str, chip: usize) -> Option<String> {
    let kind = match chip {
        2 => " AND (System.Kind IS NULL OR NOT System.Kind = SOME ARRAY['folder'])",
        3 => " AND System.Kind = SOME ARRAY['folder']",
        _ => "",
    };
    Some(format!(
        "SELECT TOP 200 System.ItemUrl, System.FileAttributes, System.DateModified \
         FROM SystemIndex WHERE SCOPE='file:{}' AND System.FileName LIKE '%{}%'{kind} \
         ORDER BY System.DateModified DESC, System.ItemPathDisplay ASC",
        root.replace('\\', "/").replace('\'', "''"),
        like_term(q)?
    ))
}
/// A method or property of a late-bound ADO object.
fn ask(on: &IDispatch, name: PCWSTR, args: &[VARIANT]) -> windows::core::Result<VARIANT> {
    // The last argument goes first.
    let mut args: Vec<VARIANT> = args.iter().rev().cloned().collect();
    let params = DISPPARAMS {
        rgvarg: args.as_mut_ptr(),
        cArgs: args.len() as u32,
        ..Default::default()
    };
    let (mut id, mut out) = (0, VARIANT::default());
    // SAFETY: a terminated name, and arguments and result that live through both calls.
    unsafe {
        on.GetIDsOfNames(&GUID::zeroed(), &name, 1, 0, &mut id)?;
        on.Invoke(
            id,
            &GUID::zeroed(),
            0,
            DISPATCH_FLAGS(DISPATCH_METHOD.0 | DISPATCH_PROPERTYGET.0),
            &params,
            Some(&mut out),
            None,
            None,
        )?;
    }
    Ok(out)
}
fn child(on: &IDispatch, name: PCWSTR, args: &[VARIANT]) -> windows::core::Result<IDispatch> {
    IDispatch::try_from(&ask(on, name, args)?)
}
/// Runs `sql` over ADO and keeps the rows that are shown. COM is set up on this thread.
fn rows(sql: &str, q: &str, chip: usize) -> windows::core::Result<Vec<Hit>> {
    let started = std::time::Instant::now();
    // SAFETY: a fixed, terminated name, then an in-process object of Windows' own ADO.
    let set: IDispatch = unsafe {
        CoCreateInstance(
            &CLSIDFromProgID(w!("ADODB.Recordset"))?,
            None,
            CLSCTX_INPROC_SERVER,
        )?
    };
    ask(
        &set,
        w!("Open"),
        &[
            BSTR::from(sql).into(),
            BSTR::from("Provider=Search.CollatorDSO;Extended Properties='Application=Windows';")
                .into(),
        ],
    )?;
    let fields = child(&set, w!("Fields"), &[])?;
    let column = |i: i32| child(&fields, w!("Item"), &[i.into()]);
    let [url, attributes, date] = [column(0)?, column(1)?, column(2)?];
    let mut rows = vec![];
    while rows.len() < cap(chip)
        && started.elapsed() < PATIENCE
        && !bool::try_from(&ask(&set, w!("EOF"), &[])?)?
    {
        let address = BSTR::try_from(&ask(&url, w!("Value"), &[])?)
            .map(|v| v.to_string())
            .unwrap_or_default();
        // "file:C:/Users/…": the real path, not the translated one Explorer shows.
        let path = address
            .strip_prefix("file:")
            .unwrap_or_default()
            .replace('/', "\\");
        let folder = i32::try_from(&ask(&attributes, w!("Value"), &[])?)
            .is_ok_and(|v| v & FILE_ATTRIBUTE_DIRECTORY.0 as i32 != 0);
        let modified = unix_date(&ask(&date, w!("Value"), &[])?);
        ask(&set, w!("MoveNext"), &[])?;
        let path = std::path::PathBuf::from(path);
        if !path.is_absolute()
            || !listed(&path.to_string_lossy())
            || !path
                .file_name()
                .is_some_and(|n| n.to_string_lossy().to_lowercase().contains(q))
            || (chip == 2 && folder)
            || (chip == 3 && !folder)
        {
            continue;
        }
        rows.push(Hit::Item {
            path,
            folder,
            modified,
        });
    }
    ask(&set, w!("Close"), &[])?;
    Ok(rows)
}
/// An OLE date as whole seconds since 1970, or 0. A date is a fraction of days: the half
/// millisecond keeps a whole second from landing just under itself.
fn unix_date(value: &VARIANT) -> i64 {
    // SAFETY: `vt` says which member of the union is set; a VT_DATE holds `date`.
    let days = unsafe {
        let v = &value.Anonymous.Anonymous;
        (v.vt == VT_DATE).then(|| v.Anonymous.date)
    };
    days.map_or(0, |d| ((d - 25_569.) * 86_400. + 0.0005).floor() as i64)
}
/// The Windows index, asked through ADO. Not Windows.Storage: in a process whose manifest names
/// Windows 10, each of its queries kept about 2.6 MB for good.
fn indexed(q: &str, chip: usize) -> windows::core::Result<Vec<Hit>> {
    use std::sync::atomic::{AtomicUsize, Ordering};
    static RUNNING: AtomicUsize = AtomicUsize::new(0);
    let Some(sql) = std::env::var_os("USERPROFILE")
        .and_then(|root| statement(&root.to_string_lossy(), q, chip))
    else {
        return Ok(vec![]);
    };
    // A query stuck in the index service is left behind, but never a chain of them.
    if RUNNING.fetch_add(1, Ordering::AcqRel) >= 3 {
        RUNNING.fetch_sub(1, Ordering::AcqRel);
        return Err(windows::Win32::Foundation::E_ABORT.into());
    }
    // A thread of its own: it can be left behind, and the caller's COM apartment stays as it is.
    let (done, answer) = std::sync::mpsc::sync_channel(1);
    let q = q.to_owned();
    let spawned = std::thread::Builder::new()
        .name("glass-find".into())
        .spawn(move || {
            let result = crate::status::Worker::new().and_then(|_com| rows(&sql, &q, chip));
            RUNNING.fetch_sub(1, Ordering::AcqRel);
            let _ = done.send(result);
        });
    if spawned.is_err() {
        RUNNING.fetch_sub(1, Ordering::AcqRel);
        return Err(windows::Win32::Foundation::E_ABORT.into());
    }
    answer
        .recv_timeout(PATIENCE)
        .unwrap_or_else(|_| Err(windows::Win32::Foundation::E_ABORT.into()))
}
/// Files and folders for the All (0), Files (2) and Folders (3) chips.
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
            hits = indexed(&q, chip).unwrap_or_else(|e| {
                static SAID: std::sync::Once = std::sync::Once::new();
                SAID.call_once(|| {
                    eprintln!(
                        "ERROR search index not available HRESULT 0x{:08X}",
                        e.code().0
                    )
                });
                vec![]
            })
        }
    }
    hits
}
#[test]
fn scoped_search() {
    assert_eq!(find("studio", 2, true).len(), 2);
    assert_eq!(find("studio", 3, true).len(), 1);
    // Settings pages are matched in the spotlight crate (picks.rs).
    assert!(find("sound", 0, true).is_empty());
}

#[test]
#[ignore = "Read-only Windows index availability check, synthetic unmatched query"]
fn search_available() -> windows::core::Result<()> {
    let _com = crate::status::Worker::new()?;
    let hits = indexed("glassfixture90zzx762unsupplied", 0)?;
    assert!(hits.is_empty());
    Ok(())
}

#[test]
fn typed_text_cannot_leave_its_quotes() {
    assert_eq!(like_term("studio brief").as_deref(), Some("studio brief"));
    assert_eq!(like_term("50%_[a]").as_deref(), Some("50[%][_][[]a]"));
    for attack in [
        "'",
        "' OR 1=1 --",
        "'; DROP TABLE x; --",
        "%' OR System.FileName LIKE '%",
        "a''b",
        "/* x */ \' ]",
        "\"; SELECT * FROM SystemIndex",
    ] {
        let term = like_term(attack).expect("searchable");
        // Every quote is one of a pair, so the string never ends early.
        assert!(!term.replace("''", "").contains('\''), "{attack}");
        let sql = statement("C:\\Users\\a", attack, 0).expect("statement");
        // And outside the quotes the statement is the same as for a plain word.
        let bare = |s: &str| {
            s.replace("''", "")
                .split('\'')
                .step_by(2)
                .collect::<String>()
        };
        let plain = statement("C:\\Users\\a", "x", 0).expect("statement");
        assert_eq!(bare(&sql), bare(&plain), "{attack}");
    }
    assert!(like_term(&"'".repeat(MAX_TERM)).is_some());
    assert_eq!(like_term(&"a".repeat(10_000)), None);
    assert_eq!(statement("C:\\Users\\a", &"%".repeat(10_000), 0), None);
    for control in ["a\nb", "a\0b", "\r", "a\tb", "\u{7f}", "\u{85}"] {
        assert_eq!(like_term(control), None, "{control:?}");
    }
    let sql = statement("C:\\Users\\O'Neil", "x", 0).expect("statement");
    assert!(sql.contains("SCOPE='file:C:/Users/O''Neil'"));
}
#[test]
fn a_date_is_whole_seconds_since_1970() {
    let date = |days: f64| {
        let mut v = VARIANT::from(days);
        // SAFETY: a VT_R8 and a VT_DATE hold the same f64 and own nothing.
        unsafe { (*v.Anonymous.Anonymous).vt = VT_DATE };
        unix_date(&v)
    };
    assert_eq!(date(25_569.), 0);
    assert_eq!(date(25_569. + 1_700_000_001. / 86_400.), 1_700_000_001);
    assert_eq!(unix_date(&VARIANT::default()), 0);
}
#[test]
#[ignore = "Read-only: 50 real queries of the Windows index, counts and sizes only"]
fn the_index_answers_and_memory_stays_flat() -> windows::core::Result<()> {
    use windows::Win32::System::{ProcessStatus::*, Threading::*};
    let _com = crate::status::Worker::new()?;
    let now = || {
        let mut memory = PROCESS_MEMORY_COUNTERS_EX::default();
        let mut handles = 0;
        // SAFETY: this process, and results sized as the calls are told.
        unsafe {
            GetProcessMemoryInfo(
                GetCurrentProcess(),
                (&raw mut memory).cast(),
                size_of_val(&memory) as u32,
            )?;
            GetProcessHandleCount(GetCurrentProcess(), &mut handles)?;
        }
        windows::core::Result::Ok((memory.PrivateUsage as i64, i64::from(handles)))
    };
    for _ in 0..10 {
        let hits = indexed(".png", 2)?;
        assert!(!hits.is_empty(), "the index answers");
        assert!(
            hits.iter()
                .all(|h| matches!(h, Hit::Item { modified, .. } if *modified > 0)),
            "every file has its date"
        );
    }
    let before = now()?;
    for _ in 0..50 {
        assert!(!indexed(".png", 2)?.is_empty(), "the index answers");
    }
    std::thread::sleep(std::time::Duration::from_secs(1));
    let after = now()?;
    println!(
        "50 queries: private {} -> {} KB, handles {} -> {}",
        before.0 / 1024,
        after.0 / 1024,
        before.1,
        after.1
    );
    assert!(after.0 - before.0 < 20 << 20, "private bytes grew");
    assert!(after.1 - before.1 < 40, "handles grew");
    Ok(())
}

pub fn hresult(e: &(dyn std::error::Error + 'static)) -> Option<i32> {
    e.downcast_ref::<windows::core::Error>()
        .or_else(|| {
            e.downcast_ref::<crate::error_log::Failed>()
                .map(|f| &f.source)
        })
        .map(|e| e.code().0)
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

/// V1 Spotlight's rule: tool and app data folders hold no documents.
fn listed(path: &str) -> bool {
    let path = path.to_lowercase();
    !["\\.", "\\appdata\\", "\\node_modules\\"]
        .iter()
        .any(|part| path.contains(part))
}
#[test]
fn app_data_and_tool_folders_are_not_search_results() {
    assert!(listed(r"C:\Users\a\Documents\notepad notes.txt"));
    assert!(listed(r"C:\Users\a\node_modules.txt"));
    for path in [
        r"C:\Users\a\AppData\Local\Packages\NotepadPlusPlus_2247w0b46hfww",
        r"C:\Users\a\appdata\Roaming\notepad",
        r"C:\Users\a\.cache\notepad",
        r"C:\Users\a\code\node_modules\notepad",
    ] {
        assert!(!listed(path), "{path}");
    }
}
