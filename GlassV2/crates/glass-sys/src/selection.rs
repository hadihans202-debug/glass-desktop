//! The selected words of the app in front, for the selected-text pill. Windows' accessibility
//! reader first; only where an app has none, one copy that is put straight back. Everything stays
//! in memory and nothing here is logged.
use std::time::{Duration, Instant};
use windows::{
    Win32::{
        Foundation::{CloseHandle, HGLOBAL},
        System::{Com::*, DataExchange::*, Memory::*, Ole::CF_UNICODETEXT, Threading::*},
        UI::{Accessibility::*, Input::KeyboardAndMouse::*, WindowsAndMessaging::*},
    },
    core::{PCWSTR, PWSTR, Result, w},
};

/// The most that is read of a selection, in UTF-16 units.
const LETTERS: i32 = 4000;
/// The most clipboard that is kept to be put back.
const KEPT: usize = 32 << 20;

/// What [`read`] found. No `Debug`: the words are the owner's.
#[derive(PartialEq, Eq)]
pub enum Selected {
    Words(String),
    /// "Select some text first".
    Nothing,
    /// A password field: never touched.
    Password,
    /// The app gives its words to no reader and a copy is not safe here ("This app hides its
    /// text. Copy it, then use Spotlight").
    Hidden,
    /// The app runs as administrator and gave its words to no reader: a copy key would be
    /// dropped by Windows.
    Admin,
}

/// The reader's answer stands when it has the words or met a password; else a window that takes
/// no keys is [`Selected::Admin`]. None: the copy way. `takes_input` is asked only when needed.
fn choose(answer: Option<Selected>, takes_input: impl FnOnce() -> bool) -> Option<Selected> {
    match answer {
        Some(Selected::Words(_) | Selected::Password) => answer,
        _ if !takes_input() => Some(Selected::Admin),
        _ => answer,
    }
}

/// The selection of the focused window. Waits on the app (about 1.5 s at most): call it on a
/// worker, and before the pill takes anything over.
pub fn read() -> Selected {
    if cfg!(test) {
        // Tests never read the owner's screen or clipboard.
        return Selected::Nothing;
    }
    // SAFETY: balanced below when it succeeds.
    let com = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) }.is_ok();
    let answer = accessible();
    if com {
        // SAFETY: every interface is gone with `accessible`.
        unsafe { CoUninitialize() };
    }
    let takes = || crate::desktop::takes_input(crate::desktop::front_window());
    match choose(answer.ok().flatten(), takes) {
        Some(answer) => answer,
        // No text pattern (or no answer): the copy way, unless the front must not get keys.
        None => {
            let (class, exe) = front();
            if may_press(&class, &exe) {
                copied()
            } else {
                Selected::Hidden
            }
        }
    }
}
/// None: the focused element has no text pattern.
fn accessible() -> Result<Option<Selected>> {
    // SAFETY: a COM apartment of this thread; finite provider timeouts.
    unsafe {
        let ui: IUIAutomation2 = CoCreateInstance(&CUIAutomation8, None, CLSCTX_INPROC_SERVER)?;
        ui.SetConnectionTimeout(250)?;
        ui.SetTransactionTimeout(250)?;
        let focused = ui.GetFocusedElement()?;
        if focused.CurrentIsPassword()?.as_bool() {
            return Ok(Some(Selected::Password));
        }
        let Ok(text) = focused.GetCurrentPatternAs::<IUIAutomationTextPattern>(UIA_TextPatternId)
        else {
            return Ok(None);
        };
        let ranges = text.GetSelection()?;
        let mut words = String::new();
        for i in 0..ranges.Length()?.min(8) {
            let room = LETTERS - words.encode_utf16().count() as i32;
            if room <= 0 {
                break;
            }
            words.push_str(&ranges.GetElement(i)?.GetText(room)?.to_string());
        }
        Ok(Some(found(words)))
    }
}
fn found(words: String) -> Selected {
    if words.trim().is_empty() {
        Selected::Nothing
    } else {
        Selected::Words(words)
    }
}

