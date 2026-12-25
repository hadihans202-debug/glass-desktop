//! `--shell` only (never previews, tests or proofs): V2 takes over the desktop as V1 does.
//! Explorer's taskbars hidden and on auto-hide (V1 TrayService.cs `Taskbar`), a work-area strip
//! under the menu bar on the primary monitor (MenuBar.cs `Reserve`), Windows' own banners off
//! per app (Notify.cs `WindowsBanners`) and WindowFX's minimise/restore effects off
//! (MinimizeFx.cs `SetWindowFx`). Windows' own minimise animation is the Dock's (dock/genie.rs).
//! Every change is written to the restore file first; `restore` undoes exactly what it lists:
//! on quit, sign-out, a panic, a native crash, `GlassV2.exe --restore`, and at the next start.
//! While the taskbar is hidden the shell hosts the tray icons itself (`tray_host.rs`).
#[path = "tray_host.rs"]
mod tray_host;
use std::{
    cell::Cell,
    io::{self, Write},
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicIsize, AtomicU8, Ordering::SeqCst},
        mpsc,
    },
    time::{Duration, Instant},
};
use windows::{
    Win32::{
        Foundation::*,
        Graphics::Gdi::*,
        System::{LibraryLoader::GetModuleHandleW, Registry::*, Threading::*},
        UI::{Accessibility::*, HiDpi::*, Shell::*, WindowsAndMessaging::*},
    },
    core::{HSTRING, PCWSTR, PWSTR, Result, w},
};

/// What the shell wants taken over right now.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Want {
    /// Explorer's taskbars hidden and on auto-hide.
    pub hide: bool,
    /// The work-area strip under the menu bar, in DIP (0: none).
    pub strip: u32,
    /// Windows' own banners off for the apps whose banners V2 shows.
    pub banners: bool,
    /// WindowFX's minimise/restore effects off (the Dock plays its own).
    pub wfx: bool,
}

/// What V2 changed, with the values to put back. Saved before each change.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Record {
    /// Our app-bar window (0: none registered).
    pub appbar: isize,
    pub hidden: bool,
    /// Auto-hide was off and we switched it on.
    pub autohide: bool,
    /// Apps whose banners we switched off (they had no setting of their own).
    pub banners: Vec<String>,
    /// WindowFX's minimise and restore values before ours.
    pub wfx: Option<[String; 2]>,
}
impl Record {
    fn text(&self) -> String {
        let mut s = format!(
            "appbar={}\nhidden={}\nautohide={}\nbanners={}\n",
            self.appbar,
            u8::from(self.hidden),
            u8::from(self.autohide),
            self.banners.join("|")
        );
        if let Some([m, r]) = &self.wfx {
            s += &format!("wfx_minimize={m}\nwfx_restore={r}\n");
        }
        s
    }
    fn parse(text: &str) -> Self {
        let mut r = Self::default();
        let (mut m, mut x) = (None, None);
        for (k, v) in text.lines().filter_map(|l| l.split_once('=')) {
            match k {
                "appbar" => r.appbar = v.parse().unwrap_or(0),
                "hidden" => r.hidden = v == "1",
                "autohide" => r.autohide = v == "1",
                "banners" => {
                    r.banners = v
                        .split('|')
                        .filter(|a| !a.is_empty())
                        .map(Into::into)
                        .collect()
                }
                "wfx_minimize" => m = Some(v.to_owned()),
                "wfx_restore" => x = Some(v.to_owned()),
                _ => {}
            }
        }
        r.wfx = m.zip(x).map(|(m, x)| [m, x]);
        r
    }
}

/// `%LOCALAPPDATA%\GlassV2\desktop-restore.txt`
fn path() -> io::Result<PathBuf> {
    let base = std::env::var_os("LOCALAPPDATA").ok_or(io::ErrorKind::NotFound)?;
    Ok(PathBuf::from(base).join(r"GlassV2\desktop-restore.txt"))
}
fn load(path: &Path) -> Option<Record> {
    std::fs::read_to_string(path)
        .ok()
        .map(|t| Record::parse(&t))
}
/// Complete files only (a power cut leaves the old one); nothing left to undo: no file.
fn save(path: &Path, rec: &Record) -> io::Result<()> {
    if *rec == Record::default() {
        return match std::fs::remove_file(path) {
            Err(e) if e.kind() != io::ErrorKind::NotFound => Err(e),
            _ => Ok(()),
        };
    }
    std::fs::create_dir_all(path.parent().ok_or(io::ErrorKind::InvalidInput)?)?;
    let tmp = path.with_extension("tmp");
    let mut f = std::fs::File::create(&tmp)?;
    f.write_all(rec.text().as_bytes())?;
    f.sync_data()?;
    drop(f);
    std::fs::rename(tmp, path)
}

/// The desktop as `sync` sees it (a fake in tests).
trait Desk {
    fn autohide(&mut self) -> bool;
    /// False: Explorer gave no answer (hung); it stays listed for `--restore` / the next start.
    fn set_autohide(&mut self, on: bool) -> bool;
    fn show_bars(&mut self, show: bool);
    /// Apps with no banner setting of their own, Windows' own prompts left out.
    fn eligible(&mut self) -> Vec<String>;
    fn banner(&mut self, app: &str, off: bool);
    /// None: WindowFX isn't installed.
    fn wfx(&mut self) -> Option<[String; 2]>;
    fn set_wfx(&mut self, values: &[String; 2]);
    fn unreserve(&mut self, appbar: isize);
}

