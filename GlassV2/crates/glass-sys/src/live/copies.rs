//! Explorer copying, moving or deleting files (V1 Copies): its visible
//! "OperationStatusWindow"s and the percent in their titles. A WinEvent hook notices a copy
//! window showing or closing; while one is up its title is read every 2 s (V1's rate).
use super::{COPIES, Copying, RECORDING, Signal};
use std::{
    collections::HashMap,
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

/// One copy window between readings: enough to tell, once it is gone, whether it can have finished.
/// (Explorer tells no result.)
#[derive(Clone, Copy)]
struct Seen {
    /// The last title's percent and when the title first said it; `None`: it showed none (an error
    /// or a question stands there, or it is still calculating).
    percent: Option<(u8, Instant)>,
    /// The different percent before it.
    was: Option<(u8, Instant)>,
    read: Instant,
    /// When the window came up.
    born: Instant,
}
/// A window that went away with less than this, at the speed seen, had not finished. (Not 100:
/// titles round down, so a steady copy that ended comes to 98 or more.)
/// shortcut: a copy cancelled in its last 3 % counts as done; the countdown's Cancel is left then.
const COPIED: u8 = 97;
/// Explorer is read this often while a copy window is up.
const EVERY: Duration = Duration::from_secs(2);
impl Seen {
    fn finished(&self, now: Instant) -> bool {
        let Some((p, at)) = self.percent else {
            return false;
        };
        // Up for less than one reading: too short for a speed, and it showed no error.
        if now - self.born < EVERY {
            return true;
        }
        // A short copy can jump from far below to gone between two readings: go on at the speed
        // seen (with one percent only, since the window came up).
        let (q, then) = self.was.unwrap_or((0, self.born));
        let time = (at - then).as_secs_f32();
        let speed = if time > 0. {
            f32::from(p.saturating_sub(q)) / time
        } else {
            0.
        };
        let more = speed * (now - self.read).min(EVERY).as_secs_f32();
        f32::from(p) + more >= f32::from(COPIED)
    }
}
#[derive(Default)]
struct Windows {
    seen: HashMap<isize, Seen>,
    /// Copy windows that went away unfinished, ever.
    lost: u64,
}
impl Windows {
    fn step(&mut self, now: Instant, list: &[(isize, Option<u8>)]) {
        self.seen.retain(|id, w| {
            let there = list.iter().any(|l| l.0 == *id);
            self.lost += u64::from(!there && !w.finished(now));
            there
        });
        for &(id, p) in list {
            let w = self.seen.entry(id).or_insert(Seen {
                percent: None,
                was: None,
                read: now,
                born: now,
            });
            match (p, w.percent) {
                (Some(p), Some((q, _))) if p == q => {}
                (Some(p), before) => (w.percent, w.was) = (Some((p, now)), before.or(w.was)),
                (None, before) => (w.percent, w.was) = (None, before.or(w.was)),
            }
            w.read = now;
        }
    }
}
#[derive(Default)]
pub(super) struct Copies {
    next: Option<Instant>,
    windows: Windows,
}
impl Copies {
    pub(super) fn due(&self) -> Option<Instant> {
        self.next
    }
    /// Copy windows that have gone away unfinished, counted since the start.
    pub(super) fn lost(&self) -> u64 {
        self.windows.lost
    }
    pub(super) fn read(&mut self, now: Instant) -> Option<Copying> {
        let mut list = Vec::new();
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
            let p = percent(&String::from_utf16_lossy(&buf[..n]));
            if let Some(p) = p {
                least = Some(least.map_or(p, |l| l.min(p)))
            }
            list.push((h.0 as isize, p));
        }
        self.windows.step(now, &list);
        self.next = (jobs > 0).then(|| now + EVERY);
        (jobs > 0).then_some(Copying {
            jobs,
            percent: least,
        })
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn only_a_copy_that_can_have_ended_counts_as_finished() {
        use super::Windows;
        use std::time::{Duration, Instant};
        let start = Instant::now();
        // Readings 2 s apart, then the window is gone 2 s after the last one.
        let lost = |readings: &[&[(isize, Option<u8>)]]| {
            let mut w = Windows::default();
            for (i, list) in readings.iter().chain([&&[][..]]).enumerate() {
                w.step(start + Duration::from_secs(2 * i as u64), list);
            }
            w.lost
        };
        // Near the end, or short and fast.
        assert_eq!(lost(&[&[(1, Some(40))], &[(1, Some(97))]]), 0);
        assert_eq!(
            lost(&[&[(1, Some(25))], &[(1, Some(50))], &[(1, Some(75))]]),
            0
        );
        // Stopped by an error or a question and then cancelled; never a percent; cancelled early.
        assert_eq!(lost(&[&[(1, Some(45))], &[(1, None)]]), 1);
        assert_eq!(lost(&[&[(1, Some(95))], &[(1, None)]]), 1);
        assert_eq!(lost(&[&[(1, None)]]), 1);
        assert_eq!(lost(&[&[(1, Some(20))], &[(1, Some(30))]]), 1);
        // Stood still, then cancelled: no speed to go on.
        assert_eq!(
            lost(&[&[(1, Some(75))], &[(1, Some(75))], &[(1, Some(75))]]),
            1
        );
        // Two windows: the one that is cancelled is judged, not the lowest number.
        assert_eq!(
            lost(&[&[(1, Some(95)), (2, Some(10))], &[(1, Some(96))]]),
            1
        );
    }
    #[test]
    fn a_steady_copy_that_ended_is_finished_and_one_cancelled_late_is_not() {
        use super::Windows;
        use std::time::{Duration, Instant};
        let start = Instant::now();
        let at = |ms: u64| start + Duration::from_millis(ms);
        // A copy of `ms`, its window up `shown` ms after its start and read every 2 s from then.
        let steady = |ms: u64, shown: u64| {
            let mut w = Windows::default();
            for t in (shown..ms).step_by(2000) {
                w.step(at(t), &[(1, Some((t * 100 / ms) as u8))]);
            }
            w.step(at(ms), &[]);
            w.lost
        };
        for secs in 3..=19 {
            assert_eq!(steady(secs * 1000, 0), 0, "{secs} s");
            assert_eq!(steady(secs * 1000, 1100), 0, "{secs} s, shown late");
        }
        // Up for less than one reading.
        assert_eq!(steady(2500, 1000), 0);
        // An hour-long copy, cancelled at 92 %.
        let mut w = Windows::default();
        w.step(at(0), &[(1, Some(91))]);
        w.step(at(36_000), &[(1, Some(92))]);
        w.step(at(38_000), &[]);
        assert_eq!(w.lost, 1);
    }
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
