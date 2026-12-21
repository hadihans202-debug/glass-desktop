//! Explorer copying, moving or deleting files (V1 Copies): its visible
//! "OperationStatusWindow"s and the percent in their titles. A WinEvent hook notices a copy
//! window showing or closing; while one is up its title is read every 2 s (V1's rate).
use super::{COPIES, Copying, RECORDING, Signal};
use std::{
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};
use windows::{
    Win32::{Foundation::*, UI::Accessibility::*, UI::WindowsAndMessaging::*},
    core::w,
};

/// "45% complete" -> 45. Titles are localized ("7 % abgeschlossen", "%45 tamamlandı").
pub(super) fn percent(title: &str) -> Option<u8> {
    let c: Vec<char> = title.chars().collect();
    let number = |d: &[char]| d.iter().collect::<String>().parse::<u32>().ok();
    for i in (0..c.len()).filter(|&i| c[i] == '%') {
        // "45%", "7 %"
        let mut end = i;
        while end > 0 && c[end - 1] == ' ' {
            end -= 1
        }
        let mut start = end;
        while start > 0 && end - start < 3 && c[start - 1].is_ascii_digit() {
            start -= 1
        }
        // "%45"
        let mut from = i + 1;
        while c.get(from) == Some(&' ') {
            from += 1
        }
        let mut to = from;
        while to < c.len() && to - from < 3 && c[to].is_ascii_digit() {
            to += 1
        }
        if let Some(n) = number(&c[start..end]).or_else(|| number(&c[from..to])) {
            return Some(n.min(100) as u8);
        }
    }
    None
}

static SIGNAL: Mutex<Option<Arc<Signal>>> = Mutex::new(None);
unsafe extern "system" fn shown(
    _: HWINEVENTHOOK,
    _: u32,
    hwnd: HWND,
    object: i32,
    _: i32,
    _: u32,
    _: u32,
) {
    if object != OBJID_WINDOW.0 || hwnd.is_invalid() {
        return;
    }
    let mut class = [0u16; 32];
    // SAFETY: a window handle from the hook; writable buffer.
    let n = unsafe { GetClassNameW(hwnd, &mut class) };
    let class = String::from_utf16_lossy(&class[..n.max(0) as usize]);
    // ShareX (a WinForms app) showing a window may be a recording starting (recording.rs).
    let bit = if class == "OperationStatusWindow" {
        COPIES
    } else if class.starts_with("WindowsForms10.") && sharex(hwnd) {
        RECORDING
    } else {
        return;
    };
    if let Ok(s) = SIGNAL.lock()
        && let Some(s) = s.as_ref()
    {
        s.mark(bit)
    }
}
fn sharex(hwnd: HWND) -> bool {
    use windows::Win32::System::Threading::*;
    let mut pid = 0;
    // SAFETY: a window handle from the hook; the process is opened for a limited query only.
    unsafe {
        GetWindowThreadProcessId(hwnd, Some(&mut pid));
        let Ok(p) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) else {
            return false;
        };
        let mut buf = [0u16; 1024];
        let mut len = buf.len() as u32;
        let ok = QueryFullProcessImageNameW(
            p,
            PROCESS_NAME_WIN32,
            windows::core::PWSTR(buf.as_mut_ptr()),
            &mut len,
        )
        .is_ok();
        let _ = CloseHandle(p);
        ok && String::from_utf16_lossy(&buf[..len as usize])
            .to_lowercase()
            .ends_with("\\sharex.exe")
    }
}

/// The hook lives on the worker thread (its callbacks arrive through its message queue).
pub(super) struct Hook(Vec<HWINEVENTHOOK>);
impl Hook {
    pub(super) fn new(signal: Arc<Signal>) -> Self {
        if let Ok(mut s) = SIGNAL.lock() {
            *s = Some(signal)
        }
        // SAFETY: out-of-context hooks on this thread, removed in Drop.
        let hooks = [EVENT_OBJECT_SHOW, EVENT_OBJECT_HIDE]
            .into_iter()
            .map(|e| unsafe {
                SetWinEventHook(e, e, None, Some(shown), 0, 0, WINEVENT_OUTOFCONTEXT)
            })
            .filter(|h| !h.is_invalid())
            .collect();
        Self(hooks)
    }
}
impl Drop for Hook {
    fn drop(&mut self) {
        for h in self.0.drain(..) {
            // SAFETY: a hook made in `new` on this thread.
            unsafe {
                let _ = UnhookWinEvent(h);
            }
        }
        if let Ok(mut s) = SIGNAL.lock() {
            *s = None
        }
    }
}

#[derive(Default)]
pub(super) struct Copies {
    next: Option<Instant>,
}
impl Copies {
    pub(super) fn due(&self) -> Option<Instant> {
        self.next
    }
    pub(super) fn read(&mut self, now: Instant) -> Option<Copying> {
        let mut jobs = 0;
        let mut least: Option<u8> = None;
        let mut h = HWND::default();
        loop {
            // SAFETY: walks top-level windows of one class; titles go into a local buffer.
            h = match unsafe { FindWindowExW(None, Some(h), w!("OperationStatusWindow"), None) } {
                Ok(next) if !next.is_invalid() => next,
                _ => break,
            };
            // (Explorer makes it hidden and shows it only if the copy takes a while.)
            // SAFETY: as above.
            if !unsafe { IsWindowVisible(h) }.as_bool() {
                continue;
            }
            jobs += 1;
            let mut buf = [0u16; 256];
            // SAFETY: as above.
            let n = unsafe { GetWindowTextW(h, &mut buf) }.max(0) as usize;
            if let Some(p) = percent(&String::from_utf16_lossy(&buf[..n])) {
                least = Some(least.map_or(p, |l| l.min(p)))
            }
        }
        self.next = (jobs > 0).then(|| now + Duration::from_secs(2));
        (jobs > 0).then_some(Copying {
            jobs,
            percent: least,
        })
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn copy_titles() {
        use super::percent;
        assert_eq!(percent("45% complete"), Some(45));
        assert_eq!(percent("Zu 7 % abgeschlossen"), Some(7));
        assert_eq!(percent("%45 tamamlandı"), Some(45));
        assert_eq!(percent("100% complete"), Some(100));
        assert_eq!(percent("2 items: 30% complete"), Some(30));
        assert_eq!(percent("Copying..."), None);
        assert_eq!(percent(""), None);
    }
}