/// Moves the desktop to `want`. Taking something saves the record first, giving it back
/// saves after, so the file always lists at least what is changed.
fn sync(
    rec: &mut Record,
    want: Want,
    d: &mut impl Desk,
    save: &mut impl FnMut(&Record) -> io::Result<()>,
) -> io::Result<()> {
    if want.hide && !rec.hidden {
        // Only if it was off (setting it again makes Explorer show the bar), as V1.
        // (still ours from a quit Explorer didn't answer, though it is on now)
        rec.autohide = rec.autohide || !d.autohide();
        rec.hidden = true;
        save(rec)?;
        if rec.autohide {
            d.set_autohide(true);
        }
    }
    if want.hide {
        d.show_bars(false); // every pass: Explorer shows it again by itself
    } else if rec.hidden || rec.autohide {
        if rec.hidden {
            d.show_bars(true);
        }
        if rec.autohide && d.set_autohide(false) {
            rec.autohide = false;
        }
        rec.hidden = false;
        save(rec)?;
    }
    if want.banners {
        // Eligible ones have no setting yet, so each is turned off (one a crash listed early too).
        let fresh = d.eligible();
        if !fresh.is_empty() {
            for app in &fresh {
                if !rec.banners.iter().any(|b| b.eq_ignore_ascii_case(app)) {
                    rec.banners.push(app.clone());
                }
            }
            save(rec)?;
            for app in &fresh {
                d.banner(app, true);
            }
        }
    } else if !rec.banners.is_empty() {
        for app in &rec.banners {
            d.banner(app, false);
        }
        rec.banners.clear();
        save(rec)?;
    }
    match (want.wfx, rec.wfx.take()) {
        (true, None) => {
            // Already off and not ours: yours (or V1's, which puts back its own).
            if let Some(old) = d.wfx().filter(|v| v.iter().any(|s| s != "0")) {
                rec.wfx = Some(old);
                save(rec)?;
                d.set_wfx(&["0".into(), "0".into()]);
            }
        }
        (false, Some(old)) => {
            d.set_wfx(&old);
            save(rec)?;
        }
        (_, old) => rec.wfx = old,
    }
    Ok(())
}
/// Everything back, then the file goes.
fn undo(rec: &mut Record, d: &mut impl Desk, path: &Path) -> io::Result<()> {
    if rec.appbar != 0 {
        d.unreserve(rec.appbar);
        rec.appbar = 0;
    }
    sync(rec, Want::default(), d, &mut |r| save(path, r))?;
    save(path, rec)
}

/// Puts back what the restore file lists (a crashed or killed shell's leftovers). Callers
/// make sure no shell runs; `--restore` claims the shell's event first.
pub fn restore() -> Result<()> {
    restore_at(&path().map_err(|_| E_FAIL)?, true)
}
fn restore_at(path: &Path, nudge: bool) -> Result<()> {
    let Some(mut rec) = load(path) else {
        return Ok(());
    };
    undo(&mut rec, &mut Real { nudge }, path).map_err(|_| E_FAIL.into())
}

const CALLBACK: u32 = WM_APP + 78;
const CREATED: u8 = 1;
const MOVED: u8 = 2;
const ENDED: u8 = 4;
/// The screen signal changed (a thread message).
const SCREEN: u32 = WM_APP + 50;
thread_local! {
    static FLAGS: Cell<u8> = const { Cell::new(0) };
    static TASKBAR_CREATED: Cell<u32> = const { Cell::new(0) };
    static HIDING: Cell<bool> = const { Cell::new(false) };
    /// The last window in front that isn't a taskbar (V1 `lastFront`).
    static FRONT: Cell<isize> = const { Cell::new(0) };
}
fn flag(f: u8) {
    FLAGS.with(|c| c.set(c.get() | f));
}
fn ended() -> bool {
    FLAGS.with(|c| c.get() & ENDED != 0)
}

