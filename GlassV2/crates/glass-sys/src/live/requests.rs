//! Requests from other Glass V2 processes to the bar's island (V1 Countdown / LapWatch started
//! from Spotlight or FRIDAY, V1 Confirmations with Undo) and the clipboard's "Copied" pill.
//! One message-only window on the live worker thread: WM_COPYDATA in, WM_CLIPBOARDUPDATE in.
//! Payloads are parsed strictly (any local process can send); nothing is logged.
use super::{CLIPBOARD, REQUESTS, Signal};
use crate::file_tools::clips;
use std::{
    path::PathBuf,
    sync::{Arc, Mutex},
};
use windows::{
    Win32::{
        Foundation::*,
        System::{
            DataExchange::*,
            Memory::{GlobalLock, GlobalSize, GlobalUnlock},
        },
        UI::{Shell::*, WindowsAndMessaging::*},
    },
    core::{PCWSTR, w},
};

const CLASS: PCWSTR = w!("GlassV2.Live");
const TIMER: usize = 1;
const STOPWATCH: usize = 2;
const CONFIRM: usize = 3;
const EYES: usize = 4;
const FOCUS: usize = 5;
/// V1's longest timer.
pub const MAX_TIMER: u32 = 24 * 3600;
const MAX_PAYLOAD: u32 = 1 << 20;

#[derive(Clone, Debug, PartialEq)]
pub enum Request {
    /// Start (or replace) the countdown, in seconds.
    Timer(u32),
    /// Start the stopwatch (or resume it when paused).
    Stopwatch,
    Confirm(Confirm),
    /// 20 minutes at the screen: a short "look far away" pill, or nothing in a call, a game or Focus.
    EyeBreak,
    /// "focus 25": a countdown of this many seconds with notifications quiet.
    Focus(u32),
}
/// V1 `Confirmations.Show`: what just happened, merged with the same kind while it shows.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Confirm {
    /// "trash" (files to the Recycle Bin), "shot" (a screenshot to it), "copied" / "moved"
    /// (files to the desktop).
    pub what: String,
    /// Process-local only. Never reconstructed from window messages.
    pub paste: Option<PasteUndo>,
    pub count: u32,
    /// Trash only: the paths that went in, put back by Undo.
    pub undo: Vec<PathBuf>,
    /// When the trash action started (FILETIME, UTC): only its own bin records come back.
    pub since: i64,
}
type Action = Box<dyn FnOnce() + Send>;
#[derive(Clone)]
pub struct PasteUndo(Arc<Mutex<Option<Action>>>);
impl std::fmt::Debug for PasteUndo {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("PasteUndo")
    }
}
impl PartialEq for PasteUndo {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}
impl PasteUndo {
    pub fn new(undo: impl FnOnce() + Send + 'static) -> Self {
        Self(Arc::new(Mutex::new(Some(Box::new(undo)))))
    }
    pub fn run(self) {
        if let Ok(mut slot) = self.0.lock()
            && let Some(action) = slot.take()
        {
            let _ = std::thread::Builder::new().spawn(action);
        }
    }
}
/// The desktop worker and island share the same process. A paste capability never crosses IPC.
pub fn confirm_paste(cut: bool, count: u32, undo: impl FnOnce() + Send + 'static) -> bool {
    enqueue(Request::Confirm(Confirm {
        what: if cut { "moved" } else { "copied" }.into(),
        count,
        paste: Some(PasteUndo::new(undo)),
        ..Default::default()
    }))
}
const KINDS: [&str; 4] = ["trash", "shot", "copied", "moved"];

