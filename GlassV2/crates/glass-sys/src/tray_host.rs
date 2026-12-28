//! `--shell` only, while Explorer's taskbar is hidden (V1 TrayService.cs). Apps add their tray
//! icons by sending WM_COPYDATA to the first "Shell_TrayWnd" window: V2 makes one (kept above
//! Explorer's in Z-order) on its own thread, copies each icon into `controls::tray::publish`,
//! and passes every message on to Explorer's tray unchanged, so Explorer still holds every icon
//! (and shows their balloons as notifications). If the shell quits or crashes, the window is
//! gone and apps reach Explorer directly again.
use crate::{
    controls::tray::{self, Entry, Icon},
    pilot_data::Image,
};
use std::{
    cell::RefCell,
    collections::HashMap,
    sync::{
        Mutex,
        atomic::{AtomicIsize, Ordering::Relaxed},
    },
};
use windows::{
    Win32::{
        Foundation::*,
        Graphics::Imaging::*,
        Security::{GetTokenInformation, TOKEN_ELEVATION, TOKEN_QUERY, TokenElevation},
        System::{
            Com::*, DataExchange::COPYDATASTRUCT, LibraryLoader::GetModuleHandleW, Threading::*,
        },
        UI::{HiDpi::*, Shell::*, WindowsAndMessaging::*},
    },
    core::{GUID, PCWSTR, w},
};

const SIGNATURE: u32 = 0x3475_3423;
const NIM_ADD: u32 = 0;
const NIM_MODIFY: u32 = 1;
const NIM_DELETE: u32 = 2;
const NIM_SETVERSION: u32 = 4;
const NIF_MESSAGE: u32 = 0x1;
const NIF_ICON: u32 = 0x2;
const NIF_TIP: u32 = 0x4;
const NIF_STATE: u32 = 0x8;
const NIF_GUID: u32 = 0x20;
const NIF_SHOWTIP: u32 = 0x80;
/// What Shell_NotifyIcon sends (the same layout from 32- and 64-bit apps; handles as u32).
const TRAYDATA: usize = 964;

/// One Shell_NotifyIcon call as it reaches the taskbar (WM_COPYDATA kind 1).
#[derive(Debug, Default, PartialEq)]
struct Note {
    message: u32,
    hwnd: u32,
    id: u32,
    flags: u32,
    callback: u32,
    icon: u32,
    tip: Option<String>,
    hidden: Option<bool>,
    version: u32,
    guid: Option<GUID>,
}
fn u32_at(b: &[u8], at: usize) -> u32 {
    u32::from_le_bytes([b[at], b[at + 1], b[at + 2], b[at + 3]])
}
fn text_at(b: &[u8], at: usize, chars: usize) -> String {
    let units: Vec<u16> = b[at..at + chars * 2]
        .as_chunks::<2>()
        .0
        .iter()
        .map(|c| u16::from_le_bytes(*c))
        .take_while(|&u| u != 0)
        .collect();
    String::from_utf16_lossy(&units)
}
/// Older apps send a shorter structure: what's missing reads as zero (V1 `Read`).
fn parse(data: &[u8]) -> Option<Note> {
    if data.len() < 24 {
        return None;
    }
    let mut b = [0u8; TRAYDATA];
    let n = data.len().min(TRAYDATA);
    b[..n].copy_from_slice(&data[..n]);
    if u32_at(&b, 0) != SIGNATURE {
        return None;
    }
    let flags = u32_at(&b, 20);
    let (state, mask) = (u32_at(&b, 288), u32_at(&b, 292));
    Some(Note {
        message: u32_at(&b, 4),
        hwnd: u32_at(&b, 12),
        id: u32_at(&b, 16),
        flags,
        callback: u32_at(&b, 24),
        icon: u32_at(&b, 28),
        tip: (flags & NIF_TIP != 0).then(|| text_at(&b, 32, 128)),
        // NIS_HIDDEN, only when the app says it changes it
        hidden: (flags & NIF_STATE != 0 && mask & 1 != 0).then_some(state & 1 != 0),
        version: u32_at(&b, 808),
        guid: (flags & NIF_GUID != 0).then(|| guid_at(&b, 944)),
    })
}
fn guid_at(b: &[u8], at: usize) -> GUID {
    let mut d4 = [0u8; 8];
    d4.copy_from_slice(&b[at + 8..at + 16]);
    GUID::from_values(
        u32_at(b, at),
        u16::from_le_bytes([b[at + 4], b[at + 5]]),
        u16::from_le_bytes([b[at + 6], b[at + 7]]),
        d4,
    )
}
/// The menu's key for an icon: its GUID if it has one, else "window:id" (as `tray::Icon::key`).
fn key(guid: Option<GUID>, hwnd: u32, id: u32) -> String {
    match guid.filter(|g| *g != GUID::zeroed()) {
        Some(g) => format!("{g:?}"),
        None => format!("{}:{id}", hwnd as isize),
    }
}

