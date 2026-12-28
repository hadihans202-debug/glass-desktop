//! Preview ownership and event sources. No shell registration or global input hooks.
use std::{cell::Cell, marker::PhantomData, rc::Rc};
use windows::{
    Win32::{
        Foundation::*,
        System::{SystemInformation::*, Threading::*},
        UI::{Accessibility::*, HiDpi::*, WindowsAndMessaging::*},
    },
    core::{PCWSTR, Result, w},
};
thread_local! {static FOREGROUND:Cell<bool>=const{Cell::new(true)};static MOVED:Cell<bool>=const{Cell::new(false)};}
unsafe extern "system" fn changed(
    _: HWINEVENTHOOK,
    event: u32,
    hwnd: HWND,
    object: i32,
    _: i32,
    _: u32,
    _: u32,
) {
    // SAFETY: callbacks are delivered on the registering STA. We only compare borrowed handles.
    unsafe {
        if event == EVENT_SYSTEM_FOREGROUND {
            FOREGROUND.set(true)
        } else if object == 0 && hwnd == GetForegroundWindow() {
            MOVED.set(true)
        }
    }
}
struct Hook(HWINEVENTHOOK);
impl Drop for Hook {
    fn drop(&mut self) {
        // SAFETY: hooks live only on the creating thread, including teardown.
        unsafe {
            let _ = UnhookWinEvent(self.0);
        }
    }
}
fn hook(event: u32, pid: u32) -> Result<Hook> {
    // SAFETY: static callback, no data pointers, out of context on the owning thread only.
    let value = unsafe {
        SetWinEventHook(
            event,
            event,
            None,
            Some(changed),
            pid,
            0,
            WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS,
        )
    };
    if value.is_invalid() {
        return Err(E_FAIL.into());
    }
    Ok(Hook(value))
}