/// V1 `Countdown.Parse`: "timer 10 min", "timer for 1h 30m", "timer 90s", "timer 5" (a bare
/// number is minutes). None if it isn't a timer request or is over 24 h.
pub fn parse_timer(q: &str) -> Option<u32> {
    let q = q.trim().to_lowercase();
    let rest = q.strip_prefix("timer")?;
    if !rest.starts_with(char::is_whitespace) {
        return None;
    }
    let rest = rest.trim_start();
    let rest = rest.strip_prefix("for ").unwrap_or(rest);
    let mut secs = 0u64;
    let mut chars = rest.chars().peekable();
    let mut any = false;
    loop {
        while chars.next_if(|c| c.is_whitespace()).is_some() {}
        if chars.peek().is_none() {
            break;
        }
        let mut n = String::new();
        while let Some(d) = chars.next_if(char::is_ascii_digit) {
            n.push(d);
        }
        let n: u64 = n.parse().ok()?;
        while chars.next_if(|c| c.is_whitespace()).is_some() {}
        let mut unit = String::new();
        while let Some(c) = chars.next_if(char::is_ascii_alphabetic) {
            unit.push(c);
        }
        let scale = match unit.as_str() {
            "h" | "hr" | "hrs" | "hour" | "hours" => 3600,
            "" | "m" | "min" | "mins" | "minute" | "minutes" => 60,
            "s" | "sec" | "secs" | "second" | "seconds" => 1,
            _ => return None,
        };
        secs = secs.saturating_add(n.saturating_mul(scale));
        any = true;
    }
    (any && secs > 0 && secs <= u64::from(MAX_TIMER)).then_some(secs as u32)
}

fn encode(r: &Request) -> (usize, String) {
    match r {
        Request::Timer(s) => (TIMER, s.to_string()),
        Request::Stopwatch => (STOPWATCH, String::new()),
        Request::EyeBreak => (EYES, String::new()),
        Request::Focus(s) => (FOCUS, s.to_string()),
        Request::Confirm(c) => {
            let mut t = format!("{}\n{}\n{}", c.what, c.count, c.since);
            for p in &c.undo {
                t.push('\n');
                t.push_str(&p.to_string_lossy());
            }
            (CONFIRM, t)
        }
    }
}
fn decode(kind: usize, text: &str) -> Option<Request> {
    match kind {
        TIMER => {
            let s: u32 = text.parse().ok()?;
            (1..=MAX_TIMER).contains(&s).then_some(Request::Timer(s))
        }
        STOPWATCH if text.is_empty() => Some(Request::Stopwatch),
        EYES if text.is_empty() => Some(Request::EyeBreak),
        FOCUS => {
            let s: u32 = text.parse().ok()?;
            (1..=MAX_TIMER).contains(&s).then_some(Request::Focus(s))
        }
        CONFIRM => {
            let mut lines = text.split('\n');
            let what = lines.next()?;
            if !KINDS.contains(&what) {
                return None;
            }
            let count: u32 = lines.next()?.parse().ok()?;
            let since: i64 = lines.next()?.parse().ok()?;
            let undo: Vec<PathBuf> = lines.take(4097).map(PathBuf::from).collect();
            // Undo only puts back absolute paths, and only for the trash kinds.
            if !(1..=100_000).contains(&count)
                || since < 0
                || undo.len() > 4096
                || (!undo.is_empty() && (since == 0 || undo.len() != count as usize))
                || undo.iter().any(|p| !p.is_absolute())
                || (!undo.is_empty() && !what.ends_with("trash") && what != "shot")
            {
                return None;
            }
            Some(Request::Confirm(Confirm {
                paste: None,
                what: what.into(),
                count,
                undo,
                since,
            }))
        }
        _ => None,
    }
}