/// The front window's class and program file name, in small letters.
fn front() -> (String, String) {
    // SAFETY: read-only queries of the front window; the process handle is closed here.
    unsafe {
        let hwnd = GetForegroundWindow();
        let mut class = [0u16; 128];
        let n = GetClassNameW(hwnd, &mut class) as usize;
        let mut pid = 0;
        GetWindowThreadProcessId(hwnd, Some(&mut pid));
        let mut exe = String::new();
        if let Ok(process) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) {
            let mut path = [0u16; 1024];
            let mut len = path.len() as u32;
            if QueryFullProcessImageNameW(
                process,
                PROCESS_NAME_WIN32,
                PWSTR(path.as_mut_ptr()),
                &mut len,
            )
            .is_ok()
            {
                let path = String::from_utf16_lossy(&path[..len as usize]);
                exe = path.rsplit('\\').next().unwrap_or_default().into();
            }
            let _ = CloseHandle(process);
        }
        (
            String::from_utf16_lossy(&class[..n]).to_ascii_lowercase(),
            exe.to_ascii_lowercase(),
        )
    }
}
/// A terminal is never sent a key: a copy key can stop the program that runs in it. An unknown
/// front is not sent one either.
fn may_press(class: &str, exe: &str) -> bool {
    const CLASSES: [&str; 5] = [
        "cascadia_hosting_window_class",
        "consolewindowclass",
        "putty",
        "mintty",
        "virtualconsoleclass",
    ];
    const PROGRAMS: [&str; 10] = [
        "windowsterminal.exe",
        "conhost.exe",
        "openconsole.exe",
        "putty.exe",
        "mintty.exe",
        "wezterm-gui.exe",
        "alacritty.exe",
        "hyper.exe",
        "tabby.exe",
        "conemu64.exe",
    ];
    !exe.is_empty() && !CLASSES.contains(&class) && !PROGRAMS.contains(&exe)
}

