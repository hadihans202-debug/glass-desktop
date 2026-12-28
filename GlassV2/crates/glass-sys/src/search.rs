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
pub fn escape(text: &str) -> String {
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
static SAID: std::sync::Mutex<QuestionSlot> = std::sync::Mutex::new(None);
/// Spoken words on their way to Spotlight: one slot in memory, read once, gone after 5 s.
/// The caller then opens Spotlight (or leaves it open).
pub fn say(words: &str) -> bool {
    let words = words.trim();
    let Ok(mut slot) = SAID.lock() else {
        return false;
    };
    *slot = (!words.is_empty()).then(|| (std::time::Instant::now(), words.to_owned()));
    slot.is_some()
}
/// Spotlight takes them as it opens; an open one also asks [`said_waiting`] before it toggles.
pub fn take_said() -> Option<String> {
    take_recent(&mut *SAID.lock().ok()?)
}
pub fn said_waiting() -> bool {
    SAID.lock().is_ok_and(|s| {
        s.as_ref()
            .is_some_and(|(when, _)| when.elapsed().as_secs() < 5)
    })
}

#[test]
fn spoken_words_are_handed_over_once() {
    assert!(!say("  ") && take_said().is_none());
    assert!(say(" note milk ") && said_waiting());
    assert_eq!(take_said().as_deref(), Some("note milk"));
    assert!(!said_waiting() && take_said().is_none());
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

/// All screens together (left, top, width, height), in pixels.
pub fn all_screens() -> [i32; 4] {
    use windows::Win32::UI::WindowsAndMessaging::*;
    // SAFETY: plain system metrics.
    unsafe {
        [
            GetSystemMetrics(SM_XVIRTUALSCREEN),
            GetSystemMetrics(SM_YVIRTUALSCREEN),
            GetSystemMetrics(SM_CXVIRTUALSCREEN),
            GetSystemMetrics(SM_CYVIRTUALSCREEN),
        ]
    }
}
/// The pointer and the screen it is on (left, top, width, height), in pixels.
pub fn pointer() -> Option<([i32; 2], [i32; 4])> {
    use windows::Win32::{
        Foundation::POINT,
        Graphics::Gdi::{GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromPoint},
        UI::WindowsAndMessaging::GetCursorPos,
    };
    let mut p = POINT::default();
    let mut info = MONITORINFO {
        cbSize: size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    // SAFETY: both outputs are ours and writable; the monitor handle is only borrowed.
    unsafe {
        GetCursorPos(&mut p).ok()?;
        GetMonitorInfoW(MonitorFromPoint(p, MONITOR_DEFAULTTONEAREST), &mut info)
            .ok()
            .ok()?;
    }
    let r = info.rcMonitor;
    Some((
        [p.x, p.y],
        [r.left, r.top, r.right - r.left, r.bottom - r.top],
    ))
}
/// Leaves one of our own windows out of every screen read, shared screen and recording, or puts
/// it back in. False: Windows refused, so the window must not show what needs hiding.
pub fn keep_from_captures(hwnd: HWND, on: bool) -> bool {
    use windows::Win32::UI::WindowsAndMessaging::{
        SetWindowDisplayAffinity, WDA_EXCLUDEFROMCAPTURE, WDA_NONE,
    };
    let how = if on { WDA_EXCLUDEFROMCAPTURE } else { WDA_NONE };
    // SAFETY: a window of the calling thread; Windows checks that it is this process's.
    unsafe { SetWindowDisplayAffinity(hwnd, how) }.is_ok()
}
/// The colour picker's look at the screen, on its own thread: a small square of pixels at a
/// time, in memory only. It keeps the glass lens's rules (`glass-ui` liquid/sample.rs).
#[derive(Default)]
pub struct Eye {
    full: crate::desktop::Fullscreen,
    /// Whether a camera or a recording ran, and when that was last asked.
    used: Option<(std::time::Instant, bool)>,
}
/// What stops a read.
struct Now {
    front: bool,
    full: bool,
    used: bool,
    overlay: bool,
    sharing: bool,
    remote: bool,
}
impl Now {
    fn may_read(&self) -> bool {
        self.front && !(self.full || self.used || self.overlay || self.sharing || self.remote)
    }
}
impl Eye {
    fn now(&mut self) -> Now {
        use windows::Win32::UI::WindowsAndMessaging::{
            GetForegroundWindow, GetSystemMetrics, SM_REMOTESESSION,
        };
        let fresh = |t: &std::time::Instant| t.elapsed() < std::time::Duration::from_millis(300);
        let used = match self.used {
            Some((at, used)) if fresh(&at) => used,
            _ => crate::pilot_data::capture_in_use(),
        };
        if self.used.is_none_or(|(at, _)| !fresh(&at)) {
            self.used = Some((std::time::Instant::now(), used));
        }
        // SAFETY: read-only queries.
        let (front, remote) = unsafe {
            (
                !GetForegroundWindow().is_invalid(),
                GetSystemMetrics(SM_REMOTESESSION) != 0,
            )
        };
        let games = crate::desktop::owner_games();
        Now {
            front,
            full: crate::desktop::game_foreground_with(&games)
                || self.full.active(&games).unwrap_or(true),
            used,
            overlay: crate::desktop::capture_overlay(),
            sharing: crate::notifications::sharing(),
            remote,
        }
    }
    /// The `side` x `side` pixels round `at` as 0xRRGGBB, row by row. None: not now (a game or a
    /// full-screen video, a camera, a recording, a shared screen).
    // shortcut: with HDR on, Windows hands out its SDR picture, so a bright colour can be a
    // little off; read the display in float if that ever matters.
    pub fn read(&mut self, at: [i32; 2], side: u32) -> Option<Vec<u32>> {
        let side = i32::try_from(side).ok()?;
        let rect = [at[0] - side / 2, at[1] - side / 2, side, side];
        self.picture(rect, [side as u32; 2])
    }
    /// The rectangle (left, top, width, height) squeezed to `out` pixels, 64 x 64 at most, each
    /// the average of what it covers, as 0xRRGGBB row by row. Same refusals as [`Eye::read`].
    pub fn picture(&mut self, rect: [i32; 4], out: [u32; 2]) -> Option<Vec<u32>> {
        if out.iter().any(|n| !(1..=64).contains(n)) || rect[2] < 1 || rect[3] < 1 {
            return None;
        }
        if !self.now().may_read() {
            return None;
        }
        let bytes = grab(rect, out.map(|n| n as i32))?;
        Some(
            bytes
                .as_chunks::<4>()
                .0
                .iter()
                .map(|p| u32::from_le_bytes([p[0], p[1], p[2], 0]))
                .collect(),
        )
    }
    /// The whole rectangle as BGRA bytes, one for one. It must lie on the screens. Same refusals.
    pub fn area(&mut self, rect: [i32; 4]) -> Option<Vec<u8>> {
        if !on_screens(rect, all_screens()) || !self.now().may_read() {
            return None;
        }
        grab(rect, [rect[2], rect[3]])
    }
}
/// The rectangle lies wholly on the desktop and is no larger than it.
fn on_screens([x, y, w, h]: [i32; 4], [sx, sy, sw, sh]: [i32; 4]) -> bool {
    w > 0
        && h > 0
        && x >= sx
        && y >= sy
        && i64::from(x) + i64::from(w) <= i64::from(sx) + i64::from(sw)
        && i64::from(y) + i64::from(h) <= i64::from(sy) + i64::from(sh)
}
/// The screen's `[x, y, w, h]` as `ow` x `oh` BGRA pixels, in memory only.
fn grab([x, y, w, h]: [i32; 4], [ow, oh]: [i32; 2]) -> Option<Vec<u8>> {
    use windows::Win32::Graphics::Gdi::*;
    let info = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: ow,
            biHeight: -oh,
            biPlanes: 1,
            biBitCount: 32,
            ..Default::default()
        },
        ..Default::default()
    };
    // SAFETY: an owned top-down 32-bit bitmap of `ow` x `oh` pixels, read only while it
    // lives; every handle taken here is given back on every way out.
    unsafe {
        let screen = GetDC(None);
        if screen.is_invalid() {
            return None;
        }
        let mem = CreateCompatibleDC(Some(screen));
        let mut bits = std::ptr::null_mut();
        let mut out = None;
        if !mem.is_invalid()
            && let Ok(bmp) =
                CreateDIBSection(Some(screen), &info, DIB_RGB_COLORS, &mut bits, None, 0)
        {
            let old = SelectObject(mem, bmp.into());
            if !old.is_invalid() {
                let copied = if (w, h) == (ow, oh) {
                    BitBlt(mem, 0, 0, w, h, Some(screen), x, y, SRCCOPY).is_ok()
                } else {
                    SetStretchBltMode(mem, HALFTONE);
                    let _ = SetBrushOrgEx(mem, 0, 0, None);
                    StretchBlt(mem, 0, 0, ow, oh, Some(screen), x, y, w, h, SRCCOPY).as_bool()
                };
                if !bits.is_null() && copied && GdiFlush().as_bool() {
                    let n = ow as usize * oh as usize * 4;
                    let px = std::slice::from_raw_parts_mut(bits.cast::<u8>(), n);
                    out = Some(px.to_vec());
                    // What was on the screen does not stay in the freed bitmap.
                    px.fill(0);
                }
                SelectObject(mem, old);
            }
            let _ = DeleteObject(bmp.into());
        }
        if !mem.is_invalid() {
            let _ = DeleteDC(mem);
        }
        ReleaseDC(None, screen);
        out
    }
}
#[test]
fn a_read_stays_on_the_screens_and_within_its_size() {
    let screens = [-100, 0, 2000, 1000];
    assert!(on_screens([-100, 0, 2000, 1000], screens));
    assert!(on_screens([50, 60, 10, 10], screens));
    for off in [
        [-101, 0, 10, 10],
        [0, 0, 1901, 10],
        [0, 995, 10, 6],
        [0, 0, 0, 10],
        [0, 0, i32::MAX, 1],
    ] {
        assert!(!on_screens(off, screens), "{off:?}");
    }
    // Refused by size before anything is asked or read.
    let mut eye = Eye::default();
    assert!(eye.picture([0, 0, 100, 100], [65, 1]).is_none());
    assert!(eye.picture([0, 0, 0, 100], [8, 8]).is_none());
    assert!(eye.read([0, 0], 0).is_none() && eye.read([0, 0], 65).is_none());
    assert!(eye.area([0, 0, -1, 4]).is_none());
}
/// How long the flash guard's look takes. It reads this screen (in memory, nothing kept).
#[test]
#[ignore = "reads the owner's screen: run by hand"]
fn one_whole_screen_look_timed() {
    let rect = screens();
    let mut eye = Eye::default();
    for _ in 0..3 {
        let start = std::time::Instant::now();
        let got = eye.picture(rect, [48, 30]).is_some();
        eprintln!("read={got} in {:?}", start.elapsed());
    }
}
#[test]
fn any_one_reason_stops_the_colour_pickers_read() {
    let clear = || Now {
        front: true,
        full: false,
        used: false,
        overlay: false,
        sharing: false,
        remote: false,
    };
    assert!(clear().may_read());
    for stop in [
        |n: &mut Now| n.front = false,
        |n: &mut Now| n.full = true,
        |n: &mut Now| n.used = true,
        |n: &mut Now| n.overlay = true,
        |n: &mut Now| n.sharing = true,
        |n: &mut Now| n.remote = true,
    ] {
        let mut n = clear();
        stop(&mut n);
        assert!(!n.may_read());
    }
}

/// The most entries of one folder that are looked at.
const LOOKED_AT: usize = 20_000;
/// What lies in `dir`, newest first, without hidden and system files. The names, times and kinds
/// come from the folder itself: no file is opened, so nothing of a cloud drive is downloaded.
/// It can wait long for a sleeping disk or a server: call it on a thread of its own.
pub fn inside(dir: &std::path::Path) -> std::io::Result<Vec<Hit>> {
    use std::os::windows::fs::MetadataExt;
    use windows::Win32::Storage::FileSystem::{FILE_ATTRIBUTE_HIDDEN, FILE_ATTRIBUTE_SYSTEM};
    let unseen = FILE_ATTRIBUTE_HIDDEN.0 | FILE_ATTRIBUTE_SYSTEM.0;
    let mut hits = vec![];
    for entry in std::fs::read_dir(dir)?.flatten().take(LOOKED_AT) {
        // (on Windows this is what the listing itself said)
        let Ok(about) = entry.metadata() else {
            continue;
        };
        if about.file_attributes() & unseen != 0 {
            continue;
        }
        let since = |t: std::time::SystemTime| t.duration_since(std::time::UNIX_EPOCH).ok();
        hits.push(Hit::Item {
            path: entry.path(),
            // (a junction is a folder too, though not `is_dir`)
            folder: about.file_attributes() & FILE_ATTRIBUTE_DIRECTORY.0 != 0,
            modified: (about.modified().ok().and_then(since)).map_or(0, |d| d.as_secs() as i64),
        });
    }
    newest_first(&mut hits);
    Ok(hits)
}
fn newest_first(hits: &mut [Hit]) {
    hits.sort_by_cached_key(|h| match h {
        Hit::Item { modified, .. } => (-modified, h.name().to_lowercase()),
        Hit::Page(..) => (0, String::new()),
    });
}
#[test]
fn a_folder_lists_its_newest_first_and_hides_what_windows_hides() {
    let dir = std::env::temp_dir().join(format!("glass-inside-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("Sub")).expect("a scratch folder");
    let at = |secs| std::time::UNIX_EPOCH + std::time::Duration::from_secs(secs);
    for (name, secs) in [("old.txt", 1_000_000), ("new.txt", 4_000_000_000)] {
        let file = std::fs::File::create(dir.join(name)).expect("a scratch file");
        file.set_modified(at(secs)).expect("its time");
    }
    std::fs::write(dir.join("hidden.txt"), "").expect("a scratch file");
    let hidden = HSTRING::from(dir.join("hidden.txt").as_path());
    // SAFETY: a scratch file of this test.
    unsafe {
        use windows::Win32::Storage::FileSystem::*;
        SetFileAttributesW(&hidden, FILE_ATTRIBUTE_HIDDEN).expect("hidden");
    }
    let found = inside(&dir).expect("listed");
    let names: Vec<_> = found.iter().map(Hit::name).collect();
    assert_eq!(names, ["new.txt", "Sub", "old.txt"]);
    let folders = |h: &&Hit| matches!(h, Hit::Item { folder: true, .. });
    assert_eq!(found.iter().filter(folders).count(), 1);
    assert!(inside(&dir.join("not there")).is_err());
    let _ = std::fs::remove_dir_all(dir);
}

/// All screens together (left, top, width, height), in pixels.
pub fn screens() -> [i32; 4] {
    use windows::Win32::UI::WindowsAndMessaging::{
        GetSystemMetrics, SM_CXVIRTUALSCREEN, SM_CYVIRTUALSCREEN, SM_XVIRTUALSCREEN,
        SM_YVIRTUALSCREEN,
    };
    [
        SM_XVIRTUALSCREEN,
        SM_YVIRTUALSCREEN,
        SM_CXVIRTUALSCREEN,
        SM_CYVIRTUALSCREEN,
    ]
    // SAFETY: a read-only query.
    .map(|m| unsafe { GetSystemMetrics(m) })
}
type Moved<'a> = &'a mut dyn FnMut();
/// The drag's own source. `live::drag_out` leaves it to the shell, which then draws its picture
/// under the pointer and tells nobody where that is.
#[windows::core::implement(windows::Win32::System::Ole::IDropSource, Agile = false)]
struct Hand {
    /// Emptied before `drag_copy` returns, so nothing borrowed is reached later.
    moved: std::rc::Rc<std::cell::Cell<Option<*mut (dyn FnMut() + 'static)>>>,
}
/// Whether the drag goes on: Esc or another button ends it, letting go drops.
fn goes_on(escape: bool, left: bool, others: bool) -> windows::core::HRESULT {
    use windows::Win32::Foundation::{DRAGDROP_S_CANCEL, DRAGDROP_S_DROP, S_OK};
    match (escape || others, left) {
        (true, _) => DRAGDROP_S_CANCEL,
        (_, false) => DRAGDROP_S_DROP,
        _ => S_OK,
    }
}
impl windows::Win32::System::Ole::IDropSource_Impl for Hand_Impl {
    fn QueryContinueDrag(
        &self,
        escape: windows::core::BOOL,
        keys: windows::Win32::System::SystemServices::MODIFIERKEYS_FLAGS,
    ) -> windows::core::HRESULT {
        use windows::Win32::System::SystemServices::{MK_LBUTTON, MK_MBUTTON, MK_RBUTTON};
        let down =
            |k: windows::Win32::System::SystemServices::MODIFIERKEYS_FLAGS| keys.0 & k.0 != 0;
        goes_on(
            escape.as_bool(),
            down(MK_LBUTTON),
            down(MK_RBUTTON) || down(MK_MBUTTON),
        )
    }
    fn GiveFeedback(&self, _: windows::Win32::System::Ole::DROPEFFECT) -> windows::core::HRESULT {
        // Taken out while it runs, so it is never entered twice.
        if let Some(moved) = self.moved.take() {
            // SAFETY: `drag_copy` is still on this thread's stack and holds the closure; it
            // empties the cell before it returns.
            unsafe { (*moved)() };
            self.moved.set(Some(moved));
        }
        windows::Win32::Foundation::DRAGDROP_S_USEDEFAULTCURSORS
    }
}
/// Drags `file` out of Glass; copies only. Blocks until it is let go; `moved` runs at the start
/// and after every move of the pointer. True: some app took it. False: cancelled, or nothing
/// there takes files, or the file is gone (`moved` never ran then).
// shortcut: a file on a server that is off holds this thread until Windows gives up; look the
// item up on a worker if that is ever felt.
pub fn drag_copy(file: &std::path::Path, moved: Moved) -> bool {
    use windows::Win32::{
        Foundation::DRAGDROP_S_DROP,
        System::Ole::{
            DROPEFFECT_COPY, DROPEFFECT_NONE, DoDragDrop, IDropSource, OleInitialize,
            OleUninitialize,
        },
        UI::Shell::{BHID_DataObject, IShellItem, SHCreateItemFromParsingName},
    };
    if !file.is_absolute() {
        return false;
    }
    // SAFETY: OLE scoped to this call; the shell's own data object for the item; copy only. The
    // closure's lifetime is only erased for the drag: the cell is emptied before this returns.
    unsafe {
        if OleInitialize(None).is_err() {
            return false;
        }
        let moved = std::mem::transmute::<*mut dyn FnMut(), *mut (dyn FnMut() + 'static)>(moved);
        let hook = std::rc::Rc::new(std::cell::Cell::new(Some(moved)));
        let source: IDropSource = Hand {
            moved: hook.clone(),
        }
        .into();
        let mut effect = DROPEFFECT_NONE;
        let dropped = SHCreateItemFromParsingName::<_, _, IShellItem>(&HSTRING::from(file), None)
            .and_then(|item| item.BindToHandler::<_, IDataObject>(None, &BHID_DataObject))
            .is_ok_and(|data| {
                DoDragDrop(&data, &source, DROPEFFECT_COPY, &mut effect) == DRAGDROP_S_DROP
            });
        hook.set(None);
        drop(source);
        OleUninitialize();
        dropped && effect != DROPEFFECT_NONE
    }
}
#[test]
fn a_drag_ends_with_the_button_and_esc_calls_it_off() {
    use windows::Win32::Foundation::{DRAGDROP_S_CANCEL, DRAGDROP_S_DROP, S_OK};
    assert_eq!(goes_on(false, true, false), S_OK);
    assert_eq!(goes_on(false, false, false), DRAGDROP_S_DROP);
    assert_eq!(goes_on(true, true, false), DRAGDROP_S_CANCEL);
    assert_eq!(goes_on(false, true, true), DRAGDROP_S_CANCEL);
    // Copy is all that is ever offered, and what is no full path is not dragged.
    let source = include_str!("search.rs");
    let drag = &source[source.find("pub fn drag_copy").expect("the drag")..];
    let drag = &drag[..drag.find("#[test]").expect("its end")];
    assert!(!drag.contains(concat!("DROPEFFECT_", "MOVE")));
    assert!(!drag.contains(concat!("DROPEFFECT_", "LINK")));
    assert!(!drag_copy(
        std::path::Path::new("notes.txt"),
        &mut || panic!("no drag")
    ));
}