/// Sends `r` to the island (the bar's live worker). False when no island runs or it is hung.
pub fn send(r: &Request) -> bool {
    let (kind, text) = encode(r);
    let bytes = text.into_bytes();
    // SAFETY: a message-only window found by class; the data outlives the synchronous send.
    unsafe {
        let Ok(to) = FindWindowExW(Some(HWND_MESSAGE), None, CLASS, None) else {
            return false;
        };
        let data = COPYDATASTRUCT {
            dwData: kind,
            cbData: bytes.len() as u32,
            lpData: bytes.as_ptr() as *mut _,
        };
        let mut answer = 0usize;
        SendMessageTimeoutW(
            to,
            WM_COPYDATA,
            WPARAM(0),
            LPARAM(&data as *const _ as isize),
            SMTO_ABORTIFHUNG,
            500,
            Some(&mut answer),
        )
        .0 != 0
            && answer == 1
    }
}
/// A countdown started from Spotlight / FRIDAY ("timer 10 min": see [`parse_timer`]).
pub fn start_timer(seconds: u32) -> bool {
    send(&Request::Timer(seconds))
}
pub fn start_stopwatch() -> bool {
    send(&Request::Stopwatch)
}
/// Spotlight's "focus 25".
pub fn start_focus(seconds: u32) -> bool {
    send(&Request::Focus(seconds))
}
/// Settings > Notifications "Eye breaks".
pub fn eye_break() -> bool {
    send(&Request::EyeBreak)
}
/// V1 `Confirmations.Show`: e.g. `confirm("trash", n, paths, since)` after files went to the
/// Recycle Bin (`since`: [`filetime_now`] taken just before), or ("copied", n, vec![], 0).
pub fn confirm(what: &str, count: u32, undo: Vec<PathBuf>, since: i64) -> bool {
    send(&Request::Confirm(Confirm {
        paste: None,
        what: what.into(),
        count,
        undo,
        since,
    }))
}
/// V1's timer chime: Windows' Alarm01, else the exclamation sound. Played asynchronously.
pub fn chime() {
    use windows::Win32::Media::Audio::*;
    let file = std::env::var_os("WINDIR")
        .map(|w| PathBuf::from(w).join(r"Media\Alarm01.wav"))
        .filter(|f| f.is_file());
    // SAFETY: a NUL-ended path that outlives the call (SND_ASYNC copies what it needs).
    let played = file.is_some_and(|f| unsafe {
        PlaySoundW(
            &windows::core::HSTRING::from(f.as_os_str()),
            None,
            SND_FILENAME | SND_ASYNC | SND_NODEFAULT,
        )
        .as_bool()
    });
    if !played {
        // SAFETY: a static sound alias name.
        let _ = unsafe { PlaySoundW(w!("SystemExclamation"), None, SND_ALIAS | SND_ASYNC) };
    }
}
/// Now as a FILETIME (UTC 100 ns ticks), the Recycle Bin's clock.
pub fn filetime_now() -> i64 {
    // SAFETY: no arguments.
    let t = unsafe { windows::Win32::System::SystemInformation::GetSystemTimeAsFileTime() };
    (i64::from(t.dwHighDateTime) << 32) | i64::from(t.dwLowDateTime)
}

fn enqueue(r: Request) -> bool {
    if let Ok(mut inbox) = INBOX.lock()
        && let Some((signal, list)) = inbox.as_mut()
        && list.len() < 64
    {
        list.push(r);
        signal.mark(REQUESTS);
        return true;
    }
    false
}
static INBOX: Mutex<Option<(Arc<Signal>, Vec<Request>)>> = Mutex::new(None);
pub(super) fn take() -> Vec<Request> {
    INBOX
        .lock()
        .ok()
        .and_then(|mut i| i.as_mut().map(|(_, l)| std::mem::take(l)))
        .unwrap_or_default()
}

unsafe extern "system" fn proc(h: HWND, m: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    match m {
        WM_COPYDATA => {
            // SAFETY: WM_COPYDATA's lParam is a COPYDATASTRUCT valid for this call; the size is
            // bounded before the bytes are read.
            let request = unsafe {
                let d = &*(l.0 as *const COPYDATASTRUCT);
                if d.cbData > MAX_PAYLOAD || (d.cbData > 0 && d.lpData.is_null()) {
                    None
                } else {
                    let bytes = if d.cbData == 0 {
                        &[][..]
                    } else {
                        std::slice::from_raw_parts(d.lpData as *const u8, d.cbData as usize)
                    };
                    std::str::from_utf8(bytes)
                        .ok()
                        .and_then(|t| decode(d.dwData, t))
                }
            };
            let Some(r) = request else {
                return LRESULT(0);
            };
            LRESULT(isize::from(enqueue(r)))
        }
        WM_CLIPBOARDUPDATE => {
            if let Ok(inbox) = INBOX.lock()
                && let Some((signal, _)) = inbox.as_ref()
            {
                signal.mark(CLIPBOARD)
            }
            LRESULT(0)
        }
        // SAFETY: everything else gets the default handling for our own window.
        _ => unsafe { DefWindowProcW(h, m, w, l) },
    }
}