struct Real {
    nudge: bool,
}
const NOTES: &str = r"Software\Microsoft\Windows\CurrentVersion\Notifications\Settings";
const WFX: PCWSTR = w!(r"Software\Stardock\WindowFX4\WFX.ini\GLOBAL");
const WFX_NAMES: [PCWSTR; 2] = [w!("CustomMinimizeAnim"), w!("CustomRestoreAnim")];
fn app_key(app: &str) -> HSTRING {
    HSTRING::from(format!(r"{NOTES}\{app}"))
}
/// The keys inside one notification key (`""`: the root), and whether it has values of its own.
fn note_key(app: &str) -> (Vec<String>, bool) {
    let (mut inside, mut values) = (vec![], 0u32);
    let mut key = HKEY::default();
    let path = if app.is_empty() {
        HSTRING::from(NOTES)
    } else {
        app_key(app)
    };
    // SAFETY: enumeration of our own user's key; names are bounded and the key closed after.
    unsafe {
        if RegOpenKeyExW(HKEY_CURRENT_USER, &path, None, KEY_READ, &mut key).is_err() {
            return (inside, false);
        }
        for i in 0.. {
            let mut name = [0u16; 256];
            let mut len = name.len() as u32;
            let name_out = Some(PWSTR(name.as_mut_ptr()));
            if RegEnumKeyExW(key, i, name_out, &mut len, None, None, None, None).is_err() {
                break;
            }
            inside.push(String::from_utf16_lossy(&name[..len as usize]));
        }
        let count = Some(&raw mut values);
        let _ = RegQueryInfoKeyW(
            key, None, None, None, None, None, None, count, None, None, None, None,
        );
        let _ = RegCloseKey(key);
    }
    (inside, values > 0)
}
/// Every app id below the root. A desktop app's id is often a path, whose parts Windows keeps as
/// keys inside each other: only the last one is the app.
fn app_ids(read: &mut dyn FnMut(&str) -> (Vec<String>, bool)) -> Vec<String> {
    let mut ids = vec![];
    let mut open: Vec<_> = read("").0.into_iter().map(|app| (app, 0)).collect();
    while let Some((app, depth)) = open.pop() {
        let (inside, own) = read(&app);
        if own || inside.is_empty() {
            ids.push(app.clone());
        }
        if depth < 16 {
            open.extend(inside.iter().map(|n| (format!(r"{app}\{n}"), depth + 1)));
        }
    }
    ids
}
#[test]
fn an_app_whose_id_is_a_path_is_found_whole() {
    let keys = [
        "Mail!App",
        r"{1AC1}",
        r"{1AC1}\Shell",
        r"{1AC1}\Shell\v1.0",
        r"{1AC1}\Shell\v1.0\shell.exe",
        r"{1AC1}\other.exe",
        r"Both",
        r"Both\inner.exe",
    ];
    let mut ids = app_ids(&mut |app| {
        let inside = keys.iter().filter_map(|k| match app {
            "" => Some(*k),
            _ => k.strip_prefix(app)?.strip_prefix('\\'),
        });
        let inside = inside.filter(|k| !k.contains('\\')).map(String::from);
        (inside.collect(), app == "Both")
    });
    ids.sort();
    assert_eq!(
        ids,
        [
            "Both",
            r"Both\inner.exe",
            "Mail!App",
            r"{1AC1}\Shell\v1.0\shell.exe",
            r"{1AC1}\other.exe",
        ]
    );
}
fn show_banner(app: &str) -> Option<u32> {
    let mut v = 0u32;
    let mut n = 4u32;
    // SAFETY: fixed DWORD output with its size.
    unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            &app_key(app),
            w!("ShowBanner"),
            RRF_RT_REG_DWORD,
            None,
            Some((&raw mut v).cast()),
            Some(&mut n),
        )
    }
    .is_ok()
    .then_some(v)
}
/// Timed-out Explorer calls still running.
static HUNG: AtomicIsize = AtomicIsize::new(0);
/// Explorer calls run off the calling thread with a time limit, so a hung Explorer never
/// stalls the takeover thread or quit (None: no answer in 2 s). While one is still stuck,
/// later calls give up at once. Our tray host steps behind Explorer's for them (V1 `Aside`).
fn bounded<T: Send + 'static>(work: impl FnOnce() -> T + Send + 'static) -> Option<T> {
    bounded_for(Duration::from_secs(2), move || tray_host::aside(work))
}
fn bounded_for<T: Send + 'static>(
    limit: Duration,
    work: impl FnOnce() -> T + Send + 'static,
) -> Option<T> {
    if HUNG.load(SeqCst) > 0 {
        return None;
    }
    // 0 running, 1 done, 2 given up on
    let state = Arc::new(AtomicU8::new(0));
    let (tx, rx) = mpsc::channel();
    let s = state.clone();
    std::thread::Builder::new()
        .spawn(move || {
            let out = work();
            if s.swap(1, SeqCst) == 2 {
                HUNG.fetch_sub(1, SeqCst);
            }
            let _ = tx.send(out);
        })
        .ok()?;
    match rx.recv_timeout(limit) {
        Ok(out) => Some(out),
        Err(_) if state.swap(2, SeqCst) == 0 => {
            HUNG.fetch_add(1, SeqCst);
            None
        }
        Err(_) => rx.recv().ok(), // finished just now
    }
}
fn appbar(msg: u32, hwnd: HWND, rc: RECT) -> Option<RECT> {
    let h = hwnd.0 as isize;
    bounded(move || {
        let mut d = APPBARDATA {
            cbSize: size_of::<APPBARDATA>() as u32,
            hWnd: HWND(h as _),
            uCallbackMessage: CALLBACK,
            uEdge: ABE_TOP,
            rc,
            ..Default::default()
        };
        // SAFETY: size-tagged record; Explorer only reads/writes it during the call.
        unsafe { SHAppBarMessage(msg, &mut d) };
        d.rc
    })
}
/// Explorer's own taskbar (never our tray host's window of the same class).
fn tray() -> Option<HWND> {
    tray_host::explorer()
}
fn bars() -> Vec<HWND> {
    let mut list = vec![];
    for class in [w!("Shell_TrayWnd"), w!("Shell_SecondaryTrayWnd")] {
        let mut after = None;
        // SAFETY: read-only top-level lookups; each found handle continues the walk.
        while let Ok(h) = unsafe { FindWindowExW(None, after, class, PCWSTR::null()) } {
            let mut pid = 0;
            // SAFETY: borrowed handle, writable pid. Our tray host's window is never a taskbar.
            if unsafe { GetWindowThreadProcessId(h, Some(&mut pid)) } != 0
                && pid != std::process::id()
            {
                list.push(h);
            }
            after = Some(h);
        }
    }
    list
}
fn is_bar(h: HWND) -> bool {
    let mut class = [0u16; 32];
    // SAFETY: bounded class-name read of a borrowed handle.
    let n = unsafe { GetClassNameW(h, &mut class) } as usize;
    matches!(
        String::from_utf16_lossy(&class[..n]).as_str(),
        "Shell_TrayWnd" | "Shell_SecondaryTrayWnd"
    )
}
fn visible(h: HWND) -> bool {
    // SAFETY: read-only check of a borrowed handle.
    unsafe { IsWindowVisible(h) }.as_bool()
}
/// The front back to the window that had it (a game stood frozen when the hidden taskbar kept it).
fn give_front() {
    let h = HWND(FRONT.get() as _);
    // SAFETY: borrowed handle check.
    if !h.is_invalid() && visible(h) && !unsafe { IsIconic(h) }.as_bool() {
        // SAFETY: as above; Windows may refuse the switch.
        let _ = unsafe { SetForegroundWindow(h) };
    }
}
/// Sunk and hidden without activating anything, never waiting on a busy Explorer (V1 HideBar).
fn hide_bar(h: HWND) {
    // SAFETY: asynchronous position change of a borrowed top-level window.
    unsafe {
        if GetForegroundWindow() == h {
            give_front();
        }
        let _ = SetWindowPos(
            h,
            Some(HWND_BOTTOM),
            0,
            0,
            0,
            0,
            SWP_ASYNCWINDOWPOS | SWP_HIDEWINDOW | SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
        );
        if GetForegroundWindow().is_invalid() {
            give_front();
        }
    }
}
/// A throwaway app bar makes Explorer recompute the work area (V1 `Nudge`).
fn nudge() {
    if let Ok(h) = window() {
        appbar(ABM_NEW, h, RECT::default());
        let rc = RECT {
            right: 1,
            bottom: 1,
            ..Default::default()
        };
        if let Some(rc) = appbar(ABM_QUERYPOS, h, rc) {
            appbar(ABM_SETPOS, h, rc);
            appbar(ABM_REMOVE, h, rc);
        }
        // SAFETY: our own window, made just above on this thread.
        let _ = unsafe { DestroyWindow(h) };
    }
}
/// None: no Explorer taskbar, or no answer in time.
fn appbar_state(set: Option<u32>) -> Option<u32> {
    let bar = tray()?.0 as isize;
    bounded(move || {
        let mut d = APPBARDATA {
            cbSize: size_of::<APPBARDATA>() as u32,
            hWnd: HWND(bar as _),
            lParam: LPARAM(set.unwrap_or_default() as isize),
            ..Default::default()
        };
        let msg = if set.is_some() {
            ABM_SETSTATE
        } else {
            ABM_GETSTATE
        };
        // SAFETY: size-tagged record for Explorer's own taskbar.
        unsafe { SHAppBarMessage(msg, &mut d) as u32 }
    })
}
impl Desk for Real {
    fn autohide(&mut self) -> bool {
        // No answer: taken as yours, so it's never recorded as ours and switched off later.
        appbar_state(None).is_none_or(|s| s & ABS_AUTOHIDE != 0)
    }
    fn set_autohide(&mut self, on: bool) -> bool {
        appbar_state(Some(if on { ABS_AUTOHIDE } else { ABS_ALWAYSONTOP })).is_some()
    }
    fn show_bars(&mut self, show: bool) {
        HIDING.set(!show);
        for h in bars() {
            if show {
                // SAFETY: borrowed handle; SW_SHOWNA activates nothing; async, never waits on Explorer.
                let _ = unsafe { ShowWindowAsync(h, SW_SHOWNA) };
            } else if visible(h) {
                hide_bar(h);
            }
        }
    }
    fn eligible(&mut self) -> Vec<String> {
        let mut list = app_ids(&mut note_key);
        // Windows' own prompts keep their banners: only Windows can press their buttons (V1 SystemToast).
        list.retain(|a| !crate::notifications::native_banner(a) && show_banner(a).is_none());
        list
    }
    fn banner(&mut self, app: &str, off: bool) {
        let key = app_key(app);
        // SAFETY: one DWORD value of an existing per-app key of our own user.
        unsafe {
            if off && show_banner(app).is_none() {
                let zero = 0u32;
                let _ = RegSetKeyValueW(
                    HKEY_CURRENT_USER,
                    &key,
                    w!("ShowBanner"),
                    REG_DWORD.0,
                    Some((&raw const zero).cast()),
                    4,
                );
            } else if !off && show_banner(app) == Some(0) {
                let _ = RegDeleteKeyValueW(HKEY_CURRENT_USER, &key, w!("ShowBanner"));
            }
        }
    }
    fn wfx(&mut self) -> Option<[String; 2]> {
        let mut key = HKEY::default();
        // SAFETY: existence check only, closed at once.
        unsafe {
            RegOpenKeyExW(HKEY_CURRENT_USER, WFX, None, KEY_READ, &mut key)
                .ok()
                .ok()?;
            let _ = RegCloseKey(key);
        }
        Some(WFX_NAMES.map(|name| {
            let mut buf = [0u16; 32];
            let mut n = 64u32;
            // SAFETY: bounded REG_SZ output.
            let read = unsafe {
                RegGetValueW(
                    HKEY_CURRENT_USER,
                    WFX,
                    name,
                    RRF_RT_REG_SZ,
                    None,
                    Some(buf.as_mut_ptr().cast()),
                    Some(&mut n),
                )
            };
            if read.is_ok() {
                String::from_utf16_lossy(&buf[..(n as usize / 2).saturating_sub(1)])
            } else {
                "1".into() // V1 reads a missing value as on
            }
        }))
    }
    fn set_wfx(&mut self, values: &[String; 2]) {
        if self.wfx().is_none() {
            return; // uninstalled meanwhile: no key made for it
        }
        for (name, v) in WFX_NAMES.iter().zip(values) {
            let text: Vec<u16> = v.encode_utf16().chain([0]).collect();
            // SAFETY: NUL-terminated REG_SZ with its byte length. Applies after WindowFX restarts.
            let _ = unsafe {
                RegSetKeyValueW(
                    HKEY_CURRENT_USER,
                    WFX,
                    *name,
                    REG_SZ.0,
                    Some(text.as_ptr().cast()),
                    (text.len() * 2) as u32,
                )
            };
        }
    }
    fn unreserve(&mut self, hwnd: isize) {
        // Works for a dead window too: a killed shell's strip stays registered for minutes.
        appbar(ABM_REMOVE, HWND(hwnd as _), RECT::default());
        if self.nudge {
            nudge();
        }
    }
}