pub struct Watch {
    _foreground: Hook,
    movement: Option<Hook>,
    stop: HANDLE,
    _sta: PhantomData<Rc<()>>,
}
impl Drop for Watch {
    fn drop(&mut self) {
        // SAFETY: exclusive owner, wait has finished before dropping.
        unsafe {
            let _ = CloseHandle(self.stop);
        }
    }
}
/// The one-process shell's exit signal, `Local\GlassV2.Shell.Exit`: only `--shell --quit`,
/// Settings' Quit/Restart Glass and the install scripts set it. Every `Watch` made in the
/// shell shares it. The shell also holds (never waits on) the previews' exit event, so a
/// preview refuses to start beside it, yet a preview's `--quit` can't stop the desktop.
#[derive(Clone, Copy)]
pub struct Shell(usize);
static SHELL: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
impl Shell {
    /// None if another shell already runs in this session. A preview left open (for example
    /// `--notifications-preview`) holds the same exit event: it is asked to quit and the shell
    /// takes over, so a stray preview never keeps the production shell from starting.
    pub fn claim() -> Result<Option<Self>> {
        let Some(stop) = claim_shell(
            w!(r"Local\GlassV2.Shell"),
            w!(r"Local\GlassV2.Preview.Exit"),
            w!(r"Local\GlassV2.Shell.Exit"),
        )?
        else {
            return Ok(None);
        };
        SHELL.store(stop.0 as usize, std::sync::atomic::Ordering::Release);
        Ok(Some(Self(stop.0 as usize)))
    }
    pub(crate) fn handle(self) -> HANDLE {
        HANDLE(self.0 as _)
    }
    /// `--shell --quit`: asks the running shell to stop. Err if none runs.
    pub fn quit() -> Result<()> {
        signal_exit(w!(r"Local\GlassV2.Shell.Exit"))
    }
    pub fn stopped(self) -> bool {
        // SAFETY: the shell event is never closed.
        unsafe { WaitForSingleObject(self.handle(), 0) != WAIT_TIMEOUT }
    }
    /// Sleep until the shell stops or `ms` pass; true if it stopped.
    pub fn wait(self, ms: u32) -> bool {
        // SAFETY: as above.
        unsafe { WaitForSingleObject(self.handle(), ms) != WAIT_TIMEOUT }
    }
}
fn signal_exit(name: PCWSTR) -> Result<()> {
    // SAFETY: open a named exit event of this session, set it, close the temporary handle.
    unsafe {
        let event = OpenEventW(EVENT_MODIFY_STATE, false, name)?;
        let signal = SetEvent(event);
        CloseHandle(event)?;
        signal
    }
}
/// [`claim_named`] on the previews' event (held open for the life of the process, never
/// waited on), then the shell's own exit event, which is the one returned.
fn claim_shell(mark: PCWSTR, preview: PCWSTR, exit: PCWSTR) -> Result<Option<HANDLE>> {
    if claim_named(mark, preview)?.is_none() {
        return Ok(None);
    }
    // SAFETY: a named manual-reset event kept open until exit. A quit left set by a shell
    // still on its way out is not this one's.
    unsafe {
        let stop = CreateEventW(None, true, false, exit)?;
        ResetEvent(stop)?;
        Ok(Some(stop))
    }
}
/// The shell's claim: `mark` says a shell runs (kept open for the life of the process); `exit`
/// is the stop event it shares with previews. None if `mark` is taken or a preview won't quit in 3 s.
fn claim_named(mark: PCWSTR, exit: PCWSTR) -> Result<Option<HANDLE>> {
    // SAFETY: named events of this session; `mark` and the returned event stay open until exit.
    unsafe {
        let held = CreateEventW(None, true, false, mark)?;
        if GetLastError() == ERROR_ALREADY_EXISTS {
            CloseHandle(held)?;
            return Ok(None);
        }
        for _ in 0..30 {
            let stop = CreateEventW(None, true, false, exit)?;
            if GetLastError() != ERROR_ALREADY_EXISTS {
                return Ok(Some(stop));
            }
            // A preview's: stop it; the event goes once its last handle closes.
            let _ = SetEvent(stop);
            CloseHandle(stop)?;
            Sleep(100);
        }
        CloseHandle(held)?;
        Ok(None)
    }
}
#[test]
fn a_preview_quit_leaves_the_shell_running() -> Result<()> {
    let id = std::process::id();
    let name = |n: &str| windows::core::HSTRING::from(format!(r"Local\GlassV2.QuitTest{n}.{id}"));
    let (mark, preview, exit) = (name("Shell"), name("Preview"), name("Exit"));
    let p = |h: &windows::core::HSTRING| PCWSTR(h.as_ptr());
    let stop = claim_shell(p(&mark), p(&preview), p(&exit))?.expect("shell");
    // A preview can't start beside the shell: its exit event is taken.
    // SAFETY: test-only events named after this process.
    unsafe {
        let other = CreateEventW(None, true, false, &preview)?;
        assert_eq!(GetLastError(), ERROR_ALREADY_EXISTS);
        CloseHandle(other)?;
        // `--bar-preview --quit` (and every other preview quit) leaves the shell running...
        signal_exit(p(&preview))?;
        assert_eq!(WaitForSingleObject(stop, 0), WAIT_TIMEOUT);
        // ...`--shell --quit` stops it.
        signal_exit(p(&exit))?;
        assert_eq!(WaitForSingleObject(stop, 0), WAIT_OBJECT_0);
        CloseHandle(stop)
    }
}
#[test]
fn shell_claim_stops_a_preview_but_never_a_shell() -> Result<()> {
    let id = std::process::id();
    let name = |n: &str| windows::core::HSTRING::from(format!(r"Local\GlassV2.Test{n}.{id}"));
    let (mark, exit) = (name("Shell"), name("Exit"));
    // SAFETY: test-only events named after this process.
    unsafe {
        // A "preview" holds the exit event and closes it once asked to stop.
        let preview = CreateEventW(None, true, false, &exit)?;
        let watcher = preview.0 as usize;
        let quit = std::thread::spawn(move || {
            WaitForSingleObject(HANDLE(watcher as _), 5000);
            let _ = CloseHandle(HANDLE(watcher as _));
        });
        let stop = claim_named(PCWSTR(mark.as_ptr()), PCWSTR(exit.as_ptr()))?.expect("shell wins");
        quit.join().expect("preview");
        assert_eq!(WaitForSingleObject(stop, 0), WAIT_TIMEOUT, "a fresh stop");
        // A second shell is refused and leaves the first one running.
        assert!(claim_named(PCWSTR(mark.as_ptr()), PCWSTR(exit.as_ptr()))?.is_none());
        assert_eq!(WaitForSingleObject(stop, 0), WAIT_TIMEOUT);
        CloseHandle(stop)
    }
}
/// True inside `GlassV2.exe --shell` (after [`Shell::claim`]).
pub fn in_shell() -> bool {
    SHELL.load(std::sync::atomic::Ordering::Acquire) != 0
}
/// A named single-instance guard for a window with its own process (Games, About); None if
/// one is already open. Released when dropped.
pub fn single(name: &str) -> Result<Option<std::os::windows::io::OwnedHandle>> {
    use std::os::windows::io::{FromRawHandle, OwnedHandle};
    let id = windows::core::HSTRING::from(format!(r"Local\GlassV2.Single.{name}"));
    // SAFETY: a named event owned by the returned handle.
    unsafe {
        let h = CreateEventW(None, true, false, &id)?;
        if GetLastError() == ERROR_ALREADY_EXISTS {
            CloseHandle(h)?;
            return Ok(None);
        }
        Ok(Some(OwnedHandle::from_raw_handle(h.0)))
    }
}
/// Presses a shell part's named request (`"center"`: open or close the Notification Center);
/// false if no part listens. Any process of the session may ask.
pub fn ask(name: &str) -> Result<bool> {
    signal(name)
}
/// Listens for [`ask`]`(name)`: wait on `signals()`, then `requested()` takes the press.
/// None if another part already listens.
pub fn listen(name: &str) -> Result<Option<Surface>> {
    // Manual reset: a listener's message wait wakes on the event without consuming it, and
    // `requested()` then takes it. Auto-reset (the router's own triggers) lost every press
    // that arrived while the part slept: the clock click never opened the Notification Center.
    Surface::create(&format!("route-{name}"), false, true)
}
/// The calling thread's id, for [`thread_hung`].
pub fn thread_id() -> u32 {
    // SAFETY: no arguments, no side effects.
    unsafe { GetCurrentThreadId() }
}
/// A visible window of thread `tid` has taken no input for 5 s (Windows' "Not responding").
/// A thread with no window, or that is waiting for input, is not hung.
pub fn thread_hung(tid: u32) -> bool {
    unsafe extern "system" fn each(h: HWND, hung: LPARAM) -> windows::core::BOOL {
        // SAFETY: `hung` points at the caller's bool for the duration of the enumeration.
        unsafe {
            if IsWindowVisible(h).as_bool() && IsHungAppWindow(h).as_bool() {
                *(hung.0 as *mut bool) = true;
                return false.into();
            }
        }
        true.into()
    }
    let mut hung = false;
    // SAFETY: the callback only writes the local flag, which outlives the call.
    let _ = unsafe { EnumThreadWindows(tid, Some(each), LPARAM(&raw mut hung as isize)) };
    hung
}
/// Waits up to `ms` for process `pid` to end (a restarted shell waits for the frozen one).
pub fn wait_exit(pid: u32, ms: u32) {
    // SAFETY: synchronize-only handle, closed after the bounded wait.
    unsafe {
        if let Ok(h) = OpenProcess(PROCESS_SYNCHRONIZE, false, pid) {
            WaitForSingleObject(h, ms);
            let _ = CloseHandle(h);
        }
    }
}
#[test]
fn windowless_thread_is_not_hung() {
    assert!(!thread_hung(thread_id()));
    wait_exit(u32::MAX - 3, 10);
}
impl Watch {
    pub fn new() -> Result<Option<Self>> {
        Self::with(w!(r"Local\GlassV2.Preview.Exit"), true)
    }
    /// A production window with its own process (Force Quit): its own single-instance exit
    /// event, so it opens beside the shell instead of colliding with the shell's claim.
    pub fn named(name: &str) -> Result<Option<Self>> {
        let id = windows::core::HSTRING::from(format!(r"Local\GlassV2.{name}.Exit"));
        Self::with(PCWSTR(id.as_ptr()), false)
    }
    fn with(exit: PCWSTR, shared: bool) -> Result<Option<Self>> {
        let foreground = hook(EVENT_SYSTEM_FOREGROUND, 0)?;
        let shell = if shared {
            SHELL.load(std::sync::atomic::Ordering::Acquire)
        } else {
            0
        };
        // SAFETY: named manual-reset event lasts only as long as this preview;
        // in the shell each Watch owns a duplicate of the shell's event.
        unsafe {
            let stop = if shell != 0 {
                let me = GetCurrentProcess();
                let mut stop = HANDLE::default();
                DuplicateHandle(
                    me,
                    HANDLE(shell as _),
                    me,
                    &mut stop,
                    0,
                    false,
                    DUPLICATE_SAME_ACCESS,
                )?;
                stop
            } else {
                let stop = CreateEventW(None, true, false, exit)?;
                if GetLastError() == ERROR_ALREADY_EXISTS {
                    CloseHandle(stop)?;
                    return Ok(None);
                }
                stop
            };
            FOREGROUND.set(true);
            Ok(Some(Self {
                _foreground: foreground,
                movement: None,
                stop,
                _sta: PhantomData,
            }))
        }
    }
    /// A preview's `--quit`. Never stops the shell (see [`Shell`]).
    pub fn quit() -> Result<()> {
        signal_exit(w!(r"Local\GlassV2.Preview.Exit"))
    }
    pub fn handle(&self) -> HANDLE {
        self.stop
    }
    pub fn stopped(&self) -> bool {
        // SAFETY: borrowed handle remains valid for this check.
        unsafe { WaitForSingleObject(self.stop, 0) != WAIT_TIMEOUT }
    }
    pub fn changed(&mut self) -> (bool, bool) {
        let foreground = FOREGROUND.replace(false);
        if foreground {
            let mut pid = 0;
            // SAFETY: foreground handle is borrowed and the process output is writable.
            unsafe {
                GetWindowThreadProcessId(GetForegroundWindow(), Some(&mut pid));
            }
            self.movement = if pid == 0 {
                None
            } else {
                hook(EVENT_OBJECT_LOCATIONCHANGE, pid).ok()
            };
        }
        (foreground, MOVED.replace(false))
    }
}
/// After a wait woke: no signal is set, no message waits (a [`wake`] is one) and no window took
/// the front or moved there. All that came was a hook's callback, for the pointer mostly: it runs
/// in here, so compare the counters it keeps afterwards.
pub fn only_hooks_woke(signals: &[HANDLE]) -> bool {
    let mut msg = MSG::default();
    // SAFETY: borrowed live handles, no wait; the message is left where it is.
    let (signal, message) = unsafe {
        (
            WaitForMultipleObjects(signals, false, 0) != WAIT_TIMEOUT,
            PeekMessageW(&mut msg, None, 0, 0, PM_NOREMOVE).as_bool(),
        )
    };
    !signal && !message && !FOREGROUND.get() && !MOVED.get()
}
#[test]
fn a_hook_callback_alone_is_no_wake_for_the_loop() -> Result<()> {
    // SAFETY: this test thread's own queue, event and message-only window.
    unsafe {
        let mut msg = MSG::default();
        while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {}
        let signal = CreateEventW(None, true, false, None)?;
        FOREGROUND.set(false);
        MOVED.set(false);
        let h = CreateWindowExW(
            WINDOW_EX_STYLE(0),
            w!("Static"),
            PCWSTR::null(),
            WINDOW_STYLE(0),
            0,
            0,
            0,
            0,
            Some(HWND_MESSAGE),
            None,
            None,
            None,
        )?;
        // (event 0x7001: private to this test)
        let pid = std::process::id();
        let hook = SetWinEventHook(0x7001, 0x7001, None, Some(changed), pid, 0, 0);
        NotifyWinEvent(0x7001, h, 0, 0);
        let wait = |ms| MsgWaitForMultipleObjectsEx(None, ms, QS_ALLINPUT, MWMO_INPUTAVAILABLE);
        assert_eq!(wait(1000), WAIT_OBJECT_0, "the callback wakes the wait");
        assert!(only_hooks_woke(&[signal]), "and nothing else is there");
        assert_eq!(wait(0), WAIT_TIMEOUT, "used up: the next wait sleeps");
        PostThreadMessageW(GetCurrentThreadId(), WM_NULL, WPARAM(0), LPARAM(0))?;
        assert!(!only_hooks_woke(&[signal]), "a wake from another thread");
        assert!(
            PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool(),
            "kept"
        );
        SetEvent(signal)?;
        assert!(!only_hooks_woke(&[signal]));
        ResetEvent(signal)?;
        MOVED.set(true);
        assert!(!only_hooks_woke(&[signal]), "the front window moved");
        MOVED.set(false);
        let _ = UnhookWinEvent(hook);
        DestroyWindow(h)?;
        CloseHandle(signal)
    }
}
pub fn wake() -> impl Fn() + Send + Sync + 'static {
    // The receiving STA marks itself gone (under the same lock) before its
    // thread ID can be reused, so a late sender never posts to a stranger.
    struct Alive(Arc<std::sync::Mutex<bool>>);
    impl Drop for Alive {
        fn drop(&mut self) {
            if let Ok(mut alive) = self.0.lock() {
                *alive = false;
            }
        }
    }
    thread_local!(static ALIVE: Alive = Alive(Arc::new(std::sync::Mutex::new(true))));
    let alive = ALIVE.with(|a| a.0.clone());
    // SAFETY: initialize the STA queue before another thread can notify it.
    let thread = unsafe {
        let _ = PeekMessageW(&mut MSG::default(), None, 0, 0, PM_NOREMOVE);
        GetCurrentThreadId()
    };
    move || {
        if let Ok(alive) = alive.lock()
            && *alive
        {
            // SAFETY: data-free notification to the live creating STA.
            unsafe {
                let _ = PostThreadMessageW(thread, WM_APP + 49, WPARAM(0), LPARAM(0));
            }
        }
    }
}
#[test]
fn wake_stops_after_its_thread_exits() {
    let w = std::thread::spawn(wake).join().expect("thread");
    // Posting would target a dead (possibly reused) thread ID; it must be skipped.
    w();
    let alive = std::thread::spawn(|| {
        let w = wake();
        w();
        let mut msg = MSG::default();
        // SAFETY: own queue, non-blocking.
        unsafe { PeekMessageW(&mut msg, None, WM_APP + 49, WM_APP + 49, PM_REMOVE).as_bool() }
    });
    assert!(alive.join().expect("thread"));
}
pub fn time() -> SYSTEMTIME {
    // SAFETY: GetLocalTime returns a copied value.
    unsafe { GetLocalTime() }
}
#[derive(Clone, Copy, PartialEq)]
pub struct Display {
    pub width: u32,
    pub percent: u32,
    pub maximized: bool,
    pub pixels: i32,
}
pub fn display() -> Display {
    // SAFETY: read-only queries on the primary display and borrowed foreground handle.
    unsafe {
        use windows::Win32::Graphics::Gdi::{MONITOR_DEFAULTTOPRIMARY, MonitorFromPoint};
        let monitor = MonitorFromPoint(POINT::default(), MONITOR_DEFAULTTOPRIMARY);
        let (mut dpi, mut y) = (96, 96);
        if GetDpiForMonitor(monitor, MDT_EFFECTIVE_DPI, &mut dpi, &mut y).is_err() {
            dpi = GetDpiForSystem()
        }
        let dpi = dpi.max(96);
        let pixels = GetSystemMetrics(SM_CXSCREEN).max(1);
        Display {
            width: pixels as u32 * 96 / dpi,
            percent: (dpi * 100 + 48) / 96,
            pixels,
            maximized: IsZoomed(GetForegroundWindow()).as_bool(),
        }
    }
}
struct Probe {
    width: i32,
    bottom: i32,
    limit: i32,
}
unsafe extern "system" fn bar(hwnd: HWND, ctx: LPARAM) -> windows::core::BOOL {
    // SAFETY: EnumWindows is synchronous with the stack probe. No mutable alias escapes.
    unsafe {
        let probe = &mut *(ctx.0 as *mut Probe);
        let mut r = RECT::default();
        if IsWindowVisible(hwnd).as_bool()
            && GetWindowRect(hwnd, &mut r).is_ok()
            && r.top.abs_diff(0) <= 8
            && r.left.abs_diff(0) <= 8
            && r.right.abs_diff(probe.width) <= 8
            && r.bottom > 8
            && r.bottom <= probe.limit
        {
            let mut pid = 0;
            GetWindowThreadProcessId(hwnd, Some(&mut pid));
            if crate::desktop::process_file(pid).is_ok_and(|s| {
                s.rsplit('\\')
                    .next()
                    .is_some_and(|n| n.eq_ignore_ascii_case("Glass.exe"))
            }) {
                probe.bottom = probe.bottom.max(r.bottom);
            }
        }
    }
    true.into()
}
impl Display {
    /// Primary V1 bar in physical pixels plus a logical six-pixel gap. In the shell the bar
    /// owns the top of the screen (its strip is reserved), so it sits at 0.
    pub fn preview_y(self, fallback: u32) -> i32 {
        if in_shell() {
            return 0;
        }
        let scale = |dip: u32| ((dip * self.percent + 50) / 100) as i32;
        let mut p = Probe {
            width: self.pixels,
            bottom: 0,
            limit: scale(80),
        };
        // SAFETY: enumeration finishes before the stack probe goes out of scope.
        unsafe {
            let _ = EnumWindows(Some(bar), LPARAM((&raw mut p) as isize));
        }
        (if p.bottom == 0 {
            scale(fallback)
        } else {
            p.bottom
        }) + scale(6)
    }
}