/// The worker's window (made on the worker thread, which pumps its messages).
pub(super) struct Window(HWND);
impl Window {
    pub(super) fn new(signal: Arc<Signal>) -> Option<Self> {
        if let Ok(mut inbox) = INBOX.lock() {
            *inbox = Some((signal, vec![]))
        }
        // SAFETY: a message-only window owned by this thread, destroyed in Drop.
        unsafe {
            let _ = RegisterClassW(&WNDCLASSW {
                lpfnWndProc: Some(proc),
                lpszClassName: CLASS,
                ..Default::default()
            });
            let h = CreateWindowExW(
                WINDOW_EX_STYLE::default(),
                CLASS,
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
            )
            .ok()?;
            // A shell started elevated still takes requests from Spotlight's normal rights.
            let _ = ChangeWindowMessageFilterEx(h, WM_COPYDATA, MSGFLT_ALLOW, None);
            let _ = AddClipboardFormatListener(h);
            Some(Self(h))
        }
    }
    /// V1 `NowBar.Copied`: "Image", "“the first line”" (24 characters), "3 files", or None
    /// when nothing showable was copied or the copier asked not to be watched (password
    /// managers). Shown only, never logged. The same visit feeds the clipboard history
    /// (file_tools::clips, when it is on); Glass's own copies count for neither.
    pub(super) fn copied(&self) -> Option<String> {
        if crate::selection::own_copy() {
            return None;
        }
        // SAFETY: the clipboard is opened by this window, read with bounds and closed.
        unsafe {
            let format = |name: PCWSTR| {
                let f = RegisterClipboardFormatW(name);
                f != 0 && IsClipboardFormatAvailable(f).is_ok()
            };
            if format(w!("ExcludeClipboardContentFromMonitorProcessing"))
                || format(w!("Clipboard Viewer Ignore"))
                // File tools' "Copy text": its own pill gives the count, never the words.
                || format(crate::file_tools::PICTURE_TEXT)
            {
                return None;
            }
            let has = |f: u32| IsClipboardFormatAvailable(f).is_ok();
            let (text, image, files) = (has(13), has(8) || has(2) || has(17), has(15));
            if !(text || image || files) {
                return None;
            }
            let mut open = false;
            for _ in 0..4 {
                if OpenClipboard(Some(self.0)).is_ok() {
                    open = true;
                    break;
                }
                std::thread::sleep(std::time::Duration::from_millis(25));
            }
            if !open {
                return None;
            }
            let history = RegisterClipboardFormatW(w!("CanIncludeInClipboardHistory"));
            let refused = history != 0
                && IsClipboardFormatAvailable(history).is_ok()
                && GetClipboardData(history).ok().is_none_or(|h| {
                    let g = HGLOBAL(h.0);
                    let p = GlobalLock(g) as *const u32;
                    let no = p.is_null() || GlobalSize(g) < 4 || p.read_unaligned() == 0;
                    let _ = GlobalUnlock(g);
                    no
                });
            let preview = if refused {
                None
            } else if image && !text {
                Some("Image".into())
            } else if text {
                GetClipboardData(13).ok().map(|h| {
                    let g = HGLOBAL(h.0);
                    let p = GlobalLock(g) as *const u16;
                    // Bounded by the block's size, and by the first line (V1 read the whole text).
                    let max = GlobalSize(g) / 2;
                    let mut line = vec![];
                    if !p.is_null() {
                        for i in 0..max.min(4096) {
                            let c = *p.add(i);
                            if c == 0 || (c == 10 || c == 13) && !line.is_empty() {
                                break;
                            }
                            if c != 10 && c != 13 {
                                line.push(c);
                            }
                        }
                    }
                    let _ = GlobalUnlock(g);
                    preview_text(&String::from_utf16_lossy(&line))
                })
            } else {
                GetClipboardData(15).ok().map(|h| {
                    let n = DragQueryFileW(HDROP(h.0), u32::MAX, None);
                    if n == 1 {
                        "1 file".into()
                    } else {
                        format!("{n} files")
                    }
                })
            };
            let kept = if refused { None } else { clips::grab() };
            let _ = CloseClipboard();
            if let Some(raw) = kept {
                clips::keep(raw);
            }
            preview
        }
    }
}
fn preview_text(line: &str) -> String {
    let t = line.trim();
    if t.is_empty() {
        "Text".into()
    } else {
        format!("\u{201c}{}\u{201d}", super::short(t, 24))
    }
}
impl Drop for Window {
    fn drop(&mut self) {
        // SAFETY: our own window, on its thread.
        unsafe {
            let _ = RemoveClipboardFormatListener(self.0);
            let _ = DestroyWindow(self.0);
        }
        if let Ok(mut inbox) = INBOX.lock() {
            *inbox = None
        }
    }
}