unsafe extern "system" fn proc(h: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    match msg {
        WM_QUERYENDSESSION => return LRESULT(1),
        // Sign-out or shutdown: after this returns the process may end at any moment.
        WM_ENDSESSION if w.0 != 0 => {
            let _ = restore();
            flag(ENDED);
            return LRESULT(0);
        }
        WM_DISPLAYCHANGE | WM_DPICHANGED => flag(MOVED),
        CALLBACK if w.0 == ABN_POSCHANGED as usize => flag(MOVED),
        m if m != 0 && m == TASKBAR_CREATED.get() => flag(CREATED),
        _ => {}
    }
    // SAFETY: unhandled messages go to the default procedure with their own arguments.
    unsafe { DefWindowProcW(h, msg, w, l) }
}
/// A hidden top-level window (message-only ones miss broadcasts such as TaskbarCreated).
fn window() -> Result<HWND> {
    // SAFETY: static class name and procedure; a second registration fails harmlessly.
    unsafe {
        let instance = GetModuleHandleW(None)?.into();
        RegisterClassW(&WNDCLASSW {
            lpfnWndProc: Some(proc),
            hInstance: instance,
            lpszClassName: w!("GlassV2.Desktop"),
            ..Default::default()
        });
        CreateWindowExW(
            WS_EX_TOOLWINDOW,
            w!("GlassV2.Desktop"),
            PCWSTR::null(),
            WS_POPUP,
            0,
            0,
            0,
            0,
            None,
            None,
            Some(instance),
            None,
        )
    }
}