/// Stores `value`; true when it is another one.
fn put<T: PartialEq>(slot: &mut T, value: T) -> bool {
    let changed = *slot != value;
    *slot = value;
    changed
}

/// Every icon the host holds, in the order apps first added them.
#[derive(Default)]
struct State {
    held: Vec<Entry>,
    /// exe (lower case) -> the order it was first seen, so a restarted app keeps its place.
    firsts: HashMap<String, u64>,
}
impl State {
    /// V1 `Apply`. `owner` gives the pid and exe of a window the first time it's seen.
    /// True when the list changed: many apps send the same icon and tip again every second, and
    /// each published list draws the bar again.
    fn apply(
        &mut self,
        n: &Note,
        owner: impl FnOnce() -> (u32, String),
        image: Option<Image>,
    ) -> bool {
        let k = key(n.guid, n.hwnd, n.id);
        let found = self.held.iter().position(|e| e.icon.key == k);
        if n.message == NIM_DELETE {
            return found.map(|i| self.held.remove(i)).is_some();
        }
        let i = match found {
            Some(i) => i,
            None if matches!(n.message, NIM_ADD | NIM_MODIFY) => {
                let (pid, exe) = owner();
                let next = self.firsts.len() as u64;
                let first = *self.firsts.entry(exe.to_lowercase()).or_insert(next);
                self.held.push(Entry {
                    hwnd: n.hwnd as isize,
                    callback: 0,
                    id: n.id,
                    version: 0,
                    show_tip: false,
                    pid,
                    hidden: false,
                    first,
                    icon: Icon {
                        key: k,
                        tip: String::new(),
                        exe,
                        image: None,
                        inverted: None,
                    },
                });
                self.held.len() - 1
            }
            None => return false,
        };
        let e = &mut self.held[i];
        // (an icon added by GUID may come back from a new window of its app)
        let mut changed =
            found.is_none() | put(&mut e.hwnd, n.hwnd as isize) | put(&mut e.id, n.id);
        if n.message == NIM_SETVERSION {
            changed |= put(&mut e.version, n.version);
        }
        if n.flags & NIF_MESSAGE != 0 {
            changed |= put(&mut e.callback, n.callback);
        }
        if let Some(img) = image.filter(|img| e.icon.image.as_ref() != Some(img)) {
            e.icon.inverted = tray::ink(&img);
            e.icon.image = Some(img);
            changed = true;
        }
        if let Some(tip) = &n.tip {
            changed |= put(&mut e.icon.tip, tip.clone());
            changed |= put(&mut e.show_tip, n.flags & NIF_SHOWTIP != 0);
        }
        if let Some(h) = n.hidden {
            changed |= put(&mut e.hidden, h);
        }
        changed
    }
    /// Icons whose app ended without removing them. True when any went.
    fn drop_dead(&mut self, alive: impl Fn(isize) -> bool) -> bool {
        let before = self.held.len();
        self.held.retain(|e| alive(e.hwnd));
        self.held.len() != before
    }
}

