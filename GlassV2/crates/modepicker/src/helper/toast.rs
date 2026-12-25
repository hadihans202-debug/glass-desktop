//! The one thing the helper does for Glass: G-Helper runs as admin, so only an admin program may
//! give its popup an empty area while Glass shows its own. Two fixed words come over the pipe
//! (on, off); the window is found and checked here, never named by the caller. It is lent to one
//! Glass process and ends with it, with "off", and with the helper.
use super::win::{image_of, same, user_of_pid};
use std::cell::Cell;
use std::path::{Path, PathBuf};
use windows::Win32::{
    Foundation::*,
    Graphics::Gdi::{CreateRectRgn, DeleteObject, GetWindowRgnBox, SetWindowRgn},
    System::{Diagnostics::ToolHelp::*, Threading::*},
    UI::{
        Accessibility::{HWINEVENTHOOK, SetWinEventHook, UnhookWinEvent},
        Shell::{QUNS_RUNNING_D3D_FULL_SCREEN, SHQueryUserNotificationState},
        WindowsAndMessaging::*,
    },
};
use windows::core::w;

/// The wire form: exactly these two lines, nothing before, after or inside.
pub fn command(line: &str) -> Option<bool> {
    match line {
        "hud-mask" => Some(true),
        "hud-restore" => Some(false),
        _ => None,
    }
}

#[derive(Clone, Copy, Debug)]
enum Say {
    On(u32),
    Off(u32),
    /// The Glass process it is lent to ended.
    Gone,
}
/// The Glass process the popup is kept empty for, after `say`; None: it has its area back. A
/// Glass that is on its way out can't take it from the one that came after it.
fn holder(now: Option<u32>, say: Say) -> Option<u32> {
    match say {
        Say::On(pid) => Some(pid),
        Say::Off(pid) if now.is_some_and(|holder| holder != pid) => now,
        Say::Off(_) | Say::Gone => None,
    }
}
/// The only window that may ever be touched.
fn is_toast(class: &str, title: &str, image: &Path) -> bool {
    class.starts_with("WindowsForms10.")
        && title == "FloatingNativeWindow"
        && is_ghelper(image.file_name().and_then(|n| n.to_str()).unwrap_or(""))
}
fn is_ghelper(file: &str) -> bool {
    file.eq_ignore_ascii_case("GHelper.exe")
}

fn exclusive_game() -> bool {
    // SAFETY: shell state query, no window is raised.
    unsafe { SHQueryUserNotificationState() }.is_ok_and(|s| s == QUNS_RUNNING_D3D_FULL_SCREEN)
}
/// The popup's area empty, or its own again. Never hides, moves, raises or focuses it.
fn region(empty: bool, sid: &str) {
    // SAFETY: finds only a local top-level popup, then checks its class, title, image, user and
    // thread again before changing the region. SetWindowRgn owns the region on success.
    unsafe {
        let Ok(h) = FindWindowExW(None, None, None, w!("FloatingNativeWindow")) else {
            return;
        };
        let mut pid = 0;
        let thread = GetWindowThreadProcessId(h, Some(&mut pid));
        let (mut class, mut title) = ([0u16; 128], [0u16; 64]);
        let c = GetClassNameW(h, &mut class).max(0) as usize;
        let t = GetWindowTextW(h, &mut title).max(0) as usize;
        let text = |b: &[u16]| String::from_utf16_lossy(b);
        if thread == 0
            || !image_of(pid).is_some_and(|p| is_toast(&text(&class[..c]), &text(&title[..t]), &p))
            || user_of_pid(pid).as_deref() != Some(sid)
        {
            return;
        }
        let mut r = RECT::default();
        // 0 no region, 1 an empty one, 2+ one of its own, which is left alone.
        let kind = GetWindowRgnBox(h, &mut r).0;
        let mut check = 0;
        if GetWindowThreadProcessId(h, Some(&mut check)) != thread || check != pid || kind > 1 {
            return;
        }
        if empty && kind == 0 && !exclusive_game() {
            let area = CreateRectRgn(0, 0, 0, 0);
            if !area.is_invalid() && SetWindowRgn(h, Some(area), true) == 0 {
                let _ = DeleteObject(area.into());
            }
        } else if !empty && kind == 1 {
            SetWindowRgn(h, None, true);
        }
    }
}
/// The running G-Helper of this user.
fn ghelper(sid: &str) -> Option<u32> {
    // SAFETY: one owned snapshot, a record with its size set.
    unsafe {
        let snapshot = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0).ok()?;
        let mut p = PROCESSENTRY32W {
            dwSize: size_of::<PROCESSENTRY32W>() as u32,
            ..Default::default()
        };
        let mut found = None;
        let mut more = Process32FirstW(snapshot, &mut p);
        while more.is_ok() && found.is_none() {
            let len = p.szExeFile.iter().position(|&c| c == 0).unwrap_or(0);
            if is_ghelper(&String::from_utf16_lossy(&p.szExeFile[..len]))
                && user_of_pid(p.th32ProcessID).as_deref() == Some(sid)
            {
                found = Some(p.th32ProcessID);
            }
            more = Process32NextW(snapshot, &mut p);
        }
        let _ = CloseHandle(snapshot);
        found
    }
}