/// The clipboard, open for this thread.
struct Board;
impl Board {
    fn open() -> Option<Self> {
        for _ in 0..10 {
            // SAFETY: closed by the drop.
            if unsafe { OpenClipboard(None) }.is_ok() {
                return Some(Board);
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        None
    }
}
impl Drop for Board {
    fn drop(&mut self) {
        // SAFETY: opened by this thread.
        unsafe {
            let _ = CloseClipboard();
        }
    }
}
fn named(name: PCWSTR) -> u32 {
    // SAFETY: a terminated literal.
    unsafe { RegisterClipboardFormatW(name) }
}
/// The copy way is not used at all while the clipboard says "not for watchers": `history` is the
/// value of CanIncludeInClipboardHistory when that format is there. `ours`: we put this clipboard
/// back ourselves, so that 0 is our own and not the app's.
fn private(monitor: bool, ignore: bool, history: Option<u32>, ours: bool) -> bool {
    monitor || ignore || (history == Some(0) && !ours)
}
/// Marks a clipboard that [`put_back`] wrote.
const PUT_BACK: PCWSTR = w!("GlassV2.PutBack");
/// Whether one format can be kept and put back: `Some(true)` keep it, `Some(false)` leave it
/// (Windows makes it again from the DIB), None: the clipboard cannot be kept.
fn keepable(format: u32, has_dib: bool) -> Option<bool> {
    match format {
        // Bitmap and palette.
        2 | 9 => has_dib.then_some(false),
        // Metafiles, owner-drawn, display, private and GDI-object handles.
        3 | 14 | 0x80..=0x8f | 0x200..=0x3ff => None,
        _ => Some(true),
    }
}
/// # Safety
/// The clipboard is open on this thread.
unsafe fn bytes(format: u32) -> Option<Vec<u8>> {
    // SAFETY: the caller has the clipboard open; the block is only borrowed and read inside its
    // size.
    unsafe {
        let block = HGLOBAL(GetClipboardData(format).ok()?.0);
        let size = GlobalSize(block);
        if size > KEPT {
            return None;
        }
        let from = GlobalLock(block).cast::<u8>();
        if from.is_null() {
            return None;
        }
        let out = std::slice::from_raw_parts(from, size).to_vec();
        let _ = GlobalUnlock(block);
        Some(out)
    }
}
type Contents = Vec<(u32, Vec<u8>)>;
/// Everything on the clipboard. None: it must not or cannot be kept, so nothing is pressed.
fn keep() -> Option<Contents> {
    let _board = Board::open()?;
    // SAFETY: the clipboard is open; every block is only borrowed.
    unsafe {
        let history = named(w!("CanIncludeInClipboardHistory"));
        let history = IsClipboardFormatAvailable(history).is_ok().then(|| {
            bytes(history)
                .and_then(|b| {
                    b.get(..4)
                        .map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
                })
                .unwrap_or(0)
        });
        let there = |name| IsClipboardFormatAvailable(named(name)).is_ok();
        if private(
            there(w!("ExcludeClipboardContentFromMonitorProcessing")),
            there(w!("Clipboard Viewer Ignore")),
            history,
            there(PUT_BACK),
        ) {
            return None;
        }
        // 8 and 17: the two DIB formats.
        let dib = IsClipboardFormatAvailable(8).is_ok() || IsClipboardFormatAvailable(17).is_ok();
        let (mut out, mut total, mut format) = (Contents::new(), 0, 0);
        loop {
            format = EnumClipboardFormats(format);
            if format == 0 {
                return Some(out);
            }
            if keepable(format, dib)? {
                let data = bytes(format)?;
                total += data.len();
                if total > KEPT {
                    return None;
                }
                out.push((format, data));
            }
        }
    }
}
/// Puts the owner's own clipboard back, kept out of history and cloud (it is there already) and
/// marked so that the island does not say "Copied".
fn put_back(mut kept: Contents) {
    if !kept.is_empty() {
        for (name, value) in [
            (w!("CanIncludeInClipboardHistory"), 0u32),
            (w!("CanUploadToCloudClipboard"), 0),
            (crate::file_tools::PICTURE_TEXT, 1),
            (PUT_BACK, 1),
        ] {
            let format = named(name);
            kept.retain(|k| k.0 != format);
            kept.insert(0, (format, value.to_le_bytes().to_vec()));
        }
    }
    let _ = crate::file_tools::ocr::put(&kept);
}

fn down(key: VIRTUAL_KEY) -> bool {
    // SAFETY: a read-only key query.
    unsafe { GetAsyncKeyState(i32::from(key.0)) < 0 }
}
/// Ctrl+Insert, never Ctrl+C: that can stop a running program in a built-in terminal.
fn press_copy() -> bool {
    let key = |vk: VIRTUAL_KEY, up: bool| INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: vk,
                dwFlags: KEYBD_EVENT_FLAGS(
                    (KEYEVENTF_EXTENDEDKEY.0 * u32::from(vk == VK_INSERT))
                        | (KEYEVENTF_KEYUP.0 * u32::from(up)),
                ),
                ..Default::default()
            },
        },
    };
    let keys = [
        key(VK_CONTROL, false),
        key(VK_INSERT, false),
        key(VK_INSERT, true),
        key(VK_CONTROL, true),
    ];
    // SAFETY: four key events from the stack.
    unsafe { SendInput(&keys, size_of::<INPUT>() as i32) == 4 }
}
static OURS: std::sync::Mutex<Option<Instant>> = std::sync::Mutex::new(None);
/// True while a copy of ours and its putting back are on the clipboard (and a moment after):
/// the island and the clipboard history leave those changes alone.
pub fn own_copy() -> bool {
    OURS.lock()
        .is_ok_and(|t| t.is_some_and(|until| Instant::now() < until))
}
fn ours(for_how_long: Duration) {
    if let Ok(mut t) = OURS.lock() {
        *t = Some(Instant::now() + for_how_long);
    }
}
fn copied() -> Selected {
    // The pill's own key (Ctrl+Alt+X) must be up, or the app sees Ctrl+Alt+Insert.
    let start = Instant::now();
    while [VK_CONTROL, VK_MENU, VK_SHIFT, VK_LWIN, VK_RWIN, VK_X]
        .into_iter()
        .any(down)
    {
        if start.elapsed() > Duration::from_secs(1) {
            return Selected::Hidden;
        }
        std::thread::sleep(Duration::from_millis(15));
    }
    let Some(kept) = keep() else {
        return Selected::Hidden;
    };
    // SAFETY: a counter, read only.
    let number = || unsafe { GetClipboardSequenceNumber() };
    let before = number();
    ours(Duration::from_secs(2));
    if !press_copy() {
        return Selected::Hidden;
    }
    let sent = Instant::now();
    while number() == before {
        if sent.elapsed() > Duration::from_millis(300) {
            // shortcut: an app that copies later than this keeps the selection on the clipboard.
            ours(Duration::ZERO);
            return Selected::Nothing;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    let after = number();
    let words = Board::open().and_then(|_board| {
        // SAFETY: the clipboard is open.
        let data = unsafe { bytes(CF_UNICODETEXT.0.into()) }?;
        let units: Vec<u16> = data
            .as_chunks::<2>()
            .0
            .iter()
            .map(|c| u16::from_le_bytes([c[0], c[1]]))
            .take_while(|&u| u != 0)
            .take(LETTERS as usize)
            .collect();
        Some(String::from_utf16_lossy(&units))
    });
    // Only while nobody else has changed it since.
    if number() == after {
        put_back(kept);
    }
    ours(Duration::from_millis(500));
    found(words.unwrap_or_default())
}

/// "Copy clean": plain words without hidden marks, odd spaces, words cut at a line's end and the
/// tracking parts of links.
pub fn clean(text: &str) -> String {
    let plain: String = text
        .replace("\r\n", "\n")
        .replace(['\r', '\u{2028}', '\u{2029}'], "\n")
        .chars()
        .filter(|&c| {
            !matches!(c as u32, 0xad | 0x200b | 0x200e | 0x200f | 0x2060 | 0xfeff
                | 0x202a..=0x202e | 0x2066..=0x2069)
                && (!c.is_control() || matches!(c, '\n' | '\t'))
        })
        .map(|c| match c as u32 {
            0xa0 | 0x2000..=0x200a | 0x202f | 0x205f | 0x3000 => ' ',
            _ => c,
        })
        .collect();
    let mut out = String::with_capacity(plain.len());
    let mut lines = plain.split('\n').map(str::trim_end).peekable();
    while let Some(line) = lines.next() {
        out.push_str(&links(line));
        let Some(next) = lines.peek() else {
            break;
        };
        // "inter-" / "national": one word again.
        let mut end = line.chars().rev();
        let cut = end.next() == Some('-')
            && end.next().is_some_and(char::is_alphabetic)
            && next.chars().next().is_some_and(char::is_lowercase);
        if cut {
            out.pop();
        } else {
            out.push('\n');
        }
    }
    out.trim().to_owned()
}
fn links(line: &str) -> String {
    line.split(' ')
        .map(|word| {
            let lower = word.to_ascii_lowercase();
            if lower.starts_with("https://") || lower.starts_with("http://") {
                link(word)
            } else {
                word.to_owned()
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}
fn link(url: &str) -> String {
    let (url, place) = url.split_at(url.find('#').unwrap_or(url.len()));
    let Some((address, query)) = url.split_once('?') else {
        return format!("{url}{place}");
    };
    let kept: Vec<&str> = query
        .split('&')
        .filter(|part| {
            let name = part.split('=').next().unwrap_or_default();
            !(name.starts_with("utm_") || ["fbclid", "gclid", "mc_eid"].contains(&name))
        })
        .collect();
    if kept.is_empty() {
        format!("{address}{place}")
    } else {
        format!("{address}?{}{place}", kept.join("&"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn copy_clean_keeps_the_words_and_drops_the_rest() {
        assert_eq!(clean("a\u{200b}b\u{ad}c\u{a0}d\u{202e}"), "abc d");
        assert_eq!(
            clean("inter-\r\nnational  \nwell-\nKnown - \nx"),
            "international\nwell-\nKnown -\nx"
        );
        assert_eq!(
            clean("see https://a.example/p?utm_source=x&v=3&fbclid=y#top now"),
            "see https://a.example/p?v=3#top now"
        );
        assert_eq!(
            clean("https://a.example/?gclid=1&mc_eid=2"),
            "https://a.example/"
        );
        for same in [
            "https://youtube.com/watch?v=abc",
            "مرحبا\u{200c}بكم",
            "👩\u{200d}💻 ok",
            "utm_source=kept in words",
        ] {
            assert_eq!(clean(same), same);
        }
    }
    #[test]
    fn an_administrator_window_is_said_only_where_the_reader_gave_no_words() {
        let words = || Some(Selected::Words("a".into()));
        let cases = [
            (words(), false, words()),
            (Some(Selected::Password), false, Some(Selected::Password)),
            (Some(Selected::Nothing), false, Some(Selected::Admin)),
            (None, false, Some(Selected::Admin)),
            (Some(Selected::Nothing), true, Some(Selected::Nothing)),
            (None, true, None),
        ];
        for (i, (answer, takes, want)) in cases.into_iter().enumerate() {
            assert!(choose(answer, || takes) == want, "case {i}");
        }
    }
    #[test]
    fn terminals_and_unknown_windows_get_no_key() {
        assert!(may_press("notepad", "notepad.exe"));
        assert!(!may_press(
            "cascadia_hosting_window_class",
            "windowsterminal.exe"
        ));
        assert!(!may_press("consolewindowclass", "cmd.exe"));
        assert!(!may_press("org.wezfurlong.wezterm", "wezterm-gui.exe"));
        assert!(!may_press("window", ""));
    }
    #[test]
    fn a_private_or_unkeepable_clipboard_is_left_alone() {
        assert!(private(true, false, None, false));
        assert!(private(false, true, None, true));
        assert!(private(false, false, Some(0), false));
        assert!(!private(false, false, Some(1), false));
        assert!(!private(false, false, None, false));
        // The clipboard we put back ourselves can be read from again.
        assert!(!private(false, false, Some(0), true));
        // Text, DIB and registered formats are kept; a bitmap comes back from its DIB.
        assert_eq!(keepable(13, false), Some(true));
        assert_eq!(keepable(0xc123, false), Some(true));
        assert_eq!(keepable(2, true), Some(false));
        assert_eq!(keepable(2, false), None);
        assert_eq!(keepable(14, true), None);
        assert_eq!(keepable(0x300, false), None);
        // Tests never touch the real one.
        assert!(read() == Selected::Nothing);
        assert!(!own_copy());
    }
}