/// Some apps draw their icon small inside a big see-through square: the empty border is cut
/// off (to a square around what's drawn, a pixel of air kept) so every icon fills its slot.
fn trim(img: Image) -> Image {
    let (w, h) = (img.width as usize, img.height as usize);
    let (mut left, mut top, mut right, mut bottom) = (w, h, 0, 0);
    let mut any = false;
    for (i, p) in img.pixels.as_chunks::<4>().0.iter().enumerate() {
        if p[3] > 24 {
            let (x, y) = (i % w, i / w);
            (left, right, top, bottom) = (left.min(x), right.max(x), top.min(y), bottom.max(y));
            any = true;
        }
    }
    let side = (right + 1 - left).max(bottom + 1 - top);
    if !any || side * 10 >= w.max(h) * 8 {
        return img; // all see-through, or already fills it
    }
    let side = w.min(h).min(side + 2);
    let (cx, cy) = ((left + right).div_ceil(2), (top + bottom).div_ceil(2));
    let x0 = cx.saturating_sub(side / 2).min(w - side);
    let y0 = cy.saturating_sub(side / 2).min(h - side);
    let mut out = Vec::with_capacity(side * side * 4);
    for y in y0..y0 + side {
        out.extend_from_slice(&img.pixels[(y * w + x0) * 4..(y * w + x0 + side) * 4]);
    }
    Image {
        width: side as u32,
        height: side as u32,
        pixels: out.into(),
    }
}
/// The app's icon, copied at once (it may destroy it right after), premultiplied BGRA.
fn picture(handle: u32) -> Option<Image> {
    // SAFETY: a copy of the app's icon handle is read through WIC on this COM thread and
    // destroyed after; the pixel buffer is sized exactly from the bounded dimensions.
    unsafe {
        let copy = CopyIcon(HICON(handle as usize as _)).ok()?;
        let factory: windows::core::Result<IWICImagingFactory> =
            CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER);
        let bitmap = factory.and_then(|f| f.CreateBitmapFromHICON(copy));
        let _ = DestroyIcon(copy);
        let source = WICConvertBitmapSource(&GUID_WICPixelFormat32bppPBGRA, &bitmap.ok()?).ok()?;
        let (mut width, mut height) = (0, 0);
        source.GetSize(&mut width, &mut height).ok()?;
        if !(1..=256).contains(&width) || !(1..=256).contains(&height) {
            return None;
        }
        let mut pixels = vec![0; (width * height * 4) as usize];
        source
            .CopyPixels(std::ptr::null(), 4 * width, &mut pixels)
            .ok()?;
        Some(trim(Image {
            width,
            height,
            pixels: pixels.into(),
        }))
    }
}

/// Our window (0: not running). Other threads only post to it or move it.
static HOST: AtomicIsize = AtomicIsize::new(0);
/// The menu bar's strip in physical pixels, told to apps as "the taskbar" (empty: Explorer's).
static BAR: Mutex<RECT> = Mutex::new(RECT {
    left: 0,
    top: 0,
    right: 0,
    bottom: 0,
});
thread_local! {
    static STATE: RefCell<State> = RefCell::default();
}
fn alive(h: isize) -> bool {
    // SAFETY: IsWindow accepts any value.
    unsafe { IsWindow(Some(HWND(h as _))).as_bool() }
}
fn owner_pid(h: HWND) -> u32 {
    let mut pid = 0;
    // SAFETY: borrowed handle, writable pid.
    unsafe { GetWindowThreadProcessId(h, Some(&mut pid)) };
    pid
}
/// Every "Shell_TrayWnd" but ours, in Z-order.
fn trays() -> Vec<HWND> {
    let (mut list, mut after) = (vec![], None);
    // SAFETY: read-only top-level lookups; each found handle continues the walk.
    while let Ok(h) = unsafe { FindWindowExW(None, after, w!("Shell_TrayWnd"), PCWSTR::null()) } {
        if owner_pid(h) != std::process::id() {
            list.push(h);
        }
        after = Some(h);
    }
    list
}
/// Explorer's real taskbar window. Every app's tray call asks: the last answer stands while that
/// window lives (Explorer restarts), then all of them are looked through again.
pub(crate) fn explorer() -> Option<HWND> {
    static LAST: AtomicIsize = AtomicIsize::new(0);
    let last = HWND(LAST.load(Relaxed) as _);
    if is_tray(last) {
        return Some(last);
    }
    let found = trays().into_iter().find(|&h| {
        crate::desktop::process_file(owner_pid(h)).is_ok_and(|f| {
            f.rsplit('\\')
                .next()
                .is_some_and(|n| n.eq_ignore_ascii_case("explorer.exe"))
        })
    });
    LAST.store(found.map_or(0, |h| h.0 as isize), Relaxed);
    found
}
/// A live window that is a taskbar (a dead one's handle may name any other window later).
fn is_tray(h: HWND) -> bool {
    let mut class = [0u16; 16];
    // SAFETY: any handle value is accepted; the class goes into a sized buffer.
    let n = unsafe { GetClassNameW(h, &mut class) }.max(0) as usize;
    String::from_utf16_lossy(&class[..n]) == "Shell_TrayWnd"
}
/// Another app (V1 Glass) already hosts the tray: never take it from it.
fn foreign_host() -> bool {
    trays().into_iter().any(|h| Some(h) != explorer())
}