#[test]
fn isolated_exit() -> Result<()> {
    // SAFETY: use a process-local unnamed event, never signal an existing preview.
    unsafe {
        let event = CreateEventW(None, true, false, None)?;
        assert_eq!(WaitForSingleObject(event, 0), WAIT_TIMEOUT);
        SetEvent(event)?;
        assert_eq!(WaitForSingleObject(event, 0), WAIT_OBJECT_0);
        CloseHandle(event)
    }
}

/// On a fixed drive of this PC: a network one may sleep and asking it stalls, and a watch on a
/// removable one could keep it from being ejected.
pub fn on_fixed_drive(path: &std::path::Path) -> bool {
    use std::path::{Component, Prefix};
    let Some(Component::Prefix(p)) = path.components().next() else {
        return false;
    };
    let (Prefix::Disk(letter) | Prefix::VerbatimDisk(letter)) = p.kind() else {
        return false;
    };
    let root = windows::core::HSTRING::from(format!(r"{}:\", letter as char));
    // SAFETY: a drive root string. 3 is DRIVE_FIXED.
    unsafe { windows::Win32::Storage::FileSystem::GetDriveTypeW(&root) == 3 }
}
/// Wake once for each coalesced V2 profile change. No polling or UI disk I/O.
pub struct Changes {
    stop: std::sync::Arc<std::os::windows::io::OwnedHandle>,
    worker: Option<std::thread::JoinHandle<()>>,
}
struct Directory(HANDLE);
// SAFETY: change notification handles are process-wide and moved to just one worker.
unsafe impl Send for Directory {}
impl Drop for Directory {
    fn drop(&mut self) {
        // SAFETY: sole owner and no outstanding wait.
        unsafe {
            let _ = windows::Win32::Storage::FileSystem::FindCloseChangeNotification(self.0);
        }
    }
}
impl Changes {
    pub fn new(path: &std::path::Path, refresh: impl FnMut() + Send + 'static) -> Result<Self> {
        Self::watch(path, true, refresh)
    }
    pub fn names(path: &std::path::Path, refresh: impl FnMut() + Send + 'static) -> Result<Self> {
        Self::watch(path, false, refresh)
    }
    fn watch(
        path: &std::path::Path,
        writes: bool,
        mut refresh: impl FnMut() + Send + 'static,
    ) -> Result<Self> {
        use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
        use windows::Win32::Storage::FileSystem::*;
        // SAFETY: read-only directory notice, no subtree. Each returned handle gets one owner.
        let (dir, stop) = unsafe {
            let dir = Directory(FindFirstChangeNotificationW(
                &windows::core::HSTRING::from(path.as_os_str()),
                false,
                if writes {
                    FILE_NOTIFY_CHANGE_FILE_NAME | FILE_NOTIFY_CHANGE_LAST_WRITE
                } else {
                    FILE_NOTIFY_CHANGE_FILE_NAME
                },
            )?);
            let stop = std::sync::Arc::new(OwnedHandle::from_raw_handle(
                CreateEventW(None, true, false, None)?.0,
            ));
            (dir, stop)
        };
        let event = stop.clone();
        let worker = std::thread::Builder::new()
            .name("glass-config".into())
            .spawn(move || {
                let dir = dir;
                // SAFETY: both handle owners stay alive until the worker leaves this function.
                unsafe {
                    let handles = [HANDLE(event.as_raw_handle()), dir.0];
                    while WaitForMultipleObjects(&handles, false, INFINITE).0 == 1 {
                        if FindNextChangeNotification(dir.0).is_err() {
                            break;
                        }
                        refresh();
                    }
                }
            })
            .map_err(|_| windows::core::Error::from(E_FAIL))?;
        Ok(Self {
            stop,
            worker: Some(worker),
        })
    }
}
impl Drop for Changes {
    fn drop(&mut self) {
        use std::os::windows::io::AsRawHandle;
        // SAFETY: event is owned by both ends and remains valid until join.
        unsafe {
            let _ = SetEvent(HANDLE(self.stop.as_raw_handle()));
        }
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

/// Windows colourization proxy. Never open a wallpaper file or sample the screen.
pub fn accent() -> u32 {
    let mut color = 0;
    // SAFETY: DWM writes only the two output scalars.
    unsafe {
        let _ = windows::Win32::Graphics::Dwm::DwmGetColorizationColor(
            &mut color,
            &mut Default::default(),
        );
    }
    color
}

/// Current user's Windows short-time convention. No file or setting writes.
pub fn clock_24h() -> bool {
    use windows::Win32::System::Registry::*;
    let mut value = [0u16; 4];
    let mut bytes = size_of_val(&value) as u32;
    // SAFETY: fixed registry key with a bounded, typed string destination.
    unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            w!(r"Control Panel\International"),
            w!("iTime"),
            RRF_RT_REG_SZ,
            None,
            Some(value.as_mut_ptr().cast()),
            Some(&mut bytes),
        )
        .is_ok()
            && value[0] == u16::from(b'1')
    }
}

pub fn screen_width() -> i32 {
    // SAFETY: read-only primary monitor metric. No DPI lookup needed.
    unsafe { GetSystemMetrics(SM_CXSCREEN).max(1) }
}
/// Height available on the same primary monitor as the preview, in physical pixels.
pub fn screen_height() -> u32 {
    // SAFETY: no pointers, single read-only system metric.
    unsafe { GetSystemMetrics(SM_CYSCREEN).max(1) as u32 }
}

pub fn glass_tone() -> u32 {
    wallpaper_tone().unwrap_or(0x182233)
}

/// Average just the top strip of the Windows theme cache. Never read screen
/// pixels, resolve the original photo or save a filename or image.
pub fn wallpaper_tone() -> Option<u32> {
    use windows::{
        Win32::{Graphics::Imaging::*, System::Com::*},
        core::HSTRING,
    };
    let path = std::path::PathBuf::from(std::env::var_os("APPDATA")?)
        .join(r"Microsoft\Windows\Themes\TranscodedWallpaper");
    let meta = path.symlink_metadata().ok()?;
    if !meta.is_file() || meta.len() > 32 * 1024 * 1024 {
        return None;
    }
    // Multiple launcher threads read the same strip. Keep only the resulting RGB
    // and file version. Never hold the cache lock through WIC calls.
    static TONE: std::sync::Mutex<Option<(std::time::SystemTime, u64, u32)>> =
        std::sync::Mutex::new(None);
    let modified = meta.modified().ok();
    if let Some(version) = modified
        && let Ok(cache) = TONE.lock()
        && let Some((stamp, len, color)) = *cache
        && (stamp, len) == (version, meta.len())
    {
        return Some(color);
    }
    // SAFETY: caller has a COM apartment. WIC owns its decoder, the clip is
    // bounded by the frame, and each row has exactly width * 4 writable bytes.
    unsafe {
        let factory: IWICImagingFactory =
            CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER).ok()?;
        let decoder = factory
            .CreateDecoderFromFilename(
                &HSTRING::from(path.as_os_str()),
                None,
                GENERIC_READ,
                WICDecodeMetadataCacheOnDemand,
            )
            .ok()?;
        let frame = decoder.GetFrame(0).ok()?;
        let (mut w, mut h) = (0, 0);
        frame.GetSize(&mut w, &mut h).ok()?;
        if !(1..=8192).contains(&w) || !(1..=8192).contains(&h) {
            return None;
        }
        let rows = (h / 32).clamp(1, 32);
        let rect = WICRect {
            X: 0,
            Y: 0,
            Width: w as i32,
            Height: rows as i32,
        };
        let source = WICConvertBitmapSource(&GUID_WICPixelFormat32bppBGRA, &frame).ok()?;
        let mut pixels = vec![0; (w * rows * 4) as usize];
        source.CopyPixels(&rect, w * 4, &mut pixels).ok()?;
        let mut sum = [0u32; 3];
        for pixel in pixels.as_chunks::<4>().0 {
            for (s, byte) in sum.iter_mut().zip(pixel) {
                *s += u32::from(*byte);
            }
        }
        let [b, g, r] = sum.map(|v| v / (w * rows));
        let color = 0xff000000 | (r << 16) | (g << 8) | b;
        if let Some(version) = modified
            && let Ok(mut cache) = TONE.lock()
        {
            *cache = Some((version, meta.len(), color));
        }
        Some(color)
    }
}

/// A second invocation signals the retained host. No foreground hook, file,
/// payload, shared window handle or external window enumeration.
pub struct Surface {
    toggle: HANDLE,
    stop: HANDLE,
    cache_until: std::sync::OnceLock<std::time::Instant>,
    on_expiry: std::sync::Mutex<Option<fn()>>,
    warm: std::sync::atomic::AtomicBool,
}
// SAFETY: the handles are thread-independent kernel events. The last Arc
// closes them only after the router and worker have both finished waiting.
unsafe impl Send for Surface {}
// SAFETY: event operations are synchronized by the kernel.
unsafe impl Sync for Surface {}
impl Surface {
    /// Whether this start came from `warm_live` (mount parked, do not show);
    /// true once. A user press during the warm start arrives as `requested`.
    pub fn take_warm(&self) -> bool {
        self.warm.swap(false, std::sync::atomic::Ordering::AcqRel)
    }
    /// The router retains the surface while its CPU cache can be reused.
    /// Expiry and shutdown release the bytes. A new launch takes them over.
    pub fn release_on_expiry(&self, release: fn()) {
        *self.on_expiry.lock().unwrap_or_else(|e| e.into_inner()) = Some(release);
    }
    fn hand_off_cache(&self) {
        self.on_expiry
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .take();
    }
    pub fn keep_cache_until(&self, deadline: std::time::Instant) {
        let _ = self.cache_until.set(deadline);
    }
    pub fn open(name: &str, fixture: bool) -> Result<Option<Self>> {
        // The router's route triggers are auto-reset: its WaitForMultipleObjects consumes them.
        Self::create(name, fixture, !name.starts_with("route-"))
    }
    fn create(name: &str, fixture: bool, manual: bool) -> Result<Option<Self>> {
        use windows::core::HSTRING;
        let id = format!(r"Local\GlassV2.Surface.{name}.{fixture}");
        // SAFETY: keep the named event handles until this STA finishes waiting.
        unsafe {
            let toggle = CreateEventW(None, manual, false, &HSTRING::from(&id))?;
            if GetLastError() == ERROR_ALREADY_EXISTS {
                let result = SetEvent(toggle);
                let _ = CloseHandle(toggle);
                result?;
                return Ok(None);
            }
            let stop = match CreateEventW(None, true, false, &HSTRING::from(format!("{id}.Stop"))) {
                Ok(h) => h,
                Err(e) => {
                    let _ = CloseHandle(toggle);
                    return Err(e);
                }
            };
            Ok(Some(Self {
                toggle,
                stop,
                cache_until: Default::default(),
                on_expiry: Default::default(),
                warm: Default::default(),
            }))
        }
    }
    pub fn quit(name: &str) {
        for fixture in [false, true] {
            let id = windows::core::HSTRING::from(format!(
                r"Local\GlassV2.Surface.{name}.{fixture}.Stop"
            ));
            // SAFETY: set only our process family's payload-free exit signal.
            unsafe {
                if let Ok(h) = OpenEventW(EVENT_MODIFY_STATE, false, &id) {
                    let _ = SetEvent(h);
                    let _ = CloseHandle(h);
                }
            }
        }
    }
    /// Re-queue a consumed request for the router after a failed wake.
    pub fn again(&self) {
        // SAFETY: owned event handle, payload-free signal.
        unsafe {
            let _ = SetEvent(self.toggle);
        }
    }
    pub fn signals(&self) -> [HANDLE; 2] {
        [self.toggle, self.stop]
    }
    pub fn stopped(&self) -> bool {
        // SAFETY: owned stop event, non-blocking query.
        unsafe { WaitForSingleObject(self.stop, 0) != WAIT_TIMEOUT }
    }
    pub fn requested(&self) -> bool {
        // MsgWaitForMultipleObjectsEx must not consume a surface request.
        // SAFETY: only the worker (or router after join) acknowledges it.
        unsafe {
            if WaitForSingleObject(self.toggle, 0) != WAIT_OBJECT_0 {
                return false;
            }
            let _ = ResetEvent(self.toggle);
            true
        }
    }
}
impl Drop for Surface {
    fn drop(&mut self) {
        if let Some(release) = self
            .on_expiry
            .get_mut()
            .unwrap_or_else(|e| e.into_inner())
            .take()
        {
            release();
        }
        // SAFETY: both owned handles, no waits remain.
        unsafe {
            let _ = CloseHandle(self.stop);
            let _ = CloseHandle(self.toggle);
        }
    }
}
#[test]
fn a_listened_press_survives_the_wait_that_wakes_on_it() -> Result<()> {
    let name = format!("listen-fixture-{}", std::process::id());
    let part = listen(&name)?.expect("first listener");
    assert!(ask(&name)?);
    // The part's message loop wakes on the event (as MsgWaitForMultipleObjectsEx does)...
    // SAFETY: the listener's own event, alive for the call.
    let woke = unsafe { WaitForSingleObject(part.signals()[0], 0) };
    assert_eq!(woke, WAIT_OBJECT_0);
    // ...and the press is still there to take, once.
    assert!(part.requested() && !part.requested());
    Ok(())
}
#[test]
fn independent_surface_requests() -> Result<()> {
    let name = format!("fixture-{}", std::process::id());
    let first = Surface::open(&name, true)?.expect("first instance");
    let other = Surface::open(&name, false)?.expect("independent");
    assert!(Surface::open(&name, true)?.is_none());
    assert_eq!(
        // SAFETY: mirror the STA waking up before its event loop consumes the command.
        unsafe { WaitForSingleObject(first.toggle, 0) },
        WAIT_OBJECT_0
    );
    assert!(first.requested() && !first.requested() && !other.requested());
    Surface::quit(&name);
    assert!(first.stopped() && other.stopped());
    Ok(())
}

use std::sync::Arc;
#[cfg(not(test))]
const NAMES: [&str; 3] = ["spotlight", "apps", "mission"];
#[cfg(test)]
const NAMES: [&str; 3] = ["test-a", "test-b", "test-c"];

fn locked<T>(f: impl FnOnce() -> Result<T>) -> Result<T> {
    // SAFETY: a short-lived kernel mutex serializes route creation and final
    // shutdown. No shell or rendering calls run while the mutex is held.
    unsafe {
        let lock = CreateMutexW(None, false, w!(r"Local\GlassV2.Surface.Start"))?;
        if !matches!(
            WaitForSingleObject(lock, 3000),
            WAIT_OBJECT_0 | WAIT_ABANDONED
        ) {
            let _ = CloseHandle(lock);
            return Err(E_FAIL.into());
        }
        let result = f();
        let _ = ReleaseMutex(lock);
        let _ = CloseHandle(lock);
        result
    }
}
/// Each screen has a press route and a warm route (index + NAMES.len()).
const ROUTES: usize = 2 * NAMES.len();
fn route_name(i: usize) -> String {
    if i < NAMES.len() {
        NAMES[i].to_owned()
    } else {
        format!("{}-warm", NAMES[i - NAMES.len()])
    }
}
fn signal(name: &str) -> Result<bool> {
    let id = windows::core::HSTRING::from(format!(r"Local\GlassV2.Surface.route-{name}.false"));
    // SAFETY: payload-free, current-session event, closed before returning.
    unsafe {
        match OpenEventW(EVENT_MODIFY_STATE, false, &id) {
            Ok(h) => {
                let result = SetEvent(h);
                let _ = CloseHandle(h);
                result?;
                Ok(true)
            }
            Err(e) if e.code() == ERROR_FILE_NOT_FOUND.to_hresult() => Ok(false),
            Err(e) => Err(e),
        }
    }
}
/// Whether a router owns this route, without pressing it.
fn owned(name: &str) -> Result<bool> {
    let id = windows::core::HSTRING::from(format!(r"Local\GlassV2.Surface.route-{name}.false"));
    // SAFETY: existence check only, closed before returning.
    unsafe {
        match OpenEventW(SYNCHRONIZATION_SYNCHRONIZE, false, &id) {
            Ok(h) => {
                let _ = CloseHandle(h);
                Ok(true)
            }
            Err(e) if e.code() == ERROR_FILE_NOT_FOUND.to_hresult() => Ok(false),
            Err(e) => Err(e),
        }
    }
}
/// Launcher fast path. Start the executable only if there is no resident router.
pub fn trigger_live(name: &str) -> Result<bool> {
    if !NAMES.contains(&name) {
        return Err(E_INVALIDARG.into());
    }
    locked(|| signal(name))
}

/// Start a screen parked (pre-warm) on its own route, so a user press in the same
/// moment is never merged into it. False if no router runs; a running screen ignores it.
pub fn warm_live(name: &str) -> Result<bool> {
    if !NAMES.contains(&name) {
        return Err(E_INVALIDARG.into());
    }
    locked(|| signal(&format!("{name}-warm")))
}

/// Windows that run in their own `GlassV2.exe` process (each guards its own single instance),
/// so opening one never grows the shell's memory or waits on its threads.
fn window_args(name: &str) -> Option<&'static [&'static str]> {
    Some(match name {
        "settings" => &["--settings"],
        "force-quit" => &["--force-quit"],
        // Ctrl+Alt+Esc (keys.rs), never a Dock or menu launch.
        "force-quit-key" => &["--force-quit", "--over-game"],
        "games" => &["--games", "--live"],
        "prompter" => &["--prompter"],
        "prompter-edit" => &["--prompter-edit"],
        "scroll-shot" => &["--scroll-shot"],
        "about" => &["--about"],
        _ => return None,
    })
}
#[test]
fn windows_open_their_own_process() {
    assert_eq!(window_args("games"), Some(&["--games", "--live"][..]));
    assert_eq!(window_args("force-quit"), Some(&["--force-quit"][..]));
    // Only the owner's hotkey asks for this one.
    assert_eq!(
        window_args("force-quit-key"),
        Some(&["--force-quit", "--over-game"][..])
    );
    assert_eq!(window_args("prompter"), Some(&["--prompter"][..]));
    assert_eq!(window_args("prompter-edit"), Some(&["--prompter-edit"][..]));
    assert!(window_args("spotlight").is_none() && window_args("x").is_none());
}
/// Used by the live Dock, bar, hotkeys and desktop menu: a resident screen ("spotlight",
/// "apps", "mission") or a window ("settings", "force-quit", "games", "about"). The CLI
/// fallback checks again under the startup mutex in case another launcher started the router.
pub fn launch_surface(name: &str) -> Result<()> {
    let args: Vec<String> = match window_args(name) {
        Some(args) => args.iter().map(|a| (*a).to_owned()).collect(),
        None if trigger_live(name)? => return Ok(()),
        None => vec![format!("--{name}")],
    };
    // The running shell has About itself, and the empty glass Settings and Games start on,
    // ready at once (glass windows.rs, which drops the ask while Games is open).
    let shell = matches!(name, "about" | "settings" | "games")
        && ask(&format!("window-{name}")).unwrap_or(false);
    if name == "about" && shell {
        return Ok(());
    }
    let exe = std::env::current_exe().map_err(|_| E_FAIL)?;
    std::process::Command::new(exe)
        .args(args)
        .spawn()
        .map_err(|_| E_FAIL)?;
    Ok(())
}