unsafe extern "system" fn seen(
    _: HWINEVENTHOOK,
    event: u32,
    h: HWND,
    object: i32,
    _: i32,
    _: u32,
    _: u32,
) {
    if object != OBJID_WINDOW.0 || h.is_invalid() {
        return;
    }
    if event == EVENT_SYSTEM_FOREGROUND {
        if !is_bar(h) {
            FRONT.set(h.0 as isize);
        } else if HIDING.get() && !visible(h) {
            give_front();
        }
    } else if HIDING.get() && is_bar(h) {
        hide_bar(h); // EVENT_OBJECT_SHOW: Explorer brought it back (an app flashed)
    }
}
struct Hook(HWINEVENTHOOK);
impl Drop for Hook {
    fn drop(&mut self) {
        // SAFETY: made and dropped on this thread.
        let _ = unsafe { UnhookWinEvent(self.0) };
    }
}
/// Foreground changes everywhere; shows in Explorer (whose id changes when it restarts).
fn hooks() -> Vec<Hook> {
    let mut pid = 0;
    if let Some(bar) = tray() {
        // SAFETY: borrowed handle, writable id.
        unsafe { GetWindowThreadProcessId(bar, Some(&mut pid)) };
    }
    let hook = |event, pid| {
        let flags = WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS;
        // SAFETY: static callback, out of context, delivered on this thread's message loop.
        let h = unsafe { SetWinEventHook(event, event, None, Some(seen), pid, 0, flags) };
        (!h.is_invalid()).then_some(Hook(h))
    };
    let mut list: Vec<_> = hook(EVENT_SYSTEM_FOREGROUND, 0).into_iter().collect();
    if pid != 0 {
        list.extend(hook(EVENT_OBJECT_SHOW, pid));
    }
    list
}

type Filter = Option<unsafe extern "system" fn(*const std::ffi::c_void) -> i32>;
#[link(name = "kernel32")]
unsafe extern "system" {
    fn SetUnhandledExceptionFilter(filter: Filter) -> Filter;
}
/// A native crash ends the process with no unwinding: give everything back first.
fn guard_crashes() {
    unsafe extern "system" fn crashed(_: *const std::ffi::c_void) -> i32 {
        if let Ok(p) = path() {
            let _ = restore_at(&p, false); // (no new windows in a crashing process)
        }
        0 // EXCEPTION_CONTINUE_SEARCH: Windows' own crash handling goes on
    }
    // SAFETY: a static filter that only reads our own file and calls the APIs above.
    unsafe { SetUnhandledExceptionFilter(Some(crashed)) };
}