/// Starts the host on its own thread. False: V1 (or another shell) holds the tray.
pub(crate) fn start() -> bool {
    if HOST.load(Relaxed) != 0 {
        return true;
    }
    if foreign_host() {
        return false;
    }
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::Builder::new()
        .name("GlassV2 tray".into())
        .spawn(move || {
            if serve(&tx).is_err() {
                let _ = tx.send(false);
            }
        })
        .is_ok()
        && rx
            .recv_timeout(std::time::Duration::from_secs(2))
            .unwrap_or(false)
}
/// Closes the host and asks every app to add its icons again (they all still sit in
/// Explorer's tray too; the broadcast covers any a hung Explorer missed).
pub(crate) fn stop() {
    let h = HOST.swap(0, Relaxed);
    if h == 0 {
        return;
    }
    // SAFETY: our own window; WM_CLOSE destroys it on its thread. Bounded wait, then a
    // broadcast with no pointers.
    unsafe {
        let _ = SendMessageTimeoutW(
            HWND(h as _),
            WM_CLOSE,
            WPARAM(0),
            LPARAM(0),
            SMTO_NORMAL,
            2000,
            None,
        );
        let created = RegisterWindowMessageW(w!("TaskbarCreated"));
        let _ = PostMessageW(Some(HWND_BROADCAST), created, WPARAM(0), LPARAM(0));
    }
    tray::publish(vec![]);
}
/// Explorer restarted: ours goes back in front of its new tray, then every app is asked to
/// add its icons again (on the tray thread, so the order holds).
pub(crate) fn announce() {
    let h = HOST.load(Relaxed);
    if h != 0 {
        // SAFETY: a private message with no payload to our own window.
        let _ = unsafe { PostMessageW(Some(HWND(h as _)), ANNOUNCE, WPARAM(0), LPARAM(0)) };
    }
}
const ANNOUNCE: u32 = WM_APP + 7;
/// The menu bar's strip (physical px): apps placing menus by "the taskbar" put them under it.
pub(crate) fn set_bar(rc: RECT) {
    if let Ok(mut b) = BAR.lock() {
        *b = rc;
    }
    let h = HOST.load(Relaxed);
    if h != 0 {
        // SAFETY: our own never-shown window; asynchronous, so a busy tray thread never waits us.
        let _ = unsafe {
            SetWindowPos(
                HWND(h as _),
                Some(HWND_TOPMOST),
                rc.left,
                rc.top,
                rc.right - rc.left,
                rc.bottom - rc.top,
                SWP_NOACTIVATE | SWP_ASYNCWINDOWPOS,
            )
        };
    }
}
/// Runs work that must reach Explorer's own tray, not ours (the takeover's app-bar calls
/// made through ours didn't take effect in V1): ours steps behind for that moment.
pub(crate) fn aside<T>(work: impl FnOnce() -> T) -> T {
    let h = HOST.load(Relaxed);
    let place = |z: HWND| {
        if h != 0 {
            // SAFETY: z-order change of our own window only.
            let _ = unsafe {
                SetWindowPos(
                    HWND(h as _),
                    Some(z),
                    0,
                    0,
                    0,
                    0,
                    SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
                )
            };
        }
    };
    place(HWND_BOTTOM);
    let out = work();
    place(HWND_TOPMOST);
    out
}
/// Ours must be the first "Shell_TrayWnd" in Z-order (the one apps find). Apps' ITaskbarList
/// calls (progress, MarkFullscreenWindow) look up "TaskbandHWND" on it: lent from Explorer's.
fn keep_on_top(h: HWND) {
    // SAFETY: property reads/writes and a z-order change on our own window.
    unsafe {
        if let Some(ex) = explorer() {
            let band = GetPropW(ex, w!("TaskbandHWND"));
            if !band.is_invalid() && GetPropW(h, w!("TaskbandHWND")) != band {
                let _ = SetPropW(h, w!("TaskbandHWND"), Some(band));
            }
        }
        let first = FindWindowW(w!("Shell_TrayWnd"), PCWSTR::null()).ok();
        if lost_top(first.map(|f| f.0 as isize), h.0 as isize) {
            let _ = SetWindowPos(
                h,
                Some(HWND_TOPMOST),
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
            );
        }
    }
}
/// Apps find the tray by class name, topmost first: move only when ours is no longer it.
fn lost_top(first: Option<isize>, me: isize) -> bool {
    first != Some(me)
}
#[test]
fn the_host_reorders_only_when_it_lost_the_top() {
    assert!(!lost_top(Some(7), 7));
    assert!(lost_top(Some(8), 7));
    assert!(lost_top(None, 7), "unknown: put it back");
}
fn publish() {
    let list = STATE.with(|s| s.borrow().held.clone());
    tray::publish(list);
}