/// V1 `Confirmations.Untrash`, run on its own thread: each path's newest Recycle Bin record
/// made by this trash action (`since`) goes back to that path, unless something is there now.
/// A big folder may still be on its way into the bin: waited for up to 10 s.
pub fn restore(paths: Vec<PathBuf>, since: i64) {
    std::thread::spawn(move || {
        let Some(sid) = user_sid() else {
            return;
        };
        let until = std::time::Instant::now() + std::time::Duration::from_secs(10);
        // One table a drive's bin.
        let mut tables = std::collections::HashMap::<PathBuf, Bin>::new();
        for path in paths.into_iter().filter(|p| p.is_absolute()) {
            let Some(root) = path.ancestors().last() else {
                continue;
            };
            let bin = root.join("$Recycle.Bin").join(&sid);
            let best = loop {
                let there = path.exists();
                let best = (!there && bin.is_dir())
                    .then(|| {
                        let table = tables.entry(bin.clone()).or_default();
                        find(table, &path, || index(&bin, since))
                    })
                    .flatten();
                if best.is_some() || std::time::Instant::now() > until || (!there && since == 0) {
                    break best;
                }
                std::thread::sleep(std::time::Duration::from_millis(250));
            };
            let Some(info) = best else {
                continue;
            };
            let Some(name) = info.file_name().and_then(|n| n.to_str()) else {
                continue;
            };
            let data = bin.join(format!("$R{}", &name[2..]));
            // In use, or the bin changed meanwhile: left in the bin.
            if restore_without_replacing(&data, &path) {
                let _ = std::fs::remove_file(&info);
            }
        }
    });
}
// The destination can be recreated after the bin scan. MoveFileW fails
// atomically on collision, including for a file created during the scan.
pub fn restore_without_replacing(data: &std::path::Path, path: &std::path::Path) -> bool {
    use windows::{Win32::Storage::FileSystem::MoveFileW, core::HSTRING};
    // SAFETY: both owned path buffers live through the synchronous call.
    unsafe {
        MoveFileW(
            &HSTRING::from(data.as_os_str()),
            &HSTRING::from(path.as_os_str()),
        )
        .is_ok()
    }
}
/// The bin's newest record of this action for each original path (lower case).
type Bin = std::collections::HashMap<String, (i64, PathBuf)>;
/// `path`'s record, from the table read once; the bin is read again only for a path not in it.
fn find(table: &mut Bin, path: &std::path::Path, scan: impl FnOnce() -> Bin) -> Option<PathBuf> {
    let key = path.to_string_lossy().to_ascii_lowercase();
    if !table.contains_key(&key) {
        *table = scan();
    }
    table.get(&key).map(|r| r.1.clone())
}
fn index(bin: &std::path::Path, since: i64) -> Bin {
    let mut table = Bin::new();
    for e in std::fs::read_dir(bin).into_iter().flatten().flatten() {
        let name = e.file_name();
        if !name.to_string_lossy().starts_with("$I") {
            continue;
        }
        let Ok(bytes) = std::fs::read(e.path()) else {
            continue;
        };
        if let Some((original, when)) = record(&bytes)
            && fresh(when, since)
        {
            let key = original.to_ascii_lowercase();
            if table.get(&key).is_none_or(|b| when > b.0) {
                table.insert(key, (when, e.path()));
            }
        }
    }
    table
}
/// A record belongs to this trash action when it is no older than its start (2 s of slack).
fn fresh(when: i64, since: i64) -> bool {
    since == 0 || when >= since - 20_000_000
}
/// A `$I` record: version 2 (size, deletion time, name length, the path) or version 1
/// (Vista to 8: a fixed 260 characters). (original path, deletion FILETIME).
fn record(b: &[u8]) -> Option<(String, i64)> {
    let num = |at: usize| Some(i64::from_le_bytes(b.get(at..at + 8)?.try_into().ok()?));
    let version = num(0)?;
    let when = num(16)?;
    let utf16 = |bytes: &[u8]| {
        let u: Vec<u16> = bytes
            .as_chunks::<2>()
            .0
            .iter()
            .map(|c| u16::from_le_bytes(*c))
            .take_while(|&c| c != 0)
            .collect();
        String::from_utf16_lossy(&u)
    };
    let original = match version {
        2 => {
            let chars = i32::from_le_bytes(b.get(24..28)?.try_into().ok()?);
            let end = 28usize.checked_add(usize::try_from(chars).ok()?.checked_mul(2)?)?;
            utf16(b.get(28..end)?)
        }
        1 => utf16(b.get(24..24 + 520)?),
        _ => return None,
    };
    (!original.is_empty()).then_some((original, when))
}
fn user_sid() -> Option<String> {
    use windows::Win32::{
        Security::{Authorization::ConvertSidToStringSidW, *},
        System::Threading::*,
    };
    // SAFETY: this process's token, read into a sized buffer; the SID string is freed.
    unsafe {
        let mut token = HANDLE::default();
        OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token).ok()?;
        let mut need = 0;
        let _ = GetTokenInformation(token, TokenUser, None, 0, &mut need);
        let mut buf = vec![0u8; need as usize];
        let ok = GetTokenInformation(
            token,
            TokenUser,
            Some(buf.as_mut_ptr().cast()),
            need,
            &mut need,
        );
        let _ = CloseHandle(token);
        ok.ok()?;
        let user = &*(buf.as_ptr() as *const TOKEN_USER);
        let mut s = windows::core::PWSTR::null();
        ConvertSidToStringSidW(user.User.Sid, &mut s).ok()?;
        let text = s.to_string().ok();
        let _ = LocalFree(Some(HLOCAL(s.0.cast())));
        text
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn undo_reads_the_bin_once_for_many_files() {
        let scans = std::cell::Cell::new(0);
        let scan = || {
            scans.set(scans.get() + 1);
            Bin::from([
                (r"c:\a.txt".to_string(), (1, PathBuf::from("$IA"))),
                (r"c:\b.txt".to_string(), (1, PathBuf::from("$IB"))),
            ])
        };
        let mut table = Bin::new();
        let mut at = |p: &str| find(&mut table, std::path::Path::new(p), scan);
        assert_eq!(at(r"C:\A.txt"), Some("$IA".into()));
        assert_eq!(at(r"C:\b.txt"), Some("$IB".into()));
        assert_eq!(scans.get(), 1);
        assert_eq!(at(r"C:\late.txt"), None);
        assert_eq!(scans.get(), 2, "a missing one looks again");
    }
    #[test]
    fn timer_words_like_v1() {
        assert_eq!(parse_timer("timer 10 min"), Some(600));
        assert_eq!(parse_timer("timer 1h 30m"), Some(5400));
        assert_eq!(parse_timer("Timer for 90s"), Some(90));
        assert_eq!(parse_timer("timer 5"), Some(300));
        assert_eq!(parse_timer("timer 2 hours 5 seconds"), Some(7205));
        assert_eq!(parse_timer("timers"), None);
        assert_eq!(parse_timer("timer"), None);
        assert_eq!(parse_timer("timer 0"), None);
        assert_eq!(parse_timer("timer 25h"), None, "over a day");
        assert_eq!(parse_timer("timer 10 lightyears"), None);
        assert_eq!(parse_timer("chrome"), None);
        assert_eq!(parse_timer("timer 99999999999999999999"), None);
    }
    #[test]
    fn paste_undo_runs_once_across_concurrent_clones() {
        let (tx, rx) = std::sync::mpsc::channel();
        let action = PasteUndo::new(move || tx.send(()).expect("receiver remains live"));
        std::thread::scope(|scope| {
            let second = action.clone();
            scope.spawn(move || second.run());
            action.run();
        });
        assert_eq!(rx.recv_timeout(std::time::Duration::from_secs(3)), Ok(()));
        assert_eq!(
            rx.recv_timeout(std::time::Duration::from_secs(3)),
            Err(std::sync::mpsc::RecvTimeoutError::Disconnected)
        );
    }
    #[test]
    fn paste_undo_never_round_trips_through_ipc() {
        let c = Request::Confirm(Confirm {
            what: "copied".into(),
            count: 1,
            paste: Some(PasteUndo::new(|| {})),
            ..Default::default()
        });
        let (kind, text) = encode(&c);
        assert!(matches!(
            decode(kind, &text),
            Some(Request::Confirm(Confirm { paste: None, .. }))
        ));
        assert!(decode(kind, "copied\n1\n123\nC:\\a").is_none());
    }
    #[test]
    fn restore_keeps_recreated_file_and_original() -> std::io::Result<()> {
        let test = std::env::temp_dir().join(format!(
            "glass-restore-{}-{}",
            std::process::id(),
            filetime_now()
        ));
        std::fs::create_dir(&test)?;
        let original = test.join("original");
        let dest = test.join("replacement");
        std::fs::write(&original, b"before")?;
        std::fs::write(&dest, b"after")?;
        assert!(!restore_without_replacing(&original, &dest));
        assert_eq!(std::fs::read(&dest)?, b"after");
        assert!(restore_without_replacing(&original, &test.join("free")));
        assert_eq!(std::fs::read(test.join("free"))?, b"before");
        std::fs::remove_dir_all(test)
    }
    #[test]
    fn requests_round_trip_and_bad_ones_are_dropped() {
        let confirm = Request::Confirm(Confirm {
            paste: None,
            what: "trash".into(),
            count: 2,
            undo: vec![PathBuf::from(r"C:\a\b.txt"), PathBuf::from(r"D:\c")],
            since: 133_000_000_000_000_000,
        });
        for r in [
            Request::Timer(600),
            Request::Stopwatch,
            Request::EyeBreak,
            Request::Focus(1500),
            confirm,
        ] {
            let (kind, text) = encode(&r);
            assert_eq!(decode(kind, &text), Some(r));
        }
        assert_eq!(decode(TIMER, "0"), None);
        assert_eq!(decode(TIMER, &(MAX_TIMER + 1).to_string()), None);
        assert_eq!(decode(STOPWATCH, "x"), None);
        assert_eq!(decode(EYES, "x"), None);
        assert_eq!(decode(FOCUS, "0"), None);
        assert_eq!(decode(9, ""), None);
        assert_eq!(decode(CONFIRM, "format\n1\n0"), None, "unknown kind");
        assert_eq!(decode(CONFIRM, "trash\n1\n0\nrelative.txt"), None);
        assert_eq!(
            decode(CONFIRM, "copied\n1\n0\nC:\\x"),
            None,
            "no Undo there"
        );
        assert_eq!(decode(CONFIRM, "trash\n0\n0"), None);
        assert_eq!(decode(CONFIRM, "trash\n1\n-1\nC:\\file"), None);
        assert_eq!(decode(CONFIRM, "trash\n2\n1\nC:\\file"), None);
        assert!(decode(CONFIRM, "copied\n3\n0").is_some());
    }
    #[test]
    fn recycle_records_v1_and_v2() {
        let path = r"C:\Users\x\Desktop\a.txt";
        let wide: Vec<u8> = path
            .encode_utf16()
            .chain([0])
            .flat_map(u16::to_le_bytes)
            .collect();
        let mut v2 = vec![];
        v2.extend(2i64.to_le_bytes());
        v2.extend(10i64.to_le_bytes());
        v2.extend(777i64.to_le_bytes());
        v2.extend(((wide.len() / 2) as i32).to_le_bytes());
        v2.extend(&wide);
        assert_eq!(record(&v2), Some((path.into(), 777)));
        let mut v1 = vec![];
        v1.extend(1i64.to_le_bytes());
        v1.extend(10i64.to_le_bytes());
        v1.extend(5i64.to_le_bytes());
        let mut fixed = wide.clone();
        fixed.resize(520, 0);
        v1.extend(fixed);
        assert_eq!(record(&v1), Some((path.into(), 5)));
        assert_eq!(record(&v2[..30]), None, "cut short");
        let mut bad = v2.clone();
        bad[24..28].copy_from_slice(&i32::MAX.to_le_bytes());
        assert_eq!(record(&bad), None);
        assert!(fresh(100, 0));
        assert!(fresh(5_000_000, 20_000_000), "2 s of clock slack");
        assert!(!fresh(1, 30_000_000));
    }
    #[test]
    fn copied_previews() {
        assert_eq!(preview_text("  "), "Text");
        assert_eq!(preview_text("hello"), "\u{201c}hello\u{201d}");
        assert_eq!(
            preview_text("a very long first line of copied text here"),
            "\u{201c}a very long first line \u{2026}\u{201d}"
        );
    }
}