pub fn resident(first: usize, launch: fn(usize, Arc<Surface>) -> bool) -> Result<()> {
    NAMES.get(first).ok_or(E_INVALIDARG)?;
    route(Some(first), None, launch)
}
/// The shell's router: owns the routes until the shell stops, never exits
/// when the last surface closes. Returns at once if another router owns them.
pub fn resident_until(shell: Shell, launch: fn(usize, Arc<Surface>) -> bool) -> Result<()> {
    route(None, Some(shell), launch)
}
fn route(
    first: Option<usize>,
    shell: Option<Shell>,
    launch: fn(usize, Arc<Surface>) -> bool,
) -> Result<()> {
    use std::{os::windows::io::AsRawHandle, thread::JoinHandle};
    let mut triggers = Vec::new();
    if !locked(|| {
        match first {
            Some(first) if signal(NAMES[first])? => return Ok(false),
            // The shell never presses a route: if an older router process owns
            // them, ask its screens to finish so it exits; the shell retries.
            None if owned(NAMES[0])? => {
                NAMES.iter().for_each(|n| Surface::quit(n));
                return Ok(false);
            }
            _ => {}
        }
        for i in 0..ROUTES {
            let name = route_name(i);
            triggers.push(Surface::open(&format!("route-{name}"), false)?.ok_or(E_FAIL)?);
        }
        Ok(true)
    })? {
        return Ok(());
    }
    // The first invocation belongs to this thread. Keep it distinct from a
    // second trigger arriving before the first worker has started.
    let mut next = first;
    let mut active: Vec<(usize, Arc<Surface>, JoinHandle<bool>)> = vec![];
    let mut cached: Vec<(usize, Arc<Surface>, std::time::Instant)> = vec![];
    let mut failed = false;
    loop {
        let i = if let Some(first) = next.take() {
            first
        } else {
            let mut handles: Vec<_> = triggers.iter().map(|t| t.toggle).collect();
            handles.extend(active.iter().map(|(_, _, h)| HANDLE(h.as_raw_handle())));
            // Only the stop signal and CPU cache survive a retired graphics STA.
            handles.extend(cached.iter().map(|(_, watch, _)| watch.stop));
            let quit = handles.len();
            handles.extend(shell.map(Shell::handle));
            let timeout = cached
                .iter()
                .map(|(_, _, until)| {
                    until
                        .saturating_duration_since(std::time::Instant::now())
                        .as_millis() as u32
                })
                .min()
                .unwrap_or(INFINITE);
            // SAFETY: each event and join handle lives through this blocking wait.
            let result = unsafe { WaitForMultipleObjects(&handles, false, timeout) };
            let i = result.0 as usize;
            if shell.is_some() && i == quit {
                for (_, watch, _) in &active {
                    // SAFETY: the surface's own stop event, alive in its Arc.
                    let _ = unsafe { SetEvent(watch.stop) };
                }
                for (_, _, task) in active {
                    let _ = task.join();
                }
                return Ok(());
            }
            if result == WAIT_TIMEOUT && !cached.is_empty() {
                handles.len()
            } else {
                if i >= handles.len() {
                    return Err(windows::core::Error::from_thread());
                }
                i
            }
        };
        if i >= ROUTES {
            if i >= ROUTES + active.len() {
                cached.retain(|(_, w, t)| !w.stopped() && *t > std::time::Instant::now());
            } else {
                let (id, watch, task) = active.swap_remove(i - ROUTES);
                failed |= !task.join().unwrap_or(false);
                if watch.requested() {
                    watch.hand_off_cache();
                    next = Some(id)
                } else if let Some(deadline) = watch.cache_until.get().copied()
                    && !watch.stopped()
                {
                    cached.push((id, watch, deadline));
                }
            }
            if shell.is_none() && active.is_empty() && cached.is_empty() && next.is_none() {
                next = locked(|| {
                    // A launcher can race the last join. Drain the pending
                    // event or remove the names before letting it start again.
                    let pending = triggers.iter().position(|t| {
                        // SAFETY: the router alone consumes these auto-reset events.
                        unsafe { WaitForSingleObject(t.toggle, 0) == WAIT_OBJECT_0 }
                    });
                    if pending.is_none() {
                        triggers.clear()
                    }
                    Ok(pending)
                })?;
                if next.is_none() {
                    return if failed { Err(E_FAIL.into()) } else { Ok(()) };
                }
            }
        } else if let Some((_, watch, _)) = active.iter().find(|(id, _, _)| *id == i % NAMES.len())
        {
            // A running screen is already warm: only a user press reaches it.
            if i < NAMES.len() {
                watch.again();
            }
        } else {
            let (i, warm) = (i % NAMES.len(), i >= NAMES.len());
            if let Some(pos) = cached.iter().position(|(id, _, _)| *id == i) {
                let (_, watch, _) = cached.swap_remove(pos);
                watch.hand_off_cache();
            }
            // One route failing to start costs that press; the other surfaces keep running.
            let Ok(Some(watch)) = Surface::open(NAMES[i], false) else {
                if shell.is_none() && active.is_empty() && cached.is_empty() {
                    return Err(E_FAIL.into());
                }
                failed = true;
                continue;
            };
            watch.warm.store(warm, std::sync::atomic::Ordering::Release);
            let watch = Arc::new(watch);
            let receiver = watch.clone();
            match std::thread::Builder::new()
                .name(format!("glass-{}", NAMES[i]))
                .spawn(move || launch(i, receiver))
            {
                Ok(task) => active.push((i, watch, task)),
                Err(_) if shell.is_none() && active.is_empty() && cached.is_empty() => {
                    return Err(E_FAIL.into());
                }
                Err(_) => failed = true,
            }
        }
    }
}
#[test]
fn resident_routes_without_a_desktop_action() -> Result<()> {
    assert!(launch_surface("unknown").is_err());
    assert!(resident(9, |_, _| panic!("unexpected dispatch")).is_err());
    Ok(())
}