fn serve(ready: &std::sync::mpsc::Sender<bool>) -> windows::core::Result<()> {
    // SAFETY: this thread's own COM apartment, DPI mode and window, all made and used here.
    unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let _ = SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        let instance = GetModuleHandleW(None)?.into();
        RegisterClassW(&WNDCLASSW {
            lpfnWndProc: Some(proc),
            hInstance: instance,
            lpszClassName: w!("Shell_TrayWnd"),
            ..Default::default()
        });
        // A topmost tool popup of no size: never seen, never takes clicks.
        let h = CreateWindowExW(
            WS_EX_TOOLWINDOW | WS_EX_TOPMOST,
            w!("Shell_TrayWnd"),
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
        )?;
        // From a lower-rights app only this message is let in (an elevated shell).
        let _ = ChangeWindowMessageFilterEx(h, WM_COPYDATA, MSGFLT_ALLOW, None);
        HOST.store(h.0 as isize, Relaxed);
        let _ = ready.send(true);
        let bar = BAR.lock().map(|b| *b).unwrap_or_default();
        if bar.right > bar.left {
            set_bar(bar);
        }
        keep_on_top(h);
        // Up to a second late, so Windows can wake the PC once for several timers.
        SetCoalescableTimer(Some(h), 1, 2000, None, 1000);
        // Every app re-adds its icons when "the taskbar restarts": how the current ones arrive.
        let created = RegisterWindowMessageW(w!("TaskbarCreated"));
        let _ = PostMessageW(Some(HWND_BROADCAST), created, WPARAM(0), LPARAM(0));
        let mut m = MSG::default();
        while GetMessageW(&mut m, None, 0, 0).as_bool() {
            let _ = TranslateMessage(&m);
            DispatchMessageW(&m);
        }
        CoUninitialize();
    }
    Ok(())
}