thread_local! {
    /// G-Helper made or showed a window since the last look.
    static SEEN: Cell<bool> = const { Cell::new(false) };
}
unsafe extern "system" fn event(
    _: HWINEVENTHOOK,
    event: u32,
    _: HWND,
    object: i32,
    child: i32,
    _: u32,
    _: u32,
) {
    if object == OBJID_WINDOW.0 && child == CHILDID_SELF as i32 && event != EVENT_OBJECT_DESTROY {
        SEEN.set(true);
    }
}
/// While it is on: the Glass process it is for, and the hook on G-Helper's own new windows (it
/// makes its popup anew for every key).
struct Lease {
    pid: u32,
    glass: HANDLE,
    ghelper: Option<u32>,
    hook: HWINEVENTHOOK,
}
impl Lease {
    /// `pid` must be the installed Glass; its handle keeps the number from being reused.
    fn new(pid: u32, glass: &Path) -> Option<Self> {
        // SAFETY: a wait-only handle, closed on drop.
        let handle = unsafe { OpenProcess(PROCESS_SYNCHRONIZE, false, pid) }.ok()?;
        let lease = Self {
            pid,
            glass: handle,
            ghelper: None,
            hook: HWINEVENTHOOK::default(),
        };
        image_of(pid)
            .is_some_and(|p| same(&p, glass))
            .then_some(lease)
    }
    fn unhook(&mut self) {
        if !self.hook.is_invalid() {
            // SAFETY: our own hook, removed once on the thread that set it.
            unsafe {
                let _ = UnhookWinEvent(std::mem::take(&mut self.hook));
            }
        }
    }
    /// Follows the G-Helper that runs now. Never a hook on every process.
    fn follow(&mut self, now: Option<u32>) {
        if now == self.ghelper && !self.hook.is_invalid() {
            return;
        }
        self.unhook();
        self.ghelper = now;
        if let Some(pid) = now {
            // SAFETY: out of context (nothing is loaded into G-Helper), a static callback
            // that only sets a flag, delivered through this thread's queue.
            self.hook = unsafe {
                SetWinEventHook(
                    EVENT_OBJECT_CREATE,
                    EVENT_OBJECT_SHOW,
                    None,
                    Some(event),
                    pid,
                    0,
                    WINEVENT_OUTOFCONTEXT,
                )
            };
        }
    }
}
impl Drop for Lease {
    fn drop(&mut self) {
        self.unhook();
        // SAFETY: our own handle.
        unsafe {
            let _ = CloseHandle(self.glass);
        }
    }
}
/// Gives the area back however the worker ends, a panic included.
struct GiveBack<'a>(&'a str);
impl Drop for GiveBack<'_> {
    fn drop(&mut self) {
        region(false, self.0);
    }
}