#[test]
fn shell_watches_share_one_stop() -> Result<()> {
    use std::sync::atomic::Ordering::Release;
    // SAFETY: unnamed test event, never the live preview name; closed at the end.
    let stop = unsafe { CreateEventW(None, true, false, None)? };
    SHELL.store(stop.0 as usize, Release);
    let (a, b) = (Watch::new()?.ok_or(E_FAIL)?, Watch::new()?.ok_or(E_FAIL)?);
    assert!(!a.stopped() && !b.stopped());
    assert_ne!(a.handle(), b.handle(), "each Watch owns a duplicate");
    // SAFETY: as above.
    unsafe { SetEvent(stop)? };
    assert!(a.stopped() && b.stopped());
    drop((a, b));
    assert!(
        Shell(stop.0 as usize).stopped(),
        "duplicates closed, shell event kept"
    );
    SHELL.store(0, Release);
    // SAFETY: as above.
    unsafe { CloseHandle(stop) }
}
/// The router tests share the test route names.
#[cfg(test)]
static ROUTES_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());
#[test]
fn shell_router_stays_until_stop() -> Result<()> {
    use std::sync::atomic::{AtomicUsize, Ordering::SeqCst};
    use std::time::{Duration, Instant};
    let _routes = ROUTES_LOCK.lock();
    static RUNS: AtomicUsize = AtomicUsize::new(0);
    fn run(_: usize, _: Arc<Surface>) -> bool {
        RUNS.fetch_add(1, SeqCst);
        true
    }
    let runs = |n| {
        let until = Instant::now() + Duration::from_secs(3);
        while RUNS.load(SeqCst) < n && Instant::now() < until {
            std::thread::sleep(Duration::from_millis(5));
        }
        RUNS.load(SeqCst)
    };
    // SAFETY: unnamed test event, closed after the router has returned.
    let stop = unsafe { CreateEventW(None, true, false, None)? };
    let shell = Shell(stop.0 as usize);
    let router = std::thread::spawn(move || resident_until(shell, run));
    let until = Instant::now() + Duration::from_secs(3);
    while !trigger_live(NAMES[2])? {
        assert!(Instant::now() < until, "router never took the routes");
        std::thread::sleep(Duration::from_millis(5));
    }
    assert_eq!(runs(1), 1);
    // The surface has finished; unlike a lone router, the shell's stays.
    std::thread::sleep(Duration::from_millis(50));
    assert!(trigger_live(NAMES[2])?);
    assert_eq!(runs(2), 2);
    // SAFETY: as above.
    unsafe { SetEvent(stop)? };
    router.join().map_err(|_| E_FAIL)??;
    // SAFETY: as above.
    unsafe { CloseHandle(stop)? };
    assert!(!trigger_live(NAMES[2])?, "routes released at shell stop");
    Ok(())
}
#[test]
fn shell_router_never_presses_another_router() -> Result<()> {
    use std::sync::atomic::{AtomicUsize, Ordering::SeqCst};
    use std::time::{Duration, Instant};
    let _routes = ROUTES_LOCK.lock();
    static PRESSES: AtomicUsize = AtomicUsize::new(0);
    fn run(_: usize, watch: Arc<Surface>) -> bool {
        PRESSES.fetch_add(1, SeqCst);
        while !watch.stopped() {
            std::thread::sleep(Duration::from_millis(5));
        }
        true
    }
    let old = std::thread::spawn(|| resident(1, run).is_ok());
    let until = Instant::now() + Duration::from_secs(3);
    while PRESSES.load(SeqCst) == 0 {
        assert!(Instant::now() < until, "old router never started");
        std::thread::sleep(Duration::from_millis(5));
    }
    // SAFETY: unnamed test event, closed below.
    let stop = unsafe { CreateEventW(None, true, false, None)? };
    // Returns at once: the names are taken, and the old router is asked to finish.
    resident_until(Shell(stop.0 as usize), run)?;
    assert!(old.join().map_err(|_| E_FAIL)?, "old router exits cleanly");
    assert_eq!(PRESSES.load(SeqCst), 1, "the shell pressed no route");
    // SAFETY: as above.
    unsafe { CloseHandle(stop) }
}
#[test]
fn resident_fanout_and_last_exit() -> Result<()> {
    use std::sync::atomic::{AtomicUsize, Ordering};
    let _routes = ROUTES_LOCK.lock();
    static SEEN: AtomicUsize = AtomicUsize::new(0);
    static RELEASED: AtomicUsize = AtomicUsize::new(0);
    fn run(i: usize, watch: Arc<Surface>) -> bool {
        SEEN.fetch_or(1 << i, Ordering::SeqCst);
        if i == 0 {
            if !trigger_live(NAMES[0]).unwrap_or(false) || resident(1, run).is_err() {
                return false;
            }
            let until = std::time::Instant::now() + std::time::Duration::from_secs(3);
            let mut toggled = false;
            while (!toggled || SEEN.load(Ordering::SeqCst) != 3)
                && std::time::Instant::now() < until
            {
                toggled |= watch.requested();
                std::thread::sleep(std::time::Duration::from_millis(5));
            }
            return toggled;
        }
        watch.release_on_expiry(|| {
            RELEASED.fetch_add(1, Ordering::SeqCst);
        });
        watch.keep_cache_until(std::time::Instant::now() + std::time::Duration::from_millis(40));
        true
    }
    resident(0, run)?;
    assert!(!trigger_live(NAMES[1])?);
    assert_eq!(RELEASED.load(Ordering::SeqCst), 1);
    assert_eq!(SEEN.load(Ordering::SeqCst), 3);
    Ok(())
}
#[test]
fn warm_start_keeps_a_user_press() -> Result<()> {
    use std::sync::atomic::{AtomicUsize, Ordering::SeqCst};
    use std::time::{Duration, Instant};
    let _routes = ROUTES_LOCK.lock();
    // bit 0: started, 1: started warm, 2: a user press arrived, 3: started twice.
    static SEEN: AtomicUsize = AtomicUsize::new(0);
    fn run(_: usize, watch: Arc<Surface>) -> bool {
        if SEEN.fetch_or(1, SeqCst) & 1 != 0 {
            SEEN.fetch_or(8, SeqCst);
        }
        if watch.take_warm() {
            SEEN.fetch_or(2, SeqCst);
        }
        let until = Instant::now() + Duration::from_secs(3);
        while Instant::now() < until && !watch.stopped() {
            if watch.requested() {
                SEEN.fetch_or(4, SeqCst);
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        true
    }
    assert!(warm_live("unknown").is_err());
    // SAFETY: unnamed test event, closed after the router has returned.
    let stop = unsafe { CreateEventW(None, true, false, None)? };
    let shell = Shell(stop.0 as usize);
    let router = std::thread::spawn(move || resident_until(shell, run));
    let until = Instant::now() + Duration::from_secs(3);
    while !warm_live(NAMES[1])? {
        assert!(Instant::now() < until, "router never took the routes");
        std::thread::sleep(Duration::from_millis(5));
    }
    // The user presses in the same moment: never merged into the warm start.
    assert!(trigger_live(NAMES[1])?);
    let shown = || {
        let seen = SEEN.load(SeqCst);
        seen & 1 != 0 && (seen & 2 == 0 || seen & 4 != 0)
    };
    let until = Instant::now() + Duration::from_secs(3);
    while !shown() && Instant::now() < until {
        std::thread::sleep(Duration::from_millis(5));
    }
    assert!(
        warm_live(NAMES[1])?,
        "a running screen ignores a warm press"
    );
    std::thread::sleep(Duration::from_millis(50));
    // SAFETY: as above.
    unsafe { SetEvent(stop)? };
    router.join().map_err(|_| E_FAIL)??;
    // SAFETY: as above.
    unsafe { CloseHandle(stop)? };
    let seen = SEEN.load(SeqCst);
    assert!(shown() && seen & 8 == 0, "{seen:b}");
    Ok(())
}