/// Passed on to Explorer's tray as it is (3 s at most; a hung Explorer gets nothing).
fn forward(msg: u32, w: WPARAM, l: LPARAM) -> Option<LRESULT> {
    let ex = explorer()?;
    let mut out = 0usize;
    // SAFETY: the message and its arguments are passed through unchanged; the system
    // marshals WM_COPYDATA again for Explorer.
    let ok = unsafe { SendMessageTimeoutW(ex, msg, w, l, SMTO_ABORTIFHUNG, 3000, Some(&mut out)) };
    (ok.0 != 0).then_some(LRESULT(out as isize))
}
unsafe extern "system" fn proc(h: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    match msg {
        WM_CLOSE => {
            HOST.store(0, Relaxed);
            // SAFETY: our own window, on its thread.
            let _ = unsafe { DestroyWindow(h) };
            return LRESULT(0);
        }
        WM_DESTROY => {
            // SAFETY: ends this thread's loop.
            unsafe { PostQuitMessage(0) };
            return LRESULT(0);
        }
        ANNOUNCE => {
            keep_on_top(h);
            // SAFETY: a broadcast with no pointers.
            unsafe {
                let created = RegisterWindowMessageW(w!("TaskbarCreated"));
                let _ = PostMessageW(Some(HWND_BROADCAST), created, WPARAM(0), LPARAM(0));
            }
            return LRESULT(0);
        }
        WM_TIMER => {
            keep_on_top(h);
            if STATE.with(|s| s.borrow_mut().drop_dead(alive)) {
                publish();
            }
            return LRESULT(0);
        }
        WM_COPYDATA if l.0 != 0 => {
            // SAFETY: the system hands WM_COPYDATA a valid record and cbData readable bytes
            // for the duration of this call.
            let (kind, data) = unsafe {
                let cds = &*(l.0 as *const COPYDATASTRUCT);
                let data = if cds.lpData.is_null() {
                    &[][..]
                } else {
                    std::slice::from_raw_parts(cds.lpData as *const u8, cds.cbData as usize)
                };
                (cds.dwData, data)
            };
            if kind == 1
                && let Some(n) = parse(data)
            {
                let image = (n.flags & NIF_ICON != 0 && n.icon != 0)
                    .then(|| picture(n.icon))
                    .flatten();
                let changed = STATE.with(|s| {
                    s.borrow_mut().apply(
                        &n,
                        || {
                            let pid = owner_pid(HWND(n.hwnd as usize as _));
                            (pid, crate::desktop::process_file(pid).unwrap_or_default())
                        },
                        image,
                    )
                });
                if changed {
                    publish();
                }
            }
            if let Some(r) = answer(kind, data) {
                return LRESULT(r);
            }
            return forward(msg, w, l).unwrap_or(LRESULT(1));
        }
        // Sized to the bar: if anything shows it, it would swallow the bar's clicks.
        WM_WINDOWPOSCHANGED => {
            // SAFETY: style read/write of our own window.
            unsafe {
                let style = GetWindowLongW(h, GWL_STYLE);
                if style as u32 & WS_VISIBLE.0 != 0 {
                    SetWindowLongW(h, GWL_STYLE, style & !(WS_VISIBLE.0 as i32));
                }
            }
        }
        // Posted, never sent: sent, it put Explorer into a crash loop after a restart.
        m if m == WM_USER + 372 => {
            if let Some(ex) = explorer() {
                // SAFETY: plain values passed through.
                let _ = unsafe { PostMessageW(Some(ex), m, w, l) };
            }
            return LRESULT(0);
        }
        // Anything else meant for the taskbar (commands, app-bar notices) goes to Explorer.
        m if m == WM_COMMAND || (WM_USER..0xC000).contains(&m) => {
            return forward(m, w, l).unwrap_or_default();
        }
        _ => {}
    }
    // SAFETY: unhandled messages go to the default procedure with their own arguments.
    unsafe { DefWindowProcW(h, msg, w, l) }
}