const ASK: u32 = WM_APP + 1;
/// The worker: window calls stay off the pipe's thread, so a hung G-Helper can't hold up a job.
pub struct Toast {
    thread: u32,
    run: std::thread::JoinHandle<()>,
}
impl Toast {
    pub fn start(glass: PathBuf, sid: String) -> Option<Self> {
        let (ready, id) = std::sync::mpsc::channel();
        let run = std::thread::Builder::new()
            .spawn(move || {
                let mut msg = MSG::default();
                // SAFETY: makes this thread's queue before its number is given out.
                let thread = unsafe {
                    let _ = PeekMessageW(&mut msg, None, 0, 0, PM_NOREMOVE);
                    GetCurrentThreadId()
                };
                if ready.send(thread).is_ok() {
                    serve(&glass, &sid);
                }
            })
            .ok()?;
        let thread = id.recv().ok()?;
        Some(Self { thread, run })
    }
    /// Glass process `pid` asks: on or off. False when the worker is gone.
    pub fn ask(&self, pid: u32, on: bool) -> bool {
        // SAFETY: a message of two numbers to our own thread; Windows lets no normal program
        // post to a thread of an elevated one.
        unsafe {
            PostThreadMessageW(
                self.thread,
                ASK,
                WPARAM(pid as usize),
                LPARAM(isize::from(on)),
            )
        }
        .is_ok()
    }
    /// The area back, then the worker ends.
    pub fn stop(self) {
        // SAFETY: a plain message to our own thread.
        let sent = unsafe { PostThreadMessageW(self.thread, WM_QUIT, WPARAM(0), LPARAM(0)) };
        if sent.is_ok() {
            let _ = self.run.join();
        }
    }
}
/// Sleeps until Glass asks, Glass ends or G-Helper makes a window: no timer.
fn serve(glass: &Path, sid: &str) {
    let mut lease: Option<Lease> = None;
    let _back = GiveBack(sid);
    loop {
        let wait: Vec<HANDLE> = lease.iter().map(|l| l.glass).collect();
        // SAFETY: at most one live handle, owned by `lease`.
        let woke = unsafe {
            MsgWaitForMultipleObjectsEx(Some(&wait), INFINITE, QS_ALLINPUT, MWMO_INPUTAVAILABLE)
        };
        if woke == WAIT_FAILED {
            return;
        }
        let mut says = vec![];
        if !wait.is_empty() && woke == WAIT_OBJECT_0 {
            says.push(Say::Gone);
        }
        let mut msg = MSG::default();
        // SAFETY: this thread's own queue; hook callbacks run inside the call.
        while unsafe { PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE) }.as_bool() {
            match msg.message {
                WM_QUIT => return,
                ASK if msg.hwnd.is_invalid() => {
                    let pid = msg.wParam.0 as u32;
                    says.push(if msg.lParam.0 != 0 {
                        Say::On(pid)
                    } else {
                        Say::Off(pid)
                    });
                }
                _ => {}
            }
        }
        for say in says {
            let next = holder(lease.as_ref().map(|l| l.pid), say);
            if next != lease.as_ref().map(|l| l.pid) {
                lease = next.and_then(|pid| Lease::new(pid, glass));
            }
            match &mut lease {
                Some(l) => {
                    // The window first (Glass waits for it), then the hook, then what it missed.
                    region(true, sid);
                    l.follow(ghelper(sid));
                    SEEN.set(true);
                }
                None => region(false, sid),
            }
        }
        if SEEN.replace(false) && lease.is_some() {
            region(true, sid);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_two_words_are_taken() {
        assert_eq!(command("hud-mask"), Some(true));
        assert_eq!(command("hud-restore"), Some(false));
        for line in [
            "",
            "hud-mask 123",
            "hud-mask ",
            " hud-mask",
            "HUD-MASK",
            "hud-mask\r",
            "hud-restore\nother",
            r"hud-mask C:\Windows\explorer.exe",
            "admin_temp",
            "restart-audio",
            "launch",
        ] {
            assert_eq!(command(line), None, "{line:?}");
        }
        // Nor are they jobs anyone else could ask for.
        assert!(super::super::parse("hud-mask").is_err());
        assert!(super::super::parse("hud-restore").is_err());
    }
    #[test]
    fn the_area_comes_back_when_nobody_shows_instead() {
        use Say::*;
        for (now, say, next) in [
            (None, On(7), Some(7)),
            (Some(7), On(7), Some(7)),
            (Some(7), Off(7), None),
            (Some(7), Gone, None),
            (None, Off(7), None),
            (None, Gone, None),
            // Glass restarted: the new one holds it, the old one's goodbye changes nothing.
            (Some(7), On(9), Some(9)),
            (Some(9), Off(7), Some(9)),
        ] {
            assert_eq!(holder(now, say), next, "{now:?} {say:?}");
        }
    }
    #[test]
    fn only_ghelpers_own_popup_is_ever_touched() {
        let gh = Path::new(r"D:\Apps\ghelper.EXE");
        let class = "WindowsForms10.Window.8.app.0.1";
        assert!(is_toast(class, "FloatingNativeWindow", gh));
        assert!(!is_toast(class, "G-Helper", gh), "its main window");
        assert!(!is_toast("Chrome_WidgetWin_1", "FloatingNativeWindow", gh));
        for other in [r"C:\Windows\explorer.exe", r"C:\x\GHelper.exe\a.exe", ""] {
            assert!(!is_toast(class, "FloatingNativeWindow", Path::new(other)));
        }
    }
    /// The hook sees a window as it is made, and the lease holds only for the exe it names. The
    /// window is this test's own and never shown.
    #[test]
    fn a_new_window_wakes_the_hook_and_another_exe_gets_no_lease() {
        let me = super::super::win::own_exe().expect("test exe");
        let pid = std::process::id();
        assert!(Lease::new(pid, Path::new(r"C:\Program Files\Glass\GlassV2.exe")).is_none());
        let mut lease = Lease::new(pid, &me).expect("own process");
        lease.follow(None);
        assert!(lease.hook.is_invalid(), "no G-Helper: no hook on everyone");
        lease.follow(Some(pid));
        assert!(!lease.hook.is_invalid());
        SEEN.set(false);
        // SAFETY: a hidden window of this thread, destroyed below.
        let h = unsafe {
            CreateWindowExW(
                WINDOW_EX_STYLE(0),
                w!("STATIC"),
                None,
                WS_POPUP,
                0,
                0,
                10,
                10,
                None,
                None,
                None,
                None,
            )
        }
        .expect("window");
        let end = std::time::Instant::now() + std::time::Duration::from_secs(5);
        let mut msg = MSG::default();
        while !SEEN.get() && std::time::Instant::now() < end {
            // SAFETY: this thread's own queue.
            unsafe {
                let _ = PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE);
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        // SAFETY: the test's own window.
        unsafe {
            let _ = DestroyWindow(h);
        }
        assert!(SEEN.get());
    }
}