struct Live {
    rec: Record,
    path: PathBuf,
    hwnd: HWND,
    /// The strip Explorer last approved, in pixels.
    px: i32,
    retried: bool,
    /// Explorer restarted: its app-bar list starts empty.
    lost: bool,
    /// The last sync could read notifications (else it is retried on the 30 s beat).
    listening: bool,
}
impl Live {
    fn sync(&mut self, want: Want) -> Result<()> {
        let path = self.path.clone();
        // V1 too turns Windows' banners off only once it can read the notifications.
        self.listening = want.banners && crate::status::listener().is_ok_and(|l| l.is_some());
        let want = Want {
            banners: self.listening,
            ..want
        };
        sync(&mut self.rec, want, &mut Real { nudge: true }, &mut |r| {
            save(&path, r)
        })
        .map_err(|_| E_FAIL.into())
    }
    /// The strip under the menu bar on the primary monitor (V1 MenuBar.Reserve/SetPos and
    /// its 3 s guard). `set`: Explorer moved app bars or the display changed.
    fn reserve(&mut self, dip: u32, set: bool) -> Result<()> {
        let px = ((dip * crate::preview::display().percent + 50) / 100) as i32;
        if px == 0 {
            if self.rec.appbar != 0 {
                appbar(ABM_REMOVE, self.hwnd, RECT::default());
                (self.rec.appbar, self.px) = (0, 0);
                save(&self.path, &self.rec).map_err(|_| E_FAIL)?;
            }
            return Ok(());
        }
        let mut info = MONITORINFO {
            cbSize: size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        let primary = POINT::default();
        // SAFETY: primary monitor query with a size-tagged output.
        unsafe {
            GetMonitorInfoW(
                MonitorFromPoint(primary, MONITOR_DEFAULTTOPRIMARY),
                &mut info,
            )
        }
        .ok()?;
        let (screen, work) = (info.rcMonitor, info.rcWork);
        let again = std::mem::take(&mut self.lost);
        if self.rec.appbar == 0 || again {
            self.rec.appbar = self.hwnd.0 as isize;
            save(&self.path, &self.rec).map_err(|_| E_FAIL)?;
            appbar(ABM_NEW, self.hwnd, RECT::default());
        } else if !set && self.px == px {
            if work.top >= screen.top + px {
                self.retried = false;
                return Ok(());
            }
            // Explorer registered it without moving the work area: once more, then nudge.
            if self.retried {
                nudge();
                return Ok(());
            }
            self.retried = true;
        }
        let rc = RECT {
            bottom: screen.top + px,
            ..screen
        };
        // No answer (hung Explorer): tried again on the next tick.
        let Some(mut rc) = appbar(ABM_QUERYPOS, self.hwnd, rc) else {
            return Ok(());
        };
        rc.bottom = rc.top + px;
        appbar(ABM_SETPOS, self.hwnd, rc);
        tray_host::set_bar(rc);
        self.px = px;
        Ok(())
    }
}
impl Drop for Live {
    fn drop(&mut self) {
        if !ended() {
            let _ = undo(&mut self.rec, &mut Real { nudge: true }, &self.path);
        }
        // SAFETY: our own window, on its own thread.
        let _ = unsafe { DestroyWindow(self.hwnd) };
    }
}

/// The shell's takeover loop; returns when the shell stops, giving everything back.
/// `want` is asked again whenever the thread is woken (`preview::wake`).
pub fn run(mut want: impl FnMut() -> Want) -> Result<()> {
    struct Owned(HANDLE);
    impl Drop for Owned {
        fn drop(&mut self) {
            // SAFETY: sole owner.
            let _ = unsafe { CloseHandle(self.0) };
        }
    }
    let name = w!(r"Local\GlassV2.Shell.Exit");
    // SAFETY: wait-only handle to the shell's exit event, closed on return.
    let stop = Owned(unsafe { OpenEventW(SYNCHRONIZATION_SYNCHRONIZE, false, name)? });
    let game = crate::desktop::game_holds_screen;
    // Started under a game (a restart mid-game): nothing changes until it's gone (V1 holds its
    // bar, Dock and taskbar rule the same way). A crashed shell's leftovers stay as they are.
    while game() {
        // SAFETY: valid handle, bounded wait.
        if unsafe { WaitForSingleObject(stop.0, 1000) } != WAIT_TIMEOUT {
            return Ok(());
        }
    }
    guard_crashes();
    // SAFETY: physical pixels for the app-bar rects and `display()` on this thread, set
    // before the window (which keeps the awareness it was made with).
    let _ = unsafe { SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
    // SAFETY: registration of a fixed broadcast name.
    TASKBAR_CREATED.set(unsafe { RegisterWindowMessageW(w!("TaskbarCreated")) });
    let hwnd = window()?;
    for m in [CALLBACK, TASKBAR_CREATED.get()] {
        // SAFETY: our window; lets Explorer's notices reach an elevated shell.
        let _ = unsafe { ChangeWindowMessageFilterEx(hwnd, m, MSGFLT_ALLOW, None) };
    }
    let path = path().map_err(|_| E_FAIL)?;
    // A record left by a crash is the truth about the originals: what is still wanted carries
    // on without a flash, the rest is put back by the first sync. Its dead strip goes first.
    let mut live = Live {
        rec: load(&path).unwrap_or_default(),
        path,
        hwnd,
        px: 0,
        retried: false,
        lost: false,
        listening: false,
    };
    if live.rec.appbar != 0 {
        Real { nudge: false }.unreserve(live.rec.appbar);
        live.rec.appbar = 0;
    }
    let mut _watch = hooks();
    let mut w = want();
    live.sync(w)?;
    live.reserve(w.strip, true)?;
    let mut synced = Instant::now();
    // A new app registering for banners is a new key here.
    let apps = NewApps::watch();
    // The screen going or coming back ends the wait, so the next pass runs at once.
    // SAFETY: no arguments.
    let me = unsafe { GetCurrentThreadId() };
    let _screen = crate::screen::subscribe(move || {
        // SAFETY: a bare message to this thread's queue; lost if the thread has gone.
        let _ = unsafe { PostThreadMessageW(me, SCREEN, WPARAM(0), LPARAM(0)) };
    });
    /// The tray host runs while the taskbar is hidden; stopped first on the way out.
    struct Tray(bool);
    impl Drop for Tray {
        fn drop(&mut self) {
            if self.0 {
                tray_host::stop();
            }
        }
    }
    let mut tray_on = Tray(false);
    let mut explorer_seen = tray().map(|h| h.0 as isize);
    // Never while V1 (or anything else) hosts the tray: tried again every 2 s.
    tray_on.0 = live.rec.hidden && tray_host::start();
    loop {
        let mut handles = vec![stop.0];
        handles.extend(apps.as_ref().map(|a| a.event));
        let wait = beat(crate::screen::off());
        // SAFETY: valid handle slice; messages are drained below.
        let woke = unsafe { MsgWaitForMultipleObjects(Some(&handles), false, wait, QS_ALLINPUT) };
        let registered = apps.is_some() && woke.0 == WAIT_OBJECT_0.0 + 1;
        let watching = apps.as_ref().is_some_and(|a| !registered || a.arm());
        let mut returned = false;
        if woke == WAIT_OBJECT_0 {
            return Ok(()); // Drop gives everything back
        }
        let mut wanted = false;
        let mut msg = MSG::default();
        // SAFETY: this thread's own queue.
        while unsafe { PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE) }.as_bool() {
            if msg.hwnd.is_invalid() && msg.message == WM_APP + 49 {
                wanted = true; // preview::wake: settings changed
                continue;
            }
            if msg.hwnd.is_invalid() && msg.message == SCREEN {
                returned = true;
                continue;
            }
            // SAFETY: a message just taken from our queue.
            unsafe {
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }
        if ended() {
            continue; // given back already; the session is closing
        }
        let flags = FLAGS.replace(0);
        if flags & CREATED != 0 {
            _watch = hooks();
            live.lost = true;
            // Explorer restarted (not our own broadcast): apps re-add their icons to whichever
            // tray is first; ours goes back on top and asks them once more.
            let now = tray().map(|h| h.0 as isize);
            if now != explorer_seen {
                explorer_seen = now;
                if tray_on.0 {
                    tray_host::announce();
                }
            }
        }
        let tick = woke == WAIT_TIMEOUT || returned;
        if asks(wanted, tick)
            && let next = want()
            && next != w
        {
            w = next;
            live.sync(w)?;
        }
        // Explorer restarted, or a new app may have registered for banners.
        if flags & CREATED != 0
            || w.banners && resync(registered, synced.elapsed(), live.listening && watching)
        {
            live.sync(w)?;
            synced = Instant::now();
        }
        if tick && live.rec.hidden {
            Real { nudge: false }.show_bars(false);
        }
        if live.rec.hidden != tray_on.0 && (tick || wanted) {
            tray_on.0 = if live.rec.hidden {
                tray_host::start()
            } else {
                tray_host::stop();
                false
            };
        }
        // A work-area change reaches a fullscreen game: it waits for the game to go.
        if (tick || wanted || flags != 0) && !game() {
            live.reserve(w.strip, flags & MOVED != 0)?;
        }
    }
}

/// The housekeeping wait: 2 s, far longer while nobody can see the desktop.
fn beat(screen_off: bool) -> u32 {
    if screen_off { 30_000 } else { 2000 }
}
/// Whether to walk the banner apps again. `sure`: the registry watch is armed and the
/// notifications readable, so only a slow safety pass is left; else V1's 30 s retry.
fn resync(registered: bool, since: Duration, sure: bool) -> bool {
    registered || since >= Duration::from_secs(if sure { 300 } else { 30 })
}
/// Signals when an app's notification settings key appears or goes.
struct NewApps {
    key: HKEY,
    event: HANDLE,
}
impl NewApps {
    fn watch() -> Option<Self> {
        let mut key = HKEY::default();
        // SAFETY: a notify-only handle on our own user's key and an unnamed auto-reset
        // event, both closed in Drop.
        unsafe {
            RegOpenKeyExW(
                HKEY_CURRENT_USER,
                &HSTRING::from(NOTES),
                None,
                KEY_NOTIFY,
                &mut key,
            )
            .ok()
            .ok()?;
            let Ok(event) = CreateEventW(None, false, false, None) else {
                let _ = RegCloseKey(key);
                return None;
            };
            let apps = Self { key, event };
            apps.arm().then_some(apps)
        }
    }
    /// One signal per arm, on the arming thread.
    fn arm(&self) -> bool {
        // SAFETY: both handles live as long as self.
        unsafe {
            RegNotifyChangeKeyValue(
                self.key,
                // (an id that is a path is made inside another key)
                true,
                REG_NOTIFY_CHANGE_NAME,
                Some(self.event),
                true,
            )
            .is_ok()
        }
    }
}
impl Drop for NewApps {
    fn drop(&mut self) {
        // SAFETY: sole owner of both.
        unsafe {
            let _ = RegCloseKey(self.key);
            let _ = CloseHandle(self.event);
        }
    }
}
#[test]
fn housekeeping_slows_only_while_unseen() {
    assert_eq!((beat(false), beat(true)), (2000, 30_000));
    let s = Duration::from_secs;
    assert!(resync(true, s(0), true), "a new app, at once");
    assert!(!resync(false, s(30), true), "nothing registered");
    assert!(resync(false, s(300), true), "slow safety pass");
    assert!(
        resync(false, s(30), false),
        "no access yet: retried as before"
    );
    assert!(!resync(false, s(29), false));
}
/// When `want` is asked: when woken, and on every tick, so a Notification Center that failed
/// or started late (nothing wakes us for that) gets Windows' banners back in step.
fn asks(woken: bool, tick: bool) -> bool {
    woken || tick
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{cell::RefCell, collections::BTreeMap, rc::Rc};

    /// Auto-hide, taskbar shown, per-app banner values, WindowFX values.
    type State = (
        bool,
        bool,
        BTreeMap<String, Option<u32>>,
        Option<[String; 2]>,
    );
    /// The desktop in memory. Every change checks that the saved record already lists it.
    struct Fake {
        autohide: bool,
        shown: bool,
        banners: BTreeMap<String, Option<u32>>,
        wfx: Option<[String; 2]>,
        reserved: Vec<isize>,
        saved: Rc<RefCell<Record>>,
        /// Explorer doesn't answer app-bar calls.
        hung: bool,
    }
    impl Fake {
        fn new(autohide: bool, wfx: Option<[&str; 2]>) -> Self {
            let apps = [
                ("App.One", None),
                ("App.Two", Some(0)),
                ("Windows.SystemToast.Hello", None),
            ];
            Self {
                autohide,
                shown: true,
                banners: apps.into_iter().map(|(k, v)| (k.to_owned(), v)).collect(),
                wfx: wfx.map(|v| v.map(String::from)),
                reserved: vec![],
                saved: Rc::default(),
                hung: false,
            }
        }
        fn state(&self) -> State {
            (
                self.autohide,
                self.shown,
                self.banners.clone(),
                self.wfx.clone(),
            )
        }
    }
    #[test]
    fn a_tick_asks_again_what_is_wanted() {
        assert!(asks(true, false));
        assert!(asks(false, true));
        assert!(!asks(false, false));
    }
    impl Desk for Fake {
        fn autohide(&mut self) -> bool {
            self.autohide
        }
        fn set_autohide(&mut self, on: bool) -> bool {
            assert!(
                !on || self.saved.borrow().autohide,
                "auto-hide set before it was saved"
            );
            if self.hung {
                return false;
            }
            self.autohide = on;
            true
        }
        fn show_bars(&mut self, show: bool) {
            assert!(
                show || self.saved.borrow().hidden,
                "hidden before it was saved"
            );
            self.shown = show;
        }
        fn eligible(&mut self) -> Vec<String> {
            self.banners
                .iter()
                .filter(|(k, v)| v.is_none() && !crate::notifications::native_banner(k))
                .map(|(k, _)| k.clone())
                .collect()
        }
        fn banner(&mut self, app: &str, off: bool) {
            assert!(!off || self.saved.borrow().banners.iter().any(|b| b == app));
            let v = self.banners.get_mut(app).expect("known app");
            if off && v.is_none() {
                *v = Some(0)
            } else if !off && *v == Some(0) {
                *v = None
            }
        }
        fn wfx(&mut self) -> Option<[String; 2]> {
            self.wfx.clone()
        }
        fn set_wfx(&mut self, values: &[String; 2]) {
            assert!(values[0] != "0" || self.saved.borrow().wfx.is_some());
            self.wfx = Some(values.clone());
        }
        fn unreserve(&mut self, appbar: isize) {
            self.reserved.retain(|&a| a != appbar);
        }
    }
    const ALL: Want = Want {
        hide: true,
        strip: 32,
        banners: true,
        wfx: true,
    };
    fn temp(name: &str) -> PathBuf {
        std::env::temp_dir().join(format!("glass-takeover-{name}-{}", std::process::id()))
    }
    /// Saves to `path` and mirrors the last save into the fake for its write-ahead checks.
    fn saver(path: &Path, d: &Fake) -> impl FnMut(&Record) -> io::Result<()> + use<> {
        let (path, mirror) = (path.to_owned(), d.saved.clone());
        move |r: &Record| {
            *mirror.borrow_mut() = r.clone();
            save(&path, r)
        }
    }

    #[test]
    fn record_round_trip_and_garbage() {
        let r = Record {
            appbar: 1234,
            hidden: true,
            autohide: true,
            banners: vec!["A.B!App".into(), "C_d".into()],
            wfx: Some(["1".into(), "2".into()]),
        };
        assert_eq!(Record::parse(&r.text()), r);
        let hidden = Record {
            hidden: true,
            ..Default::default()
        };
        assert_eq!(Record::parse("\0garbage\nhidden=1\nappbar=x"), hidden);
        assert_eq!(Record::parse(""), Record::default());
    }

    #[test]
    fn take_and_give_back_exactly() -> io::Result<()> {
        let path = temp("exact");
        let mut d = Fake::new(false, Some(["1", "1"]));
        let before = d.state();
        let mut rec = Record::default();
        let mut save_to = saver(&path, &d);
        sync(&mut rec, ALL, &mut d, &mut save_to)?;
        assert_eq!((d.autohide, d.shown), (true, false));
        assert_eq!(d.banners["App.One"], Some(0));
        assert_eq!(
            d.banners["Windows.SystemToast.Hello"], None,
            "Windows' own prompts keep theirs"
        );
        assert_eq!(rec.banners, ["App.One"], "App.Two was already off: yours");
        assert_eq!(d.wfx, Some(["0".into(), "0".into()]));
        assert_eq!(
            load(&path),
            Some(rec.clone()),
            "the file lists everything changed"
        );
        // Settings change: only the taskbar given back.
        sync(&mut rec, Want { hide: false, ..ALL }, &mut d, &mut save_to)?;
        assert_eq!((d.autohide, d.shown, rec.hidden), (false, true, false));
        assert_eq!(d.banners["App.One"], Some(0));
        undo(&mut rec, &mut d, &path)?;
        assert_eq!(d.state(), before);
        assert!(!path.exists(), "nothing left to undo: no file");
        Ok(())
    }

    #[test]
    fn your_own_settings_are_left_alone() -> io::Result<()> {
        let path = temp("yours");
        // Auto-hide already yours, WindowFX already off, or not installed.
        for wfx in [Some(["0", "0"]), None] {
            let mut d = Fake::new(true, wfx);
            let before = d.state();
            let mut rec = Record::default();
            let mut save_to = saver(&path, &d);
            sync(&mut rec, ALL, &mut d, &mut save_to)?;
            assert!(!rec.autohide && rec.wfx.is_none() && rec.hidden);
            undo(&mut rec, &mut d, &path)?;
            assert_eq!(d.state(), before);
        }
        Ok(())
    }

    /// A shell dies mid-takeover; the next one (or `--restore`) reads the file and repairs.
    #[test]
    fn crash_leaves_a_file_the_next_start_repairs() -> io::Result<()> {
        let path = temp("crash");
        let mut d = Fake::new(false, Some(["1", "2"]));
        let mut before = d.state();
        let mut rec = Record {
            appbar: 77,
            ..Default::default()
        };
        d.reserved.push(77);
        let mut save_to = saver(&path, &d);
        sync(&mut rec, ALL, &mut d, &mut save_to)?;
        save(&path, &rec)?; // then killed: nothing given back
        // A crash between a save and its change: the file lists more than was done.
        let mut stale = load(&path).expect("restore file");
        stale.banners.push("App.Never".into());
        save(&path, &stale)?;
        d.banners.insert("App.Never".into(), None);
        before.2.insert("App.Never".into(), None);
        // Next shell start: the record is the truth about the originals, nothing re-recorded.
        let mut next = load(&path).expect("restore file");
        sync(&mut next, ALL, &mut d, &mut save_to)?;
        assert!(next.autohide, "still ours although auto-hide is on now");
        assert_eq!(
            next.wfx,
            Some(["1".into(), "2".into()]),
            "the originals, not our zeros"
        );
        // ... and its quit (or `--restore`) puts back exactly the first originals.
        undo(&mut next, &mut d, &path)?;
        assert_eq!(d.state(), before);
        assert!(d.reserved.is_empty(), "the dead shell's strip is removed");
        assert!(!path.exists() && !path.with_extension("tmp").exists());
        Ok(())
    }

    /// A hung Explorer: the call gives up in time, later ones at once, and all is normal
    /// again once it answers.
    #[test]
    fn hung_explorer_calls_are_bounded() {
        let start = std::time::Instant::now();
        let (answer, hung) = mpsc::channel::<()>();
        let stuck = bounded_for(Duration::from_millis(50), move || {
            let _ = hung.recv();
            1
        });
        assert_eq!(stuck, None);
        assert!(start.elapsed() < Duration::from_secs(1));
        assert_eq!(
            bounded_for(Duration::from_secs(5), || 2),
            None,
            "gives up at once"
        );
        drop(answer);
        while HUNG.load(SeqCst) > 0 {
            std::thread::yield_now()
        }
        assert_eq!(bounded_for(Duration::from_secs(5), || 3), Some(3));
    }

    /// Explorer hangs at quit: auto-hide stays listed, and the next start (or `--restore`)
    /// still gives it back.
    #[test]
    fn hung_quit_keeps_auto_hide_listed() -> io::Result<()> {
        let path = temp("hung");
        let mut d = Fake::new(false, None);
        let before = d.state();
        let mut rec = Record::default();
        let mut save_to = saver(&path, &d);
        sync(&mut rec, ALL, &mut d, &mut save_to)?;
        d.hung = true;
        undo(&mut rec, &mut d, &path)?;
        assert!(d.autohide && d.shown && rec.autohide && path.exists());
        d.hung = false;
        let mut next = load(&path).expect("restore file");
        sync(&mut next, ALL, &mut d, &mut save_to)?;
        assert!(next.autohide, "still ours although it is on now");
        undo(&mut next, &mut d, &path)?;
        assert_eq!(d.state(), before);
        assert!(!path.exists());
        Ok(())
    }

    #[test]
    fn restore_without_a_file_changes_nothing() -> Result<()> {
        restore_at(&temp("none"), false)
    }

    /// The fatal hook, in a child process with its own profile folder: the installed filter
    /// gives back what the file lists (only a banner switch of an app that doesn't exist).
    #[test]
    fn crash_filter_restores_from_the_file() -> io::Result<()> {
        if std::env::var_os("GLASS_TEST_CRASH").is_some() {
            guard_crashes();
            // SAFETY: swaps our filter out to call it as Windows would; it ignores the argument.
            unsafe {
                let ours = SetUnhandledExceptionFilter(None).expect("installed");
                ours(std::ptr::null());
            }
            return Ok(());
        }
        let root = temp("fatal");
        let file = root.join(r"GlassV2\desktop-restore.txt");
        let banner = Record {
            banners: vec!["Glass.TestOnly.NoSuchApp".into()],
            ..Default::default()
        };
        save(&file, &banner)?;
        let ok = std::process::Command::new(std::env::current_exe()?)
            .args([
                "--exact",
                "takeover::tests::crash_filter_restores_from_the_file",
            ])
            .env("GLASS_TEST_CRASH", "1")
            .env("LOCALAPPDATA", &root)
            .output()?
            .status
            .success();
        assert!(
            ok && !file.exists(),
            "the filter put it back and removed the file"
        );
        std::fs::remove_dir_all(root)
    }
}