/// The app-bar replies V2 gives itself (V1 / ManagedShell): None goes to Explorer.
/// `ours`: the question isn't about Explorer's own bar.
fn appbar_reply(message: u32, ours: bool) -> Option<isize> {
    match message {
        // ABM_GETSTATE: "always on top", not Explorer's auto-hide (maximised browsers left a gap)
        4 if ours => Some(ABS_ALWAYSONTOP as isize),
        // ABM_GETAUTOHIDEBAR(EX): there is none
        7 | 11 => Some(0),
        // ABM_ACTIVATE / ABM_WINDOWPOSCHANGED: passed on, they raised Explorer's hidden taskbar
        6 | 9 => Some(1),
        _ => None,
    }
}
/// Shell_NotifyIconGetRect answers: 1 its top-left corner, 2 its size, packed as Explorer does.
fn packed_rect(message: u32, r: RECT) -> Option<isize> {
    let pack = |hi: i32, lo: i32| (((hi & 0xffff) << 16) | (lo & 0xffff)) as isize;
    match message {
        1 => Some(pack(r.top, r.left)),
        2 => Some(pack(r.bottom - r.top, r.right - r.left)),
        _ => None,
    }
}
/// Questions answered here (on the tray thread); None: Explorer answers.
fn answer(kind: usize, b: &[u8]) -> Option<isize> {
    let bar = BAR.lock().map(|b| *b).unwrap_or_default();
    // APPBARMSGDATAV3 (64 bytes): APPBARDATA64, dwMessage, hSharedMemory, dwSourceProcessId
    if kind == 0 && b.len() == 64 && bar.right > bar.left {
        let message = u32_at(b, 40);
        if message == ABM_GETTASKBARPOS {
            let (shared, pid) = (
                u64::from_le_bytes(b[48..56].try_into().ok()?),
                u32_at(b, 56),
            );
            return taskbar_pos(shared, pid, bar).then_some(1);
        }
        let ours = explorer().is_none_or(|ex| ex.0 as usize as u32 != u32_at(b, 4));
        return appbar_reply(message, ours);
    }
    // WINNOTIFYICONIDENTIFIER (40 bytes): the icon the app last had clicked in the menu
    if kind == 3 && b.len() >= 40 {
        let guid = guid_at(b, 24);
        let at = tray::clicked_at(&key(Some(guid), u32_at(b, 16), u32_at(b, 20)))?;
        let r = RECT {
            left: at.x - 16,
            top: at.y - 16,
            right: at.x + 16,
            bottom: at.y + 16,
        };
        return packed_rect(u32_at(b, 4), r);
    }
    None
}
/// ABM_GETTASKBARPOS: the bar's strip at the top, written into the asking app's shared
/// memory. Only for an app with normal rights: an elevated shell never writes where a
/// low-rights caller aims it (another admin process); those get Explorer's answer.
fn taskbar_pos(shared: u64, pid: u32, bar: RECT) -> bool {
    if !not_elevated(pid) {
        return false;
    }
    // SAFETY: SHLockShared maps the caller's 40-byte APPBARDATA (or fails); only rc and uEdge
    // inside it are written, then it is unmapped.
    unsafe {
        let p = SHLockShared(HANDLE(shared as usize as _), pid);
        if p.is_null() {
            return false;
        }
        let abd = p.cast::<u8>();
        abd.add(12).cast::<u32>().write_unaligned(ABE_TOP);
        abd.add(16).cast::<RECT>().write_unaligned(bar);
        let _ = SHUnlockShared(p);
    }
    true
}
/// True only when the process can be opened and its token says "not elevated".
fn not_elevated(pid: u32) -> bool {
    // SAFETY: query-only handles, closed before returning; fixed-size token output.
    unsafe {
        let Ok(process) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) else {
            return false;
        };
        let mut token = HANDLE::default();
        let opened = OpenProcessToken(process, TOKEN_QUERY, &mut token).is_ok();
        let _ = CloseHandle(process);
        if !opened {
            return false;
        }
        let mut e = TOKEN_ELEVATION::default();
        let mut got = 0;
        let read = GetTokenInformation(
            token,
            TokenElevation,
            Some((&raw mut e).cast()),
            size_of::<TOKEN_ELEVATION>() as u32,
            &mut got,
        );
        let _ = CloseHandle(token);
        read.is_ok() && e.TokenIsElevated == 0
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn note(message: u32, hwnd: u32, id: u32, flags: u32, tip: &str) -> Vec<u8> {
        let mut b = vec![0u8; TRAYDATA];
        let mut put = |at: usize, v: u32| b[at..at + 4].copy_from_slice(&v.to_le_bytes());
        put(0, SIGNATURE);
        put(4, message);
        put(8, 956);
        put(12, hwnd);
        put(16, id);
        put(20, flags);
        put(24, 0x8063);
        put(288, 1); // NIS_HIDDEN in dwState
        put(292, 1);
        put(808, 4);
        for (i, u) in tip.encode_utf16().enumerate() {
            b[32 + i * 2..34 + i * 2].copy_from_slice(&u.to_le_bytes());
        }
        b
    }
    fn img(w: u32, h: u32, dot: Option<(u32, u32, u32)>) -> Image {
        let mut px = vec![0u8; (w * h * 4) as usize];
        for y in 0..h {
            for x in 0..w {
                let on = dot.is_none_or(|(x0, y0, s)| {
                    (x0..x0 + s).contains(&x) && (y0..y0 + s).contains(&y)
                });
                if on {
                    px[((y * w + x) * 4 + 3) as usize] = 255;
                }
            }
        }
        Image {
            width: w,
            height: h,
            pixels: px.into(),
        }
    }

    #[test]
    fn notify_icon_data_parses_like_explorer() {
        let n = parse(&note(
            NIM_ADD,
            0x1234,
            7,
            NIF_MESSAGE | NIF_TIP | NIF_STATE,
            "Steam",
        ))
        .expect("note");
        assert_eq!(
            (n.message, n.hwnd, n.id, n.callback, n.version),
            (NIM_ADD, 0x1234, 7, 0x8063, 4)
        );
        assert_eq!(
            (n.tip.as_deref(), n.hidden, n.guid),
            (Some("Steam"), Some(true), None)
        );
        // A short (old) structure: the rest reads as zero; the wrong signature or a scrap: none.
        let short = parse(&note(NIM_MODIFY, 1, 2, NIF_MESSAGE, "")[..152]).expect("short");
        assert_eq!((short.version, short.hidden, short.tip), (0, None, None));
        let mut wrong = note(NIM_ADD, 1, 2, 0, "");
        wrong[0] = 0;
        assert!(parse(&wrong).is_none() && parse(&[0; 20]).is_none());
        // With NIF_GUID the key is the GUID, so a new window of the app keeps the icon.
        let mut g = note(NIM_ADD, 9, 1, NIF_GUID, "");
        g[944] = 0xAB;
        let guid = parse(&g).and_then(|n| n.guid).expect("guid");
        assert_eq!(key(Some(guid), 9, 1), key(Some(guid), 10, 2));
        assert_eq!(key(None, 0x1234, 7), "4660:7");
    }

    #[test]
    fn icons_follow_add_modify_version_delete() {
        let mut s = State::default();
        let red = img(1, 1, None);
        let owner = || (42, r"C:\Apps\One.exe".to_owned());
        let add = parse(&note(NIM_ADD, 5, 1, NIF_MESSAGE | NIF_TIP, "one")).expect("add");
        assert!(s.apply(&add, owner, Some(red.clone())));
        let version = parse(&note(NIM_SETVERSION, 5, 1, 0, "")).expect("version");
        assert!(s.apply(&version, || unreachable!(), None));
        let tip = parse(&note(NIM_MODIFY, 5, 1, NIF_TIP | NIF_STATE, "one busy")).expect("tip");
        assert!(s.apply(&tip, || unreachable!(), None));
        let e = &s.held[0];
        assert_eq!(
            (e.pid, e.callback, e.version, e.hidden),
            (42, 0x8063, 4, true)
        );
        assert_eq!(
            (e.icon.tip.as_str(), e.icon.key.as_str()),
            ("one busy", "5:1")
        );
        assert!(
            e.icon.image.is_some() && e.icon.inverted.is_some(),
            "kept, inked"
        );
        // The same call again: nothing to publish, so the bar is not drawn again.
        assert!(!s.apply(&tip, || unreachable!(), Some(red.clone())));
        assert!(s.apply(&tip, || unreachable!(), Some(img(2, 2, None))));
        assert!(s.apply(&tip, || unreachable!(), Some(red)));
        // A second app, then the first restarts with a new window: it keeps its first place.
        let two = parse(&note(NIM_ADD, 6, 1, 0, "two")).expect("two");
        assert!(s.apply(&two, || (43, r"C:\Apps\Two.exe".into()), None));
        let gone = parse(&note(NIM_DELETE, 5, 1, 0, "")).expect("delete");
        assert!(s.apply(&gone, || unreachable!(), None));
        let back = parse(&note(NIM_ADD, 7, 1, 0, "")).expect("back");
        assert!(s.apply(&back, || (44, r"c:\apps\one.EXE".into()), None));
        let firsts: Vec<_> = s.held.iter().map(|e| (e.hwnd, e.first)).collect();
        assert_eq!(firsts, [(6, 1), (7, 0)]);
        // Nothing to modify or delete: no change; dead windows dropped.
        let stray = parse(&note(NIM_SETVERSION, 99, 1, 0, "")).expect("stray");
        assert!(!s.apply(&stray, || unreachable!(), None));
        assert!(s.drop_dead(|h| h == 7) && s.held.len() == 1 && !s.drop_dead(|_| true));
    }

    #[test]
    fn trim_and_answers() {
        let small = trim(img(32, 32, Some((12, 12, 8))));
        assert_eq!((small.width, small.height), (10, 10));
        assert!(small.pixels.as_chunks::<4>().0.iter().any(|p| p[3] == 255));
        assert_eq!(trim(img(16, 16, None)).width, 16, "already fills it");
        let r = RECT {
            left: 2500,
            top: 0,
            right: 2546,
            bottom: 54,
        };
        assert_eq!(packed_rect(1, r), Some(2500));
        assert_eq!(packed_rect(2, r), Some((54 << 16) | 46));
        assert_eq!(appbar_reply(ABM_GETSTATE, true), Some(2));
        assert_eq!(
            appbar_reply(ABM_GETSTATE, false),
            None,
            "Explorer's own: its state"
        );
        assert_eq!(appbar_reply(ABM_SETPOS, true), None);
        assert_eq!(appbar_reply(ABM_ACTIVATE, true), Some(1));
    }
}
